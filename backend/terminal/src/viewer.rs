//! An image as the viewer shows it: the volume, the display mode and
//! colormap asked for, the three view plans, the cursor (a point of the
//! grid the views are cut from) and the slices already drawn. Shared by
//! the quick look and the interactive viewer; everything it computes comes
//! from the library.

use std::ops::Range;
use std::path::{Path, PathBuf};

use serde_json::Value;

use gnome_nifti_preview::error::{PreviewError, Result};
use gnome_nifti_preview::formats::dicom;
use gnome_nifti_preview::orientation::{self, Grid, ViewPlan};
use gnome_nifti_preview::overlay::{Layer, Overlay};
use gnome_nifti_preview::panel::{self, Display, Section};
use gnome_nifti_preview::render;
use gnome_nifti_preview::source::ReadOptions;
use gnome_nifti_preview::view::{self, Readout, SliceCache};
use gnome_nifti_preview::volume::Volume;

use crate::args::Options;
use crate::picture::{self, Crop, Picture, Stroke};

pub struct Viewer {
    pub vol: Volume,
    pub path: PathBuf,
    /// The mode asked for (the effective one is "stored" without orientation).
    pub mode: &'static str,
    /// The colormap asked for ("auto" by default).
    pub colormap: &'static str,
    pub plans: [ViewPlan; 3],
    pub cursor: [usize; 3],
    pub cache: SliceCache,
    scratch: Vec<f32>,
    /// The views show the box of the signal, not the whole field of view.
    pub cropped: bool,
    /// The box of the signal on the grid of the views, grown to hold the
    /// cursor (None inside: no signal), once looked for: in the volume shown
    /// then, whatever is shown later, so that the views do not jump from one
    /// volume to the next.
    shown: Option<Option<[Range<usize>; 3]>>,
    /// Zoomed in: the box of the grid the views show, and how many steps of
    /// √2 smaller it is than what they show otherwise.
    zoomed: Option<([Range<usize>; 3], u32)>,
    /// Where the cursor was when the zoomed box was last brought to it.
    followed: [usize; 3],
    /// `--compare`: the box of the grid that shows the part of the world
    /// the first file's views show (in place of this file's own signal).
    fitted: Option<[Range<usize>; 3]>,
    /// A maximum intensity projection in each view, of the whole image
    /// (`Some(None)`) or of a slab so many mm thick about the cursor.
    pub projection: Option<Option<f64>>,
}

/// The most steps of √2 the views are enlarged by (32 times).
pub const ZOOM_STEPS: u32 = 10;
/// Voxels a zoomed view keeps along the longest side of the image, at least.
pub const ZOOM_VOXELS: usize = 8;

/// A second image laid over the one shown (`--overlay`).
pub struct Over {
    pub overlay: Overlay,
    /// The file's name, cleaned for the terminal.
    pub name: String,
    pub shown: bool,
    /// How much of a pixel the overlay's colour takes (0 to 1).
    pub opacity: f32,
    layer: Layer,
}

/// The opacities H goes through.
pub const OPACITIES: [f32; 4] = [0.25, 0.5, 0.75, 1.0];

/// The overlay asked for, read whole (None: none asked). Its labels take the
/// colours asked with --labels and --lut; its intensities their own
/// automatic window and the palette of --overlay-palette.
pub fn open_overlay(o: &Options) -> Result<Option<Over>> {
    let Some(path) = &o.overlay else { return Ok(None) };
    let name = crate::text::clean(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string()));
    let read = || {
        let mut vol = open_volume(path, o)?;
        vol.set_window(None)?;
        vol.palette = o.overlay_palette;
        Overlay::new(vol)
    };
    // (An error names the overlay: it is reported with the image's own.)
    let overlay = read().map_err(|e| PreviewError::new(e.code, format!("Overlay {name}: {}", e.message)))?;
    Ok(Some(Over { overlay, name, shown: true, opacity: o.overlay_opacity, layer: Layer::default() }))
}

