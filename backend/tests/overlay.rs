//! A second image over another (`overlay`): placed by world coordinates,
//! whatever the two grids; labels at their nearest voxel and in their
//! colours, intensities between voxels and in a palette.

mod common;

use common::{tmpdir, Nifti};
use gnome_nifti_preview::orientation::ViewPlan;
use gnome_nifti_preview::overlay::{Layer, Overlay, MASK};
use gnome_nifti_preview::volume::Volume;
use gnome_nifti_preview::voxel::VoxelValue;

/// A NIfTI file of `dims` voxels of `size` mm whose voxel (0, 0, 0) is at
/// `origin` (mm), holding `value(i, j, k)` as `datatype` (2: bytes, 4:
/// 16-bit integers, 16: 32-bit floats).
fn image(
    dir: &std::path::Path,
    name: &str,
    datatype: i16,
    dims: [usize; 3],
    size: f64,
    origin: [f64; 3],
    value: impl Fn(usize, usize, usize) -> f32,
) -> Nifti {
    let bytes = |v: f32| match datatype {
        2 => vec![v as u8],
        4 => (v as i16).to_le_bytes().to_vec(),
        _ => v.to_le_bytes().to_vec(),
    };
    let mut n = Nifti::new(&dims.map(|d| d as i64), datatype);
    n.pixdim[1..4].copy_from_slice(&[size; 3]);
    n.srow = [[size, 0.0, 0.0, origin[0]], [0.0, size, 0.0, origin[1]], [0.0, 0.0, size, origin[2]]];
    let mut data = Vec::new();
    for k in 0..dims[2] {
        for j in 0..dims[1] {
            for i in 0..dims[0] {
                data.extend(bytes(value(i, j, k)));
            }
        }
    }
    std::fs::write(dir.join(name), n.file(&data)).unwrap();
    n
}

/// The base: 20 × 20 × 10 voxels of 1 mm from the origin, a ramp.
fn base(dir: &std::path::Path) -> Volume {
    image(dir, "base.nii", 16, [20, 20, 10], 1.0, [0.0; 3], |i, j, k| (i + j + k) as f32);
    let mut v = Volume::open(&dir.join("base.nii")).unwrap();
    v.ensure_data().unwrap();
    v
}

/// Where the overlay shows in the layer of slice `index` of `plan`: the two
/// coordinates of the base's grid that the view spans (i and j for an axial
/// view, i and k for a coronal one), sorted, and the colours there.
fn shown(layer: &Layer, plan: &ViewPlan, index: usize) -> Vec<((usize, usize), [u8; 3])> {
    let mut at: Vec<((usize, usize), [u8; 3])> = (0..layer.shown.len())
        .filter(|&p| layer.shown[p])
        .map(|p| {
            let g = plan.grid_point(index, p % plan.width, p / plan.width);
            ((g[plan.h_axis], g[plan.v_axis]), [layer.rgb[3 * p], layer.rgb[3 * p + 1], layer.rgb[3 * p + 2]])
        })
        .collect();
    at.sort_by_key(|((h, v), _)| (*v, *h));
    at
}

