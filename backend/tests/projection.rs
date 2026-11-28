//! Maximum intensity projections: what a view shows of many slices at once
//! (`render::render_projection`), the slices a slab takes, the voxel of a
//! ray where the maximum is (`view::ray_max`), and the protocol's `slice`
//! and `value` with `projection` and `slab`.

mod common;

use common::{tmpdir, Nifti};
use gnome_nifti_preview::orientation::ViewPlan;
use gnome_nifti_preview::render;
use gnome_nifti_preview::server::{respond, Session};
use gnome_nifti_preview::view;
use gnome_nifti_preview::volume::Volume;
use gnome_nifti_preview::window;
use serde_json::{json, Value};

/// The value of voxel (i, j, k) of the test image: no order along any axis.
fn value(i: usize, j: usize, k: usize) -> i16 {
    (((i * 3 + j * 5 + k * 7) % 11) * 10 + k) as i16
}

/// A 9 × 7 × 12 int16 image of `value`, 1 mm voxels, or 2 mm along z.
fn image(dir: &std::path::Path, name: &str, z_mm: f64) -> std::path::PathBuf {
    let mut n = Nifti::new(&[9, 7, 12], 4);
    n.pixdim[3] = z_mm;
    n.srow[2][2] = z_mm;
    let mut data = Vec::new();
    for k in 0..12 {
        for j in 0..7 {
            for i in 0..9 {
                data.extend_from_slice(&value(i, j, k).to_le_bytes());
            }
        }
    }
    let p = dir.join(name);
    std::fs::write(&p, n.file(&data)).unwrap();
    p
}

fn axial(vol: &Volume) -> ViewPlan {
    vol.plans("stored").unwrap().into_iter().find(|p| p.view == "axial").unwrap()
}