/// What an image without orientation says of an overlay it cannot show.
pub const NO_PLACE: &str = "This image has no orientation: the overlay cannot be placed over it.";

/// Open `path` (its header; the data are read later) with the display
/// options of `o`.
pub fn open_volume(path: &Path, o: &Options) -> Result<Volume> {
    let options = ReadOptions { dicom: dicom::Options { series: !o.no_series } };
    // A folder: its DICOMDIR, or its longest DICOM series.
    let mut vol = if path.is_dir() { view::open_folder(path, o.max_bytes)? } else { Volume::open_with(path, o.max_bytes, options)? };
    apply_options(&mut vol, o)?;
    Ok(vol)
}

/// The display options of `o` (window, percentiles, palette, label colours).
pub fn apply_options(vol: &mut Volume, o: &Options) -> Result<()> {
    if let Some((low, high)) = o.percentiles {
        vol.set_percentiles(low, high)?;
    }
    let table = match &o.lut {
        Some(p) => Some(gnome_nifti_preview::lut::read_file(p)?),
        None => None,
    };
    if o.labels != "auto" || table.is_some() {
        vol.set_label_colors(o.labels, table);
    }
    vol.palette = o.palette;
    vol.set_window(o.window)
}

/// `open_volume`, then a viewer of it.
pub fn open(path: &Path, o: &Options) -> Result<Viewer> {
    let mut v = Viewer::new(open_volume(path, o)?, path, o.mode, o.colormap, o.cache_bytes)?;
    v.cropped = !o.no_crop;
    Ok(v)
}

impl Viewer {
    /// A viewer of `vol`, keeping up to `cache_bytes` of drawn slices.
    pub fn new(vol: Volume, path: &Path, mode: &'static str, colormap: &'static str, cache_bytes: usize) -> Result<Viewer> {
        let effective = orientation::effective_mode(mode, vol.orientation_known, &vol.affine);
        let plans = vol.plans(effective)?;
        let cursor = view::start_cursor(&vol, &plans[0].grid);
        Ok(Viewer {
            vol,
            path: path.to_path_buf(),
            mode,
            colormap,
            plans,
            cursor,
            cache: SliceCache::new(cache_bytes),
            scratch: Vec::new(),
            cropped: true,
            shown: None,
            zoomed: None,
            followed: cursor,
            fitted: None,
            projection: None,
        })
    }

    /// Before the views are laid out: the box of the signal on their grid
    /// (looked for in the data the first time), grown where the cursor has
    /// left it. It never shrinks back, so that the views do not jump.
    pub fn frame(&mut self) -> Result<()> {
        // (Spectroscopy data are not an image to look for signal in.)
        if self.vol.mrs.is_some() {
            return Ok(());
        }
        // Zoomed in: the box keeps its size and goes where the cursor went
        // (not where it stays while the box is moved from under it).
        if let Some((b, _)) = &mut self.zoomed {
            let (cursor, shape) = (self.cursor, self.plans[0].grid.shape);
            if cursor != self.followed {
                for a in 0..3 {
                    let (c, len) = (cursor[a], b[a].len());
                    // With some room, as below.
                    let room = len / 8;
                    let start = if c < b[a].start {
                        c.saturating_sub(room)
                    } else if c >= b[a].end {
                        (c + 1 + room).min(shape[a]) - len
                    } else {
                        b[a].start
                    };
                    b[a] = start..start + len;
                }
                self.followed = cursor;
            }
            return Ok(());
        }
        if !self.cropped || self.fitted.is_some() {
            return Ok(());
        }
        if self.shown.is_none() {
            let grid = self.grid().clone();
            self.shown = Some(view::signal_box(&mut self.vol, &grid)?);
        }
        let shape = self.grid().shape;
        let cursor = self.cursor;
        let Some(Some(shown)) = &mut self.shown else { return Ok(()) };
        for a in 0..3 {
            let (c, r) = (cursor[a], &mut shown[a]);
            // With some room, so that a held key does not lay the views out
            // again at every step.
            let room = (r.len() / 8).max(4);
            if c < r.start {
                r.start = c.saturating_sub(room);
            } else if c >= r.end {
                r.end = (c + 1 + room).min(shape[a]);
            }
        }
        Ok(())
    }

