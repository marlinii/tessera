//! Stories of spaces (spec §10.5), over HTTP: the owner's of a space it
//! owns, and a member's of a space it is in.
//!
//! The owner's is told from the library — the photos the space's members
//! see, with everything the library knows of them. A member's is told from
//! what their share lets them see, asked live or read from the owner's
//! relay, exactly as the gallery is: a member's story can say no more than
//! their own screen could. Either can be taken away as one web page with
//! its pictures inside it.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tessera_ai::story::{self, Picture, Story, StoryKind, StoryPhoto};
use tessera_core::{
    AlbumStore, AppearanceStore, CaptionStore, ContentLevel, PhotoStore, Scope, ShareStore, SpaceId,
};
use tessera_share::{RemotePhoto, Size};

use crate::share_api::{blocking, hub, offline, peer, ApiResult, ShareApiError};
use crate::state::AppState;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/share/spaces/:id/story", get(own_story))
        .route("/api/share/spaces/:id/story.html", get(own_page))
        .route(
            "/api/share/peers/:id/remote/:share/story",
            get(member_story),
        )
        .route(
            "/api/share/peers/:id/remote/:share/story.html",
            get(member_page),
        )
}

#[derive(Deserialize)]
struct Telling {
    #[serde(default)]
    kind: StoryKind,
}

/// What this library calls itself on its own photos.
fn me(st: &AppState) -> String {
    hub(st).map_or_else(|_| "You".to_string(), |h| h.name().to_string())
}

/// A space this library owns, told: the story, and where each photo's
/// file is, for its picture.
async fn told_here(
    st: &AppState,
    id: i64,
    kind: StoryKind,
) -> ApiResult<(Story, Vec<(String, tessera_core::Photo)>)> {
    let (store, me) = (st.store.clone(), me(st));
    blocking(move || {
        let space = store
            .get_space(SpaceId(id))?
            .filter(|s| s.closed_at.is_none())
            .ok_or_else(|| tessera_core::Error::not_found("space", id))?;
        let title = store
            .get_album(space.album)?
            .map_or_else(|| "A space".to_string(), |a| a.name);
        // What the members see — nothing in a vault, nothing sensitive —
        // since a story of a space is made to be shown to them.
        let (photos, _) =
            tessera_share::policy::holds_and_sealed(store.as_ref(), &Scope::album(space.album))?;
        let mut told = Vec::new();
        let mut files = Vec::new();
        for photo in photos {
            let hash = photo.content_hash.to_hex();
            let by = match store.contributed_by(photo.id)? {
                Some(peer) => store
                    .get_peer(peer)?
                    .map_or_else(|| "someone no longer paired".to_string(), |p| p.name),
                None => me.clone(),
            };
            let caption = store
                .captions_for(photo.id)?
                .into_iter()
                .find(|c| !c.model.starts_with("mock"))
                .map(|c| c.text);
            told.push(StoryPhoto {
                photo: hash.clone(),
                id: Some(photo.id.0),
                taken_at: photo.taken_at.map(|t| t.0),
                place: store.get_location(photo.id)?.and_then(|l| l.place_name),
                caption,
                by,
                score: store.appearance_for(photo.id)?.map(|a| a.aesthetic),
            });
            files.push((hash, photo));
        }
        Ok((story::tell(&title, kind, told), files))
    })
    .await
}

async fn own_story(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<Telling>,
) -> ApiResult<Json<Value>> {
    let (story, _) = told_here(&st, id, q.kind).await?;
    Ok(Json(json!({ "story": story })))
}

