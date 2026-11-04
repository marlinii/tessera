//! Carrying people across a re-detection (spec §6 Pass 2, Design Laws 7
//! and 10).
//!
//! A new detector, or a decoder that reads the photos differently, finds
//! every face again. The detector's own groupings are its guesses and are
//! redone; what the **owner** made of the faces is not a guess, and is
//! carried onto the face found at the same place in the same photo:
//!
//! - the people they named — or once named, since a share may still name
//!   them by key — keep their faces, their cluster number and their keys,
//!   so every share by person goes on holding the same photos;
//! - a face they confirmed stays confirmed;
//! - a face they took out of someone ("not them") stays out.
//!
//! Such a face keeps its row, and so its id: the corrections that shaped it
//! still undo. When the detection is redone its template goes at once —
//! templates from two detectors mean nothing to each other — and it waits,
//! still in its cluster, as an *earlier* face, until the new detector
//! reaches its photo. Matched, it takes the new box and template; not
//! matched, it stays earlier, for the owner to judge on the person's page.
//! Every other face goes, and the new detector groups what it finds afresh.
//!
//! The rule for "the same place" is overlap: boxes compared as fractions of
//! the frame each detector looked at, each earlier face paired with at most
//! one new face, the closest pairs first.

/// An earlier face the owner shaped, as SQL over `face f`: confirmed, in a
/// cluster that has a name or a sharing key, or taken out of someone.
pub(crate) const SHAPED: &str = "(f.confirmed = 1
      OR f.cluster_id IN (SELECT cluster_id FROM person)
      OR f.cluster_id IN (SELECT cluster_id FROM person_key)
      OR EXISTS (SELECT 1 FROM correction c WHERE c.target = 'face:' || f.id))";

/// Detect every face again, carrying what the owner made of them: the faces
/// they did not shape go, the rest lose their templates and wait for the new
/// detector, and every photo is due again.
///
/// Scans are made stale, not deleted, so a share that leaves someone out
/// goes on holding back, through the re-detection, exactly what it held
/// back before — what the earlier detector saw stands until the new one has
/// looked.
pub(crate) fn faces_again() -> [String; 3] {
    [
        format!("DELETE FROM face WHERE id IN (SELECT f.id FROM face f WHERE NOT {SHAPED})"),
        "UPDATE face SET embedding = X''".to_string(),
        "UPDATE face_scan SET pass_version = 0".to_string(),
    ]
}

/// Forget every face and name: what a re-detection does when the earlier
/// faces came from a stand-in, whose boxes are not anyone's face.
pub(crate) const FACES_WIPED: &[&str] = &[
    "DELETE FROM face",
    "DELETE FROM face_scan",
    "DELETE FROM person",
    "DELETE FROM person_key",
    "DELETE FROM correction WHERE target LIKE 'person:%'",
    "DELETE FROM correction WHERE target LIKE 'faces:%'",
    "DELETE FROM correction WHERE target LIKE 'face:%'",
];

/// What turning faces off deletes besides the faces and names themselves:
/// everything the face layer made or was told that could say who is who.
///
/// - the scan markers and every sharing key — a share that named someone
///   now fails closed;
/// - the corrections that named people, confirmed faces, took faces out of
///   someone, or answered a suggestion about people (whose record keeps the
///   suggestion's title — their names);
/// - what agents asked the face tools, as the audit log kept it: the call
///   stays on the record, its arguments — a name given, a person asked
///   about — do not.
pub(crate) const FORGOTTEN: &[&str] = &[
    "DELETE FROM face_scan",
    "DELETE FROM person_key",
    "DELETE FROM peer_person",
    "DELETE FROM correction WHERE target LIKE 'person:%'",
    "DELETE FROM correction WHERE target LIKE 'faces:%'",
    "DELETE FROM correction WHERE target LIKE 'face:%'",
    "DELETE FROM correction WHERE target LIKE 'suggestion:faded:%'",
    "DELETE FROM correction WHERE target LIKE 'suggestion:together:%'",
    // An argument is read only from a row that holds JSON, so one
    // unreadable row cannot stop the withdrawal.
    "UPDATE mcp_audit SET args_json = '{\"forgotten\":\"faces were turned off\"}'
     WHERE tool IN ('get_person', 'get_person_clusters', 'label_cluster', 'memory://people')
        OR (tool = 'answer_suggestion'
            AND (CASE WHEN json_valid(args_json) THEN json_extract(args_json, '$.key') END
                     LIKE 'faded:%'
                 OR CASE WHEN json_valid(args_json) THEN json_extract(args_json, '$.key') END
                     LIKE 'together:%'))
        OR (tool = 'navigate_to'
            AND lower(trim(CASE WHEN json_valid(args_json)
                                THEN json_extract(args_json, '$.target') END)) LIKE 'person%')
        OR (tool = 'record_correction'
            AND (lower(trim(CASE WHEN json_valid(args_json)
                                 THEN json_extract(args_json, '$.target') END)) LIKE 'person:%'
                 OR lower(trim(CASE WHEN json_valid(args_json)
                                    THEN json_extract(args_json, '$.target') END)) LIKE 'face%'
                 OR lower(trim(CASE WHEN json_valid(args_json)
                                    THEN json_extract(args_json, '$.target') END))
                     LIKE 'suggestion:%'))",
];

