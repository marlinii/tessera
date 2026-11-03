//! Rescued from screenshots (spec §10.4): the photograph inside a
//! screenshot — a picture someone sent in a chat, a frame of a video call,
//! a post in a feed — found, so it can be cut out and kept as a photo of
//! its own rather than lost among receipts and conversations.
//!
//! Arithmetic over pixels, no model. Interface chrome is painted in flat
//! fills and crisp text; a photograph shown on a screen varies from pixel to
//! pixel almost everywhere and holds a great many colours. So: mark every
//! pixel that differs from its neighbours, and look for the largest
//! rectangle that is busy nearly throughout and rich in colour. A page of
//! text is busy only along its glyphs and nearly colourless; a grid of
//! thumbnails is crossed by flat gutters, and is not one photograph to
//! rescue; a small avatar or an emoji is too small to be worth it.
//!
//! [`photo_within`] answers where, as fractions of the frame; [`cut`] cuts
//! it from the original, each edge set where the screen's chrome meets the
//! photograph — to the pixel in a lossless screenshot, to within a
//! compression block in a lossy one, whose edges are smeared that far.

use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, Rgb, RgbImage};

/// Working width. Enough for a phone screen's photo to be a few hundred
/// cells, small enough to be a few milliseconds.
const WORK_W: u32 = 320;

/// Two neighbouring pixels within this of each other, on every channel,
/// are the same fill. Exactly: an interface's fills are exact, in a
/// lossless screenshot and inside a lossy one's flat blocks alike, while
/// even the smoothest backdrop of a photograph — a studio portrait's —
/// steps by a level here and there. A tolerance would take those for
/// chrome.
const SAME: i16 = 0;

/// A row or column counts toward the photograph when this much of it is
/// busy; a rectangle is one when this much of all of it is.
const LINE_BUSY: f32 = 0.5;
const RECT_BUSY: f32 = 0.72;

/// A row across the whole screen is worth starting from when this much of
/// it is busy: a photograph two-thirds the screen's width, and some chrome.
const SEED_BUSY: f32 = 0.3;

/// A photograph's tones are spread: its four commonest exact colours cover
/// at most this much of it. A bubble of text is its fill and its ink, and
/// little else. Measured on real phone screenshots: photographs 0.03–0.08,
/// a burnt-out window and all; bubbles of text and a byline beside its
/// avatar 0.57 and up.
const MAX_COMMON: f32 = 0.4;

/// Grey levels a photograph shows at least — black and white ones too,
/// which have scarcely any colours: an old print of a grandparent sent in
/// a family chat is exactly what this is for.
const MIN_LEVELS: usize = 48;

/// The least a rescued photograph is, as a share of the screen.
const MIN_W: f32 = 0.3;
const MIN_H: f32 = 0.1;
const MIN_AREA: f32 = 0.08;

/// An edge line of a rectangle less busy than this is peeled off it: the
/// ringing a lossy screenshot leaves in the chrome around a photograph, or
/// a line of text that ran up to it, is busy, but not as busy as the
/// photograph is.
const PEEL: f32 = 0.85;

/// Inside a rectangle, a line busier than this is not a gutter.
const GUTTER: f32 = 0.04;

/// The busy map of a working copy.
struct Busy {
    w: usize,
    h: usize,
    /// Prefix sums, `(w + 1) × (h + 1)`.
    sum: Vec<u32>,
}

