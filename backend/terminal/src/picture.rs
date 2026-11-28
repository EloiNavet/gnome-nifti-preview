//! The picture of a view: the slice the library draws (RGB8, cached), or
//! the part of it the view shows, scaled by the library's resampler to the
//! pixels the terminal has for it, with the crosshair drawn at that size so
//! that it never vanishes when the slice is shrunk: thin lines in the
//! Sushi viewer's colour.

use std::sync::Arc;

use gnome_nifti_preview::error::Result;
use gnome_nifti_preview::orientation::ViewPlan;
use gnome_nifti_preview::overlay::Layer;
use gnome_nifti_preview::render;
use gnome_nifti_preview::thumbnail;
use gnome_nifti_preview::view::SliceCache;
use gnome_nifti_preview::volume::Volume;

/// The crosshair colour of the Sushi viewer (#61adff).
pub const CROSSHAIR: [u8; 3] = [0x61, 0xad, 0xff];
/// The colour of the distance mark (m).
pub const MARK: [u8; 3] = [0xff, 0xd2, 0x00];

/// An RGB8 image.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
    /// The colours are those of labels: an encoder that gives several pixels
    /// one colour picks one of theirs and never a blend.
    pub exact: bool,
    /// The pixels where that holds in a picture that is not all labels (a
    /// segmentation laid over an image); empty when there are none.
    pub exact_at: Vec<bool>,
    /// The crosshair drawn on it.
    pub cross: Option<Cross>,
}

/// How the lines of a crosshair are drawn, in pixels of the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stroke {
    pub width: usize,
    /// How much of `CROSSHAIR` a pixel of the line takes, out of 255 (the
    /// rest stays the image's).
    pub ink: u8,
}

/// A crosshair on a picture: the column and the row of its lines (None for
/// a line that is not in the picture: the cursor is beside what a zoomed
/// view shows), and their stroke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cross {
    pub x: Option<usize>,
    pub y: Option<usize>,
    pub stroke: Stroke,
}

impl Cross {
    /// Pixel (px, py) is one of the crosshair's: on its column or its row
    /// (a line wider than a pixel stays centred on them, the extra pixel
    /// after).
    pub fn covers(&self, px: usize, py: usize) -> bool {
        let width = self.stroke.width;
        let on = |v: usize, line: Option<usize>| line.is_some_and(|line| v + width.saturating_sub(1) / 2 >= line && v <= line + width / 2);
        on(px, self.x) || on(py, self.y)
    }
}

impl Picture {
    pub fn new(w: usize, h: usize, rgb: Vec<u8>) -> Picture {
        Picture { w, h, rgb, exact: false, exact_at: Vec::new(), cross: None }
    }

    /// Pixel (x, y) holds a label's colour, not to be blended with others.
    pub fn is_exact(&self, x: usize, y: usize) -> bool {
        self.exact || self.exact_at.get(y * self.w + x).copied().unwrap_or(false)
    }

    /// Pixel (x, y) is one of the crosshair's.
    pub fn on_cross(&self, x: usize, y: usize) -> bool {
        self.cross.is_some_and(|c| c.covers(x, y))
    }
}

/// The part of a slice a view shows, in pixels of the slice: all of it, or
/// the box of the signal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crop {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Crop {
    /// The whole slice of `plan`.
    pub fn whole(plan: &ViewPlan) -> Crop {
        Crop { x: 0, y: 0, w: plan.width, h: plan.height }
    }

    /// The pixel of the slice at (`fx`, `fy`) of the way across and down
    /// what is shown (from 0 to 1).
    pub fn at(&self, fx: f64, fy: f64) -> (usize, usize) {
        let along = |f: f64, n: usize| ((f.max(0.0) * n as f64) as usize).min(n.saturating_sub(1));
        (self.x + along(fx, self.w), self.y + along(fy, self.h))
    }

    /// Where pixel (col, row) of the slice is across and down what is
    /// shown, from 0 to 1 (its middle); None when it is not shown.
    pub fn place(&self, at: (usize, usize)) -> Option<(f64, f64)> {
        let (fx, fy) = self.along(at);
        Some((fx?, fy?))
    }

    /// The same for its column and its row apart: a column that is shown
    /// crosses the view even when the pixel is above or below it.
    pub fn along(&self, (col, row): (usize, usize)) -> (Option<f64>, Option<f64>) {
        let place = |v: usize, from: usize, n: usize| (from..from + n).contains(&v).then(|| ((v - from) as f64 + 0.5) / n as f64);
        (place(col, self.x, self.w), place(row, self.y, self.h))
    }
}