/// Set while a withdrawal's rewrite of the database is still owed.
pub(crate) const SCRUB_PENDING: &str = "faces_scrub_pending";

/// Whether a provider is a stand-in — the same test as `tessera-ai`'s
/// `is_stand_in`, which this crate cannot depend on.
pub(crate) fn is_stand_in(provider: &str) -> bool {
    provider.starts_with("mock")
}

/// A face box: x, y, width, height.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Bounds {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

impl Bounds {
    /// From the stored `[x, y, w, h]`.
    pub(crate) fn parse(json: &str) -> Option<Self> {
        match serde_json::from_str::<Vec<f64>>(json).ok()?.as_slice() {
            &[x, y, w, h] if w > 0.0 && h > 0.0 && [x, y, w, h].iter().all(|v| v.is_finite()) => {
                Some(Bounds { x, y, w, h })
            }
            _ => None,
        }
    }

    /// As stored: to a tenth of a pixel, whole pixels as detectors write
    /// them.
    pub(crate) fn to_json(self) -> String {
        let n = |v: f64| {
            let v = (v * 10.0).round() / 10.0;
            if v.fract() == 0.0 {
                format!("{}", v as i64)
            } else {
                format!("{v}")
            }
        };
        format!("[{},{},{},{}]", n(self.x), n(self.y), n(self.w), n(self.h))
    }

    /// As fractions of a frame.
    fn within(self, frame: (f64, f64)) -> Self {
        Bounds {
            x: self.x / frame.0,
            y: self.y / frame.1,
            w: self.w / frame.0,
            h: self.h / frame.1,
        }
    }

    fn area(self) -> f64 {
        self.w * self.h
    }