impl Busy {
    fn of(img: &RgbImage) -> Self {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let differs = |a: &Rgb<u8>, b: &Rgb<u8>| {
            a.0.iter()
                .zip(b.0.iter())
                .any(|(x, y)| (*x as i16 - *y as i16).abs() > SAME)
        };
        let mut sum = vec![0u32; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0u32;
            for x in 0..w {
                let p = img.get_pixel(x as u32, y as u32);
                let right = (x + 1 < w) && differs(p, img.get_pixel(x as u32 + 1, y as u32));
                let down = (y + 1 < h) && differs(p, img.get_pixel(x as u32, y as u32 + 1));
                row += u32::from(right || down);
                sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1] + row;
            }
        }
        Busy { w, h, sum }
    }

    /// Busy pixels in `[x0, x1) × [y0, y1)`.
    fn count(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> u32 {
        let s = |x: usize, y: usize| self.sum[y * (self.w + 1) + x];
        s(x1, y1) + s(x0, y0) - s(x1, y0) - s(x0, y1)
    }

    fn share(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> f32 {
        let area = (x1 - x0) * (y1 - y0);
        if area == 0 {
            return 0.0;
        }
        self.count(x0, y0, x1, y1) as f32 / area as f32
    }
}

/// The longest run of indexes in `0..n` where `busy(i)` holds, bridging
/// gaps of up to `gap`.
fn longest_run(n: usize, gap: usize, busy: impl Fn(usize) -> bool) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    let mut start: Option<usize> = None;
    let mut last = 0;
    for i in 0..n {
        if busy(i) {
            match start {
                Some(_) if i - last <= gap + 1 => {}
                _ => {
                    if let Some(s) = start {
                        if best.is_none_or_shorter(last + 1 - s) {
                            best = Some((s, last + 1));
                        }
                    }
                    start = Some(i);
                }
            }
            last = i;
        }
    }
    if let Some(s) = start {
        if best.is_none_or_shorter(last + 1 - s) {
            best = Some((s, last + 1));
        }
    }
    best
}

trait Shorter {
    fn is_none_or_shorter(&self, len: usize) -> bool;
}

impl Shorter for Option<(usize, usize)> {
    fn is_none_or_shorter(&self, len: usize) -> bool {
        self.map_or(true, |(a, b)| b - a < len)
    }
}

/// Every run in `0..n` where `busy(i)` holds, bridging gaps up to `gap`.
fn runs(n: usize, gap: usize, busy: impl Fn(usize) -> bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut last = 0;
    for i in 0..n {
        if busy(i) {
            if let Some(s) = start {
                if i - last > gap + 1 {
                    out.push((s, last + 1));
                    start = Some(i);
                }
            } else {
                start = Some(i);
            }
            last = i;
        }
    }
    if let Some(s) = start {
        out.push((s, last + 1));
    }
    out
}

