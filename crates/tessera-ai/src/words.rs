//! Search by meaning without a picture model: over what the library
//! already knows of each photo, in words.
//!
//! A service brain cannot put pictures and words in one space — no
//! provider's API does. What nearly all of them do offer is an embedding
//! for *text*. So for an owner whose brains are services, search by
//! meaning works on each photo's **portrait in words**: its description,
//! its tags, the text read in it, where and when it was taken. "A red
//! truck at a job site" then finds the photo whose description says so.
//!
//! It is only as good as the words: a photo nothing has described is found
//! by its place and date alone. And what is sent to the service is those
//! words — not the picture — which the owner is told before it is.

use tessera_core::{
    CaptionStore, Error, OcrStore, Photo, PhotoId, PhotoStore, Result, TagStore, VectorStore,
};

use crate::semantic::EmbedReport;
use crate::service::Service;

/// Turns text into a vector. Its id starts with `text:` — that prefix is
/// how the store knows a vector was made from words, and drops it when a
/// photo's words change.
pub trait TextEmbedder: Send + Sync {
    /// The name its vectors are kept under.
    fn model_id(&self) -> &str;
    /// The vector for `text`.
    fn embed(&self, text: &str) -> Result<Vec<f32>>;
}

/// Text embeddings from a service.
pub struct ServiceTextEmbedder {
    service: std::sync::Arc<Service>,
    id: String,
}

impl ServiceTextEmbedder {
    /// Embeddings from `service`'s model.
    pub fn new(service: std::sync::Arc<Service>) -> Self {
        let id = format!("text:{}", service.id());
        Self { service, id }
    }
}

impl TextEmbedder for ServiceTextEmbedder {
    fn model_id(&self) -> &str {
        &self.id
    }

    fn embed(&self, text: &str) -> Result<Vec<f32>> {
        self.service.embed(text)
    }
}

/// A weight-free stand-in for tests: words hashed into a small space, so
/// texts sharing words are near each other.
#[derive(Clone, Debug, Default)]
pub struct MockTextEmbedder;

impl TextEmbedder for MockTextEmbedder {
    fn model_id(&self) -> &str {
        "text:mock-words"
    }

    fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let mut v = vec![0f32; 96];
        for word in text
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 2)
        {
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for b in word.bytes() {
                h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
            v[(h % 96) as usize] += 1.0;
        }
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            v.iter_mut().for_each(|x| *x /= norm);
        }
        Ok(v)
    }
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A photo in words: what a model said it shows, what it is tagged, the
/// text read in it, where and when. Never a stand-in's caption, never a
/// path or a file name.
pub fn portrait<S>(store: &S, photo: &Photo) -> Result<String>
where
    S: PhotoStore + CaptionStore + TagStore + OcrStore,
{
    let mut parts: Vec<String> = Vec::new();
    if let Some(caption) = store
        .captions_for(photo.id)?
        .into_iter()
        .filter(|c| !c.model.starts_with("mock") && !c.text.trim().is_empty())
        .max_by_key(|c| (c.pass_version, c.created_at))
    {
        parts.push(caption.text.trim().to_string());
    }
    let tags: Vec<String> = store
        .tags_for(photo.id)?
        .into_iter()
        .map(|t| t.tag)
        .collect();
    if !tags.is_empty() {
        parts.push(format!("Shows: {}.", tags.join(", ")));
    }
    let text: Vec<String> = store
        .ocr_for(photo.id)?
        .into_iter()
        .map(|r| r.text)
        .take(40)
        .collect();
    if !text.is_empty() {
        parts.push(format!("Text in it: {}.", text.join(" / ")));
    }
    if let Some(location) = store.get_location(photo.id)? {
        let place: Vec<String> = [location.place_name, location.admin_area, location.country]
            .into_iter()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .collect();
        if !place.is_empty() {
            parts.push(format!("Taken in {}.", place.join(", ")));
        }
    }
    if let Some(taken) = photo.taken_at {
        let (y, m, _) = taken.civil();
        parts.push(format!(
            "Taken in {} {y}.",
            MONTHS[(m as usize).clamp(1, 12) - 1]
        ));
    }
    if parts.is_empty() {
        parts.push("A photo.".to_string());
    }
    Ok(parts.join(" "))
}

/// The pass that embeds each photo's portrait, and the search over them.
pub struct WordsIndex<'a, E: ?Sized, S> {
    embedder: &'a E,
    store: &'a S,
    before: Option<&'a dyn Fn(PhotoId)>,
}

