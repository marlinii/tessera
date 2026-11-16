//! An export of a real store: what goes, what stays home, and that what
//! was written is what was signed.

use std::fs;
use std::path::Path;

use serde_json::Value;
use tessera_core::{
    BrainStore, CaptionStore, ContentHash, EditStore, EntityKind, EventKind, Location, NewPhoto,
    PhotoId, PhotoStore, ReceiptStore, RollupScope, SensitivityTier, TagStore, Timestamp,
    VaultStore,
};
use tessera_export::{export, verify, Kind, Options, Signer, Usage};
use tessera_store::SqliteStore;

const DAY: i64 = 86_400_000;
/// 2025-03-22T10:00:00.
const MARCH_22: i64 = 1_742_637_600_000;

struct Library {
    store: SqliteStore,
    dir: tempfile::TempDir,
    signer: Signer,
}

impl Library {
    /// A photo with a real file behind it, taken `at`, described by a
    /// real model.
    fn photo(&self, name: &str, at: i64, caption: &str) -> PhotoId {
        let path = self.dir.path().join(name);
        fs::write(&path, format!("the bytes of {name}")).unwrap();
        let hash = ContentHash::from_bytes(*blake3::hash(&fs::read(&path).unwrap()).as_bytes());
        let id = self
            .store
            .insert_photo(&NewPhoto {
                content_hash: hash,
                file_path: path.to_string_lossy().into_owned(),
                taken_at: Some(Timestamp(at)),
                mime: "image/jpeg".into(),
                ..Default::default()
            })
            .unwrap();
        self.store
            .set_location(
                id,
                &Location {
                    lat: Some(38.6270),
                    lon: Some(-90.1994),
                    place_name: Some("St. Louis".into()),
                    admin_area: Some("Missouri".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        self.store
            .put_caption(id, "moondream2", 1, caption)
            .unwrap();
        self.store
            .put_receipt(id, &self.signer.receipt(&hash, Timestamp(at + 1)))
            .unwrap();
        id
    }

    fn out(&self, name: &str) -> std::path::PathBuf {
        self.dir.path().join("exports").join(name)
    }
}

fn library() -> Library {
    let dir = tempfile::tempdir().unwrap();
    Library {
        store: SqliteStore::open(dir.path().join("tessera.db")).unwrap(),
        dir,
        signer: Signer::from_bytes(&[9; 32]),
    }
}

fn lines(dir: &Path, file: &str) -> Vec<Value> {
    fs::read_to_string(dir.join(file))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Every byte the export wrote, as one string — for saying what is not in it.
fn everything(dir: &Path) -> String {
    let mut all = String::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            all.push_str(&String::from_utf8_lossy(&fs::read(path).unwrap()));
        }
    }
    all
}

#[test]
fn an_export_is_what_the_library_knows_and_checks_out() {
    let l = library();
    let a = l.photo(
        "pole-a.jpg",
        MARCH_22,
        "A wooden utility pole beside a road.",
    );
    let b = l.photo(
        "pole-b.jpg",
        MARCH_22 + 3_600_000,
        "A bucket truck under power lines.",
    );
    let c = l.photo("lake.jpg", MARCH_22 + 40 * DAY, "A still lake at dusk.");
    l.store.add_user_tag(a, "pole").unwrap();

    let place = l.store.put_entity(EntityKind::Place, "St. Louis").unwrap();
    for p in [a, b, c] {
        l.store.add_appearance(place, p, 1.0).unwrap();
    }
    l.store
        .put_rollup(
            RollupScope::Place,
            &place.0.to_string(),
            "Three photos over two months.",
            "{}",
        )
        .unwrap();
    let event = l
        .store
        .put_event(
            EventKind::Job,
            "Work in St. Louis — Mar 22, 2025",
            Timestamp(MARCH_22),
            Timestamp(MARCH_22 + 3_600_000),
            Some("St. Louis"),
            &[place],
        )
        .unwrap();
    l.store
        .put_rollup(
            RollupScope::Event,
            &event.0.to_string(),
            "Two photos of line work.",
            "{}",
        )
        .unwrap();
    l.store
        .put_rollup(RollupScope::Month, "2025-03", "A working month.", "{}")
        .unwrap();
    l.store
        .record_correction(
            "place:Saint Louis",
            Some(r#"{"label":"Saint Louis"}"#),
            Some(r#"{"label":"St. Louis"}"#),
            Some("owner"),
        )
        .unwrap();

    let dir = l.out("first");
    let report = export(
        &l.store,
        &l.signer,
        &dir,
        &Options {
            pictures: true,
            usage: Usage::NoTraining,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(report.manifest.photos, 3);
    assert_eq!(report.manifest.pictures, 3);
    assert_eq!(report.manifest.usage, Usage::NoTraining);
    assert_eq!(report.manifest.hub, l.signer.public_hex());
    assert_eq!(report.sensitive_held_back, 0);

    // Captions: the photo by its hash, its picture beside it, no path.
    let captions = lines(&dir, "captions.jsonl");
    assert_eq!(captions.len(), 3);
    let first = &captions[0];
    assert_eq!(first["caption"], "A wooden utility pole beside a road.");
    assert_eq!(first["place"], "St. Louis, Missouri");
    assert_eq!(first["taken_at"], "2025-03-22T10:00:00");
    assert_eq!(first["tags"][0], "pole");
    let image = dir.join(first["image"].as_str().unwrap());
    assert_eq!(fs::read(image).unwrap(), b"the bytes of pole-a.jpg");

    // The graph: the place, the event with its two photos, the month.
    let graph: Value =
        serde_json::from_slice(&fs::read(dir.join("graph.jsonld")).unwrap()).unwrap();
    let nodes = graph["@graph"].as_array().unwrap();
    let named = |name: &str| nodes.iter().find(|n| n["name"] == name).unwrap();
    assert_eq!(
        named("St. Louis")["description"],
        "Three photos over two months."
    );
    let ev = named("Work in St. Louis — Mar 22, 2025");
    assert_eq!(ev["photos"].as_array().unwrap().len(), 2);
    assert_eq!(ev["about"][0], named("St. Louis")["@id"]);
    assert_eq!(named("2025-03")["description"], "A working month.");
    assert_eq!(
        nodes.iter().filter(|n| n["@type"] == "Photograph").count(),
        3
    );

    // Questions answered in the library's own words.
    let questions = lines(&dir, "questions.jsonl");
    assert!(questions.iter().any(|q| {
        q["question"] == "What do my photos from March 2025 show?"
            && q["answer"] == "A working month."
    }));
    assert!(questions.iter().any(|q| {
        q["question"] == "What is in the photo taken in St. Louis, Missouri on May 1, 2025?"
            && q["answer"] == "A still lake at dusk."
    }));

    assert_eq!(
        lines(&dir, "corrections.jsonl")[0]["after"]["label"],
        "St. Louis"
    );
    assert_eq!(lines(&dir, "receipts.jsonl").len(), 3);

    // Where the photos live, and where exactly they were taken, stay home.
    let all = everything(&dir);
    assert!(!all.contains(&l.dir.path().to_string_lossy().into_owned()));
    assert!(!all.contains("pole-a.jpg"));
    assert!(!all.contains("38.627") && !all.contains("90.199"));

    // It is what was signed.
    let checked = verify(&dir).unwrap();
    assert!(checked.ok(), "{:?}", checked.problems);

    // And any change shows.
    let mut tampered = fs::read_to_string(dir.join("captions.jsonl")).unwrap();
    tampered = tampered.replace("wooden", "golden");
    fs::write(dir.join("captions.jsonl"), tampered).unwrap();
    fs::write(dir.join("extra.txt"), "slipped in").unwrap();
    let picture = fs::read_dir(dir.join("images"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(&picture, "another picture").unwrap();
    let problems = verify(&dir).unwrap().problems;
    assert!(problems
        .iter()
        .any(|p| p.starts_with("captions.jsonl: changed")));
    assert!(problems.iter().any(|p| p.starts_with("extra.txt")));
    assert!(problems
        .iter()
        .any(|p| p.contains("not the picture its name says")));

    // A manifest rewritten to match no longer carries the hub's signature.
    let manifest = fs::read_to_string(dir.join("manifest.json")).unwrap();
    fs::write(
        dir.join("manifest.json"),
        manifest.replace("no-training", "owner-only"),
    )
    .unwrap();
    assert!(verify(&dir)
        .unwrap()
        .problems
        .iter()
        .any(|p| p.contains("signature")));

    // An export never lands on top of another.
    assert!(export(&l.store, &l.signer, &dir, &Options::default()).is_err());
}

#[test]
fn the_vault_never_leaves_and_sensitive_only_when_told() {
    let l = library();
    let open = l.photo("open.jpg", MARCH_22, "A street in the morning.");
    let sensitive = l.photo("passport.jpg", MARCH_22 + 60_000, "A passport on a desk.");
    let vaulted = l.photo("secret.jpg", MARCH_22 + 120_000, "Something put away.");
    l.store
        .set_sensitivity(sensitive, SensitivityTier::Sensitive)
        .unwrap();
    let vault = l.store.create_vault("Private").unwrap();
    l.store.put_in_vault(vaulted, Some(vault)).unwrap();
    // Open on the owner's screen — and still not exported.
    l.store.unlock_vault(vault).unwrap();

    let place = l.store.put_entity(EntityKind::Place, "St. Louis").unwrap();
    for p in [open, sensitive] {
        l.store.add_appearance(place, p, 1.0).unwrap();
    }
    l.store
        .put_rollup(
            RollupScope::Place,
            &place.0.to_string(),
            "A street and a passport.",
            "{}",
        )
        .unwrap();
    let event = l
        .store
        .put_event(
            EventKind::Gathering,
            "Mar 22, 2025 — St. Louis",
            Timestamp(MARCH_22),
            Timestamp(MARCH_22 + 60_000),
            Some("St. Louis"),
            &[place],
        )
        .unwrap();
    l.store
        .put_rollup(
            RollupScope::Event,
            &event.0.to_string(),
            "A morning with a passport.",
            "{}",
        )
        .unwrap();
    l.store
        .put_rollup(RollupScope::Month, "2025-03", "Passport month.", "{}")
        .unwrap();
    // Corrections about people are the face layer's, and stay.
    l.store
        .record_correction("person:4", None, Some(r#"{"name":"Laura"}"#), Some("owner"))
        .unwrap();

    let dir = l.out("careful");
    let report = export(&l.store, &l.signer, &dir, &Options::default()).unwrap();
    assert_eq!(report.manifest.photos, 1);
    assert_eq!(report.sensitive_held_back, 1);
    assert_eq!(report.summaries_held_back, 3, "place, event and month");
    assert!(!report.manifest.includes_sensitive);

    let all = everything(&dir);
    for kept_home in ["passport", "Passport", "put away", "Laura"] {
        assert!(!all.contains(kept_home), "{kept_home} left the library");
    }
    assert_eq!(lines(&dir, "captions.jsonl").len(), 1);
    assert_eq!(lines(&dir, "receipts.jsonl").len(), 1);
    // The event is still there — the open photo was in it — without the
    // summary written over the sensitive one.
    let graph: Value =
        serde_json::from_slice(&fs::read(dir.join("graph.jsonld")).unwrap()).unwrap();
    let ev = graph["@graph"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["@type"] == "Event")
        .unwrap();
    assert_eq!(ev["photos"].as_array().unwrap().len(), 1);
    assert!(ev.get("description").is_none());
    assert!(verify(&dir).unwrap().ok());

    // Told to, the sensitive photo goes — the vaulted one still does not.
    let dir = l.out("told");
    let report = export(
        &l.store,
        &l.signer,
        &dir,
        &Options {
            include_sensitive: true,
            kinds: vec![Kind::Captions, Kind::Graph],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(report.manifest.photos, 2);
    assert_eq!(report.summaries_held_back, 0);
    assert!(report.manifest.includes_sensitive);
    assert_eq!(report.manifest.files.len(), 2, "only what was asked for");
    let all = everything(&dir);
    assert!(all.contains("A passport on a desk."));
    assert!(all.contains("Passport month."));
    assert!(!all.contains("put away"));
}

#[test]
fn a_stand_in_caption_is_not_exported_and_a_changed_file_is_not_copied() {
    let l = library();
    let real = l.photo("real.jpg", MARCH_22, "A dog on a porch.");
    let path = l.dir.path().join("mock.jpg");
    fs::write(&path, "mock bytes").unwrap();
    let mock = l
        .store
        .insert_photo(&NewPhoto {
            content_hash: ContentHash::from_bytes([3; 32]),
            file_path: path.to_string_lossy().into_owned(),
            mime: "image/jpeg".into(),
            ..Default::default()
        })
        .unwrap();
    l.store
        .put_caption(mock, "mock-captioner", 1, "a solid red image")
        .unwrap();

    // The described photo's file is edited behind the library's back.
    let photo = l.store.get_photo(real).unwrap().unwrap();
    fs::write(&photo.file_path, "not what was imported").unwrap();

    let dir = l.out("honest");
    let report = export(
        &l.store,
        &l.signer,
        &dir,
        &Options {
            pictures: true,
            kinds: vec![Kind::Captions],
            ..Default::default()
        },
    )
    .unwrap();
    let captions = lines(&dir, "captions.jsonl");
    assert_eq!(captions.len(), 1);
    assert_eq!(captions[0]["caption"], "A dog on a porch.");
    assert!(captions[0].get("image").is_none());
    assert_eq!(report.pictures_missing, 1);
    assert_eq!(report.manifest.pictures, 0);
    assert!(verify(&dir).unwrap().ok());

    // A picture a model generated from the described photo has a
    // description too — and is not exported as a photo of anything.
    let generated = l.photo(
        "made.jpg",
        MARCH_22 + 5,
        "A dog on a porch, as a watercolour.",
    );
    l.store
        .record_derivation(generated, real, "[]", "owner")
        .unwrap();
    l.store
        .mark_made(generated, Some("a-model"), true, true)
        .unwrap();
    let dir = l.out("made");
    export(
        &l.store,
        &l.signer,
        &dir,
        &Options {
            kinds: vec![Kind::Captions, Kind::Graph],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(lines(&dir, "captions.jsonl").len(), 1);
    assert!(!everything(&dir).contains("watercolour"));
    let graph: Value =
        serde_json::from_slice(&fs::read(dir.join("graph.jsonld")).unwrap()).unwrap();
    let made = graph["@graph"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n.get("isBasedOn").is_some())
        .unwrap();
    assert!(made["digitalSourceType"]
        .as_str()
        .unwrap()
        .ends_with("compositeWithTrainedAlgorithmicMedia"));
    l.store
        .set_status(generated, tessera_core::PhotoStatus::Missing)
        .unwrap();

    // A dataset with nothing in it yet is said to be empty, not written
    // as an empty file.
    let dir = l.out("not-yet");
    let report = export(
        &l.store,
        &l.signer,
        &dir,
        &Options {
            kinds: vec![Kind::Corrections, Kind::Graph],
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(report.empty, vec![Kind::Corrections]);
    assert!(!dir.join("corrections.jsonl").exists());
    assert_eq!(report.manifest.files.len(), 1);
    assert_eq!(report.manifest.files[0].records, 2, "the two photos");
    assert!(verify(&dir).unwrap().ok());
}