#[test]
fn labels_are_placed_by_world_coordinates() {
    let dir = tmpdir("overlay-labels");
    let base = base(&dir);
    let axial = base.plans("stored").unwrap().into_iter().find(|p| p.view == "axial").unwrap();
    assert_eq!((axial.width, axial.height, axial.n_slices), (20, 20, 10));
    // A segmentation on another grid: voxels of 2 mm, its corner 3 mm along
    // x and 5 mm along y from the base's (and 1 mm under it). Label 17 in
    // its voxels (1..3, 2..4, 1..3), label 2 in voxel (4, 0, 1).
    let n = image(&dir, "seg.nii", 4, [6, 6, 4], 2.0, [3.0, 5.0, -1.0], |i, j, k| {
        if (1..3).contains(&i) && (2..4).contains(&j) && (1..3).contains(&k) {
            17.0
        } else if (i, j, k) == (4, 0, 1) {
            2.0
        } else {
            0.0
        }
    });
    assert_eq!(n.dims, [6, 6, 4]);
    let mut seg = Volume::open(&dir.join("seg.nii")).unwrap();
    seg.set_label_colors("freesurfer", None);
    let mut over = Overlay::new(seg).unwrap();
    assert!(over.is_labels());
    let mut layer = Layer::default();
    // Slice z = 2 mm of the base: voxel k = 1.5 of the overlay, its k = 2
    // (the nearest; ties go up). Label 17 covers its voxels 1 and 2 along x:
    // from 3 + 2 × 0.5 = 4 mm to 3 + 2 × 2.5 = 8 mm, the base's i = 4 to 7
    // (the centre of i = 4 is at 4 mm, on the edge: inside); along y from
    // 5 + 2 × 1.5 = 8 mm to 12 mm: j = 8 to 11.
    over.layer(&axial, 2, 1.0, &mut layer).unwrap();
    let at = shown(&layer, &axial, 2);
    let block: Vec<(usize, usize)> = (8..12).flat_map(|j| (4..8).map(move |i| (i, j))).collect();
    // Label 2 in its voxel (4, 0, 1): x from 10 to 12 mm, y from 4 to 6 mm, z from 0 to 2 mm.
    let left_hippocampus = [220, 216, 20];
    let white_matter = [245, 245, 245];
    let seventeen: Vec<(usize, usize)> = at.iter().filter(|(_, c)| *c == left_hippocampus).map(|(p, _)| *p).collect();
    assert_eq!(seventeen, block, "label 17 in its FreeSurfer colour");
    assert!(at.iter().all(|(_, c)| *c == left_hippocampus), "nothing else in this slice: {at:?}");
    // Slice z = 0: the overlay's k = 0.5, its k = 1: both labels.
    over.layer(&axial, 0, 1.0, &mut layer).unwrap();
    let at = shown(&layer, &axial, 0);
    let two: Vec<(usize, usize)> = at.iter().filter(|(_, c)| *c == white_matter).map(|(p, _)| *p).collect();
    assert_eq!(two, [(10, 4), (11, 4), (10, 5), (11, 5)], "label 2 in its colour");
    assert_eq!(at.len(), 16 + 4);
    // A slice above the overlay's labels, and one past its last voxel: clear.
    for k in [5, 9] {
        over.layer(&axial, k, 1.0, &mut layer).unwrap();
        assert!(shown(&layer, &axial, k).is_empty(), "slice {k}");
    }
    assert!(over.layer(&axial, 10, 1.0, &mut layer).is_err());
    // What is under a point of the world: the nearest voxel, its name.
    let under = over.under([5.0, 9.0, 2.0]).unwrap();
    assert_eq!((under.value, under.label, under.name.as_deref()), (VoxelValue::Integer(17), true, Some("Left-Hippocampus")));
    assert_eq!(over.under([0.0, 0.0, 0.0]), None, "outside the overlay");
    assert_eq!(over.under([3.0, 5.0, 0.0]).map(|u| u.value), Some(VoxelValue::Integer(0)));
    // The base in metres (its affine a thousandth): the same places.
    over.layer(&axial, 2, 1000.0, &mut layer).unwrap();
    assert!(shown(&layer, &axial, 2).is_empty(), "20 m away");
    // The coronal view of the same block: x 4 to 7, z where the overlay's
    // k is 1 or 2 (from 0 to 4 mm: the base's k = 0 to 3), in slice y = 9 mm.
    let coronal = base.plans("stored").unwrap().into_iter().find(|p| p.view == "coronal").unwrap();
    over.layer(&coronal, 9, 1.0, &mut layer).unwrap();
    let cells: Vec<(usize, usize)> = shown(&layer, &coronal, 9).into_iter().map(|(p, _)| p).collect();
    assert_eq!(cells, (0..4).flat_map(|k| (4..8).map(move |i| (i, k))).collect::<Vec<_>>());
}

