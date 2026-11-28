//! What the quick look and the interactive viewer draw alike: the views as
//! one figure (a black ground, each view's title, orientation letters and
//! image, a thin crosshair), the panel's sections as text, the list of
//! labels.

use gnome_nifti_preview::orientation::ViewPlan;
use gnome_nifti_preview::panel::{self, Section};
use gnome_nifti_preview::view::LabelRow;

use crate::blocks;
use crate::caps::{Caps, Graphics};
use crate::color::{Color, Depth};
use crate::layout::ViewBox;
use crate::picture::{Crop, Picture, Stroke, CROSSHAIR};
use crate::screen::{Cell, Glyph, Rect, Screen, Style};
use crate::text;

/// Largest side of a picture the terminal scales itself (Kitty, iTerm2).
pub const MAX_PICTURE_SIDE: usize = 2048;
/// Largest side of a Sixel picture, drawn pixel for pixel to fill its cells.
pub const MAX_SIXEL_SIDE: usize = 8192;

/// The pixels of a picture filling `image` with this rendering, for a slice
/// of `slice` pixels (w, h). Kitty and iTerm2 scale the picture to the cells
/// themselves: it is sent at most twice the slice's size, so that bytes go to
/// detail the slice has. Sixel is drawn as it is: it fills the cells exactly.
pub fn picture_size(caps: &Caps, image: Rect, slice: (usize, usize)) -> (usize, usize) {
    let fit = |w: usize, h: usize, max_w: usize, max_h: usize| {
        let f = (max_w as f64 / w as f64).min(max_h as f64 / h as f64).min(1.0);
        (((w as f64 * f).round() as usize).max(1), ((h as f64 * f).round() as usize).max(1))
    };
    let (w, h) = (image.w * caps.cell_px.0 as usize, image.h * caps.cell_px.1 as usize);
    match caps.graphics {
        Graphics::Octants => blocks::octant_pixels(image),
        Graphics::Blocks => blocks::half_block_pixels(image),
        Graphics::Ascii => (image.w, image.h),
        Graphics::Sixel => fit(w, h, MAX_SIXEL_SIDE, MAX_SIXEL_SIDE),
        Graphics::Kitty | Graphics::Iterm2 => {
            let (sw, sh) = (slice.0.max(1) * 2, slice.1.max(1) * 2);
            fit(w, h, sw.clamp(16, MAX_PICTURE_SIDE), sh.clamp(16, MAX_PICTURE_SIDE))
        }
    }
}

/// The ground the views are drawn on: black, as one figure (nothing where
/// no colour is shown).
pub fn ground(caps: &Caps) -> Color {
    if caps.depth == Depth::Mono {
        Color::Default
    } else {
        Color::Rgb(0, 0, 0)
    }
}

const TITLE: Color = Color::Rgb(0xa8, 0xa8, 0xa8);
const ACTIVE_TITLE: Color = Color::Rgb(0xff, 0xff, 0xff);
const LETTER: Color = Color::Rgb(0x96, 0x96, 0x96);

/// Paint the rows the boxes take with the ground, across `area`: the views
/// are then one block, not islands on the terminal's own background.
pub fn ground_rows(screen: &mut Screen, area: Rect, boxes: &[ViewBox], ground: Color) {
    let top = boxes.iter().map(|b| b.frame.y).min().unwrap_or(0);
    let bottom = boxes.iter().map(|b| b.frame.y + b.frame.h).max().unwrap_or(0);
    let rows = Rect { x: area.x, y: top, w: area.w, h: bottom.saturating_sub(top) };
    screen.fill(rows, Cell { glyph: Glyph::Char(' '), style: Style { bg: ground, ..Style::default() } });
}

/// How the crosshair is drawn in a picture of `size` pixels over the cells
/// `image`: thin unbroken lines, the image showing through. In text cells a
/// pixel is the thinnest line there is: a fine one in octants, drawn strong;
/// half a cell in half blocks, drawn light. In a picture the terminal
/// draws: a fifth of a cell's width, as strong as in the GNOME viewer.
pub fn stroke(caps: &Caps, image: Rect, size: (usize, usize)) -> Stroke {
    match caps.graphics {
        Graphics::Octants => Stroke { width: 1, ink: 190 },
        Graphics::Blocks | Graphics::Ascii => Stroke { width: 1, ink: 128 },
        Graphics::Kitty | Graphics::Iterm2 | Graphics::Sixel => {
            let per_cell = size.0 as f64 / image.w.max(1) as f64;
            Stroke { width: ((per_cell / 5.0).round() as usize).max(1), ink: 178 }
        }
    }
}

