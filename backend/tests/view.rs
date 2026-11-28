//! The viewer helpers shared by the Sushi protocol and the terminal viewer
//! (`view`), called directly: start and label cursors, readouts, the list of
//! labels, cursors carried across display modes, single-slice images, the
//! time of a volume, loading on a helper thread and the slice cache.

mod common;

use std::sync::Arc;

use common::{gz, tmpdir, within, Nifti};
use gnome_nifti_preview::view::{self, LoadState, Loading, SliceCache};
use gnome_nifti_preview::volume::Volume;
use gnome_nifti_preview::voxel::VoxelValue;

/// Blocks of labels along x (8 voxels each), 2 mm isotropic voxels.
fn segmentation(dir: &std::path::Path, ids: &[i16]) -> std::path::PathBuf {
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

/// A ramp (value = x + 10 y + 100 z) on an affine rotated by 30° about z.
fn oblique(dir: &std::path::Path) -> std::path::PathBuf {
    let mut n = Nifti::new(&[10, 10, 6], 16);
    let (c, s) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
    n.srow = [[c, -s, 0.0, 0.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let mut data = Vec::new();
    for k in 0..6 {
        for j in 0..10 {
            for i in 0..10 {
                data.extend_from_slice(&((i + 10 * j + 100 * k) as f32).to_le_bytes());
            }
        }
    }
    let p = dir.join("oblique.nii");
    std::fs::write(&p, n.file(&data)).unwrap();
    p
}

/// A float image of `dims` voxels (`size` mm each along x, 1 mm along y and
/// z, rotated by `degrees` about z): faint noise everywhere, and 1000.5 in
/// the voxels `bright` says are.
fn bright(
    dir: &std::path::Path,
    name: &str,
    dims: [usize; 3],
    size: f64,
    degrees: f64,
    bright: impl Fn(usize, usize, usize) -> bool,
) -> std::path::PathBuf {
    let mut n = Nifti::new(&dims.map(|d| d as i64), 16);
    let (c, s) = (degrees.to_radians().cos(), degrees.to_radians().sin());
    n.pixdim[1] = size;
    n.srow = [[c * size, -s, 0.0, 0.0], [s * size, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let mut data = Vec::new();
    for k in 0..dims[2] {
        for j in 0..dims[1] {
            for i in 0..dims[0] {
                let v = if bright(i, j, k) { 1000.5 } else { ((i + 3 * j + 5 * k) % 7) as f32 * 0.37 };
                data.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    let p = dir.join(name);
    std::fs::write(&p, n.file(&data)).unwrap();
    p
}

/// The box of the signal on the grid of the views.
fn signal(vol: &mut Volume, mode: &str) -> Option<[std::ops::Range<usize>; 3]> {
    let grid = vol.plans(mode).unwrap()[0].grid.clone();
    view::signal_box(vol, &grid).unwrap()
}

/// The box of the signal: what is bright, with 3 mm of room (2 voxels at
/// least), a few bright voxels far out left aside; the labels of a
/// segmentation, all of them; nothing for an image without signal.
#[test]
fn the_signal_has_a_box() {
    let dir = tmpdir("view-signal");
    let open = |f: &std::path::Path| Volume::open(f).unwrap();
    let block = |i: usize, j: usize, k: usize| (20..40).contains(&i) && (10..30).contains(&j) && (15..25).contains(&k);
    // Four bright voxels in the corners: a thousandth of the 4000 of the block.
    let stray = |i: usize, j: usize, k: usize| matches!((i, j, k), (0, 0, 0) | (59, 49, 39) | (59, 0, 39) | (0, 49, 0));
    let f = bright(&dir, "block.nii", [60, 50, 40], 1.0, 0.0, |i, j, k| block(i, j, k) || stray(i, j, k));
    let mut vol = open(&f);
    assert!(!vol.plans("neurological").unwrap()[0].grid.resampled);
    // The same in every mode: the grid of the views is that of the voxels.
    for mode in ["neurological", "radiological", "stored"] {
        assert_eq!(signal(&mut vol, mode), Some([17..43, 7..33, 12..28]), "{mode}");
    }
    // A large image is not read whole: here one voxel in five along each
    // axis (a thousand of its 120 000 voxels). The box still holds the
    // signal with its room, and is at most four voxels larger on each side.
    let mut vol = open(&bright(&dir, "clean.nii", [60, 50, 40], 1.0, 0.0, block));
    let grid = vol.plans("stored").unwrap()[0].grid.clone();
    let coarse = view::signal_box_reading(&mut vol, &grid, 1000).unwrap().unwrap();
    for (found, exact) in coarse.iter().zip([17..43, 7..33, 12..28]) {
        assert!(found.start <= exact.start && found.start + 4 >= exact.start, "{coarse:?}");
        assert!(found.end >= exact.end && found.end <= exact.end + 4, "{coarse:?}");
    }
    assert_eq!(view::signal_box_reading(&mut vol, &grid, 120_000).unwrap(), Some([17..43, 7..33, 12..28]), "within the budget: every voxel");
    // More strays than a thousandth of the signal (nine, in a line along
    // z): they are signal too, but for the four furthest out along each axis.
    let f = bright(&dir, "strays.nii", [60, 50, 40], 1.0, 0.0, |i, j, k| block(i, j, k) || (i == 2 && j == 3 && k < 9));
    assert_eq!(signal(&mut open(&f), "stored"), Some([0..43, 0..33, 1..28]));
    // Voxels of 0.5 mm along x: 6 voxels for 3 mm. Voxels of 4 mm: 2 voxels.
    let f = bright(&dir, "fine.nii", [60, 50, 40], 0.5, 0.0, block);
    assert_eq!(signal(&mut open(&f), "stored"), Some([14..46, 7..33, 12..28]));
    let f = bright(&dir, "thick.nii", [60, 50, 40], 4.0, 0.0, block);
    assert_eq!(signal(&mut open(&f), "stored"), Some([18..42, 7..33, 12..28]));
    // The room stops at the edges of the image.
    let f = bright(&dir, "edge.nii", [60, 50, 40], 1.0, 0.0, |i, j, k| i < 10 && j >= 40 && (15..25).contains(&k));
    assert_eq!(signal(&mut open(&f), "stored"), Some([0..13, 37..50, 12..28]));
    // Too few bright voxels to count (under the half percent the automatic
    // window leaves out): the window is that of the noise, which is then
    // the signal, everywhere.
    let f = bright(&dir, "speck.nii", [60, 50, 40], 1.0, 0.0, |i, j, k| i < 5 && j > 47 && k == 20);
    assert_eq!(signal(&mut open(&f), "stored"), Some([0..60, 0..50, 0..40]));

    // A segmentation: its labels exactly (2 mm voxels: 2 voxels of room),
    // down to a single voxel far from the others.
    assert_eq!(signal(&mut open(&segmentation(&dir, &[0, 0, 2, 17, 0, 0])), "stored"), Some([14..34, 0..6, 0..5]));
    let mut n = Nifti::new(&[30, 30, 30], 4);
    let mut labels = vec![0i16; 27000];
    labels[5 + 30 * (6 + 30 * 7)] = 4;
    for k in 20..24 {
        for j in 20..24 {
            for i in 20..24 {
                labels[i + 30 * (j + 30 * k)] = 9;
            }
        }
    }
    n.intent = 1002;
    let f = dir.join("sparse.nii");
    std::fs::write(&f, n.file(&labels.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())).unwrap();
    assert_eq!(signal(&mut open(&f), "stored"), Some([2..27, 3..27, 4..27]));

    // No signal: one value everywhere, or no label.
    for (name, datatype, value) in [("zeros.nii", 16, 0f32), ("flat.nii", 16, 7.5)] {
        let f = dir.join(name);
        std::fs::write(&f, Nifti::new(&[8, 8, 8], datatype).file(&(0..512).flat_map(|_| value.to_le_bytes()).collect::<Vec<u8>>())).unwrap();
        assert_eq!(signal(&mut open(&f), "stored"), None, "{name}");
    }
    let mut n = Nifti::new(&[8, 8, 8], 4);
    n.intent = 1002;
    let f = dir.join("unlabelled.nii");
    std::fs::write(&f, n.file(&[0u8; 1024])).unwrap();
    assert_eq!(signal(&mut open(&f), "stored"), None);

    // The volume shown: the block is elsewhere in the second volume.
    let mut n = Nifti::new(&[20, 20, 20, 2], 16);
    n.pixdim[4] = 2.0;
    let mut data = Vec::new();
    for t in 0..2 {
        for v in 0..8000usize {
            let (i, j, k) = (v % 20, v / 20 % 20, v / 400);
            let lit = if t == 0 { i < 6 && j < 6 && k < 6 } else { i >= 14 && j >= 14 && k >= 14 };
            data.extend_from_slice(&(if lit { 500.25f32 } else { (v % 5) as f32 * 0.21 }).to_le_bytes());
        }
    }
    let f = dir.join("two.nii");
    std::fs::write(&f, n.file(&data)).unwrap();
    let mut vol = open(&f);
    assert_eq!(signal(&mut vol, "stored"), Some([0..9, 0..9, 0..9]));
    assert!(vol.set_volume(1).unwrap().0);
    assert_eq!(signal(&mut vol, "stored"), Some([11..20, 11..20, 11..20]));
}

/// An oblique image is shown on a grid along the anatomical axes, larger
/// than it and empty in its corners. The box of the signal is found on that
/// grid: it holds every grid point that shows signal, with the room and no
/// more, whether the signal is a part of the image or all of it (the empty
/// corners of the grid are then what is left out).
#[test]
fn the_signal_box_of_an_oblique_image() {
    let dir = tmpdir("view-signal-oblique");
    // The grid points that show a voxel `lit` says is: their box on the grid.
    let hull = |vol: &Volume, lit: &dyn Fn(usize, usize, usize) -> bool| {
        let grid = vol.plans("neurological").unwrap()[0].grid.clone();
        assert!(grid.resampled);
        let (mut lo, mut hi) = ([usize::MAX; 3], [0usize; 3]);
        for z in 0..grid.shape[2] {
            for y in 0..grid.shape[1] {
                for x in 0..grid.shape[0] {
                    if grid.voxel_at([x, y, z]).is_some_and(|[i, j, k]| lit(i, j, k)) {
                        for (a, g) in [x, y, z].into_iter().enumerate() {
                            lo[a] = lo[a].min(g);
                            hi[a] = hi[a].max(g);
                        }
                    }
                }
            }
        }
        (lo, hi, grid.shape)
    };
    let check = |f: &std::path::Path, lit: &dyn Fn(usize, usize, usize) -> bool| {
        let mut vol = Volume::open(f).unwrap();
        let (lo, hi, shape) = hull(&vol, lit);
        let found = signal(&mut vol, "neurological").expect("a box");
        for a in 0..3 {
            // 3 mm of room in a grid of 1 mm (a step more or less: a voxel is
            // counted where its centre is, and shown a little further).
            let (before, after) = (lo[a] as i64 - found[a].start as i64, found[a].end as i64 - 1 - hi[a] as i64);
            let at_edge = (found[a].start == 0, found[a].end == shape[a]);
            assert!((2..=4).contains(&before) || (at_edge.0 && before >= 0), "axis {a}: {found:?} around {lo:?}..{hi:?}");
            assert!((2..=4).contains(&after) || (at_edge.1 && after >= 0), "axis {a}: {found:?} around {lo:?}..{hi:?}");
        }
        (found, shape)
    };
    // A block in the middle of the image.
    let block = |i: usize, j: usize, k: usize| (22..38).contains(&i) && (24..36).contains(&j) && (6..14).contains(&k);
    let f = bright(&dir, "oblique.nii", [60, 60, 20], 1.0, 30.0, block);
    let (found, shape) = check(&f, &block);
    assert!(shape[0] > 70 && found[0].len() < shape[0] / 2 && found[1].len() < shape[1] / 2, "{found:?} in {shape:?}");
    // On the stored grid: the voxels themselves.
    assert_eq!(signal(&mut Volume::open(&f).unwrap(), "stored"), Some([19..41, 21..39, 3..17]));
    // One voxel in three read along each axis: every grid point that shows
    // the block is still in the box, which is no more than 3 mm of room and
    // 2 voxels skipped (and a step) larger on each side.
    let mut vol = Volume::open(&f).unwrap();
    let (lo, hi, _) = hull(&vol, &block);
    let grid = vol.plans("neurological").unwrap()[0].grid.clone();
    let coarse = view::signal_box_reading(&mut vol, &grid, 5000).unwrap().unwrap();
    for a in 0..3 {
        assert!(coarse[a].start <= lo[a] && coarse[a].end > hi[a], "axis {a}: {coarse:?} around {lo:?}..{hi:?}");
        assert!(coarse[a].start + 6 >= lo[a] && coarse[a].end <= hi[a] + 7, "axis {a}: {coarse:?} around {lo:?}..{hi:?}");
    }
    // A disc that fills the image from side to side, as a head does: the
    // box leaves the empty corners of the grid out.
    let disc = |i: usize, j: usize, _k: usize| (i as f64 - 29.5).powi(2) + (j as f64 - 29.5).powi(2) < 29.0 * 29.0;
    let f = bright(&dir, "disc.nii", [60, 60, 20], 1.0, 30.0, disc);
    let (found, shape) = check(&f, &disc);
    assert!(shape[0] >= 80 && found[0].len() <= 66 && found[1].len() <= 66, "{found:?} in {shape:?}");
    // Labels on an oblique grid: the same, exactly their voxels.
    let mut n = Nifti::new(&[40, 40, 10], 4);
    let (c, s) = (30f64.to_radians().cos(), 30f64.to_radians().sin());
    n.srow = [[c, -s, 0.0, 0.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    n.intent = 1002;
    let labelled = |i: usize, j: usize, k: usize| (10..20).contains(&i) && (12..18).contains(&j) && (3..7).contains(&k);
    let data: Vec<u8> = (0..16000usize).flat_map(|v| (if labelled(v % 40, v / 40 % 40, v / 1600) { 17i16 } else { 0 }).to_le_bytes()).collect();
    let f = dir.join("oblique-labels.nii");
    std::fs::write(&f, n.file(&data)).unwrap();
    check(&f, &labelled);
}

#[test]
fn readout_names_the_structure_and_its_volume() {
    let dir = tmpdir("view-readout");
    let mut vol = Volume::open(&segmentation(&dir, &[0, 2, 17, 41, 53])).unwrap();
    let grid = vol.plans("stored").unwrap()[0].grid.clone();
    let r = view::readout(&mut vol, &grid, [8 * 2 + 3, 2, 2]).unwrap();
    assert_eq!(r.value, Some(VoxelValue::Integer(17)));
    assert!(r.categorical);
    assert_eq!(r.voxel, Some([19, 2, 2]));
    assert_eq!(r.world_mm, [38.0, 4.0, 4.0]);
    let label = r.label.expect("a label");
    assert_eq!(label.name.as_deref(), Some("Left-Hippocampus"));
    assert_eq!(label.voxels, 8 * 6 * 5);
    assert_eq!(label.volume_mm3, Some(8.0 * 240.0));
    // The background has no structure; outside the grid is refused.
    let r = view::readout(&mut vol, &grid, [1, 1, 1]).unwrap();
    assert_eq!((r.value, r.label), (Some(VoxelValue::Integer(0)), None));
    // Outside the grid: the protocol's error, word for word.
    for ijk in [[40, 0, 0], [-1, 0, 0]] {
        let e = view::readout(&mut vol, &grid, ijk).unwrap_err();
        assert_eq!(e.code, "bad_request");
        assert_eq!(e.message, format!("Voxel {ijk:?} outside image [40, 6, 5]"));
        assert_eq!(view::voxel_under(&grid, ijk).unwrap_err().message, e.message);
    }

    let list = view::label_rows(&mut vol).unwrap();
    assert_eq!((list.complete, list.scheme), (true, "freesurfer"));
    let names: Vec<_> = list.rows.iter().map(|r| r.name.as_deref().unwrap_or("")).collect();
    assert_eq!(names, ["Left-Cerebral-White-Matter", "Left-Hippocampus", "Right-Cerebral-White-Matter", "Right-Hippocampus"]);
    assert_eq!(list.rows[1].rgb, [220, 216, 20]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn intensity_images_have_no_labels_and_resampled_corners_no_voxel() {
    let dir = tmpdir("view-oblique");
    let mut vol = Volume::open(&oblique(&dir)).unwrap();
    assert_eq!(view::label_rows(&mut vol).unwrap(), view::LabelList { rows: Vec::new(), complete: true, scheme: "" });
    let plans = vol.plans("neurological").unwrap();
    let grid = plans[0].grid.clone();
    assert!(grid.resampled);
    // A corner of the world-aligned grid lies outside the rotated image.
    let r = view::readout(&mut vol, &grid, [0, 0, 0]).unwrap();
    assert_eq!((r.voxel, r.value, r.label), (None, None, None));
    // The centre of the grid is a voxel of the image, with its value.
    let c = grid.center().map(|x| x as i64);
    let r = view::readout(&mut vol, &grid, c).unwrap();
    let v = r.voxel.expect("inside");
    assert_eq!(r.value, Some(VoxelValue::Float((v[0] + 10 * v[1] + 100 * v[2]) as f64)));
    assert!(!r.categorical);
    // The nearest voxel to the grid point's own voxel coordinates.
    let vc = grid.to_voxel(grid.center());
    assert_eq!(v, vc.map(|x| x.round() as usize));

    // Carried to the stored grid and back, the cursor stays at the same place.
    let stored = vol.plans("stored").unwrap()[0].grid.clone();
    let on_stored = view::carry_cursor(&grid, &stored, c);
    assert_eq!(Some(on_stored), grid.voxel_at(grid.center()));
    let back = view::carry_cursor(&stored, &grid, on_stored.map(|x| x as i64));
    assert!((0..3).all(|a| back[a].abs_diff(grid.center()[a]) <= 1), "{back:?} vs {:?}", grid.center());
    // Same kind of grid: unchanged, clamped to the grid.
    assert_eq!(view::carry_cursor(&stored, &stored, [3, 4, 5]), [3, 4, 5]);
    assert_eq!(view::carry_cursor(&stored, &stored, [-7, 99, 2]), [0, 9, 2]);
    assert_eq!(view::start_cursor(&vol, &stored), [5, 5, 3]);
    assert_eq!(view::label_cursor(&mut vol, &stored).unwrap(), None);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn single_slices_and_volume_times() {
    let dir = tmpdir("view-single");
    let p = dir.join("flat.nii");
    std::fs::write(&p, Nifti::new(&[7, 5, 1], 2).file(&[9u8; 35])).unwrap();
    let vol = Volume::open(&p).unwrap();
    assert_eq!(view::single_view(&vol, &vol.plans("neurological").unwrap()), Some("axial"));
    let p = dir.join("cube.nii");
    std::fs::write(&p, Nifti::new(&[3, 3, 3], 2).file(&[1u8; 27])).unwrap();
    let vol = Volume::open(&p).unwrap();
    assert_eq!(view::single_view(&vol, &vol.plans("neurological").unwrap()), None);

    let mut n = Nifti::new(&[2, 2, 2, 4], 2);
    n.pixdim[4] = 2.5;
    let p = dir.join("bold.nii");
    std::fs::write(&p, n.file(&[0u8; 32])).unwrap();
    let vol = Volume::open(&p).unwrap();
    assert_eq!(view::volume_time(&vol.header, 3), Some(7.5));
    assert_eq!(view::volume_time(&Volume::open(&dir.join("cube.nii")).unwrap().header, 3), None);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn sparse_labels_and_loading_on_a_helper_thread() {
    let dir = tmpdir("view-load");
    let mut data = vec![0u8; 40 * 40 * 40];
    for k in 4..7 {
        for j in 30..33 {
            for i in 5..8 {
                data[i + 40 * (j + 40 * k)] = 1 + (i % 2) as u8;
            }
        }
    }
    let p = dir.join("sparse.nii.gz");
    std::fs::write(&p, gz(&Nifti::new(&[40, 40, 40], 2).file(&data))).unwrap();
    let vol = Box::new(Volume::open(&p).unwrap());
    let job = Loading::start(vol).unwrap_or_else(|_| panic!("no thread"));
    let mut vol = within(30, "loading", move || loop {
        match job.poll() {
            LoadState::Done(v, result) => {
                result.unwrap();
                break v;
            }
            LoadState::Running => std::thread::sleep(std::time::Duration::from_millis(2)),
            LoadState::Lost => panic!("load thread lost"),
        }
    });
    assert!(vol.data_loaded() && vol.stats_if_loaded().is_some());
    let grid = vol.plans("stored").unwrap()[0].grid.clone();
    assert_eq!(view::label_cursor(&mut vol, &grid).unwrap(), Some([6, 31, 5]));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn slice_cache_keeps_the_most_recent_within_its_budget() {
    let slice = |n: usize| (Arc::new(vec![0u8; n]), 1, 1);
    let mut c = SliceCache::new(3 * (1000 + 256));
    for i in 0..3 {
        c.put(("stored", "gray", "axial", i, 0, None), slice(1000));
    }
    assert_eq!(c.len(), 3);
    assert!(c.get(&("stored", "gray", "axial", 0, 0, None)).is_some()); // now the most recent
    c.put(("stored", "gray", "axial", 3, 0, None), slice(1000));
    assert_eq!(c.len(), 3);
    assert!(c.get(&("stored", "gray", "axial", 1, 0, None)).is_none(), "the least recent went first");
    assert!(c.get(&("stored", "gray", "axial", 0, 0, None)).is_some());
    c.put(("stored", "gray", "axial", 9, 0, None), slice(10_000)); // larger than the budget
    assert!(c.get(&("stored", "gray", "axial", 9, 0, None)).is_none());
    c.clear();
    assert!(c.is_empty());
}

#[test]
fn rgb_readouts_series_errors_and_volume_times() {
    let dir = tmpdir("view-misc");
    // RGB24: the colour of the voxel, not a label.
    let n = Nifti::new(&[2, 2, 1], 128);
    let rgb: Vec<u8> = (0..12).map(|i| (i * 20) as u8).collect();
    let p = dir.join("rgb.nii");
    std::fs::write(&p, n.file(&rgb)).unwrap();
    let mut vol = Volume::open(&p).unwrap();
    let grid = vol.plans("stored").unwrap()[0].grid.clone();
    let r = view::readout(&mut vol, &grid, [1, 1, 0]).unwrap();
    assert_eq!((r.rgb, r.categorical, r.label), (Some([180, 200, 220]), false, None));
    // Series of an image that is not DICOM, and before the catalog is read.
    let e = view::series_catalog(&mut vol).unwrap_err();
    assert_eq!((e.code, e.message.as_str()), ("bad_request", "Not a DICOM image"));
    assert_eq!(view::open_series(&vol, "1.2").err().unwrap().message, "Not a DICOM image");
    // A repetition time that is not a time.
    for tr in [0.0, -2.0, f64::NAN] {
        let mut n = Nifti::new(&[2, 2, 2, 3], 2);
        n.pixdim[4] = tr;
        let p = dir.join("tr.nii");
        std::fs::write(&p, n.file(&[0u8; 24])).unwrap();
        assert_eq!(view::volume_time(&Volume::open(&p).unwrap().header, 2), None, "TR {tr}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn loading_reports_its_progress() {
    let dir = tmpdir("view-progress");
    let p = dir.join("big.nii.gz");
    std::fs::write(&p, gz(&Nifti::new(&[64, 64, 64], 4).file(&vec![1u8; 64 * 64 * 64 * 2]))).unwrap();
    let job = Loading::start(Box::new(Volume::open(&p).unwrap())).unwrap_or_else(|_| panic!("no thread"));
    assert!(!job.cancelled());
    assert!(job.rate().is_none(), "no rate in the first 0.2 s");
    let done = within(30, "loading", move || loop {
        assert!((0.0..=1.0).contains(&job.fraction()));
        match job.poll() {
            LoadState::Done(v, r) => break (v, r),
            LoadState::Running => std::thread::sleep(std::time::Duration::from_millis(2)),
            LoadState::Lost => panic!("load thread lost"),
        }
    });
    done.1.unwrap();
    assert!(done.0.data_loaded());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn slice_cache_replaces_and_refuses_without_losing_others() {
    let slice = |n: usize| (Arc::new(vec![0u8; n]), 1, 1);
    let key = |i| ("stored", "gray", "axial", i, 0, None);
    let mut c = SliceCache::new(3 * (1000 + 256));
    c.put(key(0), slice(1000));
    c.put(key(1), slice(1000));
    // The same key again: replaced, its old size given back.
    c.put(key(0), slice(500));
    c.put(key(2), slice(400));
    assert_eq!(c.len(), 3, "756 + 1256 + 656 bytes fit");
    assert_eq!(c.get(&key(0)).unwrap().0.len(), 500);
    // Larger than the budget: refused, the others stay.
    c.put(key(9), slice(5000));
    assert_eq!(c.len(), 3);
    // One more slice: only the least recent (1) goes, had key 0 been
    // counted twice, two would have gone.
    c.put(key(3), slice(1000));
    assert!(c.get(&key(1)).is_none());
    assert!(c.get(&key(0)).is_some() && c.get(&key(2)).is_some() && c.get(&key(3)).is_some());
}