/// Physical width / height of what a view shows (voxel sizes taken as 1
/// when unusable).
pub fn physical_aspect(plan: &ViewPlan, crop: &Crop) -> f64 {
    let size = |x: f64| if x.is_finite() && x > 0.0 { x } else { 1.0 };
    let a = crop.w as f64 * size(plan.pixel_w) / (crop.h as f64 * size(plan.pixel_h));
    if a.is_finite() && a > 0.0 {
        a.clamp(1e-3, 1e3)
    } else {
        1.0
    }
}

/// The slice `index` of `plan` as the library draws it, or the maximum
/// projection of its slices `projected` (from `cache` when
/// already drawn), at the size of the slice.
#[allow(clippy::too_many_arguments)]
pub fn slice(
    vol: &mut Volume,
    mode: &'static str,
    plan: &ViewPlan,
    index: usize,
    projected: Option<std::ops::Range<usize>>,
    colormap: &str,
    cache: &mut SliceCache,
    scratch: &mut Vec<f32>,
) -> Result<(Arc<Vec<u8>>, &'static str)> {
    let cmap = render::effective_colormap(vol, colormap)?;
    // (A projection is the same whatever the slice it was asked about.)
    let at = if projected.is_some() { 0 } else { index };
    let key = (mode, cmap, plan.view, at, vol.current_volume(), projected.as_ref().map(|s| (s.start, s.end)));
    if let Some((rgb, _, _)) = cache.get(&key) {
        return Ok((rgb, cmap));
    }
    let (rgb, cmap) = match projected {
        Some(slices) => render::render_projection(vol, plan, slices, cmap, scratch)?,
        None => render::render_slice(vol, plan, index, cmap, scratch)?,
    };
    let rgb = Arc::new(rgb);
    cache.put(key, (rgb.clone(), plan.width, plan.height));
    Ok((rgb, cmap))
}

/// The part `crop` of the slice `rgb` of `plan`, scaled to `w × h` pixels:
/// the nearest voxel for a label map (no blended colours), an average when
/// shrinking, bilinear when enlarging.
pub fn scaled(rgb: &[u8], plan: &ViewPlan, crop: &Crop, cmap: &str, w: usize, h: usize) -> Result<Picture> {
    let labels = cmap == "labels";
    let (w, h) = (w.max(1), h.max(1));
    let out = if *crop == Crop::whole(plan) {
        thumbnail::resample(rgb, plan.width, plan.height, w, h, labels)?
    } else {
        let mut part = Vec::with_capacity(crop.w * crop.h * 3);
        for row in crop.y..crop.y + crop.h {
            let o = (row * plan.width + crop.x) * 3;
            part.extend_from_slice(&rgb[o..o + crop.w * 3]);
        }
        thumbnail::resample(&part, crop.w, crop.h, w, h, labels)?
    };
    Ok(Picture { exact: labels, ..Picture::new(w, h, out) })
}

/// Lay an overlay over a picture of the part `crop` of a slice of `plan`:
/// where `layer` (the overlay over that slice) shows, its colour takes
/// `opacity` (0 to 1) of the pixel. The layer is read at the nearest pixel
/// of the slice, never blended with its neighbours: the colours of
/// `labels` stay theirs, and those pixels are marked as such.
pub fn lay(pic: &mut Picture, layer: &Layer, plan: &ViewPlan, crop: &Crop, opacity: f32, labels: bool) {
    let a = (opacity.clamp(0.0, 1.0) * 256.0).round() as u32;
    let mut marked = vec![false; if labels { pic.w * pic.h } else { 0 }];
    for py in 0..pic.h {
        let row = crop.y + ((py as f64 + 0.5) * crop.h as f64 / pic.h as f64) as usize;
        for px in 0..pic.w {
            let col = crop.x + ((px as f64 + 0.5) * crop.w as f64 / pic.w as f64) as usize;
            let from = row.min(plan.height - 1) * plan.width + col.min(plan.width - 1);
            if !layer.shown.get(from).copied().unwrap_or(false) {
                continue;
            }
            let o = (py * pic.w + px) * 3;
            for (v, c) in pic.rgb[o..o + 3].iter_mut().zip(&layer.rgb[from * 3..from * 3 + 3]) {
                *v = ((*c as u32 * a + *v as u32 * (256 - a) + 128) >> 8) as u8;
            }
            if labels {
                marked[py * pic.w + px] = true;
            }
        }
    }
    if marked.iter().any(|&m| m) {
        pic.exact_at = marked;
    }
}