#[test]
fn the_slices_of_a_slab() {
    let dir = tmpdir("projection-slab");
    let vol = Volume::open(&image(&dir, "a.nii", 1.0)).unwrap();
    let plan = axial(&vol);
    assert_eq!(view::projected_slices(&vol, &plan, 5, None), 0..12, "the whole image");
    // An odd number of slices, at least as thick as asked, about the slice.
    assert_eq!(view::projected_slices(&vol, &plan, 5, Some(3.0)), 4..7);
    assert_eq!(view::projected_slices(&vol, &plan, 5, Some(4.0)), 3..8);
    assert_eq!(view::projected_slices(&vol, &plan, 5, Some(0.5)), 5..6, "the slice itself at least");
    // Cut at the edges of the image.
    assert_eq!(view::projected_slices(&vol, &plan, 0, Some(5.0)), 0..3);
    assert_eq!(view::projected_slices(&vol, &plan, 11, Some(5.0)), 9..12);
    assert_eq!(view::projected_slices(&vol, &plan, 5, Some(500.0)), 0..12);
    // Slices of 2 mm: half as many for as many mm.
    let thick = Volume::open(&image(&dir, "b.nii", 2.0)).unwrap();
    assert_eq!(view::projected_slices(&thick, &axial(&thick), 5, Some(6.0)), 4..7);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_projection_shows_the_largest_value_along_the_view() {
    let dir = tmpdir("projection-render");
    let mut vol = Volume::open(&image(&dir, "a.nii", 1.0)).unwrap();
    vol.ensure_data().unwrap();
    let plan = axial(&vol);
    let mut scratch = Vec::new();
    // Each pixel: the grey level of the largest value along z, in the window of the image.
    let expected = |vol: &mut Volume, slices: std::ops::Range<usize>| -> Vec<u8> {
        let values: Vec<f32> = (0..plan.width * plan.height)
            .map(|p| {
                let g = plan.grid_point(0, p % plan.width, p / plan.width);
                slices.clone().map(|k| value(g[0], g[1], k)).max().unwrap() as f32
            })
            .collect();
        let mut grey = Vec::new();
        window::apply_with(&values, &vol.display_window().unwrap(), false, &mut grey).unwrap();
        grey
    };
    let (rgb, cmap) = render::render_projection(&mut vol, &plan, 0..12, "gray", &mut scratch).unwrap();
    assert_eq!((rgb, cmap), (expected(&mut vol, 0..12), "gray"));
    let (rgb, _) = render::render_projection(&mut vol, &plan, 3..6, "gray", &mut scratch).unwrap();
    assert_eq!(rgb, expected(&mut vol, 3..6));
    // One slice: that slice.
    let one = render::render_projection(&mut vol, &plan, 7..8, "gray", &mut scratch).unwrap();
    assert_eq!(one, render::render_slice(&mut vol, &plan, 7, "gray", &mut scratch).unwrap());
    // Slices that are not the view's.
    for bad in [0..0, 5..13] {
        assert!(render::render_projection(&mut vol, &plan, bad.clone(), "gray", &mut scratch).is_err(), "{bad:?}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_projection_of_labels_shows_the_largest_label() {
    let dir = tmpdir("projection-labels");
    // Labels 1, 2 and 3 in three layers along z, 0 elsewhere, a column of
    // 2 where the 3 would be: the projection is 3 but there.
    let mut n = Nifti::new(&[6, 5, 6], 2);
    n.datatype = 2;
    let mut data = vec![0u8; 6 * 5 * 6];
    for k in 0..6 {
        for j in 0..5 {
            for i in 0..6 {
                data[i + 6 * (j + 5 * k)] = match (i, k) {
                    (0, _) => 2,
                    (_, 1) => 1,
                    (_, 2) => 2,
                    (_, 4) => 3,
                    _ => 0,
                };
            }
        }
    }
    let p = dir.join("seg.nii");
    std::fs::write(&p, n.file(&data)).unwrap();
    let mut vol = Volume::open(&p).unwrap();
    vol.ensure_data().unwrap();
    let plan = axial(&vol);
    let (rgb, cmap) = render::render_projection(&mut vol, &plan, 0..6, "auto", &mut Vec::new()).unwrap();
    assert_eq!(cmap, "labels");
    let colour = |l: i128| gnome_nifti_preview::labels::label_color(l);
    for p in 0..plan.width * plan.height {
        let g = plan.grid_point(0, p % plan.width, p / plan.width);
        let want = if g[0] == 0 { colour(2) } else { colour(3) };
        assert_eq!(rgb[p * 3..p * 3 + 3], want, "pixel {p}");
    }
    // Where the maximum is: the 3 at z = 4, or the first 2 in the column.
    assert_eq!(view::ray_max(&mut vol, &plan, [3, 2, 0], 0..6).unwrap(), [3, 2, 4]);
    assert_eq!(view::ray_max(&mut vol, &plan, [0, 2, 5], 0..6).unwrap(), [0, 2, 0]);
    // Within a slab without a label: the point asked.
    assert_eq!(view::ray_max(&mut vol, &plan, [3, 2, 5], 5..6).unwrap(), [3, 2, 5]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_voxel_of_the_maximum_along_a_ray() {
    let dir = tmpdir("projection-ray");
    let mut vol = Volume::open(&image(&dir, "a.nii", 1.0)).unwrap();
    let plan = axial(&vol);
    for (i, j) in [(0, 0), (4, 3), (8, 6)] {
        let best = (0..12).max_by_key(|&k| (value(i, j, k), std::cmp::Reverse(k))).unwrap();
        assert_eq!(view::ray_max(&mut vol, &plan, [i, j, 5], 0..12).unwrap(), [i, j, best], "({i}, {j})");
        let near = (3..8).max_by_key(|&k| (value(i, j, k), std::cmp::Reverse(k))).unwrap();
        assert_eq!(view::ray_max(&mut vol, &plan, [i, j, 5], 3..8).unwrap(), [i, j, near]);
    }
    std::fs::remove_dir_all(&dir).ok();
}

fn request(s: &mut Session, req: Value) -> (Value, Option<Vec<u8>>) {
    let (h, p) = respond(s, req.to_string().as_bytes());
    (h, p.map(|p| p.to_vec()))
}

#[test]
fn projections_in_the_protocol() {
    let dir = tmpdir("projection-protocol");
    let f = image(&dir, "a.nii", 1.0);
    let mut s = Session::new(8 << 20);
    request(&mut s, json!({"op": "open", "path": f, "mode": "stored"}));
    request(&mut s, json!({"op": "load"}));
    let (slice, one) = request(&mut s, json!({"op": "slice", "view": "axial", "index": 5}));
    assert_eq!((slice["ok"].clone(), slice.get("projection")), (json!(true), None), "{slice}");
    // The whole image, then a slab of 3 mm: the slices taken in the reply.
    let (whole, all) = request(&mut s, json!({"op": "slice", "view": "axial", "index": 5, "projection": "max"}));
    assert_eq!((&whole["projection"], &whole["slab"], &whole["slices"]), (&json!("max"), &Value::Null, &json!([0, 11])), "{whole}");
    assert_ne!(all, one, "not the slice (nor that slice from the cache)");
    let (slab, thin) = request(&mut s, json!({"op": "slice", "view": "axial", "index": 5, "projection": "max", "slab": 3}));
    assert_eq!((&slab["slab"], &slab["slices"]), (&json!(3.0), &json!([4, 6])), "{slab}");
    assert!(thin != all && thin != one);
    // The same as the library draws.
    let mut vol = Volume::open(&f).unwrap();
    let plan = axial(&vol);
    let mut scratch = Vec::new();
    assert_eq!(all.unwrap(), render::render_projection(&mut vol, &plan, 0..12, "auto", &mut scratch).unwrap().0);
    // What is refused.
    for (bad, why) in [
        (json!({"projection": "min"}), "Unknown projection"),
        (json!({"projection": "max", "slab": 0}), "'slab' must be"),
        (json!({"projection": "max", "slab": "thick"}), "'slab' must be"),
        (json!({"slab": 5}), "'slab' needs 'projection'"),
    ] {
        let mut req = json!({"op": "slice", "view": "axial", "index": 5});
        req.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        let (r, _) = request(&mut s, req.clone());
        assert!(r["ok"] == json!(false) && r["error"]["message"].as_str().unwrap().contains(why), "{req}: {r}");
    }
    // The value a projection shows: that of the voxel where the maximum is.
    let best = (0..12).max_by_key(|&k| (value(4, 3, k), std::cmp::Reverse(k))).unwrap();
    let (v, _) = request(&mut s, json!({"op": "value", "ijk": [4, 3, 5], "projection": "max", "view": "axial"}));
    assert_eq!((&v["ijk"], &v["value"], &v["projection"]), (&json!([4, 3, best]), &json!(value(4, 3, best)), &json!("max")), "{v}");
    let (v, _) = request(&mut s, json!({"op": "value", "ijk": [4, 3, 5]}));
    assert_eq!((&v["ijk"], v.get("projection")), (&json!([4, 3, 5]), None));
    let (v, _) = request(&mut s, json!({"op": "value", "ijk": [4, 3, 5], "projection": "max"}));
    assert!(v["error"]["message"].as_str().unwrap().contains("'view'"), "{v}");
    let (v, _) = request(&mut s, json!({"op": "value", "ijk": [40, 3, 5], "projection": "max", "view": "axial"}));
    assert_eq!(v["ok"], json!(false), "{v}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Found by fuzzing in CI: a 6 × 5 × 4 × 3 MGZ file of 354 bytes whose
/// affine is all but zero. Its grid had 663 × 677 × 1547 points and each
/// projection read them all (minutes); it is now bounded, and the three
/// projections of the whole image and of a slab take a moment.
#[test]
fn projections_of_a_degenerate_affine_are_quick() {
    let dir = tmpdir("projection-degenerate");
    let f = dir.join("degenerate.mgz");
    std::fs::write(&f, include_bytes!("../src/formats/testdata/degenerate_affine.mgz")).unwrap();
    common::within(20, "projections", move || {
        let mut vol = Volume::open(&f).unwrap();
        vol.ensure_data().unwrap();
        let mut scratch = Vec::new();
        for plan in vol.plans("neurological").unwrap() {
            let points = plan.grid.shape.iter().product::<usize>();
            assert!(points <= gnome_nifti_preview::orientation::RESAMPLED_GRID_POINTS, "{:?}", plan.grid.shape);
            for slab in [None, Some(3.0)] {
                let slices = view::projected_slices(&vol, &plan, plan.n_slices / 2, slab);
                render::render_projection(&mut vol, &plan, slices, "auto", &mut scratch).unwrap();
            }
        }
    });
}