impl<'a, E, S> WordsIndex<'a, E, S>
where
    E: TextEmbedder + ?Sized,
    S: PhotoStore + CaptionStore + TagStore + OcrStore + VectorStore,
{
    /// The pass over `embedder` and `store`.
    pub fn new(embedder: &'a E, store: &'a S) -> Self {
        Self {
            embedder,
            store,
            before: None,
        }
    }

    /// Call `before` with each photo just before its words are handed to
    /// the embedder — for a brain off this computer, the moment they leave.
    pub fn sending(mut self, before: &'a dyn Fn(PhotoId)) -> Self {
        self.before = Some(before);
        self
    }

    /// Embed up to `batch` photos whose words have no vector yet — new
    /// photos, and photos whose words changed since.
    pub fn index_pending_report(&self, batch: usize) -> Result<EmbedReport> {
        let model = self.embedder.model_id();
        if !model.starts_with("text:") {
            return Err(Error::InvalidData(
                "a text embedder's id starts with text:".into(),
            ));
        }
        let ids = self.store.photos_without_embedding(model, batch)?;
        let taken = ids.len() as u64;
        let mut embedded = 0;
        for id in ids {
            let Some(photo) = self.store.get_photo(id)? else {
                continue;
            };
            let words = portrait(self.store, &photo)?;
            if let Some(before) = self.before {
                before(id);
            }
            let vector = self.embedder.embed(&words)?;
            self.store.put_embedding(id, model, &vector)?;
            embedded += 1;
        }
        Ok(EmbedReport { taken, embedded })
    }

    /// How many photos are waiting.
    pub fn pending_count(&self) -> Result<u64> {
        self.store
            .count_photos_without_embedding(self.embedder.model_id())
    }

    /// The photos whose words are nearest to `query`, best first.
    pub fn search(&self, query: &str, k: usize) -> Result<Vec<PhotoId>> {
        let vector = self.embedder.embed(query)?;
        let hits = self.store.nearest(self.embedder.model_id(), &vector, k)?;
        Ok(hits.into_iter().map(|h| h.photo_id).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tessera_core::{ContentHash, Location, NewPhoto, Timestamp};
    use tessera_store::SqliteStore;

    fn photo(store: &SqliteStore, n: u8, caption: &str) -> PhotoId {
        let id = store
            .insert_photo(&NewPhoto {
                content_hash: ContentHash::from_bytes([n; 32]),
                file_path: format!("/secret/folder/IMG_{n}.jpg"),
                taken_at: Some(Timestamp(1_751_364_000_000)),
                mime: "image/jpeg".into(),
                ..Default::default()
            })
            .unwrap();
        if !caption.is_empty() {
            store.put_caption(id, "a-real-model", 1, caption).unwrap();
        }
        id
    }

    #[test]
    fn a_photo_is_found_by_what_is_known_of_it_and_again_when_that_changes() {
        let store = SqliteStore::open_in_memory().unwrap();
        let truck = photo(&store, 1, "A red bucket truck parked under power lines.");
        let lake = photo(&store, 2, "A still lake at dusk with pine trees.");
        let bare = photo(&store, 3, "");
        store
            .set_location(
                bare,
                &Location {
                    place_name: Some("Nashville".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        // A stand-in's caption is not something the library knows.
        store
            .put_caption(bare, "mock-captioner", 1, "a solid red image")
            .unwrap();

        let words = portrait(&store, &store.get_photo(truck).unwrap().unwrap()).unwrap();
        assert!(
            words.contains("red bucket truck") && words.contains("July 2025"),
            "{words}"
        );
        assert!(
            !words.contains("secret") && !words.contains("IMG_"),
            "no path: {words}"
        );
        let words = portrait(&store, &store.get_photo(bare).unwrap().unwrap()).unwrap();
        assert!(
            words.contains("Nashville") && !words.contains("solid red"),
            "{words}"
        );

        let index = WordsIndex::new(&MockTextEmbedder, &store);
        assert_eq!(index.pending_count().unwrap(), 3);
        assert_eq!(index.index_pending_report(10).unwrap().embedded, 3);
        assert_eq!(index.pending_count().unwrap(), 0);
        assert_eq!(
            index.search("truck under power lines", 1).unwrap(),
            vec![truck]
        );
        assert_eq!(index.search("lake with trees", 1).unwrap(), vec![lake]);
        assert_eq!(index.search("Nashville", 1).unwrap(), vec![bare]);

        // New words about a photo: its old vector goes, and it is found by them.
        store.add_user_tag(lake, "canoe").unwrap();
        assert_eq!(
            index.pending_count().unwrap(),
            1,
            "only the photo that changed"
        );
        index.index_pending_report(10).unwrap();
        assert_eq!(index.search("canoe", 1).unwrap(), vec![lake]);
    }
}
