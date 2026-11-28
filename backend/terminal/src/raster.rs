//! A quick look or a montage as a picture in a file (`--png`): the same
//! cells as on a terminal, drawn as pixels. Each cell is 12 × 16 pixels:
//! a character of the 5 × 7 font at twice its size, with a dot of room;
//! pictures take the pixels of their cells, as with Sixel.

use crate::caps::{Caps, Graphics};
use crate::color::{Color, Depth};
use crate::font;
use crate::glance::Block;
use crate::screen::Glyph;

/// Pixels of a dot of the font.
const DOT: usize = 2;
/// Pixels of a cell (width, height).
pub const CELL: (usize, usize) = ((font::WIDTH + 1) * DOT, (font::HEIGHT + 1) * DOT);
/// The picture is this many megapixels at most.
pub const MAX_PIXELS: usize = 120 << 20;

const PAPER: [u8; 3] = [0, 0, 0];
const INK: [u8; 3] = [0xc8, 0xc8, 0xc8];
const BOLD_INK: [u8; 3] = [0xff, 0xff, 0xff];
const DIM_INK: [u8; 3] = [0x80, 0x80, 0x80];

/// The "terminal" a picture file is: cells of `CELL` pixels in 24-bit
/// colour, whose pictures are drawn pixel for pixel.
pub fn caps() -> Caps {
    Caps { graphics: Graphics::Sixel, depth: Depth::TrueColor, cell_px: (CELL.0 as u32, CELL.1 as u32), tmux: false, registers: 256 }
}

/// The pixels (width, height) `blocks` take, one under the other.
pub fn size(blocks: &[Block]) -> (usize, usize) {
    (blocks.iter().map(|b| b.screen.w).max().unwrap_or(0) * CELL.0, blocks.iter().map(|b| b.screen.h).sum::<usize>() * CELL.1)
}

/// `blocks` one under the other as RGB8 pixels (width, height, pixels).
/// The rows of a cell a line or a block character fills, in eighths from
/// the top (from, to); None for the others.
fn band(c: char) -> Option<(usize, usize)> {
    Some(match c {
        '━' => (3, 5),
        '─' => (4, 5),
        '▀' => (0, 4),
        '▁'..='█' => (8 - (c as usize - '▁' as usize + 1), 8),
        _ => return None,
    })
}

