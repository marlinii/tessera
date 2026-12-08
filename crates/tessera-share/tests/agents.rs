//! A peer's agent asking a share (spec §8.7, §9.3 "agent passthrough"):
//! only when the owner let agents in, only by what the share already
//! carries, and recorded on the owner's side with what was asked.

use std::sync::Arc;

use tessera_core::{
    AlbumStore, CaptionStore, ContentLevel, Location, MemoryLevel, NewAlbum, Peer, PhotoId,
    PhotoStore, Role, Scope, ShareId, ShareStore, Timestamp, VaultStore,
};
use tessera_index::ingest::{Indexer, Outcome};
use tessera_index::thumbnail::ThumbnailCache;
use tessera_share::{
    grant, load_or_create_key, Grant, Hub, HubConfig, Network, Places, Question, ShareError,
};
use tessera_store::SqliteStore;

const MAY_1: i64 = 1_714_521_600_000; // 2024-05-01T00:00Z
const DAY: i64 = 86_400_000;

struct Side {
    hub: Hub<SqliteStore>,
    store: Arc<SqliteStore>,
    dir: tempfile::TempDir,
}

async fn hub(name: &str) -> Side {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(dir.path().join("tessera.db")).unwrap());
    let key = load_or_create_key(&dir.path().join("hub.key")).unwrap();
    let hub = Hub::start(
        store.clone(),
        key,
        HubConfig {
            name: name.into(),
            places: Places {
                thumbs: ThumbnailCache::new(dir.path().join("thumbs"), 256),
                received: dir.path().join("received"),
                mirror: dir.path().join("mirror"),
            },
            network: Network::Loopback,
            port: None,
        },
    )
    .await
    .unwrap();
    Side { hub, store, dir }
}

/// A photo taken `day` days into May 2024 in `town`, described as `said`.
fn photo(side: &Side, shade: u8, town: &str, day: i64, said: &str) -> (PhotoId, String) {
    let path = side.dir.path().join(format!("{shade}.png"));
    image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([shade, x as u8, y as u8]))
        .save(&path)
        .unwrap();
    let Outcome::Imported(id) = Indexer::new(side.store.as_ref())
        .ingest_file(&path)
        .unwrap()
    else {
        panic!("{shade} imports");
    };
    let store = side.store.as_ref();
    store
        .set_location(
            id,
            &Location {
                place_name: Some(town.into()),
                admin_area: Some("St. Clair County, Illinois".into()),
                ..Location::default()
            },
        )
        .unwrap();
    store
        .set_taken_at(id, Some(Timestamp(MAY_1 + day * DAY)))
        .unwrap();
    store.put_caption(id, "moondream", 1, said).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    (id, blake3::hash(&bytes).to_hex().to_string())
}

