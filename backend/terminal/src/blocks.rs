//! Pictures drawn with text cells: half blocks, which every terminal shows
//! (two pixels per cell, the upper one as the background colour and the
//! lower one as the foreground colour of `▄`); octants, for the terminals
//! that draw them (2 × 4 pixels per cell in two colours: four times the
//! detail, and colours that are those of a cell rather than of a pixel); or
//! characters of increasing ink without colour for terminals that have none.

use crate::color::{self, Color, Depth};
use crate::picture::Picture;
use crate::screen::{Cell, Glyph, Rect, Screen, Style};

/// Pixels a picture needs to fill `cells` with half blocks.
pub fn half_block_pixels(cells: Rect) -> (usize, usize) {
    (cells.w, cells.h * 2)
}

fn pixel(pic: &Picture, x: usize, y: usize) -> [u8; 3] {
    let o = (y * pic.w + x) * 3;
    [pic.rgb[o], pic.rgb[o + 1], pic.rgb[o + 2]]
}

/// Draw `pic` (`half_block_pixels(at)` in size) into the cells `at`.
pub fn half_blocks(pic: &Picture, depth: Depth, screen: &mut Screen, at: Rect) {
    for cy in 0..at.h.min(pic.h.div_ceil(2)) {
        for cx in 0..at.w.min(pic.w) {
            let top = depth.reduce(pixel(pic, cx, 2 * cy));
            let bottom = if 2 * cy + 1 < pic.h { depth.reduce(pixel(pic, cx, 2 * cy + 1)) } else { Color::Default };
            // One colour: a space on that background is shorter to write.
            let cell = if top == bottom {
                Cell { glyph: Glyph::Char(' '), style: Style { bg: top, ..Style::default() } }
            } else {
                Cell { glyph: Glyph::Char('▄'), style: Style { fg: bottom, bg: top, ..Style::default() } }
            };
            screen.set(at.x + cx, at.y + cy, cell);
        }
    }
}

/// Pixels a picture needs to fill `cells` with octants.
pub fn octant_pixels(cells: Rect) -> (usize, usize) {
    (cells.w * 2, cells.h * 4)
}

/// The patterns of 2 × 4 blocks that had a character before Unicode 16 gave
/// the 230 others their octants. Bit 0 is the top left block, bit 1 the top
/// right one, then the three rows below.
const OLDER_BLOCKS: [(u8, char); 26] = [
    (0x00, ' '),
    (0xff, '█'),
    (0x0f, '▀'),
    (0xf0, '▄'),
    (0x55, '▌'),
    (0xaa, '▐'),
    // Quadrants.
    (0x50, '▖'),
    (0xa0, '▗'),
    (0x05, '▘'),
    (0xf5, '▙'),
    (0xa5, '▚'),
    (0x5f, '▛'),
    (0xaf, '▜'),
    (0x0a, '▝'),
    (0x5a, '▞'),
    (0xfa, '▟'),
    // One and three quarters from the bottom, then from the top.
    (0xc0, '▂'),
    (0xfc, '▆'),
    (0x03, '\u{1FB82}'),
    (0x3f, '\u{1FB85}'),
    // One block alone in a corner, then one in the middle of a side.
    (0x01, '\u{1CEA8}'),
    (0x02, '\u{1CEAB}'),
    (0x40, '\u{1CEA3}'),
    (0x80, '\u{1CEA0}'),
    (0x14, '\u{1FBE6}'),
    (0x28, '\u{1FBE7}'),
];

/// BLOCK OCTANT-3, the first octant: they follow in the order of their
/// patterns.
const FIRST_OCTANT: u32 = 0x1CD00;

/// The character that shows each pattern of 2 × 4 blocks.
pub const OCTANTS: [char; 256] = octant_table();

const fn octant_table() -> [char; 256] {
    let mut table = [' '; 256];
    let mut next = FIRST_OCTANT;
    let mut pattern = 0;
    while pattern < 256 {
        let mut older = None;
        let mut k = 0;
        while k < OLDER_BLOCKS.len() {
            if OLDER_BLOCKS[k].0 as usize == pattern {
                older = Some(OLDER_BLOCKS[k].1);
            }
            k += 1;
        }
        table[pattern] = match (older, char::from_u32(next)) {
            (Some(c), _) => c,
            (None, Some(c)) => {
                next += 1;
                c
            }
            (None, None) => panic!("an octant that is not a character"),
        };
        pattern += 1;
    }
    table
}

