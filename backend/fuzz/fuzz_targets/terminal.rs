//! The terminal viewer on any bytes: what the terminal sends (keys, mouse
//! reports, answers to queries) gives the same events however it is split
//! between reads; the Sixel, half-block and octant encoders, at every
//! colour depth, write well-formed output for any picture. Must never
//! crash, hang or keep growing.
//!
//!   cargo +nightly fuzz run terminal CORPUS -- -max_total_time=600

#![no_main]

use libfuzzer_sys::fuzz_target;
use nitty::color::Depth;
use nitty::input::{Event, Parser};
use nitty::picture::{Cross, Picture, Stroke};
use nitty::screen::{Rect, Screen};

/// Every event of `chunks`, read one after the other, then the end of input.
fn events(chunks: &[&[u8]]) -> Vec<Event> {
    let mut p = Parser::new();
    let mut all = Vec::new();
    for c in chunks {
        all.extend(p.feed(c));
    }
    all.extend(p.flush());
    assert!(!p.pending());
    all
}

/// Output for the terminal: UTF-8, no control byte but ESC.
fn well_formed(out: &[u8]) {
    assert!(std::str::from_utf8(out).is_ok(), "not UTF-8");
    assert!(out.iter().all(|&b| b >= 0x20 || b == 0x1b), "a control byte");
}

fuzz_target!(|data: &[u8]| {
    let Some((&split, rest)) = data.split_first() else { return };
    // Input: the same events whole, in two reads cut anywhere, and byte by
    // byte (a sequence longer than the parser keeps may be dropped in parts,
    // so only inputs below that size are compared).
    let whole = events(&[rest]);
    if rest.len() <= 4096 {
        let cut = (split as usize).min(rest.len());
        assert_eq!(events(&[&rest[..cut], &rest[cut..]]), whole, "cut at {cut}");
        let bytes: Vec<&[u8]> = rest.chunks(1).collect();
        assert_eq!(events(&bytes), whole, "byte by byte");
    }

    // A picture of up to 40 × 40 pixels from the bytes.
    if rest.len() < 2 {
        return;
    }
    let (w, h) = ((rest[0] % 40) as usize + 1, (rest[1] % 40) as usize + 1);
    let rgb: Vec<u8> = (0..w * h * 3).map(|i| rest.get(2 + i % (rest.len() - 2).max(1)).copied().unwrap_or(0)).collect();
    let pic = Picture::new(w, h, rgb);
    let registers = 2 + (split as usize * 7 + rest.len()) % 1023;
    let s = nitty::graphics::sixel::encode(&pic, registers);
    assert!(s.starts_with(b"\x1bP") && s.ends_with(b"\x1b\\"));
    assert!(s[2..s.len() - 2].iter().all(|&b| (0x20..0x7f).contains(&b) || b == b'\n'), "sixel body");

    // Half blocks at every depth: all at once, then only what changed when
    // the picture is drawn again shifted by one pixel.
    let depth = [Depth::TrueColor, Depth::Ansi256, Depth::Ansi16, Depth::Mono][split as usize % 4];
    let area = Rect { x: 0, y: 0, w, h: h.div_ceil(2) };
    let mut first = Screen::new(w, h.div_ceil(2));
    nitty::blocks::half_blocks(&pic, depth, &mut first, area);
    let mut out = Vec::new();
    first.diff(None, depth, &mut out);
    well_formed(&out);
    let mut shifted = pic.rgb.clone();
    shifted.rotate_left(3);
    let mut second = Screen::new(w, h.div_ceil(2));
    nitty::blocks::half_blocks(&Picture::new(w, h, shifted.clone()), depth, &mut second, area);
    let mut out = Vec::new();
    second.diff(Some(&first), depth, &mut out);
    well_formed(&out);

    // Octants the same way: an image or labels, with a crosshair anywhere
    // (off the picture too, or one of its lines alone), of any width, or
    // none, in cells that may be fewer or more than the picture fills.
    let exact = split & 4 != 0;
    let stroke = Stroke { width: split as usize % 4, ink: rest[1] };
    let line = |v: u8, n: usize| Some(v as usize % (n + 3)).filter(|&v| v < n + 2);
    let cross = (split & 8 != 0).then(|| Cross { x: line(rest[0], w), y: line(rest[1], h), stroke });
    let cells = Rect { x: 0, y: 0, w: (w + split as usize % 3).div_ceil(2), h: (h + split as usize % 5).div_ceil(4) };
    // (Some pixels marked as labels laid over an image; a list of marks
    // shorter than the picture is no obstacle.)
    let exact_at: Vec<bool> = if split & 32 != 0 { rest.iter().take(w * h - split as usize % 2).map(|b| b & 1 == 1).collect() } else { Vec::new() };
    let mut first = Screen::new(cells.w, cells.h);
    nitty::blocks::octants(&Picture { exact, exact_at: exact_at.clone(), cross, ..pic }, depth, &mut first, cells);
    let mut out = Vec::new();
    first.diff(None, depth, &mut out);
    well_formed(&out);
    let mut second = Screen::new(cells.w, cells.h);
    nitty::blocks::octants(&Picture { exact, exact_at, cross, ..Picture::new(w, h, shifted) }, depth, &mut second, cells);
    let mut out = Vec::new();
    second.diff(Some(&first), depth, &mut out);
    well_formed(&out);
});