    /// Show the box of the signal or the whole field of view. The box starts
    /// again from the signal (and the cursor): what it had grown by is dropped.
    pub fn set_cropped(&mut self, on: bool) {
        self.cropped = on;
        self.shown = None;
        self.zoomed = None;
    }

    /// The box of the grid the views show when not zoomed in: that of the
    /// signal (after `frame`), or all of it.
    fn unzoomed(&self) -> [Range<usize>; 3] {
        if let Some(b) = &self.fitted {
            return b.clone();
        }
        match &self.shown {
            Some(Some(b)) if self.cropped => b.clone(),
            _ => self.grid().shape.map(|n| 0..n),
        }
    }

    /// What view `v` shows of its slices: the zoomed box, the box of the
    /// signal (after `frame`), or all of them.
    pub fn crop(&self, v: usize) -> Crop {
        let plan = &self.plans[v];
        let b = self.zoomed.as_ref().map_or_else(|| self.unzoomed(), |(b, _)| b.clone());
        let (c0, r0) = plan.screen_point([b[0].start, b[1].start, b[2].start]);
        let (c1, r1) = plan.screen_point([b[0].end - 1, b[1].end - 1, b[2].end - 1]);
        Crop { x: c0.min(c1), y: r0.min(r1), w: c0.abs_diff(c1) + 1, h: r0.abs_diff(r1) + 1 }
    }

    /// Show the part of the world that `other`'s views show when not zoomed
    /// in (`--compare`: the second file shows what the first does, side by
    /// side at one scale): the voxels of this grid its box overlaps,
    /// through the world (or the same indices without an orientation). None,
    /// or a box beyond this image: this file's own box again.
    pub fn fit_to(&mut self, other: Option<&Viewer>) {
        self.fitted = other.and_then(|o| self.box_of(o));
    }

