//! The histogram of the statistics (`stats.histogram`): 64 classes of the
//! sample's finite values from the smallest to the largest, for grey levels
//! only.

mod common;

use common::{tmpdir, Nifti};
use gnome_nifti_preview::server::{respond, Session};
use gnome_nifti_preview::volume::{Histogram, Volume, HISTOGRAM_BINS};
use serde_json::{json, Value};

#[test]
fn classes_of_the_values() {
    // 0 to 63: one value a class.
    let values: Vec<f32> = (0..64).map(|x| x as f32).collect();
    let h = Histogram::of(&values).unwrap();
    assert_eq!((h.low, h.high, h.counts.len()), (0.0, 63.0, HISTOGRAM_BINS));
    assert!(h.counts.iter().all(|&c| c == 1), "{:?}", h.counts);
    // The largest value in the last class, not beyond it.
    let h = Histogram::of(&[0.0, 1.0, 1.0]).unwrap();
    assert_eq!((h.counts[0], h.counts[63], h.counts.iter().sum::<u64>()), (1, 2, 3));
    // NaN and infinities are not counted; one value, or none: no histogram.
    let h = Histogram::of(&[f32::NAN, 1.0, f32::INFINITY, 3.0, f32::NEG_INFINITY]).unwrap();
    assert_eq!((h.low, h.high, h.counts.iter().sum::<u64>(), h.counts[0], h.counts[63]), (1.0, 3.0, 2, 1, 1));
    assert_eq!(Histogram::of(&[5.0, 5.0, f32::NAN]), None);
    assert_eq!(Histogram::of(&[]), None);
}

fn image(dir: &std::path::Path, name: &str, datatype: i16, data: &[u8]) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, Nifti::new(&[8, 8, 8], datatype).file(data)).unwrap();
    p
}

#[test]
fn the_histogram_of_grey_levels_only() {
    let dir = tmpdir("histogram");
    // Values 0 to 511 (int16): eight values a class.
    let ramp: Vec<u8> = (0..512i16).flat_map(|v| v.to_le_bytes()).collect();
    let mut vol = Volume::open(&image(&dir, "ramp.nii", 4, &ramp)).unwrap();
    let h = vol.stats().unwrap().histogram.clone().unwrap();
    assert_eq!((h.low, h.high), (0.0, 511.0));
    assert!(h.counts[..63].iter().all(|&c| c == 8) && h.counts[63] == 8, "{:?}", h.counts);
    // A segmentation too (it may be shown in grey levels); not a constant
    // image, nor an RGB image.
    let labels: Vec<u8> = (0..512).map(|i| (i % 3) as u8).collect();
    let mut seg = Volume::open(&image(&dir, "seg.nii", 2, &labels)).unwrap();
    let h = seg.stats().unwrap().histogram.clone().unwrap();
    assert!(seg.stats().unwrap().labels.is_labels && h.counts[0] > 0 && h.counts[32] > 0 && h.counts[63] > 0, "{h:?}");
    let mut flat = Volume::open(&image(&dir, "flat.nii", 16, &[0u8; 2048])).unwrap();
    assert_eq!(flat.stats().unwrap().histogram, None);
    let rgb: Vec<u8> = (0..512 * 3).map(|i| (i * 7 % 256) as u8).collect();
    let mut colour = Volume::open(&image(&dir, "rgb.nii", 128, &rgb)).unwrap();
    assert_eq!(colour.stats().unwrap().histogram, None);
    // In the protocol: in the statistics of `load`.
    let mut s = Session::new(1 << 20);
    let req = |s: &mut Session, r: Value| respond(s, r.to_string().as_bytes()).0;
    req(&mut s, json!({"op": "open", "path": dir.join("ramp.nii")}));
    let load = req(&mut s, json!({"op": "load"}));
    assert_eq!((&load["stats"]["histogram"]["low"], &load["stats"]["histogram"]["high"]), (&json!(0.0), &json!(511.0)), "{load}");
    assert_eq!(load["stats"]["histogram"]["counts"].as_array().unwrap().len(), 64);
    req(&mut s, json!({"op": "open", "path": dir.join("rgb.nii")}));
    assert_eq!(req(&mut s, json!({"op": "load"}))["stats"]["histogram"], Value::Null);
    std::fs::remove_dir_all(&dir).ok();
}