pub fn render(blocks: &[Block]) -> (usize, usize, Vec<u8>) {
    let (w, h) = size(blocks);
    let mut rgb = vec![0u8; w * h * 3];
    for px in rgb.chunks_exact_mut(3) {
        px.copy_from_slice(&PAPER);
    }
    let mut set = |x: usize, y: usize, c: [u8; 3]| {
        if x < w && y < h {
            rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].copy_from_slice(&c);
        }
    };
    let mut top = 0;
    for block in blocks {
        let s = &block.screen;
        for cy in 0..s.h {
            for cx in 0..s.w {
                let cell = s.get(cx, cy);
                let st = cell.style;
                let rgb_of = |c: Color, default: [u8; 3]| match c {
                    Color::Rgb(r, g, b) => [r, g, b],
                    _ => default,
                };
                let ink = if st.bold {
                    BOLD_INK
                } else if st.dim {
                    DIM_INK
                } else {
                    INK
                };
                let (mut fg, mut bg) = (rgb_of(st.fg, ink), rgb_of(st.bg, PAPER));
                if st.reverse {
                    std::mem::swap(&mut fg, &mut bg);
                }
                let (x0, y0) = (cx * CELL.0, top + cy * CELL.1);
                if bg != PAPER {
                    for y in 0..CELL.1 {
                        for x in 0..CELL.0 {
                            set(x0 + x, y0 + y, bg);
                        }
                    }
                }
                let Glyph::Char(c) = cell.glyph else { continue };
                if c == ' ' {
                    continue;
                }
                // Lines and blocks fill the cell from edge to edge, as in a
                // terminal: a scale bar, the bars of a histogram.
                if let Some((from, to)) = band(c) {
                    for y in (from * CELL.1) / 8..(to * CELL.1) / 8 {
                        for x in 0..CELL.0 {
                            set(x0 + x, y0 + y, fg);
                        }
                    }
                    continue;
                }
                // (A wide character is not drawn: a question mark in its first cell.)
                for (row, bits) in font::glyph(c).iter().enumerate() {
                    for col in (0..font::WIDTH).filter(|col| (bits >> (font::WIDTH - 1 - col)) & 1 == 1) {
                        for dy in 0..DOT {
                            for dx in 0..DOT {
                                set(x0 + DOT / 2 + col * DOT + dx, y0 + DOT / 2 + row * DOT + dy, fg);
                            }
                        }
                    }
                }
            }
        }
        for (r, pic) in &block.images {
            for y in 0..pic.h.min(r.h * CELL.1) {
                for x in 0..pic.w.min(r.w * CELL.0) {
                    let o = (y * pic.w + x) * 3;
                    set(r.x * CELL.0 + x, top + r.y * CELL.1 + y, [pic.rgb[o], pic.rgb[o + 1], pic.rgb[o + 2]]);
                }
            }
        }
        top += s.h * CELL.1;
    }
    (w, h, rgb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::Picture;
    use crate::screen::{Rect, Screen, Style};

    #[test]
    fn cells_as_pixels() {
        assert_eq!(CELL, (12, 16));
        // Lines and blocks fill their cells across.
        assert_eq!(
            (band('━'), band('▀'), band('▁'), band('▄'), band('█'), band('x')),
            (Some((3, 5)), Some((0, 4)), Some((7, 8)), Some((4, 8)), Some((0, 8)), None)
        );
        // Two cells of text, then a picture of one cell under them.
        let mut s = Screen::new(2, 2);
        s.put(0, 0, "T", Style::default(), 1);
        s.put(1, 0, "x", Style { fg: Color::Rgb(255, 0, 0), bg: Color::Rgb(0, 0, 90), ..Style::default() }, 1);
        let pic = Picture::new(12, 16, (0..12 * 16).flat_map(|i| [i as u8, 7, 9]).collect());
        let blocks = [Block { screen: s, images: vec![(Rect { x: 1, y: 1, w: 1, h: 1 }, pic)] }];
        assert_eq!(size(&blocks), (24, 32));
        let (w, h, rgb) = render(&blocks);
        assert_eq!((w, h, rgb.len()), (24, 32, 24 * 32 * 3));
        let at = |x: usize, y: usize| [rgb[(y * w + x) * 3], rgb[(y * w + x) * 3 + 1], rgb[(y * w + x) * 3 + 2]];
        // T: its bar on the first two rows of dots, 10 pixels wide after a
        // pixel of room; its stem under the middle.
        for x in 0..12 {
            assert_eq!(at(x, 1), if (1..11).contains(&x) { INK } else { PAPER }, "bar, x {x}");
            assert_eq!(at(x, 8), if (5..7).contains(&x) { INK } else { PAPER }, "stem, x {x}");
        }
        assert_eq!((at(0, 0), at(5, 15)), (PAPER, PAPER), "room around");
        // The second cell: its own colours.
        assert_eq!((at(12, 0), at(23, 15)), ([0, 0, 90], [0, 0, 90]));
        assert!((12..24).any(|x| (0..16).any(|y| at(x, y) == [255, 0, 0])));
        // The picture, pixel for pixel, in the cell under it.
        assert_eq!((at(12, 16), at(13, 16), at(12, 17), at(23, 31)), ([0, 7, 9], [1, 7, 9], [12, 7, 9], [191, 7, 9]));
        assert_eq!(at(0, 16), PAPER);
        // Bold is white, dim grey, reverse swaps; blocks follow each other.
        let mut a = Screen::new(1, 1);
        a.put(0, 0, "I", Style::default().bold(), 1);
        let mut b = Screen::new(1, 1);
        b.put(0, 0, "I", Style::default().dim().reverse(), 1);
        let (w, h, rgb) = render(&[Block { screen: a, images: Vec::new() }, Block { screen: b, images: Vec::new() }]);
        assert_eq!((w, h), (12, 32));
        let at = |x: usize, y: usize| [rgb[(y * w + x) * 3], rgb[(y * w + x) * 3 + 1], rgb[(y * w + x) * 3 + 2]];
        assert_eq!((at(5, 1), at(0, 0)), (BOLD_INK, PAPER));
        assert_eq!((at(5, 17), at(0, 16)), (PAPER, DIM_INK));
    }
}