    fn box_of(&self, other: &Viewer) -> Option<[Range<usize>; 3]> {
        let theirs = other.unzoomed();
        let (a, b) = (other.grid(), self.grid());
        let oriented = self.vol.orientation_known && other.vol.orientation_known;
        let to_voxel = orientation::ToVoxel::of(&b.affine)?;
        let scale = other.vol.mm_per_unit() / self.vol.mm_per_unit();
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        // The corners of the box (half a voxel beyond the centres of its
        // first and last voxels), here.
        for corner in 0..8 {
            let p = [0, 1, 2].map(|k| if (corner >> k) & 1 == 1 { theirs[k].end as f64 - 0.5 } else { theirs[k].start as f64 - 0.5 });
            let q = if oriented { to_voxel.at(orientation::voxel_to_world(&a.affine, p).map(|x| x * scale)) } else { p };
            for k in 0..3 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        let mut out = [0..0, 0..0, 0..0];
        for k in 0..3 {
            // The voxels whose extent (half a voxel about the centre)
            // overlaps (lo, hi); a millionth of a voxel of rounding ignored.
            let first = ((lo[k] - 0.5 + 1e-6).floor() + 1.0).max(0.0);
            let end = (hi[k] + 0.5 - 1e-6).ceil().min(b.shape[k] as f64);
            if !(first.is_finite() && end.is_finite() && end > first) {
                return None;
            }
            out[k] = first as usize..end as usize;
        }
        Some(out)
    }

    /// Steps of √2 the views are zoomed in by (0: not zoomed in).
    pub fn zoom_steps(&self) -> u32 {
        self.zoomed.as_ref().map_or(0, |z| z.1)
    }

    /// The grid point of `other` at the place of this viewer's cursor: the
    /// same point of the world (in mm, whatever unit each header uses), or
    /// without an orientation in either image the same voxel indices. None
    /// when it is beyond `other`'s grid.
    pub fn cursor_in(&self, other: &Viewer) -> Option<[usize; 3]> {
        let (a, b) = (self.grid(), other.grid());
        let at = if self.vol.orientation_known && other.vol.orientation_known {
            let world = orientation::voxel_to_world(&a.affine, self.cursor.map(|x| x as f64));
            let scale = self.vol.mm_per_unit() / other.vol.mm_per_unit();
            orientation::ToVoxel::of(&b.affine)?.at(world.map(|x| x * scale))
        } else {
            self.cursor.map(|x| x as f64)
        };
        let mut out = [0usize; 3];
        for k in 0..3 {
            // (The nearest grid point, as `Grid::from_world` rounds.)
            let x = (at[k] + 0.5).floor();
            if !(x >= 0.0 && x < b.shape[k] as f64) {
                return None;
            }
            out[k] = x as usize;
        }
        Some(out)
    }

    /// How many times larger than otherwise the views show the image (1:
    /// not zoomed in).
    pub fn zoom_factor(&self) -> f64 {
        self.zoomed.as_ref().map_or(1.0, |(_, steps)| 2f64.powf(*steps as f64 / 2.0))
    }

    /// Zoom in by `steps` times √2 (out when negative): the three views
    /// show that much less of the image, at one scale as ever, and the
    /// point under the cursor stays where it is in each (the middle of the
    /// views does when the cursor is beside them). No further than
    /// `ZOOM_STEPS`, nor than `ZOOM_VOXELS` along the longest side of the
    /// image. Gives the enlargement reached.
    pub fn zoom(&mut self, steps: i64) -> Result<f64> {
        if self.vol.mrs.is_some() {
            return Ok(1.0);
        }
        self.frame()?;
        let whole = self.unzoomed();
        let longest = whole.iter().map(|r| r.len()).max().unwrap_or(1) as f64;
        let factor = |steps: u32| 2f64.powf(steps as f64 / 2.0);
        let most = (0..=ZOOM_STEPS).rev().find(|&n| n == 0 || longest / factor(n) >= ZOOM_VOXELS as f64).unwrap_or(0);
        let now = (self.zoomed.as_ref().map_or(0, |z| z.1) as i64 + steps).clamp(0, most as i64) as u32;
        if now == 0 {
            self.zoomed = None;
            return Ok(1.0);
        }
        let seen = self.zoomed.as_ref().map_or_else(|| whole.clone(), |(b, _)| b.clone());
        let shape = self.grid().shape;
        let mut b = [0..0, 0..0, 0..0];
        for a in 0..3 {
            let len = ((whole[a].len() as f64 / factor(now)).round() as usize).clamp(1, shape[a]);
            let (c, old) = (self.cursor[a], &seen[a]);
            // The point that keeps its place, and how far along the view it is.
            let (anchor, along) = if old.contains(&c) {
                (c as f64 + 0.5, (c - old.start) as f64 + 0.5)
            } else {
                ((old.start + old.end) as f64 / 2.0, old.len() as f64 / 2.0)
            };
            let start = (anchor - along / old.len() as f64 * len as f64).round().clamp(0.0, (shape[a] - len) as f64) as usize;
            b[a] = start..start + len;
        }
        self.zoomed = Some((b, now));
        self.followed = self.cursor;
        Ok(factor(now))
    }

    /// Move what the zoomed views show by (`dx`, `dy`) eighths of view
    /// `v`, to the right and down; the cursor stays on its voxel, in view
    /// or not. False when the views are not zoomed in, or show the edge of
    /// the image there already.
    pub fn pan(&mut self, v: usize, dx: i64, dy: i64) -> bool {
        let p = &self.plans[v];
        let sides = [(p.h_axis, p.h_flip, dx), (p.v_axis, p.v_flip, dy)];
        let shape = p.grid.shape;
        let Some((b, _)) = &mut self.zoomed else { return false };
        let before = b.clone();
        for (axis, flip, d) in sides {
            let len = b[axis].len();
            let step = (len / 8).max(1) as i64 * if flip { -d } else { d };
            let start = (b[axis].start as i64 + step).clamp(0, (shape[axis] - len) as i64) as usize;
            b[axis] = start..start + len;
        }
        *b != before
    }

    /// The mode the views are in ("stored" when the orientation is unknown).
    pub fn effective_mode(&self) -> &'static str {
        orientation::effective_mode(self.mode, self.vol.orientation_known, &self.vol.affine)
    }