    fn centre(self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    fn contains(self, (px, py): (f64, f64)) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    /// Intersection over union.
    fn overlap(self, other: Self) -> f64 {
        let w = (self.x + self.w).min(other.x + other.w) - self.x.max(other.x);
        let h = (self.y + self.h).min(other.y + other.h) - self.y.max(other.y);
        if w <= 0.0 || h <= 0.0 {
            return 0.0;
        }
        let inter = w * h;
        inter / (self.area() + other.area() - inter)
    }
}

/// Below this, two boxes are not the same face. Detectors draw a face's box
/// differently — one to the chin, another to the hairline — and one 1.6
/// times the other's side, holding it, still overlaps it by 0.39; two faces
/// side by side in a crowd barely overlap at all.
const SAME_FACE: f64 = 0.3;

/// Frames within this of the same shape are the same picture at another
/// size; otherwise boxes in one mean nothing in the other.
const SAME_SHAPE: f64 = 0.01;

/// Pair earlier faces with new ones: `(earlier, new)` indexes, each used
/// once, the closest pairs first. Boxes are compared in the frames they
/// were found in when both are known, and as they are when not.
pub(crate) fn pair_up(
    earlier: &[Bounds],
    earlier_frame: Option<(f64, f64)>,
    new: &[Bounds],
    new_frame: Option<(f64, f64)>,
) -> Vec<(usize, usize)> {
    let (a, b): (Vec<Bounds>, Vec<Bounds>) = match (earlier_frame, new_frame) {
        (Some(ef), Some(nf)) => (
            earlier.iter().map(|e| e.within(ef)).collect(),
            new.iter().map(|n| n.within(nf)).collect(),
        ),
        _ => (earlier.to_vec(), new.to_vec()),
    };
    let mut candidates = Vec::new();
    for (i, e) in a.iter().enumerate() {
        for (j, n) in b.iter().enumerate() {
            let o = e.overlap(*n);
            // Overlapping enough, and one centred inside the other: a
            // neighbour's box that clips this one is not this face.
            if o >= SAME_FACE && (e.contains(n.centre()) || n.contains(e.centre())) {
                candidates.push((o, i, j));
            }
        }
    }
    candidates.sort_by(|x, y| y.0.total_cmp(&x.0).then((x.1, x.2).cmp(&(y.1, y.2))));
    let (mut used_e, mut used_n) = (vec![false; a.len()], vec![false; b.len()]);
    let mut out = Vec::new();
    for (_, i, j) in candidates {
        if !used_e[i] && !used_n[j] {
            used_e[i] = true;
            used_n[j] = true;
            out.push((i, j));
        }
    }
    out.sort_unstable();
    out
}

/// An earlier box the new scan did not find, moved into the new frame when
/// it is the same picture at another size — so its crop still shows the
/// face — and left as it was when it is not.
pub(crate) fn into_frame(
    b: Bounds,
    earlier_frame: Option<(f64, f64)>,
    new_frame: Option<(f64, f64)>,
) -> Bounds {
    let (Some(ef), Some(nf)) = (earlier_frame, new_frame) else {
        return b;
    };
    let shape = |f: (f64, f64)| f.0 / f.1;
    if (shape(ef) / shape(nf) - 1.0).abs() > SAME_SHAPE {
        return b;
    }
    let s = nf.0 / ef.0;
    Bounds {
        x: b.x * s,
        y: b.y * s,
        w: b.w * s,
        h: b.h * s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(x: f64, y: f64, w: f64, h: f64) -> Bounds {
        Bounds { x, y, w, h }
    }

    #[test]
    fn the_same_face_drawn_by_two_detectors_pairs() {
        // One draws to the chin, the other to the hairline and a little
        // wider; a neighbour stands beside.
        let earlier = [b(100.0, 100.0, 50.0, 60.0), b(170.0, 100.0, 50.0, 60.0)];
        let new = [b(165.0, 90.0, 62.0, 78.0), b(95.0, 92.0, 62.0, 76.0)];
        assert_eq!(pair_up(&earlier, None, &new, None), vec![(0, 1), (1, 0)]);
    }

    #[test]
    fn a_neighbour_is_not_the_face() {
        // Clipping it at the edge, not centred in it.
        let earlier = [b(100.0, 100.0, 50.0, 50.0)];
        let new = [b(130.0, 100.0, 50.0, 50.0)];
        assert!(pair_up(&earlier, None, &new, None).is_empty());
    }

    #[test]
    fn each_face_pairs_once_closest_first() {
        let earlier = [b(0.0, 0.0, 10.0, 10.0)];
        let new = [b(1.0, 1.0, 10.0, 10.0), b(0.0, 0.0, 10.0, 10.0)];
        assert_eq!(pair_up(&earlier, None, &new, None), vec![(0, 1)]);
    }

    #[test]
    fn frames_of_another_size_compare_as_fractions() {
        // The same photo decoded at half the size.
        let earlier = [b(400.0, 300.0, 100.0, 120.0)];
        let new = [b(200.0, 150.0, 50.0, 60.0)];
        assert!(pair_up(&earlier, None, &new, None).is_empty());
        let pairs = pair_up(
            &earlier,
            Some((2000.0, 1500.0)),
            &new,
            Some((1000.0, 750.0)),
        );
        assert_eq!(pairs, vec![(0, 0)]);
        // And a box not found again moves with the frame — when the frame
        // is the same picture, not when it turned.
        let moved = into_frame(earlier[0], Some((2000.0, 1500.0)), Some((1000.0, 750.0)));
        assert_eq!(moved, new[0]);
        let turned = into_frame(earlier[0], Some((2000.0, 1500.0)), Some((750.0, 1000.0)));
        assert_eq!(turned, earlier[0]);
    }

    #[test]
    fn boxes_roundtrip_and_nonsense_is_refused() {
        let x = Bounds::parse("[1.5, 2, 30, 40]").unwrap();
        assert_eq!(Bounds::parse(&x.to_json()), Some(x));
        assert_eq!(Bounds::parse("[1,2,3]"), None);
        assert_eq!(Bounds::parse("[1,2,0,4]"), None);
        assert_eq!(Bounds::parse("nope"), None);
    }
}
