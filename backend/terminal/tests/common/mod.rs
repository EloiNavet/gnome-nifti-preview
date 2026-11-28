//! Helpers of nitty's tests: the backend's fixture builders, a strict
//! terminal (`vt`), synthetic images and a way to run the binary.

#![allow(dead_code)]

#[path = "../../../tests/common/mod.rs"]
pub mod backend;
pub mod pty;
pub mod vt;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[allow(unused_imports)] // each test file uses some
pub use backend::{gz, tmpdir, within, Nifti};

pub const BIN: &str = env!("CARGO_BIN_EXE_nitty");

/// nitty with a known, minimal environment (a truecolor xterm, no tmux).
pub fn nitty(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut c = Command::new(BIN);
    c.args(args).env_clear().env("PATH", std::env::var_os("PATH").unwrap_or_default()).env("TERM", "xterm-256color").env("COLORTERM", "truecolor");
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().expect("nitty runs")
}

pub fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).expect("UTF-8 output")
}

/// The cells of the image of the view titled `title` (its first column and
/// row, its width and height), found from the orientation letters around
/// it: the views are drawn on one black ground, which the black of an image
/// cannot be told from.
pub fn image_rect(t: &vt::Term, title: &str) -> (usize, usize, usize, usize) {
    let (x0, ty) = t.find(title).unwrap_or_else(|| panic!("no {title} in\n{}", t.text()));
    let rows = t.cells.len();
    let letter = |x: usize, y: usize| "LRAPSI".contains(t.cell(x, y).ch);
    let lost = |what: &str| -> ! { panic!("no letter {what} the image of {title} in\n{}", t.text()) };
    // The title starts over the image's first column; the letters are in the
    // middle of each side.
    let mid = (ty + 1..rows).find(|&y| letter(x0 - 1, y)).unwrap_or_else(|| lost("left of"));
    let w = (x0..t.w).position(|x| letter(x, mid)).unwrap_or_else(|| lost("right of"));
    let above = (ty + 1..mid + 1).rev().find(|&y| letter(x0 + w / 2, y)).unwrap_or_else(|| lost("above"));
    let below = (mid..rows).find(|&y| letter(x0 + w / 2, y)).unwrap_or_else(|| lost("below"));
    (x0, above + 1, w, below - above - 1)
}

/// A head of 40 × 48 × 36 voxels of 1 mm, stored RAS: an ellipsoid of 100
/// with a bright block (400) in the right hemisphere and a bright nose
/// (300) at the front, so that left/right and front/back can be told.
pub fn head(dir: &Path, name: &str) -> PathBuf {
    let (nx, ny, nz) = (40usize, 48usize, 36usize);
    let mut n = Nifti::new(&[nx as i64, ny as i64, nz as i64], 4);
    n.srow = [[1.0, 0.0, 0.0, -20.0], [0.0, 1.0, 0.0, -24.0], [0.0, 0.0, 1.0, -18.0]];
    let mut data = Vec::new();
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let (x, y, z) = ((i as f64 - 19.5) / 17.0, (j as f64 - 23.5) / 21.0, (k as f64 - 17.5) / 15.0);
                let mut v: i16 = if x * x + y * y + z * z < 1.0 { 100 } else { 0 };
                if (28..34).contains(&i) && (18..30).contains(&j) && (12..24).contains(&k) {
                    v = 400;
                }
                if (17..23).contains(&i) && (43..47).contains(&j) && (15..21).contains(&k) {
                    v = 300;
                }
                data.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    let p = dir.join(name);
    std::fs::write(&p, gz(&n.file(&data))).unwrap();
    p
}