    pub fn grid(&self) -> &Grid {
        &self.plans[0].grid
    }

    /// The slice of view `v` the cursor is in.
    pub fn index(&self, v: usize) -> usize {
        self.cursor[self.plans[v].slice_axis]
    }

    /// Show another display mode; the cursor stays at the same place.
    pub fn set_mode(&mut self, mode: &'static str) -> Result<()> {
        let before = self.grid().clone();
        self.mode = mode;
        self.plans = self.vol.plans(self.effective_mode())?;
        self.cursor = view::carry_cursor(&before, self.grid(), self.cursor.map(|x| x as i64));
        // Another grid: the box of the signal is found on it again (and the
        // one fitted to another file's), and the views zoomed in as much
        // around the cursor.
        self.shown = None;
        self.fitted = None;
        if let Some((_, steps)) = self.zoomed.take() {
            self.zoom(steps as i64)?;
        }
        Ok(())
    }

    /// Read the data and their statistics (the quick look; the interactive
    /// viewer reads on a helper thread).
    pub fn load(&mut self) -> Result<()> {
        self.vol.ensure_data()?;
        self.vol.stats()?;
        Ok(())
    }

    /// Show volume `k` of a 4D image, waiting for it to be decompressed.
    pub fn show_volume(&mut self, k: usize) -> Result<()> {
        if k >= self.vol.n_volumes() {
            return Err(PreviewError::new("bad_request", format!("--volume {k}: the image has {} volume(s)", self.vol.n_volumes())));
        }
        if self.vol.n_volumes() > 1 {
            while !self.vol.set_volume(k as i64)?.0 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        Ok(())
    }

    /// Where the cursor starts: --at, else the labels of a sparse
    /// segmentation, else the image a DICOM series was opened on or the
    /// centre; then --slice of the view chosen.
    pub fn place_cursor(&mut self, o: &Options) -> Result<()> {
        if let Some(ijk) = o.at {
            let shape = self.vol.shape3;
            if (0..3).any(|a| ijk[a] < 0 || ijk[a] as usize >= shape[a]) {
                return Err(PreviewError::new(
                    "bad_request",
                    format!("--at {},{},{} is outside the image ({} × {} × {})", ijk[0], ijk[1], ijk[2], shape[0], shape[1], shape[2]),
                ));
            }
            let voxel = ijk.map(|x| x as usize);
            self.cursor = if self.grid().resampled {
                self.grid().from_world(orientation::voxel_to_world(&self.vol.affine, voxel.map(|x| x as f64)))
            } else {
                voxel
            };
        } else if o.colormap != "gray" && o.colormap != "rgb" {
            let grid = self.grid().clone();
            if let Some(c) = view::label_cursor(&mut self.vol, &grid)? {
                self.cursor = c;
            }
        }
        if let (Some(n), Some(name)) = (o.slice, o.view) {
            let plan = self.plans.iter().find(|p| p.view == name).expect("three views");
            if n >= plan.n_slices {
                return Err(PreviewError::new(
                    "bad_request",
                    format!("--slice {n}: the {name} view has {} slices (0 to {})", plan.n_slices, plan.n_slices - 1),
                ));
            }
            self.cursor[plan.slice_axis] = n;
        }
        Ok(())
    }

    /// The views to show: the one asked for, the one a single-slice image
    /// has, or all three.
    pub fn views(&self, asked: Option<&str>) -> Vec<usize> {
        let name = asked.or_else(|| view::single_view(&self.vol, &self.plans));
        match name {
            Some(n) => self.plans.iter().position(|p| p.view == n).into_iter().collect(),
            None => vec![0, 1, 2],
        }
    }

    pub fn effective_colormap(&mut self) -> Result<&'static str> {
        render::effective_colormap(&mut self.vol, self.colormap)
    }

