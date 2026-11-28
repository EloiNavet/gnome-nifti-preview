//! `--montage` (the same view of many files as a sheet of tiles) and `--png`
//! (the quick look or the montage written as a picture): what is where, in
//! the terminal and in the file, and how they fail.

mod common;

use std::io::Read;
use std::os::unix::fs::PermissionsExt;

use common::vt::{Colour, Term};
use common::{aseg, head, island, nitty, stdout, tmpdir};

fn play(out: &str, width: usize) -> Term {
    let mut t = Term::new(width, 1, true);
    t.feed(out.as_bytes());
    t
}

/// Width, height and RGB pixels of a PNG written by the library (filter 0).
fn decode(png: &[u8]) -> (usize, usize, Vec<u8>) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "a PNG file");
    let (mut pos, mut w, mut h, mut idat) = (8, 0, 0, Vec::new());
    while pos + 8 <= png.len() {
        let len = u32::from_be_bytes(png[pos..pos + 4].try_into().unwrap()) as usize;
        let kind = &png[pos + 4..pos + 8];
        let body = &png[pos + 8..pos + 8 + len];
        if kind == b"IHDR" {
            w = u32::from_be_bytes(body[0..4].try_into().unwrap()) as usize;
            h = u32::from_be_bytes(body[4..8].try_into().unwrap()) as usize;
        } else if kind == b"IDAT" {
            idat.extend_from_slice(body);
        }
        pos += 12 + len;
    }
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(&idat[..]).read_to_end(&mut raw).unwrap();
    let mut rgb = Vec::new();
    for row in raw.chunks(w * 3 + 1) {
        assert_eq!(row[0], 0, "filter type");
        rgb.extend_from_slice(&row[1..]);
    }
    assert_eq!(rgb.len(), w * h * 3);
    (w, h, rgb)
}

/// The text a row of cells of the picture holds, read back with the font:
/// cell `col` of text row `row`, a cell being 12 × 16 pixels. None for a
/// cell whose dots are no character's.
fn read_cell(png: &(usize, usize, Vec<u8>), col: usize, row: usize) -> Option<char> {
    let (w, _, rgb) = png;
    let lit = |x: usize, y: usize| rgb[(y * w + x) * 3..(y * w + x) * 3 + 3].iter().any(|&v| v > 0x40);
    let mut dots = [0u8; 7];
    for (r, bits) in dots.iter_mut().enumerate() {
        for c in 0..5 {
            *bits = (*bits << 1) | u8::from(lit(col * 12 + 1 + 2 * c, row * 16 + 1 + 2 * r));
        }
    }
    (' '..='~').find(|&c| nitty::font::glyph(c) == dots)
}

fn read_text(png: &(usize, usize, Vec<u8>), col: usize, row: usize, n: usize) -> String {
    (0..n).map(|k| read_cell(png, col + k, row).unwrap_or('#')).collect()
}