#[test]
fn a_mask_is_one_colour_and_intensities_a_palette() {
    let dir = tmpdir("overlay-kinds");
    let base = base(&dir);
    let axial = base.plans("stored").unwrap().into_iter().find(|p| p.view == "axial").unwrap();
    let mut layer = Layer::default();
    // A binary mask on the base's own grid: its colour, not white.
    image(&dir, "mask.nii", 2, [20, 20, 10], 1.0, [0.0; 3], |i, j, k| f32::from(u8::from(i < 3 && j < 2 && k == 4)));
    let mut mask = Overlay::new(Volume::open(&dir.join("mask.nii")).unwrap()).unwrap();
    mask.layer(&axial, 4, 1.0, &mut layer).unwrap();
    let at = shown(&layer, &axial, 4);
    assert_eq!(at.len(), 6);
    assert!(at.iter().all(|(p, c)| p.0 < 3 && p.1 < 2 && *c == MASK), "{at:?}");
    // Intensities (a PET over an MRI): 0 in most of the image, a ramp
    // along x in a block. Clear where the value is at the dark end of the
    // window, the palette elsewhere, brighter along the ramp.
    image(&dir, "pet.nii", 16, [20, 20, 10], 1.0, [0.0; 3], |i, j, k| {
        if (5..15).contains(&i) && (5..15).contains(&j) && (2..8).contains(&k) {
            (i - 4) as f32 * 10.0 + 0.5
        } else {
            0.0
        }
    });
    let mut pet = Volume::open(&dir.join("pet.nii")).unwrap();
    pet.palette = "hot";
    let mut pet = Overlay::new(pet).unwrap();
    assert!(!pet.is_labels());
    pet.layer(&axial, 5, 1.0, &mut layer).unwrap();
    let at = shown(&layer, &axial, 5);
    assert!(!at.is_empty() && at.iter().all(|(p, _)| (5..15).contains(&p.0) && (5..15).contains(&p.1)), "{at:?}");
    let reds: Vec<u8> = (5..15).map(|i| at.iter().find(|(p, _)| *p == (i, 10)).map_or(0, |(_, c)| c[0])).collect();
    assert!(reds.windows(2).all(|w| w[0] <= w[1]) && reds[9] > reds[0], "hot along the ramp: {reds:?}");
    assert_eq!(pet.under([9.0, 9.0, 5.0]).map(|u| (u.value, u.label)), Some((VoxelValue::Float(50.5), false)));
    // Between two of its voxels: the value between theirs (seen on a base
    // of 0.5 mm voxels: the ramp has twice the steps).
    image(&dir, "fine.nii", 2, [40, 40, 20], 0.5, [0.0; 3], |_, _, _| 0.0);
    let fine = Volume::open(&dir.join("fine.nii")).unwrap();
    let fine_axial = fine.plans("stored").unwrap().into_iter().find(|p| p.view == "axial").unwrap();
    pet.layer(&fine_axial, 10, 1.0, &mut layer).unwrap();
    let at = shown(&layer, &fine_axial, 10);
    let row: Vec<u32> = (10..29).map(|i| at.iter().find(|(p, _)| *p == (i, 20)).map_or(0, |(_, c)| c.iter().map(|&x| x as u32).sum())).collect();
    let steps = row.windows(2).filter(|w| w[0] < w[1]).count();
    assert!(steps >= 16 && row.windows(2).all(|w| w[0] <= w[1]), "{steps} steps up along {row:?}");
}

#[test]
fn an_overlay_needs_an_orientation() {
    let dir = tmpdir("overlay-none");
    let mut n = Nifti::new(&[4, 4, 4], 2);
    n.sform_code = 0;
    std::fs::write(dir.join("plain.nii"), n.file(&[1u8; 64])).unwrap();
    let e = Overlay::new(Volume::open(&dir.join("plain.nii")).unwrap()).err().expect("refused");
    assert_eq!((e.code, e.message.as_str()), ("bad_request", "The overlay has no orientation: it cannot be placed over another image."));
}