    /// The picture of what view `v` shows (`crop`) at `w × h` pixels, with
    /// `over` laid over it when it is shown (and this image has an
    /// orientation to place it by), and the crosshair drawn with
    /// `crosshair` or without it.
    pub fn picture(&mut self, v: usize, w: usize, h: usize, crosshair: Option<Stroke>, over: Option<&mut Over>) -> Result<Picture> {
        self.picture_marked(v, w, h, crosshair, over, None)
    }

    /// The same, with the distance mark at grid point `mark` (the plus its
    /// arm long) when the view shows it: in the slice shown, or in the
    /// slices a projection takes.
    pub fn picture_marked(
        &mut self,
        v: usize,
        w: usize,
        h: usize,
        crosshair: Option<Stroke>,
        over: Option<&mut Over>,
        mark: Option<([usize; 3], usize)>,
    ) -> Result<Picture> {
        let plan = self.plans[v].clone();
        let crop = self.crop(v);
        let index = self.index(v);
        let mode = self.effective_mode();
        let projected = self.projection.map(|slab| view::projected_slices(&self.vol, &plan, index, slab));
        let shown = projected.is_some();
        let (rgb, cmap) = picture::slice(&mut self.vol, mode, &plan, index, projected, self.colormap, &mut self.cache, &mut self.scratch)?;
        let mut pic = picture::scaled(&rgb, &plan, &crop, cmap, w, h)?;
        // (An overlay is of a slice: not over a projection.)
        if let Some(over) = over.filter(|x| x.shown && self.vol.orientation_known && !shown) {
            over.overlay.layer(&plan, index, self.vol.mm_per_unit(), &mut over.layer)?;
            picture::lay(&mut pic, &over.layer, &plan, &crop, over.opacity, over.overlay.is_labels());
        }
        if let Some(stroke) = crosshair {
            picture::crosshair(&mut pic, &crop, plan.screen_point(self.cursor), stroke);
        }
        if let Some((g, arm)) = mark.filter(|(g, _)| self.mark_shown(v, *g)) {
            picture::mark(&mut pic, &crop, plan.screen_point(g), arm);
        }
        Ok(pic)
    }

    /// View `v` shows grid point `g`: in its slice, or in the slices of its projection.
    pub fn mark_shown(&self, v: usize, g: [usize; 3]) -> bool {
        let plan = &self.plans[v];
        let index = self.index(v);
        match self.projection {
            Some(slab) => view::projected_slices(&self.vol, plan, index, slab).contains(&g[plan.slice_axis]),
            None => g[plan.slice_axis] == index,
        }
    }

    /// Where grid point `g` is in the world, in mm (by the grid's affine).
    pub fn world_mm(&self, g: [usize; 3]) -> [f64; 3] {
        let mm = self.vol.mm_per_unit();
        orientation::voxel_to_world(&self.grid().affine, g.map(|x| x as f64)).map(|x| x * mm)
    }

    /// The grid point at world point `w` (mm), None beyond the grid.
    pub fn grid_point_of(&self, w: [f64; 3]) -> Option<[usize; 3]> {
        let grid = self.grid();
        let mm = self.vol.mm_per_unit();
        let at = orientation::ToVoxel::of(&grid.affine)?.at(w.map(|x| x / mm));
        let mut out = [0usize; 3];
        for k in 0..3 {
            let x = (at[k] + 0.5).floor();
            if !(x >= 0.0 && x < grid.shape[k] as f64) {
                return None;
            }
            out[k] = x as usize;
        }
        Some(out)
    }