/// Colours no further apart than this show as one.
const ALIKE: u32 = 12;

fn brightness(c: [u8; 3]) -> u32 {
    299 * c[0] as u32 + 587 * c[1] as u32 + 114 * c[2] as u32
}

/// The pixels of `mask` (a bit each), from the first one.
fn of(mask: u8) -> impl Iterator<Item = usize> {
    (0..8).filter(move |k| (mask >> k) & 1 == 1)
}

/// The mean colour of the pixels of `mask`.
fn mean(px: &[[u8; 3]; 8], mask: u8) -> [u8; 3] {
    let n = mask.count_ones().max(1);
    let mut sum = [0u32; 3];
    for k in of(mask) {
        for (s, v) in sum.iter_mut().zip(px[k]) {
            *s += v as u32;
        }
    }
    sum.map(|s| ((s + n / 2) / n) as u8)
}

/// The colour most pixels of `mask` have (the first such colour).
fn commonest(px: &[[u8; 3]; 8], mask: u8) -> [u8; 3] {
    let mut best = (0, [0; 3]);
    for k in of(mask) {
        let n = of(mask).filter(|&j| px[j] == px[k]).count();
        if n > best.0 {
            best = (n, px[k]);
        }
    }
    best.1
}

/// The colour of a group of pixels that is nearest to their mean: one of
/// theirs.
fn typical(px: &[[u8; 3]; 8], mask: u8) -> [u8; 3] {
    let m = mean(px, mask);
    of(mask).map(|k| px[k]).min_by_key(|c| color::distance(*c, m)).unwrap_or(m)
}

/// What the pixels of a cell are, which decides the colours it may show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// An image: each group of pixels shows as its mean colour.
    Image,
    /// Labels: the two colours most pixels have, never a blend of colours.
    Labels,
    /// Labels laid over an image, mixed with it: the groups of an image,
    /// each shown as the colour of one of its pixels (the mean of two
    /// labels' tints would be the tint of a third).
    Over,
}

/// How a cell shows its 8 pixels with two colours: the pixels drawn in the
/// foreground colour (a bit each), that colour, and the background's.
/// `cross` are the pixels of the crosshair.
fn two_colours(px: &[[u8; 3]; 8], cross: u8, kind: Kind) -> (u8, [u8; 3], [u8; 3]) {
    let exact = kind == Kind::Labels;
    let colour = |mask: u8| match kind {
        Kind::Image => mean(px, mask),
        Kind::Labels => commonest(px, mask),
        Kind::Over => typical(px, mask),
    };
    // The crosshair keeps a colour to itself: a line one pixel wide would
    // vanish wherever the image has an edge of its own.
    if cross != 0 && cross != 0xff {
        return (cross, colour(cross), colour(!cross));
    }
    if exact {
        // Labels: the two colours most pixels have, and for each pixel the
        // nearer of the two. Never a blend, which would be no label's colour.
        let first = commonest(px, 0xff);
        let others = of(0xff).filter(|&k| px[k] != first).fold(0u8, |m, k| m | (1 << k));
        if others == 0 {
            return (0, first, first);
        }
        let second = commonest(px, others);
        let nearer = of(0xff).filter(|&k| color::distance(px[k], second) < color::distance(px[k], first));
        return (nearer.fold(0u8, |m, k| m | (1 << k)), second, first);
    }
    // The pixels are put in order along the line between the two colours
    // furthest apart (for grey levels: by brightness), then cut in two where
    // each group is closest to its mean colour.
    let mut ends = (0, 0, 0);
    for i in 0..8 {
        for j in i + 1..8 {
            let d = color::distance(px[i], px[j]);
            if d > ends.2 {
                ends = (i, j, d);
            }
        }
    }
    if ends.2 <= ALIKE {
        let all = colour(0xff);
        return (0, all, all);
    }
    let (dark, bright) = if brightness(px[ends.0]) <= brightness(px[ends.1]) { (px[ends.0], px[ends.1]) } else { (px[ends.1], px[ends.0]) };
    let along = |c: [u8; 3]| (0..3).map(|k| (c[k] as i32 - dark[k] as i32) * (bright[k] as i32 - dark[k] as i32)).sum::<i32>();
    let mut order = [0, 1, 2, 3, 4, 5, 6, 7];
    order.sort_by_key(|&k| along(px[k]));
    // The squared distances to the two means are least where the squared
    // sums of the groups, each over its size, are greatest.
    let weight = |mask: u8| {
        let sums = [0, 1, 2].map(|c| of(mask).map(|k| px[k][c] as f64).sum::<f64>());
        sums.iter().map(|s| s * s).sum::<f64>() / mask.count_ones() as f64
    };
    let mut best = (f64::NEG_INFINITY, 0u8);
    let mut brighter = 0xffu8;
    for darkest in &order[..7] {
        brighter &= !(1 << darkest);
        let w = weight(brighter) + weight(!brighter);
        if w > best.0 {
            best = (w, brighter);
        }
    }
    (best.1, colour(best.1), colour(!best.1))
}

