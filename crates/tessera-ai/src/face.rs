//! The face-detection provider seam, a deterministic mock, and the face pass
//! (spec §6 Pass 2, Design Law 7 — **on by default**, until the owner turns
//! faces off; see `docs/faces.md`).
//!
//! The pass detects faces, stores identity embeddings, and groups them into
//! **anonymous clusters** by incremental centroid matching. Clusters stay
//! numbers until the owner labels them; labels live in one local-only row.
//! Nothing here runs unless the daemon was explicitly given a detector.

use std::path::Path;

use image::DynamicImage;
use tessera_core::{FaceStore, NewFace, PhotoId, PhotoStore, Result};

/// Two faces closer than this (cosine) are the same person. Real face
/// embeddings (ArcFace-class) separate identities well below this line;
/// the mock's synthetic vectors are near-orthogonal across identities.
const CLUSTER_THRESHOLD: f32 = 0.6;

/// Detects faces in an image and produces identity embeddings. The production
/// implementation is an SCRFD+ArcFace-class model; providers are swappable
/// per spec §12. **Off by default**: the daemon only runs this pass when the
/// owner opted in and supplied a detector.
pub trait FaceDetector {
    /// What produced these facts — `"ocrs"`, `"mock"`, a model id.
    ///
    /// Required, and deliberately not defaulted: the library redoes a pass
    /// whose provider changed, which only works if every provider says who it
    /// is. A name beginning with `mock` marks a stand-in, so the library can
    /// say so rather than presenting its output as the real thing
    /// ([`crate::is_stand_in`]).
    fn provider(&self) -> &str;

    /// The face-pass revision. Bumping it marks previous scans stale, so a
    /// stronger model re-detects over the whole library with no re-ingest.
    fn pass_version(&self) -> i64 {
        1
    }

    /// Cosine similarity at or above which a face joins a person's cluster.
    /// Each embedding model has its own scale: the mock's synthetic vectors
    /// are near-orthogonal across identities, SFace's are not.
    fn same_person(&self) -> f32 {
        CLUSTER_THRESHOLD
    }

    /// Detect faces, returning bounds + identity embeddings.
    ///
    /// `path` accompanies the decoded pixels so lightweight implementations
    /// (and the mock) can work without a model stack.
    fn detect(&self, path: &Path, image: &DynamicImage) -> Result<Vec<NewFace>>;
}

/// A deterministic, weight-free detector that "finds" a face for every
/// `(face-NAME)` segment in the file name (e.g. `party (face-al) (face-bo).jpg`
/// → two faces). The same NAME always produces the same embedding, and
/// different NAMEs produce near-orthogonal ones — so clustering behaves like
/// it would over real identity vectors.
///
/// This is **not** a real face model — it exists so the detect → store →
/// cluster → label pipeline can be verified end-to-end without model
/// downloads or biometric data.
#[derive(Clone, Debug, Default)]
pub struct MockFaceDetector;

impl MockFaceDetector {
    /// Create a mock detector.
    pub fn new() -> Self {
        Self
    }
}

/// A stable pseudo-random unit vector for an identity token.
fn identity_embedding(token: &str) -> Vec<f32> {
    // FNV-1a per dimension + a murmur-style finalizer: short tokens only
    // perturb FNV's low bits, so without the final mix every token maps to
    // nearly the same high bits — and the same vector.
    let mut v: Vec<f32> = (0..16u64)
        .map(|dim| {
            let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ dim.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            for b in token.bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
            h ^= h >> 33;
            h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
            h ^= h >> 33;
            h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
            h ^= h >> 33;
            // Map the hash to [-1, 1).
            (h >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0
        })
        .collect();
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    for x in &mut v {
        *x /= norm;
    }
    v
}

impl FaceDetector for MockFaceDetector {
    fn provider(&self) -> &str {
        "mock-faces"
    }

    fn detect(&self, path: &Path, _image: &DynamicImage) -> Result<Vec<NewFace>> {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let mut out = Vec::new();
        let mut rest = name;
        while let Some(open) = rest.find("(face-") {
            let after = &rest[open + 6..];
            let Some(close) = after.find(')') else {
                break;
            };
            let token = after[..close].trim();
            if !token.is_empty() {
                out.push(NewFace {
                    bbox: format!("[{},0,10,10]", out.len() * 12),
                    embedding: identity_embedding(token),
                });
            }
            rest = &after[close + 1..];
        }
        Ok(out)
    }
}

/// What one run of the face pass did.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct FaceReport {
    /// How many photos this run claimed from the backlog.
    ///
    /// The scheduler needs this and nothing else to know whether there is
    /// work left: a run that took fewer than it asked for has emptied the
    /// queue. Counting the backlog instead cost 97 ms a time, twelve times a
    /// batch, at fifty thousand photos — more than the work it was pacing.
    pub taken: u64,
    /// Photos scanned (including those with no faces).
    pub scanned: u64,
    /// Faces detected across scanned photos.
    pub faces: u64,
    /// Total clusters after the clustering step.
    pub clusters: u64,
}

/// Ties a [`FaceDetector`] to a store that is both a [`PhotoStore`] and a
/// [`FaceStore`]: detects faces over photos without an up-to-date scan, then
/// clusters every unassigned face. `D` may be a trait object.
pub struct FaceIndex<'a, D: ?Sized, S> {
    detector: &'a D,
    store: &'a S,
}