/// The crosshair of a view whose picture does not show it (an image
/// protocol: the picture then stays the same while the cursor moves in its
/// plane, and is not sent again): a small mark in each margin, in line with
/// the cursor, in the crosshair's colour. An orientation letter there stays
/// and takes that colour. `at` is the cursor's pixel in the slice, of which
/// the view shows `crop` (no mark for a column or a row that is not shown).
pub fn margin_marks(screen: &mut Screen, image: Rect, crop: &Crop, at: (usize, usize)) {
    let (fx, fy) = crop.along(at);
    let x = fx.map(|f| (image.x + (f * image.w as f64) as usize).min(image.x + image.w - 1));
    let y = fy.map(|f| (image.y + (f * image.h as f64) as usize).min(image.y + image.h - 1));
    let [r, g, b] = CROSSHAIR;
    // Half a cell, against the image.
    let above = x.map(|x| [(x, image.y - 1, '▄'), (x, image.y + image.h, '▀')]);
    let beside = y.map(|y| [(image.x - 1, y, '▐'), (image.x + image.w, y, '▌')]);
    for (cx, cy, mark) in above.into_iter().chain(beside).flatten() {
        if cx < screen.w && cy < screen.h {
            let mut cell = screen.get(cx, cy);
            let letter = matches!(cell.glyph, Glyph::Char(c) if c != ' ');
            if !letter {
                cell.glyph = Glyph::Char(mark);
            }
            cell.style = Style { fg: Color::Rgb(r, g, b), bg: cell.style.bg, bold: letter, ..Style::default() };
            screen.set(cx, cy, cell);
        }
    }
}

/// The title of a view: "Axial 96/191".
pub fn title(plan: &ViewPlan, index: usize) -> String {
    format!("{} {index}/{}", plan.title, plan.n_slices.saturating_sub(1))
}

/// Title and orientation letters of a view (letters only when known), on
/// `ground`: grey, the title of the active view white and bold.
pub fn view_frame(screen: &mut Screen, b: &ViewBox, plan: &ViewPlan, index: usize, active: bool, ground: Color) {
    view_frame_of(screen, b, plan, index, active, ground, None, None);
}

/// The same, the title preceded by the letter of the file it shows (A or
/// B, `--compare`), and saying what a maximum projection shows: "Axial
/// MIP" (the whole image: no slice), "Axial 88/175 · MIP 20 mm".
#[allow(clippy::too_many_arguments)]
pub fn view_frame_of(
    screen: &mut Screen,
    b: &ViewBox,
    plan: &ViewPlan,
    index: usize,
    active: bool,
    ground: Color,
    file: Option<char>,
    projection: Option<Option<f64>>,
) {
    let on = |fg: Color| Style { fg, bg: ground, ..Style::default() };
    let style = if active { on(ACTIVE_TITLE).bold() } else { on(TITLE) };
    let what = match projection {
        None => title(plan, index),
        Some(None) => format!("{} MIP", plan.title),
        Some(Some(mm)) => format!("{} · MIP {} mm", title(plan, index), gnome_nifti_preview::panel::format_number(mm, 3)),
    };
    let t = match file {
        Some(f) => format!(" {f} {what} "),
        None => format!(" {what} "),
    };
    screen.put(b.frame.x, b.frame.y, &t, style, b.frame.w);
    let letter = on(LETTER);
    let i = b.image;
    let mid_x = i.x + i.w / 2;
    let mid_y = i.y + i.h / 2;
    let known = |l: &str| !l.is_empty() && l != "?";
    if known(plan.top) {
        screen.put(mid_x, i.y - 1, plan.top, letter, 1);
    }
    if known(plan.bottom) {
        screen.put(mid_x, i.y + i.h, plan.bottom, letter, 1);
    }
    if known(plan.left) {
        screen.put(i.x - 1, mid_y, plan.left, letter, 1);
    }
    if known(plan.right) {
        screen.put(i.x + i.w, mid_y, plan.right, letter, 1);
    }
}