/// Draw `pic` (`octant_pixels(at)` in size) into the cells `at`: the 2 × 4
/// pixels of a cell in its two colours.
pub fn octants(pic: &Picture, depth: Depth, screen: &mut Screen, at: Rect) {
    for cy in 0..at.h.min(pic.h.div_ceil(4)) {
        for cx in 0..at.w.min(pic.w.div_ceil(2)) {
            let mut px = [[0u8; 3]; 8];
            let mut cross = 0u8;
            // (A cell with a label in it, of a segmentation laid over an image.)
            let mut over = false;
            for (k, p) in px.iter_mut().enumerate() {
                // Past the edge of the picture: its last column or row again.
                let (x, y) = ((2 * cx + k % 2).min(pic.w - 1), (4 * cy + k / 2).min(pic.h - 1));
                *p = pixel(pic, x, y);
                cross |= u8::from(pic.on_cross(x, y)) << k;
                over |= pic.is_exact(x, y);
            }
            let kind = match (pic.exact, over) {
                (true, _) => Kind::Labels,
                (false, true) => Kind::Over,
                (false, false) => Kind::Image,
            };
            let (mask, fg, bg) = two_colours(&px, cross, kind);
            let (fg, bg) = (depth.reduce(fg), depth.reduce(bg));
            // One colour, or two that this terminal shows alike: a space on it.
            let cell = if mask == 0 || fg == bg {
                Cell { glyph: Glyph::Char(' '), style: Style { bg, ..Style::default() } }
            } else {
                Cell { glyph: Glyph::Char(OCTANTS[mask as usize]), style: Style { fg, bg, ..Style::default() } }
            };
            screen.set(at.x + cx, at.y + cy, cell);
        }
    }
}

/// Characters from no ink to full ink.
const RAMP: &[u8] = b" .:-=+*#%@";

