//! Slice rendering: extraction + grayscale windowing, label colouring, or the
//! colours of an RGB image.

use crate::error::{bail, Result};
use crate::labels;
use crate::orientation::ViewPlan;
use crate::volume::Volume;
use crate::voxel::VoxelValue;
use crate::window;

pub const COLORMAPS: [&str; 4] = ["auto", "gray", "labels", "rgb"];

/// "auto" is "rgb" for RGB images, "labels" for label maps, "gray" otherwise;
/// "rgb" is "gray" for an image that is not RGB.
pub fn effective_colormap(volume: &mut Volume, colormap: &str) -> Result<&'static str> {
    Ok(match colormap {
        "auto" => {
            if volume.is_rgb() {
                "rgb"
            } else if volume.stats()?.labels.is_labels {
                "labels"
            } else {
                "gray"
            }
        }
        "gray" => "gray",
        "labels" => "labels",
        "rgb" => {
            if volume.is_rgb() {
                "rgb"
            } else {
                "gray"
            }
        }
        other => bail!("bad_request", "Unknown colormap {other:?}"),
    })
}

/// The colormaps worth offering for this image, its default first.
pub fn colormap_choices(volume: &mut Volume) -> Result<Vec<&'static str>> {
    Ok(if volume.is_rgb() {
        vec!["rgb", "gray"]
    } else if volume.stats()?.labels.is_labels {
        vec!["labels", "gray"]
    } else {
        vec!["gray"]
    })
}

/// What view `plan` shows of its slices `slices` at once: at each pixel the
/// largest value along its axis (a maximum intensity projection), coloured
/// as a slice is; a label map shows the largest label. Not the colours of
/// an RGB image (its grey levels can be).
pub fn render_projection(
    volume: &mut Volume,
    plan: &ViewPlan,
    slices: std::ops::Range<usize>,
    colormap: &str,
    scratch: &mut Vec<f32>,
) -> Result<(Vec<u8>, &'static str)> {
    if slices.is_empty() || slices.end > plan.n_slices {
        bail!("bad_request", "slices {}..{} out of range 0..{}", slices.start, slices.end, plan.n_slices);
    }
    volume.ensure_data()?;
    volume.stats()?;
    let cmap = effective_colormap(volume, colormap)?;
    let mut rgb = Vec::new();
    match cmap {
        "rgb" => bail!("bad_request", "A colour image has no maximum projection: show its grey levels (L) first."),
        "labels" => {
            let binary = volume.stats()?.labels.binary;
            let mut best: Vec<VoxelValue> = Vec::new();
            for s in slices {
                for (i, v) in volume.slice_labels(plan, s).enumerate() {
                    match best.get_mut(i) {
                        None => best.push(v),
                        Some(b) if v.is_finite() && (!b.is_finite() || b.less_than(v)) => *b = v,
                        Some(_) => {}
                    }
                }
            }
            labels::colorize(best.into_iter(), binary, volume.label_table(), &mut rgb)?;
        }
        _ => {
            let mut one = Vec::new();
            volume.slice_values(plan, slices.start, false, scratch)?;
            for s in slices.start + 1..slices.end {
                volume.slice_values(plan, s, false, &mut one)?;
                // (f32::max keeps the number when one of the two is NaN.)
                for (b, &x) in scratch.iter_mut().zip(&one) {
                    *b = b.max(x);
                }
            }
            let w = volume.display_window()?;
            window::apply_with(scratch, &w, volume.inverted(), &mut rgb)?;
            window::colour(&mut rgb, volume.palette);
        }
    }
    Ok((rgb, cmap))
}

/// Render one slice as RGB8 (rows top to bottom). `scratch` is reused between calls.
pub fn render_slice(volume: &mut Volume, plan: &ViewPlan, index: usize, colormap: &str, scratch: &mut Vec<f32>) -> Result<(Vec<u8>, &'static str)> {
    if index >= plan.n_slices {
        bail!("bad_request", "slice index {index} out of range 0..{}", plan.n_slices - 1);
    }
    volume.ensure_data()?;
    volume.stats()?;
    let cmap = effective_colormap(volume, colormap)?;
    let mut rgb = Vec::new();
    if cmap == "rgb" {
        volume.slice_rgb(plan, index, &mut rgb)?;
        return Ok((rgb, cmap));
    }
    if cmap == "labels" {
        let binary = volume.stats()?.labels.binary;
        let table = volume.label_table();
        labels::colorize(volume.slice_labels(plan, index), binary, table, &mut rgb)?;
    } else {
        volume.slice_values(plan, index, false, scratch)?;
        let w = volume.display_window()?;
        window::apply_with(scratch, &w, volume.inverted(), &mut rgb)?;
        window::colour(&mut rgb, volume.palette);
    }
    Ok((rgb, cmap))
}