async fn own_page(
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Query(q): Query<Telling>,
) -> ApiResult<Response> {
    let (story, files) = told_here(&st, id, q.kind).await?;
    let thumbs = st.thumbs.clone();
    let pictures = blocking(move || {
        let mut out = HashMap::new();
        for (hash, photo) in files {
            let path = std::path::Path::new(&photo.file_path);
            // A picture that cannot be made is left blank, not the page.
            if let Ok(bytes) = thumbs
                .ensure_from_file(&photo.content_hash, path)
                .and_then(|t| Ok(std::fs::read(t)?))
            {
                out.insert(
                    hash,
                    Picture {
                        mime: "image/jpeg".into(),
                        bytes,
                    },
                );
            }
        }
        Ok(out)
    })
    .await?;
    Ok(page(&story, &pictures))
}

/// One of a peer's spaces, as this library sees it: the share's name, how
/// much it carries, and its photos — live, or from the owner's relay.
async fn seen_there(
    st: &AppState,
    id: i64,
    share: i64,
) -> ApiResult<(tessera_core::Peer, String, ContentLevel, Vec<RemotePhoto>)> {
    let peer = peer(st, id).await?;
    let hub = hub(st)?;
    let (shares, photos) = match hub.remote_shares(&peer).await {
        Ok(shares) => (shares, hub.remote_list(&peer, share).await?),
        Err(e) if offline(&e) => {
            let manifest = hub.mirror().manifest(&peer, share)?.ok_or(e)?;
            let photos = manifest.photos.into_iter().map(|p| p.photo).collect();
            (vec![manifest.share], photos)
        }
        Err(e) => return Err(e.into()),
    };
    let found = shares
        .into_iter()
        .find(|s| s.id == share && s.space)
        .ok_or_else(|| ShareApiError::Refused("no such space".into()))?;
    Ok((
        peer,
        found.name.unwrap_or_else(|| "A space".into()),
        found.content,
        photos,
    ))
}

fn told_there(
    peer: &tessera_core::Peer,
    me: &str,
    title: &str,
    kind: StoryKind,
    photos: &[RemotePhoto],
) -> Story {
    let told = photos
        .iter()
        .map(|p| StoryPhoto {
            photo: p.photo.clone(),
            id: None,
            taken_at: p.taken_at,
            place: p.place.clone(),
            caption: p.caption.clone(),
            by: if p.mine {
                me.to_string()
            } else {
                p.by.clone().unwrap_or_else(|| peer.name.clone())
            },
            score: p.score,
        })
        .collect();
    story::tell(title, kind, told)
}

async fn member_story(
    State(st): State<AppState>,
    Path((id, share)): Path<(i64, i64)>,
    Query(q): Query<Telling>,
) -> ApiResult<Json<Value>> {
    let (peer, title, _, photos) = seen_there(&st, id, share).await?;
    Ok(Json(
        json!({ "story": told_there(&peer, &me(&st), &title, q.kind, &photos) }),
    ))
}

async fn member_page(
    State(st): State<AppState>,
    Path((id, share)): Path<(i64, i64)>,
    Query(q): Query<Telling>,
) -> ApiResult<Response> {
    let (peer, title, content, photos) = seen_there(&st, id, share).await?;
    let story = told_there(&peer, &me(&st), &title, q.kind, &photos);
    let hub = hub(&st)?;
    let mut pictures = HashMap::new();
    if content >= ContentLevel::Thumbnails {
        for p in &photos {
            let got = match hub.fetch(&peer, share, &p.photo, Size::Thumb).await {
                Err(e) if offline(&e) => {
                    hub.mirrored_fetch(&peer, share, &p.photo, Size::Thumb)
                        .await
                }
                other => other,
            };
            // A picture the owner will not give is left blank, not the page.
            if let Ok(bytes) = got {
                pictures.insert(
                    p.photo.clone(),
                    Picture {
                        mime: "image/jpeg".into(),
                        bytes,
                    },
                );
            }
        }
    }
    Ok(page(&story, &pictures))
}

/// The story as a page to save.
fn page(story: &Story, pictures: &HashMap<String, Picture>) -> Response {
    let html = story::to_html(story, pictures);
    let name: String = story
        .title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{} story.html\"", name.trim()),
            ),
        ],
        html,
    )
        .into_response()
}
