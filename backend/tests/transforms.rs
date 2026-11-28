//! The two transforms of a NIfTI file, the qform and the sform: the sform is
//! the one shown, and a file whose qform says something else is said to (it
//! looks different in software that reads the qform first).

mod common;

use common::{tmpdir, Nifti};
use gnome_nifti_preview::volume::Volume;

/// A 10 × 12 × 8 image with both transforms: the sform is the identity
/// (RAS, 1 mm, origin 0), the qform starts as the same.
fn both() -> Nifti {
    let mut n = Nifti::new(&[10, 12, 8], 4);
    n.qform_code = 1;
    n.sform_code = 1;
    n
}

/// The quaternion (b, c, d) of a rotation by `degrees` about z.
fn about_z(degrees: f64) -> [f64; 3] {
    [0.0, 0.0, (degrees / 2.0).to_radians().sin()]
}

/// What the viewer says of the two transforms of `n` (None: nothing), and
/// the orientation it shows.
fn said(n: &Nifti, name: &str) -> (Option<String>, String) {
    let dir = tmpdir(&format!("transforms-{name}"));
    let f = dir.join("image.nii");
    std::fs::write(&f, n.file(&vec![0u8; 10 * 12 * 8 * 2])).unwrap();
    let info = Volume::open(&f).unwrap_or_else(|e| panic!("{name}: {}", e.message)).header_info();
    let about: Vec<String> = info["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_string())
        .filter(|w| w.contains("qform") && !w.starts_with("No valid"))
        .collect();
    assert!(about.len() <= 1, "{name}: {about:?}");
    assert!(info["header_fixes"].as_array().unwrap().iter().all(|w| !w.as_str().unwrap().contains("disagree")), "{name}: among the repairs");
    std::fs::remove_dir_all(&dir).ok();
    (about.into_iter().next(), info["orientation"].as_str().unwrap().to_string())
}

const SHOWN: &str = "The sform is shown; software that reads the qform first";

#[test]
fn transforms_that_agree_are_not_mentioned() {
    // One transform only, or two that are the same.
    let mut sform_only = both();
    sform_only.qform_code = 0;
    let mut qform_only = both();
    qform_only.sform_code = 0;
    for (n, name) in [(&sform_only, "sform"), (&qform_only, "qform"), (&both(), "same")] {
        assert_eq!(said(n, name), (None, "RAS".to_string()), "{name}");
    }
    // What rounding to the 32 bits of a header moves, and a little more: under 2° and 2 mm.
    let mut near = both();
    near.quatern = about_z(1.5);
    near.qoffset = [1.0, -1.0, 0.5];
    assert_eq!(said(&near, "near").0, None);
    // Transforms for two spaces (the scanner's, a template's) may be far
    // apart: that is what they are for.
    let mut spaces = both();
    spaces.sform_code = 4;
    spaces.quatern = about_z(12.0);
    spaces.qoffset = [90.0, -126.0, 72.0];
    assert_eq!(said(&spaces, "spaces").0, None);
}

#[test]
fn transforms_for_one_space_that_differ_are_said() {
    let differ = |what: &str, space: &str| {
        Some(format!(
            "The qform and the sform of this file are for the same space ({space}) but differ: {what}. {SHOWN} places the image differently."
        ))
    };
    // The qform turned by 10° about z.
    let mut turned = both();
    turned.quatern = about_z(10.0);
    assert_eq!(said(&turned, "turned"), (differ("their axes by 10.0°", "scanner"), "RAS".to_string()));
    // Just over the 2°.
    let mut little = both();
    little.quatern = about_z(2.5);
    assert_eq!(said(&little, "little").0, differ("their axes by 2.5°", "scanner"));
    // Its origin 5 mm away (3, 4, 0), both "aligned".
    let mut moved = both();
    (moved.qform_code, moved.sform_code) = (2, 2);
    moved.qoffset = [3.0, 4.0, 0.0];
    assert_eq!(said(&moved, "moved").0, differ("their origins by 5.0 mm", "aligned"));
    // Both.
    let mut both_ways = both();
    both_ways.quatern = about_z(10.0);
    both_ways.qoffset = [0.0, 0.0, -152.25];
    assert_eq!(said(&both_ways, "both").0, differ("their axes by 10.0°, their origins by 152.2 mm", "scanner"));
    // An image of small voxels (0.1 mm): two voxels are far already, and
    // the distance is given to the micrometre.
    let mut small = both();
    small.pixdim[1..4].copy_from_slice(&[0.1, 0.1, 0.1]);
    small.srow = [[0.1, 0.0, 0.0, 0.0], [0.0, 0.1, 0.0, 0.0], [0.0, 0.0, 0.1, 0.0]];
    small.qoffset = [0.0, 0.5, 0.0];
    assert_eq!(said(&small, "small").0, differ("their origins by 0.500 mm", "scanner"));
    small.qoffset = [0.0, 0.15, 0.0];
    assert_eq!(said(&small, "small-near").0, None, "a voxel and a half");
    // An image of large voxels (3 mm): 2 mm are far, though less than a voxel.
    let mut large = both();
    large.pixdim[1..4].copy_from_slice(&[3.0, 3.0, 3.0]);
    large.srow = [[3.0, 0.0, 0.0, 0.0], [0.0, 3.0, 0.0, 0.0], [0.0, 0.0, 3.0, 0.0]];
    large.qoffset = [0.0, 0.0, 2.5];
    assert_eq!(said(&large, "large").0, differ("their origins by 2.5 mm", "scanner"));
    large.qoffset = [0.0, 0.0, 1.5];
    assert_eq!(said(&large, "large-near").0, None);
    // Metres in the header: 1 mm voxels, origins 5 mm apart.
    let mut metres = both();
    metres.xyzt_units = 1 | 8;
    metres.pixdim[1..4].copy_from_slice(&[0.001, 0.001, 0.001]);
    metres.srow = [[0.001, 0.0, 0.0, 0.0], [0.0, 0.001, 0.0, 0.0], [0.0, 0.0, 0.001, 0.0]];
    metres.qoffset = [0.005, 0.0, 0.0];
    assert_eq!(said(&metres, "metres").0, differ("their origins by 5.0 mm", "scanner"));
}

#[test]
fn transforms_that_disagree_on_the_orientation_are_said() {
    let disagree =
        |how: &str, there: &str| Some(format!("The qform and the sform of this file disagree on its orientation ({how}). {SHOWN} {there}."));
    // A half turn about y and a z axis counted backwards (qfac −1): the
    // qform has left and right the other way round. The sform is shown.
    let mut mirrored = both();
    mirrored.quatern = [0.0, 1.0, 0.0];
    mirrored.pixdim[0] = -1.0;
    assert_eq!(said(&mirrored, "mirrored"), (disagree("qform LAS, sform RAS", "swaps left and right"), "RAS".to_string()));
    // Whatever spaces the two are for.
    mirrored.sform_code = 4;
    assert_eq!(said(&mirrored, "mirrored-spaces").0, disagree("qform LAS, sform RAS", "swaps left and right"));
    // A half turn about z: left and right, front and back.
    let mut half_turn = both();
    half_turn.quatern = [0.0, 0.0, 1.0];
    assert_eq!(said(&half_turn, "half-turn").0, disagree("qform LPS, sform RAS", "swaps left and right, front and back"));
    // A quarter turn about z: other axes altogether.
    let mut quarter = both();
    quarter.quatern = about_z(90.0);
    assert_eq!(said(&quarter, "quarter").0, disagree("qform ALS, sform RAS", "shows another orientation"));
    // The sform is the one that says left and right the other way round.
    let mut sform_mirrored = both();
    sform_mirrored.srow[0] = [-1.0, 0.0, 0.0, 9.0];
    assert_eq!(said(&sform_mirrored, "sform-mirrored"), (disagree("qform RAS, sform LAS", "swaps left and right"), "LAS".to_string()));
}

#[test]
fn a_qform_that_is_not_valid_is_said_and_the_sform_shown() {
    // A quaternion longer than 1: nibabel refuses to read the qform. The
    // file opens on its sform.
    let mut n = both();
    n.quatern = [0.9, 0.9, 0.9];
    let expected = format!("The qform of this file is not valid. {SHOWN} may refuse the file or misplace the image.");
    assert_eq!(said(&n, "invalid"), (Some(expected.clone()), "RAS".to_string()));
    // A quaternion or an origin that is not a number.
    let mut nan = both();
    nan.quatern = [f64::NAN, 0.0, 0.0];
    assert_eq!(said(&nan, "nan"), (Some(expected.clone()), "RAS".to_string()));
    let mut nowhere = both();
    nowhere.qoffset = [0.0, f64::INFINITY, 0.0];
    assert_eq!(said(&nowhere, "nowhere").0, Some(expected));
    // Alone, it is an error, as before.
    n.sform_code = 0;
    let dir = tmpdir("transforms-invalid-alone");
    let f = dir.join("image.nii");
    std::fs::write(&f, n.file(&vec![0u8; 10 * 12 * 8 * 2])).unwrap();
    assert_eq!(Volume::open(&f).err().map(|e| e.code), Some("invalid_nifti"));
    std::fs::remove_dir_all(&dir).ok();
}