fn refused(result: Result<impl std::fmt::Debug, ShareError>) -> String {
    match result {
        Err(ShareError::Refused(message)) => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn ask(text: Option<&str>, place: Option<&str>) -> Question {
    Question {
        text: text.map(str::to_string),
        place: place.map(str::to_string),
        ..Question::default()
    }
}

async fn found(side: &Side, owner: &Peer, share: ShareId, q: Question) -> Vec<String> {
    side.hub
        .remote_search(owner, share.0, q)
        .await
        .unwrap()
        .photos
        .into_iter()
        .map(|p| p.photo)
        .collect()
}

#[tokio::test]
async fn an_agent_searches_a_share_only_when_the_owner_let_it_and_only_by_what_it_carries() {
    let owner = hub("Owner").await;
    let crew = hub("Crew").await;
    let store = owner.store.as_ref();

    let (a, truck) = photo(&owner, 10, "Belleville", 1, "A red bucket truck by a pole");
    let (b, pole) = photo(&owner, 20, "Sauget", 3, "A leaning wooden pole");
    let (c, late) = photo(&owner, 30, "Belleville", 40, "A transformer on a pole");
    let (hidden, _) = photo(&owner, 40, "Belleville", 2, "A red truck in a vault");
    let job = store.create_album(&NewAlbum::manual("Job 42")).unwrap();
    for id in [a, b, c, hidden] {
        store.add_photo_to_album(job, id, None).unwrap();
    }
    let v = store.create_vault("Private").unwrap();
    store.put_in_vault(hidden, Some(v)).unwrap();

    let invite = owner
        .hub
        .invite(std::time::Duration::from_secs(60))
        .unwrap();
    let owner_seen = crew.hub.accept_invite(&invite).await.unwrap();
    let crew_seen = store.peer_by_endpoint(&crew.hub.id()).unwrap().unwrap();
    let share = |memory, agents| {
        grant(
            store,
            Grant {
                name: None,
                scope: Scope::album(job),
                landing: None,
                peer: crew_seen.id,
                role: Role::View,
                content: ContentLevel::Thumbnails,
                memory,
                agents,
            },
        )
        .unwrap()
    };
    let facts = share(MemoryLevel::Facts, false);

    // --- Off, as every share starts: the crew's people may look, their
    //     agents may not ask. The share says so, so nobody has to find out
    //     by being refused.
    let listed = crew.hub.remote_shares(&owner_seen).await.unwrap();
    assert!(!listed[0].agents);
    assert_eq!(
        refused(
            crew.hub
                .remote_search(&owner_seen, facts.0, Question::default())
                .await
        ),
        "the owner has not let agents search this share"
    );

    // --- On: places and dates, as the share carries them.
    assert!(store.set_share_agents(facts, true).unwrap());
    assert!(crew.hub.remote_shares(&owner_seen).await.unwrap()[0].agents);
    assert_eq!(
        found(&crew, &owner_seen, facts, ask(None, Some("belleville"))).await,
        vec![truck.clone(), late.clone()],
        "the vaulted Belleville photo is not there to be found"
    );
    assert_eq!(
        found(&crew, &owner_seen, facts, ask(None, Some("Illinois"))).await,
        vec![truck.clone(), pole.clone(), late.clone()]
    );
    let in_early_may = Question {
        from: Some(MAY_1),
        to: Some(MAY_1 + 10 * DAY),
        ..Question::default()
    };
    assert_eq!(
        found(&crew, &owner_seen, facts, in_early_may).await,
        vec![truck.clone(), pole.clone()]
    );
    // A facts share does not carry descriptions, so they cannot be searched.
    assert!(found(&crew, &owner_seen, facts, ask(Some("truck"), None))
        .await
        .is_empty());
    let cut = crew
        .hub
        .remote_search(
            &owner_seen,
            facts.0,
            Question {
                limit: Some(1),
                ..Question::default()
            },
        )
        .await
        .unwrap();
    assert_eq!((cut.total, cut.photos.len()), (3, 1));
    assert_eq!(cut.photos[0].caption, None);

    // --- Rich memory: descriptions too.
    let rich = share(MemoryLevel::Rich, true);
    assert_eq!(
        found(&crew, &owner_seen, rich, ask(Some("red truck"), None)).await,
        vec![truck.clone()],
        "every word must be there, and the vaulted one is still not"
    );

    // --- No memory: nothing to search by but time.
    let bare = share(MemoryLevel::None, true);
    assert_eq!(
        refused(
            crew.hub
                .remote_search(&owner_seen, bare.0, ask(None, Some("Belleville")))
                .await
        ),
        "this share carries no places or descriptions to search"
    );
    assert_eq!(
        found(&crew, &owner_seen, bare, Question::default())
            .await
            .len(),
        3
    );

    // --- Off again, in place; and a revoked share is no share.
    assert!(store.set_share_agents(facts, false).unwrap());
    assert_eq!(
        refused(
            crew.hub
                .remote_search(&owner_seen, facts.0, Question::default())
                .await
        ),
        "the owner has not let agents search this share"
    );
    store.revoke_share(rich).unwrap();
    assert!(!store.set_share_agents(rich, true).unwrap());
    assert_eq!(
        refused(
            crew.hub
                .remote_search(&owner_seen, rich.0, Question::default())
                .await
        ),
        "no such share"
    );

    // --- The owner reads what was asked, not just that something was.
    let audit = store.peer_audit(crew_seen.id, 50).unwrap();
    let asked: Vec<&str> = audit
        .iter()
        .filter(|e| e.request == "ask" && e.allowed)
        .map(|e| e.detail.as_str())
        .collect();
    assert!(asked.contains(&"\"red truck\": 1 of 1 photos"), "{asked:?}");
    assert!(
        asked.contains(&"2024-05-01 to 2024-05-10: 2 of 2 photos"),
        "{asked:?}"
    );
    assert!(audit
        .iter()
        .any(|e| e.request == "ask" && !e.allowed && e.share == Some(facts)));

    owner.hub.shutdown().await;
    crew.hub.shutdown().await;
}

#[test]
fn a_share_starts_closed_to_agents() {
    let store = SqliteStore::open_in_memory().unwrap();
    let peer = store.pin_peer(&"ab".repeat(32), "Crew", None).unwrap();
    let job = store.create_album(&NewAlbum::manual("Job")).unwrap();
    let id = grant(
        &store,
        Grant {
            name: None,
            scope: Scope::album(job),
            landing: None,
            peer,
            role: Role::View,
            content: ContentLevel::None,
            memory: MemoryLevel::None,
            agents: false,
        },
    )
    .unwrap();
    assert!(!store.get_share(id).unwrap().unwrap().agents);
}

/// An agent sees a peer's photo only when both switches the owner already
/// turns agree — agents let in, pictures carried — and then only its
/// preview, recorded on the owner's side as the agent's.
#[tokio::test]
async fn an_agent_sees_a_photo_only_when_agents_and_pictures_are_both_on() {
    let owner = hub("Owner").await;
    let crew = hub("Crew").await;
    let store = owner.store.as_ref();
    let (a, truck) = photo(&owner, 10, "Belleville", 1, "A red bucket truck by a pole");
    let (hidden, vaulted) = photo(&owner, 40, "Belleville", 2, "A red truck in a vault");
    let job = store.create_album(&NewAlbum::manual("Job 42")).unwrap();
    for id in [a, hidden] {
        store.add_photo_to_album(job, id, None).unwrap();
    }
    let v = store.create_vault("Private").unwrap();
    store.put_in_vault(hidden, Some(v)).unwrap();

    let invite = owner
        .hub
        .invite(std::time::Duration::from_secs(60))
        .unwrap();
    let owner_seen = crew.hub.accept_invite(&invite).await.unwrap();
    let crew_seen = store.peer_by_endpoint(&crew.hub.id()).unwrap().unwrap();
    let share = |content, agents| {
        grant(
            store,
            Grant {
                name: None,
                scope: Scope::album(job),
                landing: None,
                peer: crew_seen.id,
                role: Role::View,
                content,
                memory: MemoryLevel::Facts,
                agents,
            },
        )
        .unwrap()
    };
    let pictures_only = share(ContentLevel::Full, false);
    let journal = share(ContentLevel::None, true);
    let both = share(ContentLevel::Full, true);

    // Pictures for people, not for agents.
    assert_eq!(
        refused(
            crew.hub
                .remote_look(&owner_seen, pictures_only.0, &truck)
                .await
        ),
        "the owner has not let agents search this share"
    );
    // Agents, but no pictures to give them.
    assert_eq!(
        refused(crew.hub.remote_look(&owner_seen, journal.0, &truck).await),
        "this share carries no pictures for agents to look at"
    );
    // Both: the preview — not the original, though the share carries it.
    let (mime, bytes) = crew
        .hub
        .remote_look(&owner_seen, both.0, &truck)
        .await
        .unwrap();
    assert_eq!(mime, "image/jpeg");
    let preview = image::load_from_memory(&bytes).unwrap();
    assert!(preview.width() <= 256 && preview.height() <= 256);
    // A vaulted photo is as unreachable to an agent as to a person.
    assert!(crew
        .hub
        .remote_look(&owner_seen, both.0, &vaulted)
        .await
        .is_err());

    // Recorded under the crew, as the agent's.
    let audit = store.peer_audit(crew_seen.id, 50).unwrap();
    let looked: Vec<_> = audit.iter().filter(|e| e.request == "look").collect();
    assert_eq!(looked.iter().filter(|e| e.allowed).count(), 1);
    assert!(looked
        .iter()
        .any(|e| e.allowed && e.detail.starts_with("an agent looked at")));
    assert_eq!(looked.iter().filter(|e| !e.allowed).count(), 3);
}

#[tokio::test]
async fn an_agent_reads_a_share_in_sum_only_by_what_it_carries() {
    let owner = hub("Owner").await;
    let crew = hub("Crew").await;
    let store = owner.store.as_ref();

    let (a, _) = photo(&owner, 10, "Belleville", 1, "A red bucket truck");
    let (b, _) = photo(&owner, 20, "Belleville", 1, "A pole at dusk");
    let (c, _) = photo(&owner, 30, "Sauget", 3, "A leaning pole");
    let (d, _) = photo(&owner, 40, "Belleville", 40, "A transformer");
    let (hidden, _) = photo(&owner, 50, "Cahokia", 2, "In a vault");
    let job = store.create_album(&NewAlbum::manual("Job 42")).unwrap();
    for id in [a, b, c, d, hidden] {
        store.add_photo_to_album(job, id, None).unwrap();
    }
    let v = store.create_vault("Private").unwrap();
    store.put_in_vault(hidden, Some(v)).unwrap();

    let invite = owner
        .hub
        .invite(std::time::Duration::from_secs(60))
        .unwrap();
    let owner_seen = crew.hub.accept_invite(&invite).await.unwrap();
    let crew_seen = store.peer_by_endpoint(&crew.hub.id()).unwrap().unwrap();
    let share = |memory, agents| {
        grant(
            store,
            Grant {
                name: None,
                scope: Scope::album(job),
                landing: None,
                peer: crew_seen.id,
                role: Role::View,
                content: ContentLevel::None,
                memory,
                agents,
            },
        )
        .unwrap()
    };

    // --- Closed to agents: refused, like a search.
    let shut = share(MemoryLevel::Facts, false);
    assert_eq!(
        refused(crew.hub.remote_summary(&owner_seen, shut.0).await),
        "the owner has not let agents search this share"
    );

    // --- Facts: counts, months, places and days — never the vaulted photo.
    let facts = share(MemoryLevel::Facts, true);
    let sum = crew.hub.remote_summary(&owner_seen, facts.0).await.unwrap();
    assert_eq!(sum["photos"], 4, "{sum}");
    assert_eq!(sum["undated"], 0);
    assert_eq!(sum["first"], MAY_1 + DAY);
    assert_eq!(sum["last"], MAY_1 + 40 * DAY);
    assert_eq!(
        sum["months"],
        serde_json::json!([
            { "month": "2024-05", "photos": 3 },
            { "month": "2024-06", "photos": 1 },
        ])
    );
    assert_eq!(sum["places"][0]["place"], "Belleville");
    assert_eq!(sum["places"][0]["photos"], 3);
    assert_eq!(sum["places"][1]["place"], "Sauget");
    assert_eq!(sum["places"].as_array().unwrap().len(), 2);
    assert_eq!(sum["busiest_days"][0]["day"], "2024-05-02");
    assert_eq!(sum["busiest_days"][0]["photos"], 2);
    assert_eq!(sum["busiest_days"][0]["place"], "Belleville");
    assert!(!sum.to_string().contains("Cahokia"), "{sum}");
    assert!(sum.get("ok").is_none());

    // --- Times only: no places, no days that would name them.
    let times = share(MemoryLevel::None, true);
    let sum = crew.hub.remote_summary(&owner_seen, times.0).await.unwrap();
    assert_eq!(sum["photos"], 4);
    assert!(sum.get("places").is_none(), "{sum}");
    assert!(sum.get("busiest_days").is_none(), "{sum}");
    assert!(!sum.to_string().contains("Belleville"), "{sum}");

    // --- Revoked: the same "no such share" as everything else.
    store.revoke_share(facts).unwrap();
    assert_eq!(
        refused(crew.hub.remote_summary(&owner_seen, facts.0).await),
        "no such share"
    );

    // --- The owner reads that it was asked.
    let audit = store.peer_audit(crew_seen.id, 50).unwrap();
    assert!(audit.iter().any(|e| e.request == "summary"
        && e.allowed
        && e.detail == "an agent asked for a summary: 4 photos"));
    assert!(audit
        .iter()
        .any(|e| e.request == "summary" && !e.allowed && e.share == Some(shut)));

    owner.hub.shutdown().await;
    crew.hub.shutdown().await;
}