    /// The physical size of what view `v` shows (mm, whatever unit the
    /// header uses; voxel sizes taken as 1 when unusable): the views are
    /// laid out at one scale, those of two files too (`--compare`).
    pub fn extent(&self, v: usize) -> (f64, f64) {
        let (plan, crop) = (&self.plans[v], self.crop(v));
        let size = |x: f64| if x.is_finite() && x > 0.0 { x } else { 1.0 };
        let mm = self.vol.mm_per_unit();
        (crop.w as f64 * size(plan.pixel_w) * mm, crop.h as f64 * size(plan.pixel_h) * mm)
    }

    /// What `over` holds under the cursor, as text: "label 17 ·
    /// Left-Hippocampus", or a value. Nothing outside it, over its
    /// background, and when it cannot be placed.
    pub fn under(&self, over: &Over) -> Option<String> {
        if !self.vol.orientation_known {
            return None;
        }
        let mm = self.vol.mm_per_unit();
        let world = orientation::voxel_to_world(&self.grid().affine, self.cursor.map(|x| x as f64)).map(|x| x * mm);
        let u = over.overlay.under(world)?;
        if !u.label {
            return Some(panel::format_value(&u.value.to_json(), 4));
        }
        if u.value.is_zero() {
            return None;
        }
        let id = panel::format_value(&u.value.to_label_json(), 6);
        Some(match u.name.filter(|n| !n.is_empty()) {
            Some(name) => format!("label {id} · {name}"),
            None => format!("label {id}"),
        })
    }

    /// What lies under the cursor.
    pub fn readout(&mut self) -> Result<Readout> {
        let grid = self.grid().clone();
        view::readout(&mut self.vol, &grid, self.cursor.map(|x| x as i64))
    }

    /// Show maximum projections in every view (`Some(None)`: of the whole
    /// image; `Some(Some(mm))`: of a slab), or slices (None). Refused, and
    /// said why, for a spectrum and for the colours of an RGB image.
    pub fn set_projection(&mut self, p: Option<Option<f64>>) -> Result<()> {
        if p.is_some() && self.vol.mrs.is_some() {
            return Err(PreviewError::new("bad_request", "A spectrum has no maximum projection."));
        }
        if p.is_some() && self.effective_colormap()? == "rgb" {
            return Err(PreviewError::new("bad_request", "A colour image has no maximum projection: its grey levels have (--colormap gray, or L)."));
        }
        self.projection = p;
        Ok(())
    }

    /// What the grey levels shown are (palette, window, inverted), for the
    /// colour bar under the views; None for labels, colours or a spectrum.
    pub fn shades(&mut self) -> Result<Option<crate::draw::Shades>> {
        if self.vol.mrs.is_some() || self.effective_colormap()? != "gray" {
            return Ok(None);
        }
        let w = self.vol.display_window()?;
        Ok(Some(crate::draw::Shades { palette: self.vol.palette, low: w.low, high: w.high, inverted: self.vol.inverted() }))
    }

    /// Cells a mm across the views, laid out at `image_w` cells for view `v`.
    pub fn cells_per_mm(&self, v: usize, image_w: usize) -> Option<f64> {
        let mm = self.extent(v).0;
        (mm.is_finite() && mm > 0.0).then(|| image_w as f64 / mm)
    }

    /// The histogram of the grey levels shown and their window (low, high);
    /// None for labels, colours or a spectrum (as the GNOME viewer).
    pub fn histogram(&mut self) -> Result<Option<(gnome_nifti_preview::volume::Histogram, (f64, f64))>> {
        if self.vol.mrs.is_some() || self.effective_colormap()? != "gray" {
            return Ok(None);
        }
        let Some(h) = self.vol.stats()?.histogram.clone() else { return Ok(None) };
        let w = self.vol.display_window()?;
        Ok(Some((h, (w.low, w.high))))
    }