impl<'a, D, S> FaceIndex<'a, D, S>
where
    D: FaceDetector + ?Sized,
    S: PhotoStore + FaceStore,
{
    /// Create the face pass over `detector` and `store`.
    pub fn new(detector: &'a D, store: &'a S) -> Self {
        Self { detector, store }
    }

    /// Photos still needing a scan at the current pass version.
    pub fn pending(&self) -> Result<Vec<PhotoId>> {
        self.store
            .photos_needing_faces(self.detector.pass_version(), usize::MAX)
    }
    /// How many that is, without listing them.
    pub fn pending_count(&self) -> Result<u64> {
        self.store
            .count_photos_needing_faces(self.detector.pass_version())
    }

    /// Detect over up to `batch` pending photos, then cluster. Files that
    /// can't be decoded are skipped (they'll retry next pass).
    pub fn index_pending(&self, batch: usize) -> Result<FaceReport> {
        let version = self.detector.pass_version();
        let ids = self.store.photos_needing_faces(version, batch)?;
        let mut report = FaceReport {
            taken: ids.len() as u64,
            ..FaceReport::default()
        };
        for id in ids {
            let Some(photo) = self.store.get_photo(id)? else {
                continue;
            };
            let Ok(image) = tessera_index::decode::open(Path::new(&photo.file_path)) else {
                continue;
            };
            let faces = self.detector.detect(Path::new(&photo.file_path), &image)?;
            report.faces += faces.len() as u64;
            // The frame the boxes are in, so the next detector's can be
            // matched to these however the file is read then.
            let frame = Some((image.width(), image.height()));
            self.store.put_faces_in(id, version, frame, &faces)?;
            report.scanned += 1;
        }
        report.clusters = self.cluster_unassigned()?;
        Ok(report)
    }

    /// Assign every unclustered face to the nearest cluster centroid, or to a
    /// fresh cluster when nothing is close enough. Existing assignments (and
    /// with them, the owner's labels) are never disturbed, and a fresh
    /// cluster is numbered above every number held — by an earlier face
    /// waiting to be found again, a name or a key — so a stranger never
    /// takes the number of someone whose faces are not back yet.
    fn cluster_unassigned(&self) -> Result<u64> {
        let all = self.store.all_face_embeddings()?;

        // Build centroids of the clusters we already have.
        let mut centroids: Vec<(i64, Vec<f32>, usize)> = Vec::new();
        for f in all.iter().filter(|f| f.cluster_id.is_some()) {
            let id = f.cluster_id.unwrap_or_default();
            match centroids.iter_mut().find(|(c, ..)| *c == id) {
                Some((_, sum, n)) => {
                    add_into(sum, &f.embedding);
                    *n += 1;
                }
                None => centroids.push((id, f.embedding.clone(), 1)),
            }
        }
        let mut next_id = centroids
            .iter()
            .map(|&(c, ..)| c)
            .max()
            .unwrap_or(0)
            .max(self.store.max_cluster_id()?)
            + 1;

        for f in all.iter().filter(|f| f.cluster_id.is_none()) {
            let best = centroids
                .iter()
                .map(|(id, sum, n)| (*id, cosine(&f.embedding, sum, *n)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            let cluster = match best {
                Some((id, score)) if score >= self.detector.same_person() => id,
                _ => {
                    let id = next_id;
                    next_id += 1;
                    centroids.push((id, vec![0.0; f.embedding.len()], 0));
                    id
                }
            };
            self.store.assign_cluster(f.id, cluster)?;
            if let Some((_, sum, n)) = centroids.iter_mut().find(|(c, ..)| *c == cluster) {
                if sum.len() != f.embedding.len() {
                    *sum = vec![0.0; f.embedding.len()];
                    *n = 0;
                }
                add_into(sum, &f.embedding);
                *n += 1;
            }
        }

        Ok(centroids.len() as u64)
    }
}

fn add_into(sum: &mut [f32], v: &[f32]) {
    for (s, x) in sum.iter_mut().zip(v) {
        *s += x;
    }
}

/// Cosine between a vector and a centroid stored as (sum, count).
fn cosine(a: &[f32], sum: &[f32], _n: usize) -> f32 {
    if a.len() != sum.len() {
        return -1.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(sum) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        -1.0
    } else {
        dot / (na.sqrt() * nb.sqrt())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_detects_named_faces_deterministically() {
        let mock = MockFaceDetector::new();
        let img = DynamicImage::new_rgb8(1, 1);
        let faces = mock
            .detect(Path::new("/x/party (face-al) (face-bo).jpg"), &img)
            .unwrap();
        assert_eq!(faces.len(), 2);
        // Same token → identical embedding; different tokens → far apart.
        let again = mock
            .detect(Path::new("/y/other (face-al).jpg"), &img)
            .unwrap();
        assert_eq!(faces[0].embedding, again[0].embedding);
        let d = cosine(&faces[0].embedding, &faces[1].embedding, 1);
        assert!(d < CLUSTER_THRESHOLD, "identities too close: {d}");
        assert!(mock
            .detect(Path::new("/x/no-faces.jpg"), &img)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn identity_embeddings_are_unit_length() {
        let v = identity_embedding("al");
        let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-4);
    }
}