/// Draw a picture into the image cells of a box with text cells, or mark
/// those cells as covered by an image the protocol draws.
pub fn view_cells(screen: &mut Screen, caps: &Caps, image: Rect, pic: &Picture) {
    match caps.graphics {
        Graphics::Octants => blocks::octants(pic, caps.depth, screen, image),
        Graphics::Blocks => blocks::half_blocks(pic, caps.depth, screen, image),
        Graphics::Ascii => blocks::ascii(pic, screen, image),
        _ => screen.fill(image, Cell { glyph: Glyph::Image, style: Style::default() }),
    }
}

/// The panel's sections as lines of text, keys aligned per section.
/// The warnings shown above the panel, in lines of `w` cells, and an empty
/// line after them.
pub fn warning_lines(warnings: &[String], w: usize) -> Vec<(String, Style)> {
    let mut lines: Vec<(String, Style)> = warnings.iter().flat_map(|x| text::wrap(x, w)).map(|l| (l, Style::default())).collect();
    if !lines.is_empty() {
        lines.push((String::new(), Style::default()));
    }
    lines
}

pub fn section_lines(sections: &[Section]) -> Vec<(String, Style)> {
    let mut lines = Vec::new();
    for s in sections {
        lines.push((s.title.clone(), Style::default().bold()));
        let key_w = s.rows.iter().map(|(k, _)| text::str_width(k)).max().unwrap_or(0);
        for (k, v) in &s.rows {
            let pad = " ".repeat(key_w - text::str_width(k));
            lines.push((format!("  {k}{pad}  {}", text::clean(v)), Style::default()));
        }
        if let Some(t) = &s.text {
            for l in t.lines() {
                lines.push((format!("  {}", text::clean(l)), Style::default()));
            }
        }
    }
    lines
}

/// The histogram of an image's grey levels in lines of text of at most
/// `width` cells: its title; a bar for each column (the classes it covers,
/// on a logarithmic scale, none where no value is); the window shown under
/// it (▀ under the columns it covers, in the crosshair's colour); the
/// smallest and largest values.
pub fn histogram_lines(h: &gnome_nifti_preview::volume::Histogram, window: (f64, f64), width: usize) -> Vec<(String, Style)> {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let n = h.counts.len().max(1);
    let w = width.saturating_sub(2).clamp(1, n);
    let sums: Vec<u64> = (0..w).map(|c| h.counts[c * n / w..(c + 1) * n / w].iter().sum()).collect();
    let top = (*sums.iter().max().unwrap_or(&0) as f64).ln_1p();
    let bars: String = sums
        .iter()
        .map(|&s| match s {
            0 => ' ',
            _ => BARS[(((s as f64).ln_1p() / top * 8.0).ceil() as usize).clamp(1, 8) - 1],
        })
        .collect();
    // A column is in the window when the middle of its values is; a window
    // narrower than a column marks the column of its middle.
    let span = h.high - h.low;
    let at = |c: usize| h.low + (c as f64 + 0.5) / w as f64 * span;
    let middle = (((window.0 + window.1) / 2.0 - h.low) / span * w as f64).floor();
    let marks: String = (0..w).map(|c| if (window.0..=window.1).contains(&at(c)) || middle == c as f64 { '▀' } else { ' ' }).collect();
    let (low, high) = (gnome_nifti_preview::panel::format_number(h.low, 4), gnome_nifti_preview::panel::format_number(h.high, 4));
    let gap = w.saturating_sub(text::str_width(&low) + text::str_width(&high)).max(1);
    vec![
        ("Histogram".to_string(), Style::default().bold()),
        (format!("  {bars}"), Style::default()),
        // (In the crosshair's colour, apart from the bars.)
        (format!("  {marks}"), Style { fg: Color::Rgb(CROSSHAIR[0], CROSSHAIR[1], CROSSHAIR[2]), ..Style::default() }),
        (format!("  {low}{}{high}", " ".repeat(gap)), Style::default().dim()),
    ]
}

/// What the grey levels of the views are: their palette, the values at the
/// low and the high end of the window, and whether they are drawn inverted
/// (a DICOM image in MONOCHROME1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shades {
    pub palette: &'static str,
    pub low: f64,
    pub high: f64,
    pub inverted: bool,
}