/// Draw `pic` (one pixel per cell) as characters by brightness.
pub fn ascii(pic: &Picture, screen: &mut Screen, at: Rect) {
    for cy in 0..at.h.min(pic.h) {
        for cx in 0..at.w.min(pic.w) {
            let [r, g, b] = pixel(pic, cx, cy);
            let luma = (299 * r as u32 + 587 * g as u32 + 114 * b as u32) / 1000;
            let c = RAMP[(luma as usize * RAMP.len() / 256).min(RAMP.len() - 1)] as char;
            screen.set(at.x + cx, at.y + cy, Cell { glyph: Glyph::Char(c), style: Style::default() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pic(w: usize, h: usize, px: &[[u8; 3]]) -> Picture {
        Picture::new(w, h, px.iter().flatten().copied().collect())
    }

    const K: [u8; 3] = [0, 0, 0];
    const W: [u8; 3] = [255, 255, 255];
    const BLACK: Color = Color::Rgb(0, 0, 0);
    const WHITE: Color = Color::Rgb(255, 255, 255);

    fn grey(v: u8) -> [u8; 3] {
        [v, v, v]
    }

    /// The cell octants make of 8 pixels (four rows of two): its character,
    /// foreground and background.
    /// `cross`: the column and the row of a crosshair.
    fn cell(px: [[u8; 3]; 8], exact: bool, cross: Option<(usize, usize)>, depth: Depth) -> (char, Color, Color) {
        let stroke = crate::picture::Stroke { width: 1, ink: 255 };
        let cross = cross.map(|(x, y)| crate::picture::Cross { x: Some(x), y: Some(y), stroke });
        let p = Picture { exact, cross, ..pic(2, 4, &px) };
        let mut s = Screen::new(1, 1);
        octants(&p, depth, &mut s, Rect { x: 0, y: 0, w: 1, h: 1 });
        let c = s.get(0, 0);
        let Glyph::Char(ch) = c.glyph else { panic!("{c:?}") };
        (ch, c.style.fg, c.style.bg)
    }

    #[test]
    fn every_pattern_has_its_character() {
        let mut seen = std::collections::HashSet::new();
        let mut octant = FIRST_OCTANT;
        for (pattern, &c) in OCTANTS.iter().enumerate() {
            assert!(seen.insert(c), "{c:?} twice");
            assert_eq!(crate::text::width(c), 1, "{c:?}");
            match OLDER_BLOCKS.iter().find(|(p, _)| *p as usize == pattern) {
                Some((_, older)) => assert_eq!(c, *older),
                None => {
                    assert_eq!(c as u32, octant, "pattern {pattern:#04x}");
                    octant += 1;
                }
            }
        }
        assert_eq!(octant, 0x1CDE6, "230 octants, the last one BLOCK OCTANT-2345678");
        // Unicode names an octant by its blocks, numbered 1 to 8 by rows:
        // BLOCK OCTANT-3 (the left block of the second row), BLOCK OCTANT-23.
        assert_eq!((OCTANTS[0b100], OCTANTS[0b110], OCTANTS[0xfe]), ('\u{1CD00}', '\u{1CD01}', '\u{1CDE5}'));
        assert_eq!((OCTANTS[0], OCTANTS[0xff], OCTANTS[0x0f], OCTANTS[0x55], OCTANTS[0x5a]), (' ', '█', '▀', '▌', '▞'));
    }

    #[test]
    fn eight_pixels_per_cell_in_two_colours() {
        let t = Depth::TrueColor;
        // The left column white; one white pixel; all white but one.
        assert_eq!(cell([W, K, W, K, W, K, W, K], false, None, t), ('▌', WHITE, BLACK));
        assert_eq!(cell([K, K, W, K, K, K, K, K], false, None, t), ('\u{1CD00}', WHITE, BLACK));
        assert_eq!(cell([W, W, K, W, W, W, W, W], false, None, t), (OCTANTS[0xfb], WHITE, BLACK));
        // One colour, or colours too close to tell apart: a space on their mean.
        assert_eq!(cell([grey(9); 8], false, None, t), (' ', Color::Default, Color::Rgb(9, 9, 9)));
        let close = [grey(100), grey(102), grey(100), grey(102), grey(101), grey(101), grey(100), grey(102)];
        assert_eq!(cell(close, false, None, t), (' ', Color::Default, Color::Rgb(101, 101, 101)));
        // Grey levels: cut where both groups are tightest, each shown as its mean.
        let levels = [grey(10), grey(20), grey(30), grey(200), grey(210), grey(220), grey(12), grey(28)];
        assert_eq!(cell(levels, false, None, t), (OCTANTS[0b0011_1000], Color::Rgb(210, 210, 210), Color::Rgb(20, 20, 20)));
        // A colour as bright as its neighbours is still told apart (the
        // crosshair's blue on a grey of the same brightness).
        let blue = [0x61, 0xad, 0xff];
        let mut px = [grey(160); 8];
        px[5] = blue;
        assert_eq!(cell(px, false, None, t), (OCTANTS[0xff ^ (1 << 5)], Color::Rgb(160, 160, 160), Color::Rgb(0x61, 0xad, 0xff)));
    }

    #[test]
    fn labels_keep_their_colours() {
        let (a, b, c) = ([220, 216, 20], [0, 118, 14], [230, 148, 34]);
        let px = [a, a, a, a, b, b, b, c];
        // Three labels in a cell: the two most pixels have, and the pixel of
        // the third takes the nearer of them (a here).
        assert_eq!(cell(px, true, None, Depth::TrueColor), (OCTANTS[0b0111_0000], Color::Rgb(0, 118, 14), Color::Rgb(220, 216, 20)));
        // The same pixels of an image: the third colour is blended into a.
        assert_eq!(cell(px, false, None, Depth::TrueColor), (OCTANTS[0b1000_1111], Color::Rgb(222, 202, 23), Color::Rgb(0, 118, 14)));
        assert_eq!(cell([a; 8], true, None, Depth::TrueColor), (' ', Color::Default, Color::Rgb(220, 216, 20)));
    }

    #[test]
    fn a_label_laid_over_an_image_is_not_blended_with_it() {
        let label = [220, 216, 20];
        let shown = |px: [[u8; 3]; 8], marked: bool| {
            let mut p = pic(2, 4, &px);
            if marked {
                p.exact_at = px.iter().map(|c| *c == label).collect();
            }
            let mut s = Screen::new(1, 1);
            octants(&p, Depth::TrueColor, &mut s, Rect { x: 0, y: 0, w: 1, h: 1 });
            let c = s.get(0, 0);
            (c.glyph, c.style.fg, c.style.bg)
        };
        // A cell of an image, dark and bright, with a label's colour over
        // one bright pixel. As an image, the label is blended into the
        // bright group: a colour that is neither's.
        let px = [label, grey(230), grey(230), grey(230), grey(20), grey(20), grey(20), grey(20)];
        assert_eq!(shown(px, false), (Glyph::Char('▀'), Color::Rgb(228, 227, 178), Color::Rgb(20, 20, 20)));
        // Marked as a label's: the same two groups, each as one of its
        // pixels' colours.
        assert_eq!(shown(px, true), (Glyph::Char('▀'), Color::Rgb(230, 230, 230), Color::Rgb(20, 20, 20)));
        // The label over three pixels of a grey cell: its colour and the grey.
        let px = [grey(100), label, grey(100), label, grey(100), label, grey(100), grey(100)];
        assert_eq!(shown(px, true), (Glyph::Char(OCTANTS[0b0010_1010]), Color::Rgb(220, 216, 20), Color::Rgb(100, 100, 100)));
        // Mixed with the image under it, the label has as many colours as
        // pixels: the cell is cut as an image is (the label's pixels from
        // the others), and each side shows the colour of one of its pixels,
        // the nearest to their mean, which is none of theirs.
        let tints = [[160, 158, 60], [170, 168, 70], [156, 154, 56]];
        let px = [tints[0], grey(100), tints[1], grey(110), tints[2], grey(90), grey(100), grey(100)];
        let mut p = pic(2, 4, &px);
        let mut s = Screen::new(1, 1);
        octants(&p, Depth::TrueColor, &mut s, Rect { x: 0, y: 0, w: 1, h: 1 });
        assert_eq!(s.get(0, 0).style.fg, Color::Rgb(162, 160, 62), "an image: the mean");
        p.exact_at = px.iter().map(|c| tints.contains(c)).collect();
        octants(&p, Depth::TrueColor, &mut s, Rect { x: 0, y: 0, w: 1, h: 1 });
        let c = s.get(0, 0);
        assert_eq!((c.glyph, c.style.fg, c.style.bg), (Glyph::Char(OCTANTS[0b0001_0101]), Color::Rgb(160, 158, 60), Color::Rgb(100, 100, 100)));
    }

    #[test]
    fn the_crosshair_keeps_a_colour_to_itself() {
        let line = [0x61, 0xad, 0xff];
        // A line down the left column, across an edge from black to white.
        // Unknown, the line is lost to the edge: its pixels join the white ones.
        let px = [line, K, line, K, line, W, line, W];
        assert_eq!(cell(px, false, None, Depth::TrueColor).0, '▙');
        // Known, it is whole: the line in its colour, the rest as its mean.
        assert_eq!(cell(px, false, Some((0, 99)), Depth::TrueColor), ('▌', Color::Rgb(0x61, 0xad, 0xff), Color::Rgb(128, 128, 128)));
        // Across labels, each side keeps the colour most of its pixels have.
        let (a, b) = ([220, 216, 20], [0, 118, 14]);
        let px = [line, a, line, a, line, b, line, a];
        assert_eq!(cell(px, true, Some((0, 99)), Depth::TrueColor), ('▌', Color::Rgb(0x61, 0xad, 0xff), Color::Rgb(220, 216, 20)));
        // The row of the line: the two pixels of that row.
        assert_eq!(cell([K; 8], false, Some((99, 2)), Depth::TrueColor).0, ' ', "nothing drawn: the same colour");
        let px = [K, K, K, K, line, line, K, K];
        assert_eq!(cell(px, false, Some((99, 2)), Depth::TrueColor), (OCTANTS[0b0011_0000], Color::Rgb(0x61, 0xad, 0xff), BLACK));
    }

    #[test]
    fn octants_of_odd_sizes_and_fewer_colours() {
        // 3 × 5 pixels in 2 × 2 cells: past the edge, the last column and
        // the last row again.
        let p = pic(3, 5, &[W, K, W, W, K, W, W, K, W, W, K, W, K, K, W]);
        let mut s = Screen::new(2, 2);
        octants(&p, Depth::TrueColor, &mut s, Rect { x: 0, y: 0, w: 2, h: 2 });
        let mut out = Vec::new();
        s.lines(Depth::TrueColor, &mut out);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\x1b[38;2;255;255;255;48;2;0;0;0m▌\x1b[39;48;2;255;255;255m \x1b[0m\n\x1b[48;2;0;0;0m \x1b[48;2;255;255;255m \x1b[0m\n"
        );
        // Fewer cells than the picture would fill: nothing outside them.
        let mut s = Screen::new(3, 3);
        octants(&p, Depth::TrueColor, &mut s, Rect { x: 1, y: 1, w: 1, h: 1 });
        assert_eq!(s.get(1, 1).glyph, Glyph::Char('▌'));
        assert!([(0, 0), (2, 1), (1, 2), (2, 2)].iter().all(|&(x, y)| s.get(x, y) == crate::screen::BLANK));
        // 256 colours; 16 colours, where two dark greys are one colour; none.
        let px = [W, K, W, K, W, K, W, K];
        assert_eq!(cell(px, false, None, Depth::Ansi256), ('▌', Color::Index(231), Color::Index(16)));
        let dark = [K, grey(40), K, grey(40), K, grey(40), K, grey(40)];
        assert_eq!(cell(dark, false, None, Depth::Ansi16), (' ', Color::Default, Depth::Ansi16.reduce(K)));
        assert_eq!(cell(px, false, None, Depth::Mono), (' ', Color::Default, Color::Default));
    }

    #[test]
    fn two_pixels_per_cell() {
        // 2 × 4 pixels: column 0 black over white, column 1 one colour.
        let p = pic(2, 4, &[[0, 0, 0], [9, 9, 9], [255, 255, 255], [9, 9, 9], [1, 2, 3], [7, 7, 7], [1, 2, 3], [7, 7, 7]]);
        let mut s = Screen::new(2, 2);
        half_blocks(&p, Depth::TrueColor, &mut s, Rect { x: 0, y: 0, w: 2, h: 2 });
        let mut out = Vec::new();
        s.lines(Depth::TrueColor, &mut out);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\x1b[38;2;255;255;255;48;2;0;0;0m▄\x1b[39;48;2;9;9;9m \x1b[0m\n\x1b[48;2;1;2;3m \x1b[48;2;7;7;7m \x1b[0m\n"
        );
    }

    #[test]
    fn odd_heights_and_reduced_colours() {
        let p = pic(1, 3, &[[200, 0, 0], [0, 0, 200], [0, 200, 0]]);
        let mut s = Screen::new(1, 2);
        half_blocks(&p, Depth::Ansi256, &mut s, Rect { x: 0, y: 0, w: 1, h: 2 });
        assert_eq!(s.get(0, 0).style, Style { fg: Color::Index(20), bg: Color::Index(160), ..Style::default() });
        // The last pixel row alone: the lower half shows the terminal background.
        assert_eq!(s.get(0, 1).style, Style { fg: Color::Default, bg: Color::Index(40), ..Style::default() });
        let mut a = Screen::new(3, 1);
        ascii(&pic(3, 1, &[[0, 0, 0], [128, 128, 128], [255, 255, 255]]), &mut a, Rect { x: 0, y: 0, w: 3, h: 1 });
        let mut out = Vec::new();
        a.lines(Depth::TrueColor, &mut out);
        assert_eq!(out, b" +@\n");
    }
}