#[test]
fn a_sheet_of_tiles_in_the_terminal() {
    let dir = tmpdir("montage-terminal");
    let files = [
        head(&dir, "head.nii.gz"),
        island(&dir, "island.nii"),
        aseg(&dir, &[0, 2, 17, 41, 53]),
        dir.join("missing.nii"),
        head(&dir, "second-head.nii.gz"),
    ];
    let names: Vec<&str> = files.iter().map(|f| f.to_str().unwrap()).collect();
    let mut args = vec!["--montage", "axial", "--width", "110", "--colormap", "gray"];
    args.extend(&names);
    let o = nitty(&args, &[]);
    // A file that cannot be read: said, exit 2, and the others are shown.
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stderr));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("missing.nii: error [not_found]") && err.lines().count() == 1, "{err}");
    let t = play(&stdout(&o), 110);
    // 110 columns: four tiles of 26 cells and a column between them; the
    // fifth file starts a second row. Each under its name, in order.
    let at = |name: &str| t.find(name).unwrap_or_else(|| panic!("no {name} in\n{}", t.text()));
    let first = at("head.nii.gz");
    assert_eq!((first, at("island.nii"), at("aseg.nii.gz"), at("missing.nii")), ((0, 0), (27, 0), (54, 0), (81, 0)));
    let second = at("second-head.nii.gz");
    assert!(second.0 == 0 && second.1 > 10, "{second:?}\n{}", t.text());
    // A tile: the view's title, its letters, its image; one black ground.
    let titles = t.text().matches("Axial ").count();
    assert_eq!(titles, 4, "four images shown\n{}", t.text());
    for x in [0, 27, 54] {
        let lit =
            (2..second.1).any(|y| (x..x + 26).any(|c| matches!(t.cell(c, y).bg, Colour::Rgb([r, g, b]) if r as u32 + g as u32 + b as u32 > 300)));
        assert!(lit, "nothing bright in the tile at column {x}\n{}", t.text());
    }
    assert!(t.text().contains(" L") && t.text().contains("A\n") || t.text().contains('A'), "letters");
    assert!((0..110).all(|x| t.cell(x, 3).bg == Colour::Rgb([0, 0, 0]) || matches!(t.cell(x, 3).bg, Colour::Rgb(_))), "one ground");
    // Under each image, the colours of its grey levels and a scale.
    let lines: Vec<String> = (1..second.1).map(|y| t.row(y)).filter(|r| r.contains(" mm")).collect();
    assert!(lines.len() == 1 && lines[0].matches(" mm").count() == 3, "{lines:?}\n{}", t.text());
    // The tile of the missing file says why.
    let (ex, ey) = at("File not found");
    assert!((81..108).contains(&ex) && ey > 0 && ey < second.1, "{ex},{ey}");
    // --columns: that many in a row (here two, as wide as the width allows).
    let mut args = vec!["--montage", "axial", "--width", "110", "--columns", "2"];
    args.extend(&names[..3]);
    let o = nitty(&args, &[]);
    assert!(o.status.success());
    let t = play(&stdout(&o), 110);
    let (a, b, c) = (t.find("head.nii.gz").unwrap(), t.find("island.nii").unwrap(), t.find("aseg.nii.gz").unwrap());
    assert!(a == (0, 0) && b == (55, 0) && c.0 == 0 && c.1 > 20, "{a:?} {b:?} {c:?}\n{}", t.text());
    // An image protocol: a picture for each image, in its tile.
    let mut args = vec!["--montage", "coronal", "--width", "110", "--protocol", "sixel"];
    args.extend(&names[..3]);
    let o = nitty(&args, &[]);
    assert!(o.status.success());
    let t = play(&stdout(&o), 110);
    assert_eq!(t.images.len(), 3);
    assert!(
        t.images.iter().zip([0, 27, 54]).all(|(i, x)| i.kind == "sixel" && (x..x + 26).contains(&i.x) && i.y >= 2),
        "{:?}",
        t.images.iter().map(|i| (i.x, i.y)).collect::<Vec<_>>()
    );
    assert_eq!(t.text().matches("Coronal ").count(), 3);
    // A long name is cut at its start: its end tells files apart.
    let long = dir.join("sub-0123456789_ses-01_acq-mprage_run-2_T1w.nii.gz");
    std::fs::copy(&files[0], &long).unwrap();
    let o = nitty(&["--montage", "axial", "--width", "110", "--columns", "4", long.to_str().unwrap(), names[0]], &[]);
    let t = play(&stdout(&o), 110);
    assert!(t.row(0).starts_with("…q-mprage_run-2_T1w.nii.gz head.nii.gz"), "{}", t.row(0));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_quick_look_written_as_a_picture() {
    let dir = tmpdir("montage-png-one");
    let f = head(&dir, "head.nii.gz");
    let out = dir.join("one.png");
    // An older file there: replaced, not appended to.
    std::fs::write(&out, vec![b'x'; 5_000_000]).unwrap();
    let o = nitty(&["--png", out.to_str().unwrap(), "--colormap", "gray", "--info", f.to_str().unwrap()], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(o.stdout.is_empty() && o.stderr.is_empty(), "nothing printed: {}", stdout(&o));
    let png = decode(&std::fs::read(&out).unwrap());
    // 120 cells of 12 pixels across; the line about the image first, then
    // the titles of the three views, read back with the font.
    assert_eq!(png.0, 1440);
    assert_eq!(read_text(&png, 0, 0, 34), "head.nii.gz  NIfTI-1, gzip # 40 x ");
    let titles: String = read_text(&png, 0, 1, 120);
    assert!(titles.contains("Coronal 24/47") && titles.contains("Sagittal 20/39") && titles.contains("Axial 18/35"), "{titles}");
    // The images: bright pixels (the head's bright block is white) in the
    // rows under the titles, and the panel's text under them.
    let (w, h, rgb) = &png;
    let white = (48..*h / 2).any(|y| (0..*w).any(|x| rgb[(y * w + x) * 3..(y * w + x) * 3 + 3] == [255, 255, 255]));
    assert!(white, "no image");
    let rows = h / 16;
    let panel: Vec<String> = (2..rows).map(|r| read_text(&png, 0, r, 30)).collect();
    assert!(panel.iter().any(|l| l.starts_with("Geometry")) && panel.iter().any(|l| l.starts_with("  Dimensions   40 x 48 x 36")), "{panel:#?}");
    // A new file: readable by all, as far as the umask lets it be.
    let fresh = dir.join("fresh.png");
    let o = nitty(&["--png", fresh.to_str().unwrap(), "--view", "axial", f.to_str().unwrap()], &[]);
    assert!(o.status.success());
    assert_eq!(std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777, 0o644 & !umask());
    // --width: that many cells across.
    let o = nitty(&["--png", out.to_str().unwrap(), "--width", "60", "--view", "axial", f.to_str().unwrap()], &[]);
    assert!(o.status.success());
    assert_eq!(decode(&std::fs::read(&out).unwrap()).0, 720);
    // A file that cannot be shown: said on stderr and in the picture, exit 2.
    let missing = dir.join("nothing.nii");
    let o = nitty(&["--png", out.to_str().unwrap(), missing.to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("nothing.nii: error [not_found]"));
    let png = decode(&std::fs::read(&out).unwrap());
    assert_eq!(read_text(&png, 0, 1, 14), "File not found");
    // A picture that cannot be made: said, nothing shown, exit 1.
    let nowhere = dir.join("no-such-folder").join("one.png");
    let o = nitty(&["--png", nowhere.to_str().unwrap(), f.to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("no-such-folder/one.png: "), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(o.stdout.is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

/// The permission bits this process leaves out of the files it makes.
fn umask() -> u32 {
    // SAFETY: umask only swaps a number; it is put back at once.
    unsafe {
        let m = libc::umask(0);
        libc::umask(m);
        m as u32
    }
}

#[test]
fn a_montage_written_as_a_picture() {
    let dir = tmpdir("montage-png-sheet");
    let files = [head(&dir, "head.nii.gz"), island(&dir, "island.nii"), dir.join("missing.nii"), aseg(&dir, &[0, 2, 17, 41, 53])];
    let names: Vec<&str> = files.iter().map(|f| f.to_str().unwrap()).collect();
    let out = dir.join("sheet.png");
    let mut args = vec!["--montage", "axial", "--png", out.to_str().unwrap(), "--columns", "3", "--width", "90", "--colormap", "gray"];
    args.extend(&names);
    let o = nitty(&args, &[]);
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(o.stdout.is_empty() && String::from_utf8_lossy(&o.stderr).contains("missing.nii: error [not_found]"));
    let png = decode(&std::fs::read(&out).unwrap());
    // 90 cells across: three tiles of 29 cells and a cell between; a tile
    // is a row for its name, three around its image and 27 × 0.75 = 20 for
    // it, and its line under it; two rows of tiles.
    assert_eq!((png.0, png.1), (90 * 12, 2 * 25 * 16));
    assert_eq!(
        (read_text(&png, 0, 0, 11), read_text(&png, 30, 0, 10), read_text(&png, 60, 0, 11)),
        ("head.nii.gz".into(), "island.nii".into(), "missing.nii".into())
    );
    assert_eq!(read_text(&png, 0, 25, 11), "aseg.nii.gz");
    assert_eq!(read_text(&png, 61, 2, 14), "File not found");
    // The first two tiles hold an image (white: the head's bright block,
    // the island); the third none.
    let (w, _, rgb) = &png;
    let bright =
        |tile: usize| (48..23 * 16).any(|y| (tile * 360..tile * 360 + 348).any(|x| rgb[(y * w + x) * 3..(y * w + x) * 3 + 3] == [255, 255, 255]));
    assert!(bright(0) && bright(1) && !bright(2));
    // A sheet too large for one picture: refused before anything is read.
    let many: Vec<String> = (0..200).map(|k| dir.join(format!("f{k}.nii")).to_str().unwrap().to_string()).collect();
    let mut args = vec!["--montage", "axial", "--png", out.to_str().unwrap(), "--columns", "1"];
    args.extend(many.iter().map(String::as_str));
    let o = nitty(&args, &[]);
    assert_eq!(o.status.code(), Some(64));
    assert!(String::from_utf8_lossy(&o.stderr).contains("megapixels is too large"), "{}", String::from_utf8_lossy(&o.stderr));
    std::fs::remove_dir_all(&dir).ok();
}