/// The lengths a scale bar may show, in mm.
const SCALE_MM: [f64; 12] = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0];

/// The line under the figure, in `width` cells from `x` on row `y`, on
/// `ground`: at the left the colours of the grey levels from the low end of
/// the window to the high end, between their values; at the right a scale
/// bar, the longest round length in mm that takes at most a sixth of the
/// line, at `cells_per_mm` cells a mm across the views. Characters stand
/// for the colours without them (`ascii`: " .:-=+*#%@").
#[allow(clippy::too_many_arguments)]
pub fn scale_line(
    screen: &mut Screen,
    x: usize,
    y: usize,
    width: usize,
    ground: Color,
    shades: Option<Shades>,
    cells_per_mm: Option<f64>,
    ascii: bool,
) {
    let on = Style { fg: LETTER, bg: ground, ..Style::default() };
    let mut left = x;
    if let Some(sh) = shades {
        let low = panel::format_number(sh.low, 4);
        let high = panel::format_number(sh.high, 4);
        let n = 16.min(width.saturating_sub(text::str_width(&low) + text::str_width(&high) + 4) / 2);
        if n >= 4 {
            screen.put(left, y, &low, on, width);
            left += text::str_width(&low) + 1;
            let mut ramp: Vec<u8> = (0..n)
                .flat_map(|i| {
                    let t = (i as f64 + 0.5) / n as f64;
                    let g = (255.0 * if sh.inverted { 1.0 - t } else { t }).round() as u8;
                    [g, g, g]
                })
                .collect();
            gnome_nifti_preview::window::colour(&mut ramp, sh.palette);
            for (i, rgb) in ramp.chunks_exact(3).enumerate() {
                let glyph = if ascii { b" .:-=+*#%@"[(rgb[0] as usize * 9 + 127) / 255] as char } else { ' ' };
                let bg = if ascii { ground } else { Color::Rgb(rgb[0], rgb[1], rgb[2]) };
                screen.set(left + i, y, Cell { glyph: Glyph::Char(glyph), style: Style { bg, ..on } });
            }
            left += n + 1;
            screen.put(left, y, &high, on, width.saturating_sub(left - x));
            left += text::str_width(&high) + 2;
        }
    }
    let Some(cpm) = cells_per_mm.filter(|c| c.is_finite() && *c > 0.0) else { return };
    let most = (width / 6).max(4) as f64;
    let Some(&mm) = SCALE_MM.iter().rev().find(|&&mm| mm * cpm <= most && (mm * cpm).round() >= 2.0) else { return };
    let cells = (mm * cpm).round() as usize;
    let label = format!(" {} mm", panel::format_number(mm, 3));
    let start = (x + width).saturating_sub(cells + text::str_width(&label));
    if start < left {
        return;
    }
    screen.put(start, y, &"━".repeat(cells), on, cells);
    screen.put(start + cells, y, &label, on, text::str_width(&label));
}