/// Draw the crosshair through pixel (col, row) of a slice on a picture of
/// its part `crop`, in `CROSSHAIR`: the line of its column, of its row, or
/// both, as they are shown.
pub fn crosshair(pic: &mut Picture, crop: &Crop, at: (usize, usize), stroke: Stroke) {
    let (fx, fy) = crop.along(at);
    let x = fx.map(|f| ((f * pic.w as f64) as usize).min(pic.w - 1));
    let y = fy.map(|f| ((f * pic.h as f64) as usize).min(pic.h - 1));
    if x.is_none() && y.is_none() {
        return;
    }
    let cross = Cross { x, y, stroke };
    let half = stroke.width / 2 + 1;
    let near = |v: Option<usize>, n: usize| v.map_or(0..0, |v| v.saturating_sub(half)..(v + half + 1).min(n));
    let mut paint = |px: usize, py: usize| {
        if cross.covers(px, py) {
            let o = (py * pic.w + px) * 3;
            let ink = stroke.ink as u32;
            for (v, c) in pic.rgb[o..o + 3].iter_mut().zip(CROSSHAIR) {
                *v = ((c as u32 * ink + *v as u32 * (255 - ink) + 127) / 255) as u8;
            }
        }
    };
    // Each pixel once (the ink of two lines would add up where they
    // cross): whole rows near the horizontal line, else the pixels near the
    // vertical one.
    let rows = near(y, pic.h);
    for py in 0..pic.h {
        let columns = if rows.contains(&py) { 0..pic.w } else { near(x, pic.w) };
        for px in columns {
            paint(px, py);
        }
    }
    pic.cross = Some(cross);
}

