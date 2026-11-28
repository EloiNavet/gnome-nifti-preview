//! A second image shown over another: a segmentation over its anatomy, a PET
//! over an MRI. The two need not share a grid. Each pixel of a slice of the
//! base image is a point of the world, and the overlay is read at that
//! point: its nearest voxel for labels, between its voxels for intensities.

use std::collections::HashMap;

use crate::error::{bail, Result};
use crate::labels;
use crate::orientation::{self, Grid, ToVoxel, ViewPlan};
use crate::volume::Volume;
use crate::voxel::VoxelValue;
use crate::window;

/// The colour of a binary mask laid over an image (white would be lost on
/// white matter).
pub const MASK: [u8; 3] = [255, 64, 64];

pub struct Overlay {
    pub vol: Volume,
    /// The overlay's own voxel grid.
    grid: Grid,
    to_voxel: ToVoxel,
    labels: bool,
    binary: bool,
}

/// The overlay over one slice of the base image: a colour for each pixel,
/// and whether the overlay shows there.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Layer {
    pub rgb: Vec<u8>,
    pub shown: Vec<bool>,
}

/// What the overlay holds at a point.
#[derive(Debug, Clone, PartialEq)]
pub struct Under {
    pub value: VoxelValue,
    /// The overlay is a label map (the value is a label).
    pub label: bool,
    /// The label's name, from its colour table.
    pub name: Option<String>,
}

impl Overlay {
    /// `vol` as an overlay: its data are read, and its orientation must be
    /// known (it is placed by the world coordinates of its voxels).
    pub fn new(mut vol: Volume) -> Result<Overlay> {
        let Some(to_voxel) = ToVoxel::of(&vol.affine).filter(|_| vol.orientation_known) else {
            bail!("bad_request", "The overlay has no orientation: it cannot be placed over another image.");
        };
        vol.ensure_data()?;
        let stats = vol.stats()?;
        let (labels, binary) = (stats.labels.is_labels, stats.labels.binary);
        let grid = Grid::voxel(&vol.affine, vol.shape3);
        Ok(Overlay { vol, grid, to_voxel, labels, binary })
    }

    /// A label map (shown in its labels' colours, 0 left clear) and not
    /// intensities (shown in the palette, clear under the window).
    pub fn is_labels(&self) -> bool {
        self.labels
    }

    /// The overlay's voxel coordinates of a world point given in mm.
    fn voxel_of(&self, world_mm: [f64; 3]) -> [f64; 3] {
        let unit = self.vol.mm_per_unit();
        self.to_voxel.at(world_mm.map(|x| x / unit))
    }

    fn colour(&self, label: i128) -> [u8; 3] {
        if self.binary {
            MASK
        } else {
            self.vol.label_table().and_then(|t| t.get(&label)).map_or_else(|| labels::label_color(label), |e| e.rgb)
        }
    }

    /// The overlay over slice `index` of `plan`, a view of the base image
    /// (whose world unit is `base_mm` millimetres).
    pub fn layer(&mut self, plan: &ViewPlan, index: usize, base_mm: f64, out: &mut Layer) -> Result<()> {
        if index >= plan.n_slices {
            bail!("bad_request", "slice index {index} out of range 0..{}", plan.n_slices - 1);
        }
        let n = plan.width * plan.height;
        out.rgb.clear();
        out.rgb.resize(n * 3, 0);
        out.shown.clear();
        out.shown.resize(n, false);
        let w = self.vol.display_window()?;
        let palette = window::palette_colours(self.vol.palette);
        let (low, span) = (w.low as f32, (w.high - w.low) as f32);
        let mut colours: HashMap<i128, [u8; 3]> = HashMap::new();
        for row in 0..plan.height {
            for col in 0..plan.width {
                let g = plan.grid_point(index, col, row).map(|x| x as f64);
                let world = orientation::voxel_to_world(&plan.grid.affine, g).map(|x| x * base_mm);
                let v = self.voxel_of(world);
                let colour = if self.labels {
                    let label = self.grid.nearest(v).map(|ijk| self.vol.exact_at(ijk).label_id()).filter(|&l| l != 0);
                    label.map(|l| *colours.entry(l).or_insert_with(|| self.colour(l)))
                } else {
                    let x = self.grid.taps(v).map(|t| self.vol.interpolated(&t));
                    // Clear at the dark end of the window and under it.
                    x.filter(|x| x.is_finite() && *x > low && span > 0.0).map(|x| palette[window::rint(((x - low) / span).min(1.0) * 255.0) as usize])
                };
                if let Some(c) = colour {
                    let i = row * plan.width + col;
                    out.rgb[i * 3..i * 3 + 3].copy_from_slice(&c);
                    out.shown[i] = true;
                }
            }
        }
        Ok(())
    }

    /// What the overlay holds at a world point given in mm: its nearest
    /// voxel. None outside it, and for a value that is not a number.
    pub fn under(&self, world_mm: [f64; 3]) -> Option<Under> {
        let ijk = self.grid.nearest(self.voxel_of(world_mm))?;
        let value = self.vol.exact_at(ijk);
        if !value.is_finite() {
            return None;
        }
        let name = if self.labels { self.vol.label_table().and_then(|t| t.get(&value.label_id())).map(|e| e.name.clone()) } else { None };
        Some(Under { value, label: self.labels, name })
    }
}