    /// What view `v` shows under the cursor: its value, or in a maximum
    /// projection that of the voxel along the view's axis where the
    /// maximum is (and its slice).
    pub fn readout_in(&mut self, v: usize) -> Result<(Readout, Option<usize>)> {
        let Some(slab) = self.projection else { return Ok((self.readout()?, None)) };
        let at = self.max_under(v, self.cursor, slab)?;
        let grid = self.grid().clone();
        Ok((view::readout(&mut self.vol, &grid, at.map(|x| x as i64))?, Some(at[self.plans[v].slice_axis])))
    }

    /// The point of view `v`'s ray through grid point `g` where a maximum
    /// projection of a slab `slab` (or the whole image) has its maximum.
    pub fn max_under(&mut self, v: usize, g: [usize; 3], slab: Option<f64>) -> Result<[usize; 3]> {
        let plan = self.plans[v].clone();
        let slices = view::projected_slices(&self.vol, &plan, g[plan.slice_axis], slab);
        view::ray_max(&mut self.vol, &plan, g, slices)
    }

    /// The colormap in effect and the window shown (low, high, where it
    /// comes from).
    pub fn shown(&mut self) -> Result<(&'static str, (f64, f64, &'static str))> {
        let cmap = self.effective_colormap()?;
        let w = self.vol.display_window()?;
        Ok((cmap, (w.low, w.high, self.vol.window_source())))
    }

    /// The sections of the panel (Geometry, Data, File, Affine...).
    pub fn sections(&mut self, show_patient: bool) -> Result<Vec<Section>> {
        let header = self.vol.header_info();
        let (cmap, window) = self.shown()?;
        let resampled = self.grid().resampled;
        let stats = self.vol.stats()?;
        let d = Display { effective_colormap: cmap, window: Some(window), resampled, show_patient, pending: false };
        Ok(panel::sections(&header, Some(stats), &d))
    }

    /// What the GNOME viewer shows above its panel: the header's warnings
    /// (orientation, obliquity, what assembling a DICOM image found...) and
    /// the notes of the statistics (a truncated file, NaN voxels...).
    pub fn warnings(&mut self) -> Result<Vec<String>> {
        let header = self.vol.header_info();
        let mut out: Vec<String> = header["warnings"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(str::to_string)).collect();
        out.extend(self.vol.stats()?.notes.iter().cloned());
        Ok(out)
    }

    /// The file name, cleaned for the terminal.
    pub fn name(&self) -> String {
        let n = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| self.path.display().to_string());
        crate::text::clean(&n)
    }

    /// One line: format, dimensions, voxel size, orientation, datatype and
    /// window (or labels), from the panel's rows.
    pub fn summary(&mut self) -> Result<String> {
        let sections = self.sections(false)?;
        let row = |key: &str| sections.iter().flat_map(|s| s.rows.iter()).find(|(k, _)| k == key).map(|(_, v)| v.clone());
        let mut parts = Vec::new();
        for key in ["Format", "Dimensions", "Volumes", "Voxel size", "Orientation", "Datatype"] {
            if let Some(v) = row(key) {
                parts.push(if key == "Volumes" { format!("{v} volumes") } else { v });
            }
        }
        if let Some(l) = row("Labels") {
            parts.push(if l == "binary mask" { l } else { format!("{l} labels") });
        } else if let Some(w) = row("Window") {
            parts.push(format!("window {w}"));
        }
        if self.vol.n_volumes() > 1 && self.vol.browsable() {
            parts.push(format!("volume {}", self.vol.current_volume()));
        }
        Ok(parts.join(" · "))
    }

    /// The header as the protocol sends it.
    pub fn header(&self) -> Value {
        self.vol.header_info()
    }
}

/// An error with what the backend could tell of the file (`about`).
pub fn about_of(e: &PreviewError) -> Vec<Section> {
    e.about.as_deref().map(panel::about_sections).unwrap_or_default()
}