/// How a rectangle's tones are spread: the share of it its four commonest
/// exact colours cover, and how many grey levels it shows.
fn tones(img: &RgbImage, x0: usize, y0: usize, x1: usize, y1: usize) -> (f32, usize) {
    let mut counts: std::collections::HashMap<[u8; 3], u32> = std::collections::HashMap::new();
    let mut levels = [false; 256];
    for y in y0..y1 {
        for x in x0..x1 {
            let p = img.get_pixel(x as u32, y as u32).0;
            *counts.entry(p).or_default() += 1;
            let luma =
                (u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000;
            levels[luma as usize] = true;
        }
    }
    let mut top: Vec<u32> = counts.into_values().collect();
    top.sort_unstable_by(|a, b| b.cmp(a));
    let area = ((x1 - x0) * (y1 - y0)).max(1) as f32;
    let common = top.iter().take(4).sum::<u32>() as f32 / area;
    (common, levels.iter().filter(|l| **l).count())
}

/// Widen a rectangle over what a photograph can hold that chrome cannot be
/// told from: a blown-out window or sky is as flat as any interface fill,
/// but the photograph goes on beyond it. Each side moves out to the
/// farthest line that is as busy as a photograph's own, walking across
/// lines that are only partly flat — and stopping at one flat all the way
/// across, which is the gap between a photograph and whatever is next to
/// it, or the frame's edge.
fn widen(b: &Busy, r: (usize, usize, usize, usize)) -> (usize, usize, usize, usize) {
    let (mut x0, mut y0, mut x1, mut y1) = r;
    let col = |x: usize, y0: usize, y1: usize| b.share(x, y0, x + 1, y1);
    let row = |y: usize, x0: usize, x1: usize| b.share(x0, y, x1, y + 1);
    for _ in 0..2 {
        let mut far = x0;
        for x in (0..x0).rev() {
            let share = col(x, y0, y1);
            if share < GUTTER {
                break;
            }
            if share >= PEEL {
                far = x;
            }
        }
        x0 = far;
        let mut far = x1;
        for x in x1..b.w {
            let share = col(x, y0, y1);
            if share < GUTTER {
                break;
            }
            if share >= PEEL {
                far = x + 1;
            }
        }
        x1 = far;
        let mut far = y0;
        for y in (0..y0).rev() {
            let share = row(y, x0, x1);
            if share < GUTTER {
                break;
            }
            if share >= PEEL {
                far = y;
            }
        }
        y0 = far;
        let mut far = y1;
        for y in y1..b.h {
            let share = row(y, x0, x1);
            if share < GUTTER {
                break;
            }
            if share >= PEEL {
                far = y + 1;
            }
        }
        y1 = far;
    }
    (x0, y0, x1, y1)
}

/// Tighten a rectangle onto what is busy: rows, then columns, then rows
/// again, each kept where at least [`LINE_BUSY`] of it is.
fn tighten(b: &Busy, r: (usize, usize, usize, usize)) -> Option<(usize, usize, usize, usize)> {
    let (mut x0, mut y0, mut x1, mut y1) = r;
    let gap = |n: usize| (n / 100).max(1);
    for _ in 0..2 {
        let (a, z) = longest_run(x1 - x0, gap(b.w), |i| {
            b.share(x0 + i, y0, x0 + i + 1, y1) >= LINE_BUSY
        })?;
        (x0, x1) = (x0 + a, x0 + z);
        let (a, z) = longest_run(y1 - y0, gap(b.h), |i| {
            b.share(x0, y0 + i, x1, y0 + i + 1) >= LINE_BUSY
        })?;
        (y0, y1) = (y0 + a, y0 + z);
    }
    let row = |y: usize, x0: usize, x1: usize| b.share(x0, y, x1, y + 1);
    let col = |x: usize, y0: usize, y1: usize| b.share(x, y0, x + 1, y1);
    while y1 > y0 + 1 && row(y0, x0, x1) < PEEL {
        y0 += 1;
    }
    while y1 > y0 + 1 && row(y1 - 1, x0, x1) < PEEL {
        y1 -= 1;
    }
    while x1 > x0 + 1 && col(x0, y0, y1) < PEEL {
        x0 += 1;
    }
    while x1 > x0 + 1 && col(x1 - 1, y0, y1) < PEEL {
        x1 -= 1;
    }
    Some((x0, y0, x1, y1))
}

/// Whether a flat line crosses the rectangle away from its edges — the
/// gutter of a grid of thumbnails, or between two pictures.
fn crossed(b: &Busy, (x0, y0, x1, y1): (usize, usize, usize, usize)) -> bool {
    let inset = |a: usize, z: usize| (a + (z - a) / 20, z - (z - a) / 20);
    let (ya, yz) = inset(y0, y1);
    let (xa, xz) = inset(x0, x1);
    (ya..yz).any(|y| b.share(x0, y, x1, y + 1) < GUTTER)
        || (xa..xz).any(|x| b.share(x, y0, x + 1, y1) < GUTTER)
}

/// Where the photograph inside a screenshot is, as `[x, y, w, h]` fractions
/// of the frame — `None` when there is none worth rescuing.
pub fn photo_within(image: &DynamicImage) -> Option<[f32; 4]> {
    let (w0, h0) = image.dimensions();
    if w0 < 64 || h0 < 64 {
        return None;
    }
    // Nearest, so a flat fill stays exactly flat in the working copy.
    let img = if w0 > WORK_W {
        let h = ((h0 as f64 * WORK_W as f64 / w0 as f64).round() as u32).max(1);
        image.resize_exact(WORK_W, h, FilterType::Nearest).to_rgb8()
    } else {
        image.to_rgb8()
    };
    let b = Busy::of(&img);
    let (w, h) = (b.w, b.h);

    let mut best: Option<((usize, usize, usize, usize), usize)> = None;
    let seeds = runs(h, (h / 50).max(1), |y| b.share(0, y, w, y + 1) >= SEED_BUSY);
    for (y0, y1) in seeds {
        let Some(r) = tighten(&b, (0, y0, w, y1)).map(|r| widen(&b, r)) else {
            continue;
        };
        let (x0, y0, x1, y1) = r;
        let (rw, rh) = ((x1 - x0) as f32 / w as f32, (y1 - y0) as f32 / h as f32);
        if rw < MIN_W || rh < MIN_H || rw * rh < MIN_AREA {
            continue;
        }
        if b.share(x0, y0, x1, y1) < RECT_BUSY || crossed(&b, r) {
            continue;
        }
        let (common, levels) = tones(&img, x0, y0, x1, y1);
        if common > MAX_COMMON || levels < MIN_LEVELS {
            continue;
        }
        let area = (x1 - x0) * (y1 - y0);
        if best.map_or(true, |(_, a)| area > a) {
            best = Some((r, area));
        }
    }
    let ((x0, y0, x1, y1), _) = best?;
    let (fw, fh) = (w as f32, h as f32);
    Some([
        x0 as f32 / fw,
        y0 as f32 / fh,
        (x1 - x0) as f32 / fw,
        (y1 - y0) as f32 / fh,
    ])
}

/// The rectangle in pixels of `image`, edges moved — a few pixels at most —
/// to where the chrome meets the photograph: the row or column across
/// which the picture changes most.
pub fn place(image: &DynamicImage, within: [f32; 4]) -> Option<(u32, u32, u32, u32)> {
    let (iw, ih) = image.dimensions();
    let [fx, fy, fw, fh] = within;
    if !(fw > 0.0 && fh > 0.0 && fx >= 0.0 && fy >= 0.0 && fx + fw <= 1.001 && fy + fh <= 1.001) {
        return None;
    }
    let luma = image.to_luma8();
    let at = |x: u32, y: u32| i32::from(luma.get_pixel(x.min(iw - 1), y.min(ih - 1)).0[0]);
    let mut x0 = (fx * iw as f32).round() as i64;
    let mut y0 = (fy * ih as f32).round() as i64;
    let mut x1 = ((fx + fw) * iw as f32).round() as i64;
    let mut y1 = ((fy + fh) * ih as f32).round() as i64;
    // How far the coarse edge can be off: a working pixel, and a lossy
    // screenshot's ringing — one compression block — beside it.
    let reach = 2 * (iw as f32 / WORK_W as f32).ceil() as i64 + 10;
    let clamp = |v: i64, hi: u32| v.clamp(0, i64::from(hi));

    // How flat a line is: the share of neighbouring pixels along it within
    // `tol` of each other. Exactly for a lossless screenshot; loosely for a
    // lossy one, whose chrome rings beside a photograph.
    let flatness = |pixels: &mut dyn Iterator<Item = (i32, i32)>, tol: i32| -> f32 {
        let (mut same, mut n) = (0u32, 0u32);
        for (a, b) in pixels {
            n += 1;
            same += u32::from((a - b).abs() <= tol);
        }
        if n == 0 {
            0.0
        } else {
            same as f32 / n as f32
        }
    };
    let row_flat = |y: i64, x0: i64, x1: i64, tol: i32| -> f32 {
        let (a, z) = (x0.max(1) as u32, x1.min(i64::from(iw)) as u32);
        let y = y.clamp(0, i64::from(ih) - 1) as u32;
        flatness(
            &mut (a..z).step_by(2).map(|x| (at(x, y), at(x - 1, y))),
            tol,
        )
    };
    let col_flat = |x: i64, y0: i64, y1: i64, tol: i32| -> f32 {
        let (a, z) = (y0.max(1) as u32, y1.min(i64::from(ih)) as u32);
        let x = x.clamp(0, i64::from(iw) - 1) as u32;
        flatness(
            &mut (a..z).step_by(2).map(|y| (at(x, y), at(x, y - 1))),
            tol,
        )
    };
    // How much flatter the outside line is than the inside one — chrome
    // against photograph — on whichever reading says so more clearly.
    let contrast = |outside: &dyn Fn(i32) -> f32, inside: &dyn Fn(i32) -> f32| -> f32 {
        [0, 4]
            .iter()
            .map(|&t| outside(t) - inside(t))
            .fold(f32::MIN, f32::max)
    };

    // The boundary between row `y - 1` and row `y`, across [x0, x1).
    let row_step = |y: i64, x0: i64, x1: i64| -> i64 {
        if y <= 0 || y >= i64::from(ih) {
            return 0;
        }
        let (a, z) = (x0.max(0) as u32, x1.min(i64::from(iw)) as u32);
        (a..z)
            .step_by(2)
            .map(|x| i64::from((at(x, y as u32) - at(x, y as u32 - 1)).abs()))
            .sum()
    };
    let col_step = |x: i64, y0: i64, y1: i64| -> i64 {
        if x <= 0 || x >= i64::from(iw) {
            return 0;
        }
        let (a, z) = (y0.max(0) as u32, y1.min(i64::from(ih)) as u32);
        (a..z)
            .step_by(2)
            .map(|y| i64::from((at(x as u32, y) - at(x as u32 - 1, y)).abs()))
            .sum()
    };
    // The edge is the step across which the picture changes most, among
    // those with chrome outside and photograph inside — or the frame's own
    // edge, when the photograph runs to it and nothing beside it is chrome.
    let strongest =
        |around: i64, hi: u32, step: &dyn Fn(i64) -> i64, edge: &dyn Fn(i64) -> f32| -> i64 {
            let mut best: Option<(f32, i64)> = None;
            let mut frame_edge = None;
            for v in (around - reach)..=(around + reach) {
                let v = clamp(v, hi);
                if v == 0 || v == i64::from(hi) {
                    frame_edge = Some(v);
                    continue;
                }
                let c = edge(v);
                if c < 0.3 {
                    continue;
                }
                let score = step(v) as f32 * c;
                if score > 0.0 && best.map_or(true, |(b, _)| score > b) {
                    best = Some((score, v));
                }
            }
            best.map(|(_, v)| v)
                .or(frame_edge)
                .unwrap_or_else(|| clamp(around, hi))
        };
    let (ix0, ix1) = (x0, x1);
    y0 = strongest(y0, ih, &|y| row_step(y, ix0, ix1), &|y| {
        contrast(&|t| row_flat(y - 1, ix0, ix1, t), &|t| {
            row_flat(y, ix0, ix1, t)
        })
    });
    y1 = strongest(y1, ih, &|y| row_step(y, ix0, ix1), &|y| {
        contrast(&|t| row_flat(y, ix0, ix1, t), &|t| {
            row_flat(y - 1, ix0, ix1, t)
        })
    });
    let (iy0, iy1) = (y0, y1);
    x0 = strongest(x0, iw, &|x| col_step(x, iy0, iy1), &|x| {
        contrast(&|t| col_flat(x - 1, iy0, iy1, t), &|t| {
            col_flat(x, iy0, iy1, t)
        })
    });
    x1 = strongest(x1, iw, &|x| col_step(x, iy0, iy1), &|x| {
        contrast(&|t| col_flat(x, iy0, iy1, t), &|t| {
            col_flat(x - 1, iy0, iy1, t)
        })
    });
    let (x0, y0, x1, y1) = (clamp(x0, iw), clamp(y0, ih), clamp(x1, iw), clamp(y1, ih));
    (x1 > x0 + 8 && y1 > y0 + 8).then(|| (x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
}

/// The photograph cut out of the screenshot.
pub fn cut(image: &DynamicImage, within: [f32; 4]) -> Option<DynamicImage> {
    let (x, y, w, h) = place(image, within)?;
    Some(image.crop_imm(x, y, w, h))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Something like a photograph: soft light across the frame, a few
    /// shapes, sensor noise — busy everywhere, hundreds of colours.
    pub(crate) fn photograph(w: u32, h: u32, seed: u32) -> RgbImage {
        let mut s = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
        let mut noise = move || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s % 13) as i32 - 6
        };
        RgbImage::from_fn(w, h, |x, y| {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let sky = (1.0 - fy) * 160.0;
            let warm = ((fx * 6.0 + seed as f32).sin() * 40.0 + 60.0) * fy;
            let blob = if ((fx - 0.6).powi(2) + (fy - 0.6).powi(2)) < 0.04 {
                70.0
            } else {
                0.0
            };
            let mut c = |v: f32| (v as i32 + noise()).clamp(0, 255) as u8;
            Rgb([
                c(sky * 0.5 + warm + blob),
                c(sky * 0.8 + warm * 0.6),
                c(sky + 40.0 - blob),
            ])
        })
    }

    /// A phone screen: a status bar, flat chat bubbles of fake text.
    pub(crate) fn screen(w: u32, h: u32) -> RgbImage {
        let mut img = RgbImage::from_pixel(w, h, Rgb([255, 255, 255]));
        fill(&mut img, 0, 0, w, h / 20, [246, 246, 246]);
        for (i, y) in (h / 10..h).step_by((h / 9) as usize).enumerate() {
            let (x, bw) = if i % 2 == 0 {
                (w / 20, w * 3 / 5)
            } else {
                (w * 7 / 20, w * 3 / 5)
            };
            let bh = h / 14;
            if y + bh >= h {
                break;
            }
            let bubble = if i % 2 == 0 {
                [233, 233, 235]
            } else {
                [0, 122, 255]
            };
            fill(&mut img, x, y, bw, bh, bubble);
            // Lines of "glyphs".
            for line in 0..2 {
                let ty = y + bh / 4 + line * bh / 3;
                for gx in (x + 8..x + bw - 8).step_by(7) {
                    if (gx / 7 + line) % 5 != 0 {
                        fill(
                            &mut img,
                            gx,
                            ty,
                            4,
                            bh / 6,
                            if i % 2 == 0 {
                                [20, 20, 20]
                            } else {
                                [255, 255, 255]
                            },
                        );
                    }
                }
            }
        }
        img
    }

    pub(crate) fn fill(img: &mut RgbImage, x: u32, y: u32, w: u32, h: u32, c: [u8; 3]) {
        for yy in y..(y + h).min(img.height()) {
            for xx in x..(x + w).min(img.width()) {
                img.put_pixel(xx, yy, Rgb(c));
            }
        }
    }

    pub(crate) fn paste(img: &mut RgbImage, photo: &RgbImage, x: u32, y: u32) {
        for (px, py, p) in photo.enumerate_pixels() {
            if x + px < img.width() && y + py < img.height() {
                img.put_pixel(x + px, y + py, *p);
            }
        }
    }

    fn near(got: [f32; 4], want: [f32; 4]) -> bool {
        got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.02)
    }

    #[test]
    fn a_photo_in_a_chat_is_found() {
        let (w, h) = (1170, 2532);
        let mut img = screen(w, h);
        let photo = photograph(700, 900, 3);
        paste(&mut img, &photo, 380, 900);
        let found = photo_within(&DynamicImage::ImageRgb8(img.clone())).expect("found");
        let want = [
            380.0 / 1170.0,
            900.0 / 2532.0,
            700.0 / 1170.0,
            900.0 / 2532.0,
        ];
        assert!(near(found, want), "{found:?} vs {want:?}");
        // And cut to the pixel.
        let at = place(&DynamicImage::ImageRgb8(img), found).unwrap();
        assert_eq!(at, (380, 900, 700, 900));
    }

    #[test]
    fn a_conversation_alone_holds_none() {
        let img = screen(1170, 2532);
        assert_eq!(photo_within(&DynamicImage::ImageRgb8(img)), None);
    }

    #[test]
    fn a_photo_viewer_s_photo_is_found_between_its_black_bars() {
        let (w, h) = (1170, 2532);
        let mut img = RgbImage::from_pixel(w, h, Rgb([0, 0, 0]));
        paste(&mut img, &photograph(1170, 880, 9), 0, 820);
        let found = photo_within(&DynamicImage::ImageRgb8(img.clone())).expect("found");
        assert!(
            near(found, [0.0, 820.0 / 2532.0, 1.0, 880.0 / 2532.0]),
            "{found:?}"
        );
        assert_eq!(
            place(&DynamicImage::ImageRgb8(img), found).unwrap(),
            (0, 820, 1170, 880)
        );
    }

    #[test]
    fn a_blown_out_window_inside_a_photo_is_still_the_photo() {
        // Beside the curtain on the left, a window burnt to white down to
        // the floor: as flat as chrome, and still the photograph.
        let (w, h) = (1170, 2532);
        let mut img = RgbImage::from_pixel(w, h, Rgb([0, 0, 0]));
        let mut photo = photograph(1170, 780, 11);
        fill(&mut photo, 100, 0, 240, 620, [255, 255, 255]);
        paste(&mut img, &photo, 0, 114);
        let found = photo_within(&DynamicImage::ImageRgb8(img.clone())).expect("found");
        assert!(
            near(found, [0.0, 114.0 / 2532.0, 1.0, 780.0 / 2532.0]),
            "{found:?}"
        );
        assert_eq!(
            place(&DynamicImage::ImageRgb8(img), found).unwrap(),
            (0, 114, 1170, 780)
        );
    }

    #[test]
    fn a_black_and_white_photo_is_a_photo() {
        // Grandpa's old print, sent in a chat: grey, hardly a colour in it.
        let mut img = screen(1170, 2532);
        let mut print = photograph(600, 800, 13);
        for p in print.pixels_mut() {
            let g = ((u32::from(p.0[0]) + u32::from(p.0[1]) + u32::from(p.0[2])) / 3) as u8;
            *p = Rgb([g, g, g]);
        }
        paste(&mut img, &print, 420, 900);
        let found = photo_within(&DynamicImage::ImageRgb8(img.clone())).expect("found");
        assert_eq!(
            place(&DynamicImage::ImageRgb8(img), found).unwrap(),
            (420, 900, 600, 800)
        );
    }

    #[test]
    fn a_grid_of_thumbnails_is_not_one_photo() {
        let (w, h) = (1170, 2532);
        let mut img = RgbImage::from_pixel(w, h, Rgb([255, 255, 255]));
        let side = 386;
        for row in 0..4 {
            for col in 0..3 {
                let t = photograph(side, side, row * 3 + col + 20);
                paste(&mut img, &t, col * (side + 6), 300 + row * (side + 6));
            }
        }
        assert_eq!(photo_within(&DynamicImage::ImageRgb8(img)), None);
    }

    #[test]
    fn an_avatar_is_too_small_to_rescue() {
        let mut img = screen(1170, 2532);
        paste(&mut img, &photograph(120, 120, 4), 40, 300);
        assert_eq!(photo_within(&DynamicImage::ImageRgb8(img)), None);
    }

    #[test]
    fn a_lossy_screenshot_still_gives_up_its_photo() {
        // Some phones save screenshots as JPEG: flat fills come back nearly,
        // not exactly, flat.
        let mut img = screen(1170, 2532);
        paste(&mut img, &photograph(700, 900, 5), 380, 900);
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85)
            .encode_image(&img)
            .unwrap();
        let lossy = image::load_from_memory(&jpeg).unwrap();
        let found = photo_within(&lossy).expect("found");
        // To within a compression block: the edge itself is smeared there.
        let (x, y, w, h) = place(&lossy, found).unwrap();
        for (got, want) in [(x, 380), (y, 900), (x + w, 1080), (y + h, 1800)] {
            assert!(got.abs_diff(want) <= 8, "{:?}", (x, y, w, h));
        }
    }
}