/// A small object in a large field of view: 60 × 60 × 40 voxels of 1 mm,
/// stored RAS, faint noise everywhere and a block of 500 in voxels 20 to 39
/// along x, 24 to 35 along y, 14 to 25 along z. With 3 mm of room, the box
/// of its signal is voxels 17 to 42, 21 to 38 and 11 to 28.
pub fn island(dir: &Path, name: &str) -> PathBuf {
    let n = Nifti::new(&[60, 60, 40], 16);
    let mut data = Vec::new();
    for k in 0..40usize {
        for j in 0..60usize {
            for i in 0..60usize {
                let inside = (20..40).contains(&i) && (24..36).contains(&j) && (14..26).contains(&k);
                let v: f32 = if inside { 500.25 } else { ((i + 3 * j + 5 * k) % 7) as f32 * 0.37 };
                data.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    let p = dir.join(name);
    std::fs::write(&p, n.file(&data)).unwrap();
    p
}

/// A segmentation of `head` on a grid of its own (voxels of 2 mm, its
/// corner where the head's is): the hippocampi (17, 53) as two blocks,
/// 17 over the head's voxels 8 to 15 along x, 53 over 24 to 31, both over
/// 20 to 27 along y and 14 to 21 along z.
pub fn head_labels(dir: &Path, name: &str) -> PathBuf {
    let mut n = Nifti::new(&[20, 24, 18], 4);
    n.pixdim[1..4].copy_from_slice(&[2.0, 2.0, 2.0]);
    // (The centre of its first voxel is half a voxel of 1 mm further in.)
    n.srow = [[2.0, 0.0, 0.0, -19.5], [0.0, 2.0, 0.0, -23.5], [0.0, 0.0, 2.0, -17.5]];
    let mut data = Vec::new();
    for k in 0..18usize {
        for j in 0..24usize {
            for i in 0..20usize {
                let inside = (10..14).contains(&j) && (7..11).contains(&k);
                let v: i16 = match i {
                    4..=7 if inside => 17,
                    12..=15 if inside => 53,
                    _ => 0,
                };
                data.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    let p = dir.join(name);
    std::fs::write(&p, gz(&n.file(&data))).unwrap();
    p
}

/// A FreeSurfer-like segmentation: blocks of labels along x (8 voxels
/// each), 2 mm voxels.
pub fn aseg(dir: &Path, ids: &[i16]) -> PathBuf {
    let mut n = Nifti::new(&[8 * ids.len() as i64, 6, 5], 4);
    n.pixdim[1..4].copy_from_slice(&[2.0, 2.0, 2.0]);
    n.srow = [[2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0]];
    let mut data = Vec::new();
    for _ in 0..5 * 6 {
        for &id in ids {
            for _ in 0..8 {
                data.extend_from_slice(&id.to_le_bytes());
            }
        }
    }
    let p = dir.join("aseg.nii.gz");
    std::fs::write(&p, gz(&n.file(&data))).unwrap();
    p
}

/// One slice of a DICOM series (explicit VR little endian): 4 × 3 pixels of
/// 100·k + i, at 2·k mm along z, series number 1 when `series` ends with 1,
/// else 2 (as `dicomSlice` of the GJS tests).
pub fn dicom_slice(series: &str, k: usize, description: &str) -> Vec<u8> {
    fn el(out: &mut Vec<u8>, g: u16, e: u16, vr: &str, value: &[u8]) {
        let mut value = value.to_vec();
        if value.len() % 2 == 1 {
            value.push(if vr == "UI" { 0 } else { b' ' });
        }
        out.extend_from_slice(&g.to_le_bytes());
        out.extend_from_slice(&e.to_le_bytes());
        out.extend_from_slice(vr.as_bytes());
        if ["OB", "OW", "SQ", "UN"].contains(&vr) {
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(&(value.len() as u32).to_le_bytes());
        } else {
            out.extend_from_slice(&(value.len() as u16).to_le_bytes());
        }
        out.extend_from_slice(&value);
    }
    let mut meta = Vec::new();
    el(&mut meta, 2, 0x10, "UI", b"1.2.840.10008.1.2.1");
    let mut out = vec![0u8; 128];
    out.extend_from_slice(b"DICM");
    el(&mut out, 2, 0, "UL", &(meta.len() as u32).to_le_bytes());
    out.extend_from_slice(&meta);
    let s = |out: &mut Vec<u8>, g, e, vr, t: &str| el(out, g, e, vr, t.as_bytes());
    s(&mut out, 8, 0x18, "UI", &format!("{series}.{k}"));
    s(&mut out, 8, 0x60, "CS", "MR");
    s(&mut out, 8, 0x103E, "LO", description);
    s(&mut out, 0x20, 0x0E, "UI", series);
    s(&mut out, 0x20, 0x11, "IS", if series.ends_with('1') { "1" } else { "2" });
    s(&mut out, 0x20, 0x32, "DS", &format!("0\\0\\{}", 2 * k));
    s(&mut out, 0x20, 0x37, "DS", "1\\0\\0\\0\\1\\0");
    for (e, v) in [(0x02, 1u16), (0x10, 3), (0x11, 4)] {
        el(&mut out, 0x28, e, "US", &v.to_le_bytes());
    }
    s(&mut out, 0x28, 0x04, "CS", "MONOCHROME2");
    s(&mut out, 0x28, 0x30, "DS", "1\\1");
    for (e, v) in [(0x100, 16u16), (0x101, 16), (0x102, 15), (0x103, 1)] {
        el(&mut out, 0x28, e, "US", &v.to_le_bytes());
    }
    let px: Vec<u8> = (0..12u16).flat_map(|i| (100 * k as u16 + i).to_le_bytes()).collect();
    el(&mut out, 0x7FE0, 0x10, "OW", &px);
    out
}