/// Draw the distance mark on a picture of part `crop` of a slice, at pixel
/// `at` of the slice: a plus `arm` pixels long on each side, in `MARK`, its
/// pixels exact (never blended with the image's in octants). Nothing when
/// that pixel is not shown.
pub fn mark(pic: &mut Picture, crop: &Crop, at: (usize, usize), arm: usize) {
    let Some((fx, fy)) = crop.place(at) else { return };
    let x = ((fx * pic.w as f64) as usize).min(pic.w - 1);
    let y = ((fy * pic.h as f64) as usize).min(pic.h - 1);
    let n = pic.w * pic.h;
    if pic.exact_at.len() != n {
        pic.exact_at = vec![pic.exact; n];
    }
    let across = (x.saturating_sub(arm)..=(x + arm).min(pic.w - 1)).map(|px| (px, y));
    let down = (y.saturating_sub(arm)..=(y + arm).min(pic.h - 1)).map(|py| (x, py));
    for (px, py) in across.chain(down) {
        let i = py * pic.w + px;
        pic.rgb[i * 3..i * 3 + 3].copy_from_slice(&MARK);
        pic.exact_at[i] = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_distance_mark_is_a_plus() {
        let mut pic = Picture::new(9, 7, vec![0; 9 * 7 * 3]);
        mark(&mut pic, &Crop { x: 0, y: 0, w: 9, h: 7 }, (4, 3), 2);
        let marked: Vec<usize> = (0..63).filter(|&i| pic.rgb[i * 3..i * 3 + 3] == MARK).collect();
        assert_eq!(marked, [9 + 4, 2 * 9 + 4, 3 * 9 + 2, 3 * 9 + 3, 3 * 9 + 4, 3 * 9 + 5, 3 * 9 + 6, 4 * 9 + 4, 5 * 9 + 4]);
        assert!(marked.iter().all(|&i| pic.is_exact(i % 9, i / 9)) && !pic.is_exact(0, 0), "its pixels exact, the others not");
        // Cut at the edges; nothing for a pixel not shown.
        let mut pic = Picture::new(4, 4, vec![0; 48]);
        mark(&mut pic, &Crop { x: 0, y: 0, w: 4, h: 4 }, (0, 0), 3);
        assert_eq!((0..16).filter(|&i| pic.rgb[i * 3] == MARK[0]).count(), 7);
        let mut pic = Picture::new(4, 4, vec![0; 48]);
        mark(&mut pic, &Crop { x: 2, y: 2, w: 2, h: 2 }, (0, 0), 1);
        assert!(pic.rgb.iter().all(|&v| v == 0) && pic.exact_at.is_empty());
    }

    #[test]
    fn the_crosshair_is_a_column_and_a_row() {
        let cross = |width| Cross { x: Some(10), y: Some(20), stroke: Stroke { width, ink: 255 } };
        let c = cross(1);
        assert!(c.covers(10, 0) && c.covers(10, 999) && c.covers(0, 20) && c.covers(999, 20));
        assert!(!c.covers(9, 19) && !c.covers(11, 21));
        // Wider lines stay centred on the crossing (the extra pixel after it).
        assert_eq!((8..13).filter(|&x| cross(2).covers(x, 0)).collect::<Vec<_>>(), [10, 11]);
        assert_eq!((17..24).filter(|&y| cross(3).covers(0, y)).collect::<Vec<_>>(), [19, 20, 21]);
        // Drawn over the image, which shows through: black under a line of
        // half ink is half the crosshair's colour, in every pixel of the line.
        let mut pic = Picture::new(5, 4, vec![0; 60]);
        crosshair(&mut pic, &Crop { x: 0, y: 0, w: 5, h: 4 }, (1, 2), Stroke { width: 1, ink: 128 });
        let half = [0x31, 0x57, 0x80];
        for (i, px) in pic.rgb.chunks(3).enumerate() {
            let on = i % 5 == 1 || i / 5 == 2;
            assert_eq!(px, if on { &half[..] } else { &[0, 0, 0][..] }, "pixel {i}");
        }
    }

    #[test]
    fn a_view_shows_all_or_part_of_its_slice() {
        // Columns 10 to 29 and rows 4 to 11 of a slice.
        let c = Crop { x: 10, y: 4, w: 20, h: 8 };
        // The corners and the middle of what is shown.
        assert_eq!((c.at(0.0, 0.0), c.at(0.999, 0.999), c.at(0.5, 0.5)), ((10, 4), (29, 11), (20, 8)));
        // (A click in the last cell, or a little outside: the nearest pixel shown.)
        assert_eq!((c.at(1.0, 1.0), c.at(-0.2, 7.0)), ((29, 11), (10, 11)));
        // And back: the middle of each pixel, from 0 to 1 across what is shown.
        assert_eq!(c.place((10, 4)), Some((0.025, 0.0625)));
        assert_eq!(c.place((29, 11)), Some((0.975, 0.9375)));
        for outside in [(9, 4), (30, 4), (10, 3), (10, 12)] {
            assert_eq!(c.place(outside), None, "{outside:?}");
        }
        // Each pixel is where a click on it leads.
        for col in 10..30 {
            for row in 4..12 {
                let (fx, fy) = c.place((col, row)).unwrap();
                assert_eq!(c.at(fx, fy), (col, row));
            }
        }
        // The part of a slice of 6 × 4 pixels, each of its own colour, scaled
        // to its own size: those pixels.
        let rgb: Vec<u8> = (0..24u8).flat_map(|i| [i, 100 + i, 200]).collect();
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let plan = &gnome_nifti_preview::orientation::build_plans(&identity, [6, 5, 4], "stored", false).unwrap()[0];
        assert_eq!((plan.width, plan.height), (6, 4), "{}", plan.view);
        let part = scaled(&rgb, plan, &Crop { x: 2, y: 1, w: 3, h: 2 }, "labels", 3, 2).unwrap();
        assert_eq!(part.rgb, [8u8, 9, 10, 14, 15, 16].iter().flat_map(|&i| [i, 100 + i, 200]).collect::<Vec<u8>>());
        assert_eq!(scaled(&rgb, plan, &Crop::whole(plan), "labels", 6, 4).unwrap().rgb, rgb);
        // The crosshair on a picture of a part: through the pixel shown.
        let mut pic = Picture::new(6, 4, vec![0; 72]);
        crosshair(&mut pic, &Crop { x: 2, y: 1, w: 3, h: 2 }, (3, 2), Stroke { width: 1, ink: 255 });
        assert_eq!(pic.cross.map(|c| (c.x, c.y)), Some((Some(3), Some(3))));
        let mut pic = Picture::new(6, 4, vec![0; 72]);
        crosshair(&mut pic, &Crop { x: 2, y: 1, w: 3, h: 2 }, (0, 0), Stroke { width: 1, ink: 255 });
        assert_eq!((pic.cross, pic.rgb.iter().all(|&v| v == 0)), (None, true), "not shown: not drawn");
        // A pixel beside what is shown (a zoomed view moved from under the
        // cursor), in a column that is: the line down that column alone.
        let mut pic = Picture::new(6, 4, vec![0; 72]);
        crosshair(&mut pic, &Crop { x: 2, y: 1, w: 3, h: 2 }, (3, 0), Stroke { width: 1, ink: 255 });
        assert_eq!(pic.cross.map(|c| (c.x, c.y)), Some((Some(3), None)));
        let inked: Vec<usize> = (0..24).filter(|i| pic.rgb[i * 3..i * 3 + 3] != [0, 0, 0]).collect();
        assert_eq!(inked, [3, 9, 15, 21], "column 3 of each row");
        // ... and in a row that is: the line along that row.
        let mut pic = Picture::new(6, 4, vec![0; 72]);
        crosshair(&mut pic, &Crop { x: 2, y: 1, w: 3, h: 2 }, (5, 1), Stroke { width: 1, ink: 255 });
        assert_eq!(pic.cross.map(|c| (c.x, c.y)), Some((None, Some(1))));
        assert_eq!((0..24).filter(|i| pic.rgb[i * 3..i * 3 + 3] != [0, 0, 0]).collect::<Vec<_>>(), [6, 7, 8, 9, 10, 11]);
        assert_eq!(Crop { x: 2, y: 1, w: 3, h: 2 }.along((3, 0)), (Some(0.5), None));
    }

    #[test]
    fn an_overlay_is_laid_at_the_nearest_pixel() {
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let plan = &gnome_nifti_preview::orientation::build_plans(&identity, [6, 5, 4], "stored", false).unwrap()[0];
        assert_eq!((plan.width, plan.height), (6, 4));
        // The overlay shows in the pixels (2, 1) and (3, 1) of the slice, in red and green.
        let mut layer = Layer { rgb: vec![0; 72], shown: vec![false; 24] };
        for (p, colour) in [(6 + 2, [200, 0, 0]), (6 + 3, [0, 200, 0])] {
            layer.shown[p] = true;
            layer.rgb[3 * p..3 * p + 3].copy_from_slice(&colour);
        }
        // A picture twice the size of the slice, grey: each pixel of the
        // overlay covers 2 × 2 pixels, half its colour and half the grey.
        let mut pic = Picture::new(12, 8, vec![100; 12 * 8 * 3]);
        lay(&mut pic, &layer, plan, &Crop::whole(plan), 0.5, true);
        let at = |pic: &Picture, x: usize, y: usize| [pic.rgb[(y * 12 + x) * 3], pic.rgb[(y * 12 + x) * 3 + 1], pic.rgb[(y * 12 + x) * 3 + 2]];
        for y in 0..8 {
            for x in 0..12 {
                let expected = match (x / 2, y / 2) {
                    (2, 1) => [150, 50, 50],
                    (3, 1) => [50, 150, 50],
                    _ => [100, 100, 100],
                };
                assert_eq!(at(&pic, x, y), expected, "{x},{y}");
                assert_eq!(pic.is_exact(x, y), expected != [100, 100, 100], "{x},{y}");
            }
        }
        // Whole: its colour. Intensities: no pixel marked as a label's.
        let mut pic = Picture::new(12, 8, vec![100; 12 * 8 * 3]);
        lay(&mut pic, &layer, plan, &Crop::whole(plan), 1.0, false);
        assert_eq!((at(&pic, 4, 2), at(&pic, 7, 3), at(&pic, 8, 2)), ([200, 0, 0], [0, 200, 0], [100, 100, 100]));
        assert!(pic.exact_at.is_empty() && !pic.is_exact(4, 2));
        // A picture of a part of the slice (columns 3 to 5, rows 1 to 2) at
        // its own size: the green pixel is its first.
        let mut pic = Picture::new(3, 2, vec![100; 18]);
        lay(&mut pic, &layer, plan, &Crop { x: 3, y: 1, w: 3, h: 2 }, 1.0, true);
        assert_eq!(pic.rgb[..6], [0, 200, 0, 100, 100, 100]);
        assert_eq!(pic.exact_at, [true, false, false, false, false, false]);
    }
}