/// One label: a swatch in its colour, its value, name and volume.
pub fn label_line(screen: &mut Screen, x: usize, y: usize, width: usize, row: &LabelRow, depth: crate::color::Depth, highlight: bool) {
    let [r, g, b] = row.rgb;
    let swatch = Style::fg(depth.reduce([r, g, b]));
    screen.put(x, y, "■", swatch, 1);
    let (_, volume) = panel::label_line(row);
    let value = panel::format_value(&row.value.to_label_json(), 6);
    let name = row.name.clone().unwrap_or_default();
    let style = if highlight { Style::default().reverse() } else { Style::default() };
    let vol_w = text::str_width(&volume);
    let left = format!(" {value:>5}  {}", text::clean(&name));
    let room = width.saturating_sub(2 + vol_w);
    let used = screen.put(x + 1, y, &text::fit(&left, room), style, room);
    if highlight {
        screen.put(x + 1 + used, y, &" ".repeat(room - used), style, room - used);
    }
    screen.put(x + width.saturating_sub(vol_w), y, &volume, Style::default().dim(), vol_w);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Depth;

    fn caps(g: Graphics) -> Caps {
        Caps { graphics: g, depth: Depth::TrueColor, cell_px: (10, 20), tmux: false, registers: 256 }
    }

    fn plans() -> [ViewPlan; 3] {
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        gnome_nifti_preview::orientation::build_plans(&identity, [40, 48, 36], "neurological", true).unwrap()
    }

    const BLACK: Color = Color::Rgb(0, 0, 0);
    const BLUE: Color = Color::Rgb(0x61, 0xad, 0xff);

    #[test]
    fn the_views_are_one_figure() {
        let c = caps(Graphics::Blocks);
        assert_eq!(ground(&c), BLACK);
        assert_eq!(ground(&Caps { depth: Depth::Mono, graphics: Graphics::Ascii, ..c }), Color::Default, "no ground without colours");
        let plans = plans();
        let extents: Vec<crate::layout::Extent> = plans.iter().map(|p| crate::layout::Extent { w: p.width as f64, h: p.height as f64 }).collect();
        let area = Rect { x: 0, y: 0, w: 150, h: 30 };
        let boxes = crate::layout::arrange_in(area, &extents, 0.5, &crate::layout::row(3)).unwrap();
        let mut s = Screen::new(160, 40);
        ground_rows(&mut s, area, &boxes, BLACK);
        let bottom = boxes.iter().map(|b| b.frame.y + b.frame.h).max().unwrap();
        // Black from edge to edge of the area on the rows of the boxes, and
        // nowhere else.
        for y in 0..40 {
            for x in 0..160 {
                let expected = if x < 150 && y < bottom { BLACK } else { Color::Default };
                assert_eq!(s.get(x, y).style.bg, expected, "{x},{y}");
            }
        }
        // Titles and letters on it: grey, the active view's title white and bold.
        view_frame(&mut s, &boxes[0], &plans[0], 24, false, BLACK);
        view_frame(&mut s, &boxes[2], &plans[2], 18, true, BLACK);
        let at = |x: usize, y: usize| (s.get(x, y).glyph, s.get(x, y).style);
        let (f, i) = (boxes[2].frame, boxes[2].image);
        assert_eq!(at(f.x + 1, f.y), (Glyph::Char('A'), Style { fg: Color::Rgb(255, 255, 255), bg: BLACK, bold: true, ..Style::default() }));
        assert_eq!(at(boxes[0].frame.x + 1, 0), (Glyph::Char('C'), Style { fg: Color::Rgb(0xa8, 0xa8, 0xa8), bg: BLACK, ..Style::default() }));
        let letter = Style { fg: Color::Rgb(0x96, 0x96, 0x96), bg: BLACK, ..Style::default() };
        assert_eq!(at(i.x - 1, i.y + i.h / 2), (Glyph::Char('L'), letter));
        assert_eq!(at(i.x + i.w, i.y + i.h / 2), (Glyph::Char('R'), letter));
        assert_eq!(at(i.x + i.w / 2, i.y - 1), (Glyph::Char('A'), letter));
        assert_eq!(at(i.x + i.w / 2, i.y + i.h), (Glyph::Char('P'), letter));
    }

    #[test]
    fn marks_in_the_margins_in_line_with_the_cursor() {
        let plans = plans();
        let axial = &plans[2];
        let b = ViewBox { view: 2, frame: Rect { x: 4, y: 3, w: 42, h: 27 }, image: Rect { x: 5, y: 5, w: 40, h: 24 } };
        let mut s = Screen::new(60, 40);
        ground_rows(&mut s, Rect { x: 0, y: 0, w: 60, h: 40 }, &[b], BLACK);
        view_frame(&mut s, &b, axial, 18, false, BLACK);
        // The cursor in column 10 of 40 and row 12 of 48: cell 10 of 40 and 6 of 24.
        margin_marks(&mut s, b.image, &Crop::whole(axial), (10, 12));
        let mark = Style { fg: BLUE, bg: BLACK, ..Style::default() };
        let at = |x: usize, y: usize| (s.get(x, y).glyph, s.get(x, y).style);
        // Half a cell against the image, on each side.
        assert_eq!(at(15, 4), (Glyph::Char('▄'), mark));
        assert_eq!(at(15, 29), (Glyph::Char('▀'), mark));
        assert_eq!(at(4, 11), (Glyph::Char('▐'), mark));
        assert_eq!(at(45, 11), (Glyph::Char('▌'), mark));
        // In the middle of the view the marks are where the letters are:
        // the letters stay, in the crosshair's colour.
        let mut s = Screen::new(60, 40);
        ground_rows(&mut s, Rect { x: 0, y: 0, w: 60, h: 40 }, &[b], BLACK);
        view_frame(&mut s, &b, axial, 18, false, BLACK);
        margin_marks(&mut s, b.image, &Crop::whole(axial), (20, 24));
        let at = |x: usize, y: usize| (s.get(x, y).glyph, s.get(x, y).style);
        let lettered = Style { bold: true, ..mark };
        assert_eq!(at(25, 4), (Glyph::Char('A'), lettered));
        assert_eq!(at(25, 29), (Glyph::Char('P'), lettered));
        assert_eq!(at(4, 17), (Glyph::Char('L'), lettered));
        assert_eq!(at(45, 17), (Glyph::Char('R'), lettered));
        let shown = |s: &Screen, c: char| (0..40).any(|y| (0..60).any(|x| s.get(x, y).glyph == Glyph::Char(c)));
        assert!("▄▀▐▌".chars().all(|c| !shown(&s, c)), "no mark besides the letters");
        // A view that shows a part of its slices (columns 10 to 29, rows 12
        // to 35): the marks are where the cursor is in that part, and there
        // is none for a cursor outside it.
        let part = Crop { x: 10, y: 12, w: 20, h: 24 };
        let mut s = Screen::new(60, 40);
        margin_marks(&mut s, b.image, &part, (10, 12));
        // (A column of the slice is two cells wide here: the mark is at its middle.)
        assert_eq!((s.get(6, 4).glyph, s.get(4, 5).glyph), (Glyph::Char('▄'), Glyph::Char('▐')), "the first column and row shown");
        let mut s = Screen::new(60, 40);
        margin_marks(&mut s, b.image, &part, (29, 35));
        assert_eq!((s.get(44, 29).glyph, s.get(45, 28).glyph), (Glyph::Char('▀'), Glyph::Char('▌')), "the last ones");
        let mut s = Screen::new(60, 40);
        margin_marks(&mut s, b.image, &part, (5, 5));
        assert!("▄▀▐▌".chars().all(|c| !shown(&s, c)), "a cursor that is not shown has no mark");
        // Beside what is shown, in a row that is (a zoomed view moved from
        // under the cursor): the marks of that row, none above or below.
        let mut s = Screen::new(60, 40);
        margin_marks(&mut s, b.image, &part, (5, 20));
        assert_eq!((s.get(4, 13).glyph, s.get(45, 13).glyph), (Glyph::Char('▐'), Glyph::Char('▌')));
        assert!("▄▀".chars().all(|c| !shown(&s, c)), "no mark for its column");
    }

    #[test]
    fn the_line_under_the_figure() {
        let grey = Shades { palette: "gray", low: 0.0, high: 400.0, inverted: false };
        // 80 cells, 2 cells a mm: a bar of 10 mm (20 cells, under a sixth: 13), then 5 mm.
        let mut s = Screen::new(80, 1);
        scale_line(&mut s, 0, 0, 80, BLACK, Some(grey), Some(1.0), false);
        let line: String = (0..80)
            .map(|x| match s.get(x, 0).glyph {
                Glyph::Char(c) => c,
                _ => ' ',
            })
            .collect();
        assert!(line.starts_with("0 ") && line.contains(" 400") && line.trim_end().ends_with("━━━━━━━━━━ 10 mm"), "{line:?}");
        // The ramp: 16 cells from black to white between the two values.
        let bg = |x: usize| s.get(x, 0).style.bg;
        assert_eq!((bg(2), bg(17)), (Color::Rgb(8, 8, 8), Color::Rgb(247, 247, 247)));
        // Inverted, in another palette; in characters for a text-only terminal.
        let mut s = Screen::new(80, 1);
        scale_line(&mut s, 0, 0, 80, BLACK, Some(Shades { inverted: true, palette: "hot", ..grey }), None, false);
        assert!(matches!(s.get(2, 0).style.bg, Color::Rgb(r, _, _) if r > 200), "the high end first: {:?}", s.get(2, 0).style.bg);
        let mut s = Screen::new(80, 1);
        scale_line(&mut s, 0, 0, 80, Color::Default, Some(grey), None, true);
        let ramp: String = (2..18)
            .map(|x| match s.get(x, 0).glyph {
                Glyph::Char(c) => c,
                _ => '?',
            })
            .collect();
        assert_eq!(ramp, " ..:--==++**#%%@");
        // No room for a bar of 2 cells at least: none; a small voxel: 0.5 mm.
        let mut s = Screen::new(80, 1);
        scale_line(&mut s, 0, 0, 80, BLACK, None, Some(0.002), false);
        assert!((0..80).all(|x| s.get(x, 0).glyph != Glyph::Char('━')));
        let mut s = Screen::new(80, 1);
        scale_line(&mut s, 0, 0, 80, BLACK, None, Some(20.0), false);
        let line: String = (0..80)
            .map(|x| match s.get(x, 0).glyph {
                Glyph::Char(c) => c,
                _ => ' ',
            })
            .collect();
        assert!(line.trim_end().ends_with("━━━━━━━━━━ 0.5 mm"), "{line:?}");
    }

    #[test]
    fn histograms_in_text() {
        use gnome_nifti_preview::volume::Histogram;
        // 8 classes from 0 to 80: one a column at 10 cells, the bars on a
        // logarithmic scale, nothing where no value is.
        let h = Histogram { low: 0.0, high: 80.0, counts: vec![0, 1, 9, 99, 999, 9, 0, 1] };
        let lines = histogram_lines(&h, (20.0, 50.0), 10);
        let text: Vec<&str> = lines.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(text, ["Histogram", "   ▁▃▆█▃ ▁", "    ▀▀▀   ", "  0     80"]);
        // Columns that gather two classes; a window narrower than a column;
        // a window beside the values.
        let lines = histogram_lines(&h, (41.0, 42.0), 6);
        assert_eq!((lines[1].0.as_str(), lines[2].0.as_str()), ("  ▁▆█▁", "    ▀ "));
        assert_eq!(histogram_lines(&h, (100.0, 200.0), 10)[2].0, "          ");
    }

    #[test]
    fn the_crosshair_is_thin() {
        let image = Rect { x: 0, y: 0, w: 60, h: 30 };
        // Text cells: a pixel wide; stronger in octants, where a pixel is finer.
        assert_eq!(stroke(&caps(Graphics::Octants), image, (120, 120)), Stroke { width: 1, ink: 190 });
        assert_eq!(stroke(&caps(Graphics::Blocks), image, (60, 60)), Stroke { width: 1, ink: 128 });
        assert_eq!(stroke(&caps(Graphics::Ascii), image, (60, 30)), Stroke { width: 1, ink: 128 });
        // Pictures: a fifth of a cell wide (10 pixels a cell here, then 2).
        assert_eq!(stroke(&caps(Graphics::Sixel), image, (600, 600)), Stroke { width: 2, ink: 178 });
        assert_eq!(stroke(&caps(Graphics::Kitty), image, (128, 128)), Stroke { width: 1, ink: 178 });
        assert_eq!(stroke(&caps(Graphics::Iterm2), image, (128, 128)), Stroke { width: 1, ink: 178 });
    }

    #[test]
    fn picture_sizes() {
        let image = Rect { x: 1, y: 2, w: 60, h: 30 };
        // Text cells: 2 × 4 pixels per cell, two, or one.
        assert_eq!(picture_size(&caps(Graphics::Octants), image, (256, 256)), (120, 120));
        assert_eq!(picture_size(&caps(Graphics::Blocks), image, (256, 256)), (60, 60));
        assert_eq!(picture_size(&caps(Graphics::Ascii), image, (256, 256)), (60, 30));
        // Sixel fills its cells exactly, whatever the slice.
        assert_eq!(picture_size(&caps(Graphics::Sixel), image, (64, 64)), (600, 600));
        // Kitty and iTerm2 scale it themselves: at most twice the slice.
        assert_eq!(picture_size(&caps(Graphics::Kitty), image, (64, 64)), (128, 128));
        assert_eq!(picture_size(&caps(Graphics::Iterm2), image, (1000, 1000)), (600, 600));
    }
}
