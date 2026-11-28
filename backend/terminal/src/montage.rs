//! A contact sheet (`--montage VIEW`): the same view of many files, in rows
//! of tiles, each under its file's name and between its orientation
//! letters. A corpus checked at a glance; a file that cannot be read has a
//! tile that says so.

use std::path::Path;

use gnome_nifti_preview::error::{PreviewError, Result};

use crate::args::Options;
use crate::caps::Caps;
use crate::draw;
use crate::glance::{self, Block};
use crate::layout::{self, Extent, BOX_COLS, BOX_ROWS, GAP};
use crate::picture::Picture;
use crate::screen::{Rect, Screen, Style};
use crate::text;
use crate::viewer;

/// Cells a tile is wide when the width leaves the choice, and at most.
const TILE: usize = 26;
const WIDEST: usize = 60;

/// Tiles in a row, and the cells of a tile (width, height): as many tiles
/// of `TILE` cells as fit in `cols`, or fewer and wider ones for fewer
/// files (--columns: that many, whatever the files), each as tall as a
/// square picture, the room around it and the line under it.
pub fn grid(o: &Options, n: usize, cols: usize, cell_aspect: f64) -> (usize, (usize, usize)) {
    let per_row = o.columns.unwrap_or_else(|| ((cols + GAP) / (TILE + GAP)).clamp(1, n.max(1)));
    let w = ((cols + GAP) / per_row).saturating_sub(GAP).clamp(BOX_COLS + 1, WIDEST);
    let h = (((w - BOX_COLS) as f64 * cell_aspect).round() as usize).max(1) + BOX_ROWS + 1;
    (per_row, (w, h))
}

/// One tile in the cells `at` of `s`: the view named `view` of `path`, as
/// large as fits, under the file's name, and under it the colours of its
/// grey levels and a scale. The picture, for an image protocol to draw.
fn tile(o: &Options, path: &Path, view: &str, caps: &Caps, s: &mut Screen, at: Rect) -> Result<Option<(Rect, Picture)>> {
    let mut v = glance::opened(o, path)?;
    v.frame()?;
    let mut over = viewer::open_overlay(o)?;
    if over.is_some() && !v.vol.orientation_known {
        return Err(PreviewError::new("bad_request", viewer::NO_PLACE));
    }
    let i = v.plans.iter().position(|p| p.view == view).unwrap_or(2);
    let (w, h) = v.extent(i);
    // (Its last row for the line under the view.)
    let room = Rect { h: at.h.saturating_sub(1), ..at };
    let Some(boxes) = layout::arrange_in(room, &[Extent { w, h }], caps.cell_aspect(), &layout::row(1)) else { return Ok(None) };
    let b = boxes[0];
    let plan = v.plans[i].clone();
    let crop = v.crop(i);
    let ground = draw::ground(caps);
    draw::view_frame_of(s, &b, &plan, v.index(i), false, ground, None, v.projection);
    let size = draw::picture_size(caps, b.image, (crop.w, crop.h));
    let pic = v.picture(i, size.0, size.1, None, over.as_mut())?;
    draw::view_cells(s, caps, b.image, &pic);
    let ascii = caps.graphics == crate::caps::Graphics::Ascii || caps.depth == crate::color::Depth::Mono;
    // (On the tile's last row: the lines of a row of tiles in line.)
    draw::scale_line(s, at.x, at.y + at.h - 1, at.w, ground, v.shades()?, v.cells_per_mm(i, b.image.w), ascii);
    Ok(Some((b.image, pic)))
}

/// The montage of the files of `o`, a block for each row of tiles, given
/// to `emit` as it is made (so that a long sheet scrolls by while it is
/// read). The files that could not be shown, with why: their tiles say so.
pub fn run(
    o: &Options,
    view: &str,
    caps: &Caps,
    cols: usize,
    emit: &mut dyn FnMut(Block) -> std::io::Result<()>,
) -> std::io::Result<Vec<(usize, PreviewError)>> {
    let (per_row, (w, h)) = grid(o, o.files.len(), cols, caps.cell_aspect());
    let ground = Style { bg: draw::ground(caps), ..Style::default() };
    let mut failed = Vec::new();
    for (r, files) in o.files.chunks(per_row).enumerate() {
        let mut s = Screen::new(cols, h + 1);
        s.fill(Rect { x: 0, y: 0, w: cols, h: h + 1 }, crate::screen::Cell { glyph: crate::screen::Glyph::Char(' '), style: ground });
        let mut images = Vec::new();
        for (k, path) in files.iter().enumerate() {
            let at = Rect { x: k * (w + GAP), y: 1, w, h };
            let name = text::clean(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string()));
            // The end of a long name tells files apart better than its start.
            let shown = if text::str_width(&name) > w {
                let tail: String = name.chars().rev().take(w.saturating_sub(1)).collect::<Vec<_>>().into_iter().rev().collect();
                format!("…{tail}")
            } else {
                name
            };
            s.put(at.x, 0, &shown, Style { bold: true, ..ground }, w);
            match tile(o, path, view, caps, &mut s, at) {
                Ok(Some(image)) => images.push(image),
                Ok(None) => {}
                Err(e) => {
                    for (y, line) in text::wrap(&e.message, w.saturating_sub(2)).iter().take(h.saturating_sub(2)).enumerate() {
                        s.put(at.x + 1, at.y + 1 + y, line, Style { dim: true, ..ground }, w - 1);
                    }
                    failed.push((r * per_row + k, e));
                }
            }
        }
        emit(Block { screen: s, images })?;
    }
    Ok(failed)
}
