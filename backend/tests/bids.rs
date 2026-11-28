//! What a BIDS dataset tells of a NIfTI image (`bids`): the acquisition of
//! its JSON sidecars in the panel, the labels of a `_dseg.tsv` for a
//! segmentation, beside the image or, in a dataset, inherited from the
//! folders above it; files that cannot be used are said and left aside.

mod common;

use common::{gz, tmpdir, Nifti};
use gnome_nifti_preview::panel::{self, Display};
use gnome_nifti_preview::view;
use gnome_nifti_preview::volume::Volume;
use serde_json::{json, Value};

/// An image of 8 × 6 × 4 voxels whose voxel (i, j, k) holds `1 + i / 2`
/// (labels 1 to 4 along x), written as `name` in `dir`.
fn image(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    image_of(dir, name, [1, 2, 3, 4])
}

/// The same with these four labels (those of a FreeSurfer segmentation,
/// say), in a folder made if need be.
fn image_of(dir: &std::path::Path, name: &str, labels: [i16; 4]) -> std::path::PathBuf {
    let n = Nifti::new(&[8, 6, 4], 4);
    let data: Vec<u8> = (0..8 * 6 * 4).flat_map(|v| labels[(v % 8) / 2].to_le_bytes()).collect();
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, if name.ends_with(".gz") { gz(&n.file(&data)) } else { n.file(&data) }).unwrap();
    p
}

fn notes(info: &Value) -> Vec<String> {
    info["warnings"].as_array().unwrap().iter().map(|w| w.as_str().unwrap().to_string()).collect()
}

#[test]
fn the_acquisition_of_the_sidecar_is_in_the_panel() {
    let dir = tmpdir("bids-json");
    let f = image(&dir, "sub-01_ses-02_T1w.nii.gz");
    // No sidecar: nothing said, no section.
    let info = Volume::open(&f).unwrap().header_info();
    assert_eq!((&info["bids"], notes(&info)), (&Value::Null, Vec::new()));
    let sidecar = dir.join("sub-01_ses-02_T1w.json");
    std::fs::write(
        &sidecar,
        json!({"Manufacturer": "Siemens", "MagneticFieldStrength": 3, "RepetitionTime": 2.3, "EchoTime": 0.00298, "FlipAngle": 9}).to_string(),
    )
    .unwrap();
    let mut vol = Volume::open(&f).unwrap();
    let info = vol.header_info();
    let rows = json!([["Scanner", "Siemens"], ["Field", "3 T"], ["TR", "2.3 s"], ["TE", "2.98 ms"], ["Flip angle", "9°"]]);
    assert_eq!((&info["bids"]["rows"], notes(&info)), (&rows, Vec::new()));
    // In the panel: a section of its own, after those every image has.
    vol.ensure_data().unwrap();
    let stats = vol.stats().unwrap();
    let d = Display { effective_colormap: "labels", window: None, resampled: false, show_patient: false, pending: false };
    let sections = panel::sections(&info, Some(stats), &d);
    let titles: Vec<&str> = sections.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Geometry", "Data", "File", "Affine", "Acquisition (JSON sidecar)"]);
    assert_eq!(sections[4].rows[3], ("TE".to_string(), "2.98 ms".to_string()));
    // The same for an uncompressed image of the same name.
    let plain = image(&dir, "sub-01_ses-02_T1w.nii");
    assert_eq!(Volume::open(&plain).unwrap().header_info()["bids"]["rows"], rows);
    // A sidecar that starts with a byte order mark, as some editors write.
    std::fs::write(&sidecar, "\u{feff}{\"RepetitionTime\": 2.3}").unwrap();
    let info = Volume::open(&f).unwrap().header_info();
    assert_eq!((&info["bids"]["rows"], notes(&info)), (&json!([["TR", "2.3 s"]]), Vec::new()));
    // A sidecar that tells nothing we show: no section, nothing said.
    std::fs::write(&sidecar, r#"{"SliceTiming": [0, 1], "Anything": "else"}"#).unwrap();
    let info = Volume::open(&f).unwrap().header_info();
    assert_eq!((&info["bids"], notes(&info)), (&Value::Null, Vec::new()));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn sidecars_that_cannot_be_used_are_said_and_left_aside() {
    let dir = tmpdir("bids-bad");
    let f = image(&dir, "sub-01_T1w.nii.gz");
    let sidecar = dir.join("sub-01_T1w.json");
    let said = |why: &str| vec![format!("The sidecar sub-01_T1w.json is not used: {why}.")];
    let opened = || {
        let mut v = Volume::open(&f).expect("the image opens whatever lies beside it");
        v.ensure_data().unwrap();
        v.header_info()
    };
    // Not JSON; not text; larger than 1 MiB; a folder of that name.
    std::fs::write(&sidecar, "{\"RepetitionTime\": 2.3,").unwrap();
    let info = opened();
    assert_eq!((&info["bids"], notes(&info)), (&Value::Null, said("not valid JSON")));
    std::fs::write(&sidecar, [0xff, 0xfe, 0x00, 0x7b]).unwrap();
    assert_eq!(notes(&opened()), said("not text (UTF-8)"));
    std::fs::write(&sidecar, format!("{{\"RepetitionTime\": 2.3, \"x\": \"{}\"}}", "a".repeat(1 << 20))).unwrap();
    assert_eq!(notes(&opened()), said("larger than 1.0 MiB"));
    std::fs::remove_file(&sidecar).unwrap();
    std::fs::create_dir(&sidecar).unwrap();
    assert_eq!(notes(&opened()), said("not a file that can be read"));
    std::fs::remove_dir(&sidecar).unwrap();
    // Deeply nested JSON: refused by the parser, not a crash.
    std::fs::write(&sidecar, format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000))).unwrap();
    assert_eq!(notes(&opened()), said("not valid JSON"));
    // A name with escape sequences in it is cleaned in what is said.
    let evil = image(&dir, "a\x1b[31m.nii");
    std::fs::write(dir.join("a\x1b[31m.json"), "nope").unwrap();
    let info = Volume::open(&evil).unwrap().header_info();
    assert_eq!(notes(&info), ["The sidecar a[31m.json is not used: not valid JSON."]);
    std::fs::remove_dir_all(&dir).ok();
}

/// A dataset kept by git-annex (DataLad) is made of symbolic links into its
/// store: a sidecar that is one is read, and one whose content was not
/// fetched (a link to nothing) is not there.
#[test]
fn a_sidecar_that_is_a_symbolic_link() {
    let dir = tmpdir("bids-links");
    let f = image(&dir, "sub-01_T1w.nii.gz");
    let store = dir.join("store");
    std::fs::create_dir(&store).unwrap();
    std::fs::write(store.join("MD5E-s27--0123.json"), r#"{"RepetitionTime": 2.3}"#).unwrap();
    let sidecar = dir.join("sub-01_T1w.json");
    std::os::unix::fs::symlink("store/MD5E-s27--0123.json", &sidecar).unwrap();
    let info = Volume::open(&f).unwrap().header_info();
    assert_eq!((&info["bids"]["rows"], notes(&info)), (&json!([["TR", "2.3 s"]]), Vec::new()));
    std::fs::remove_file(&sidecar).unwrap();
    std::os::unix::fs::symlink("store/not-fetched.json", &sidecar).unwrap();
    let info = Volume::open(&f).unwrap().header_info();
    assert_eq!((&info["bids"], notes(&info)), (&Value::Null, Vec::new()));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_labels_of_a_dseg_table_name_and_colour_a_segmentation() {
    let dir = tmpdir("bids-dseg");
    let f = image(&dir, "sub-01_space-orig_dseg.nii.gz");
    let table = dir.join("sub-01_space-orig_dseg.tsv");
    let names = |vol: &mut Volume| -> Vec<(String, Option<String>, [u8; 3])> {
        vol.ensure_data().unwrap();
        let list = view::label_rows(vol).unwrap();
        list.rows.iter().map(|r| (list.scheme.to_string(), r.name.clone(), r.rgb)).collect()
    };
    // Without a table: no names.
    let plain = names(&mut Volume::open(&f).unwrap());
    assert!(plain.len() == 4 && plain.iter().all(|(scheme, name, _)| scheme == "random" && name.is_none()), "{plain:?}");
    std::fs::write(&table, "index\tname\tcolor\n1\tGray Matter\t#ff5500\n2\tWhite Matter\t#00ff00\n3\tCSF\tn/a\n").unwrap();
    let mut vol = Volume::open(&f).unwrap();
    let with = names(&mut vol);
    assert_eq!(with[0], ("sidecar".to_string(), Some("Gray Matter".to_string()), [255, 85, 0]));
    assert_eq!(with[1], ("sidecar".to_string(), Some("White Matter".to_string()), [0, 255, 0]));
    // A label without a colour keeps its own; one the table does not list
    // has no name.
    assert_eq!((with[2].1.as_deref(), with[2].2), (Some("CSF"), plain[2].2));
    assert_eq!((with[3].1.as_deref(), with[3].2), (None, plain[3].2));
    assert!(notes(&vol.header_info()).is_empty());
    // The name under the cursor, and the colours of a slice.
    let grid = vol.plans("stored").unwrap()[0].grid.clone();
    let r = view::readout(&mut vol, &grid, [2, 1, 1]).unwrap();
    assert_eq!(r.label.and_then(|l| l.name).as_deref(), Some("White Matter"));
    // Colours asked for by name, or a table given, come first.
    vol.set_label_colors("random", None);
    assert!(names(&mut vol).iter().all(|(scheme, name, _)| scheme == "random" && name.is_none()));
    vol.set_label_colors("auto", None);
    assert_eq!(names(&mut vol)[0].0, "sidecar");
    // A table that starts with a byte order mark.
    std::fs::write(&table, "\u{feff}index\tname\n1\tGray Matter\n").unwrap();
    let mut vol = Volume::open(&f).unwrap();
    assert_eq!(names(&mut vol)[0].1.as_deref(), Some("Gray Matter"));
    assert!(notes(&vol.header_info()).is_empty());
    // A table that cannot be used: said, the generic colours.
    std::fs::write(&table, "label\tname\n1\tGray Matter\n").unwrap();
    let mut vol = Volume::open(&f).unwrap();
    assert_eq!(notes(&vol.header_info()), ["The label table sub-01_space-orig_dseg.tsv is not used: no index and name columns."]);
    assert!(names(&mut vol).iter().all(|(scheme, _, _)| scheme == "random"));
    // Only a `_dseg` image looks for one: a table of events beside a
    // functional image is not a label table.
    let bold = image(&dir, "sub-01_task-rest_bold.nii.gz");
    std::fs::write(dir.join("sub-01_task-rest_bold.tsv"), "index\tname\n1\tnot labels\n").unwrap();
    let mut vol = Volume::open(&bold).unwrap();
    assert!(names(&mut vol).iter().all(|(scheme, name, _)| scheme == "random" && name.is_none()));
    assert!(notes(&vol.header_info()).is_empty());
    std::fs::remove_dir_all(&dir).ok();
}

/// The rows of the acquisition `image` shows, and what is said of its sidecars.
fn acquisition(image: &std::path::Path) -> (Vec<(String, String)>, Vec<String>) {
    let info = Volume::open(image).unwrap().header_info();
    let rows = info["bids"]["rows"].as_array().map(|r| r.iter().map(|kv| (kv[0].as_str().unwrap().into(), kv[1].as_str().unwrap().into())).collect());
    (rows.unwrap_or_default(), notes(&info))
}

fn rows(of: &[(&str, &str)]) -> Vec<(String, String)> {
    of.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// In a dataset (a folder with a `dataset_description.json`), the sidecars
/// of the folders above an image are its own too when their names fit
/// (the inheritance principle of BIDS): read from the root down, a nearer
/// key replacing a farther one.
#[test]
fn sidecars_of_a_dataset_are_inherited() {
    let dir = tmpdir("bids-inherited");
    let root = dir.join("ds");
    let func = root.join("sub-01/ses-02/func");
    let f = image(&func, "sub-01_ses-02_task-rest_run-1_bold.nii.gz");
    let write = |path: &str, json: Value| {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, json.to_string()).unwrap()
    };
    write("dataset_description.json", json!({"Name": "test", "BIDSVersion": "1.10.0"}));
    write("task-rest_bold.json", json!({"RepetitionTime": 2.0, "TaskName": "rest", "Manufacturer": "Siemens"}));
    write("sub-01/sub-01_task-rest_bold.json", json!({"RepetitionTime": 1.5, "FlipAngle": 80}));
    write("sub-01/ses-02/func/sub-01_ses-02_task-rest_run-1_bold.json", json!({"EchoTime": 0.03, "FlipAngle": 75}));
    // Not this image's: another task, another suffix, another subject, an
    // entity its name has not; and a file above the root of the dataset.
    write("task-nback_bold.json", json!({"TaskName": "nback", "MagneticFieldStrength": 7}));
    write("T1w.json", json!({"MagneticFieldStrength": 1.5}));
    write("sub-02_task-rest_bold.json", json!({"InversionTime": 1}));
    write("sub-01/ses-02/acq-x_bold.json", json!({"InversionTime": 2}));
    write("../bold.json", json!({"MagneticFieldStrength": 7}));
    let inherited = rows(&[("Scanner", "Siemens"), ("Task", "rest"), ("TR", "1.5 s"), ("TE", "30 ms"), ("Flip angle", "75°")]);
    assert_eq!(acquisition(&f), (inherited.clone(), Vec::new()));
    // The dataset's description is not a sidecar of anything, whatever it holds.
    write("dataset_description.json", json!({"Name": "test", "RepetitionTime": 9, "Manufacturer": "None"}));
    assert_eq!(acquisition(&f).0, inherited);
    // Two in one folder (which the specification forbids): the one that
    // names more of the image last.
    write("sub-01/ses-02/func/task-rest_bold.json", json!({"FlipAngle": 60, "InversionTime": 0.9}));
    let two = rows(&[("Scanner", "Siemens"), ("Task", "rest"), ("TR", "1.5 s"), ("TE", "30 ms"), ("TI", "0.9 s"), ("Flip angle", "75°")]);
    assert_eq!(acquisition(&f), (two.clone(), Vec::new()));
    // One that cannot be used is said; the others are.
    std::fs::write(root.join("bold.json"), "{\"RepetitionTime\": ").unwrap();
    assert_eq!(acquisition(&f), (two, vec!["The sidecar bold.json is not used: not valid JSON.".to_string()]));
    std::fs::remove_file(root.join("bold.json")).unwrap();
    std::fs::remove_file(func.join("task-rest_bold.json")).unwrap();
    // The image given by a relative path, and through a link to its folder.
    let link = dir.join("link");
    std::os::unix::fs::symlink(&func, &link).unwrap();
    assert_eq!(acquisition(&link.join("sub-01_ses-02_task-rest_run-1_bold.nii.gz")).0, inherited);
    assert_eq!(acquisition(&func.join("../func/../func/sub-01_ses-02_task-rest_run-1_bold.nii.gz")).0, inherited);
    // An image that is a link into a store (git-annex): its name and its
    // folder in the dataset are what count.
    let store = dir.join("store");
    std::fs::create_dir(&store).unwrap();
    std::fs::rename(&f, store.join("SHA256E-s400--abcd.nii.gz")).unwrap();
    std::os::unix::fs::symlink(store.join("SHA256E-s400--abcd.nii.gz"), &f).unwrap();
    assert_eq!(acquisition(&f), (inherited, Vec::new()));
    // A dataset inside another (derivatives): its root is where it stops.
    write("derivatives/pipe/dataset_description.json", json!({"Name": "derived"}));
    let derived = image(&root.join("derivatives/pipe/sub-01/func"), "sub-01_task-rest_bold.nii.gz");
    assert_eq!(acquisition(&derived), (Vec::new(), Vec::new()));
    write("derivatives/pipe/bold.json", json!({"RepetitionTime": 3}));
    assert_eq!(acquisition(&derived).0, rows(&[("TR", "3 s")]));
    // Without a description in the image's folder or the five above it, no
    // dataset: the file of the image's own name alone.
    let near = image(&root.join("derivatives/pipe/a/b/c/d/e"), "sub-01_task-rest_bold.nii.gz");
    assert_eq!(acquisition(&near).0, rows(&[("TR", "3 s")]));
    let deep = image(&root.join("derivatives/pipe/a/b/c/d/e/f"), "sub-01_task-rest_bold.nii.gz");
    assert_eq!(acquisition(&deep), (Vec::new(), Vec::new()));
    std::fs::remove_file(root.join("dataset_description.json")).unwrap();
    assert_eq!(acquisition(&f), (rows(&[("TE", "30 ms"), ("Flip angle", "75°")]), Vec::new()));
    std::fs::remove_dir_all(&dir).ok();
}

/// The labels of a list: their names and colours.
type Named = Vec<(Option<String>, [u8; 3])>;

/// The label table of a dataset: the nearest one that fits the image is
/// used, alone; over FreeSurfer's names and colours for one of its
/// parcellations (fMRIPrep writes `desc-aseg_dseg.tsv` at the root for the
/// `desc-aseg_dseg` images of every subject).
#[test]
fn the_label_table_of_a_dataset() {
    let dir = tmpdir("bids-table");
    let root = dir.join("ds");
    let anat = root.join("sub-01/anat");
    let f = image_of(&anat, "sub-01_desc-aseg_dseg.nii.gz", [2, 17, 41, 53]);
    std::fs::write(root.join("dataset_description.json"), "{}").unwrap();
    let labels = |image: &std::path::Path| -> (String, Named, Vec<String>) {
        let mut vol = Volume::open(image).unwrap();
        vol.ensure_data().unwrap();
        let list = view::label_rows(&mut vol).unwrap();
        (list.scheme.to_string(), list.rows.iter().map(|r| (r.name.clone(), r.rgb)).collect(), notes(&vol.header_info()))
    };
    let named = |names: [&str; 4], colours: [[u8; 3]; 4]| -> Named { names.iter().zip(colours).map(|(n, c)| (Some(n.to_string()), c)).collect() };
    let (wm, hippocampus, wm_right) = ([245, 245, 245], [220, 216, 20], [245, 245, 245]);
    let freesurfer = named(
        ["Left-Cerebral-White-Matter", "Left-Hippocampus", "Right-Cerebral-White-Matter", "Right-Hippocampus"],
        [wm, hippocampus, wm_right, hippocampus],
    );
    assert_eq!(labels(&f), ("freesurfer".to_string(), freesurfer.clone(), Vec::new()));
    // A table at the root, names only: its names, FreeSurfer's for the
    // labels it leaves out, FreeSurfer's colours.
    std::fs::write(root.join("desc-aseg_dseg.tsv"), "index\tname\n17\tHippocampus L\n53\tHippocampus R\n").unwrap();
    std::fs::write(root.join("desc-aparcaseg_dseg.tsv"), "index\tname\n17\tOf another image\n").unwrap();
    std::fs::write(root.join("desc-aseg_probseg.tsv"), "index\tname\n17\tOf another suffix\n").unwrap();
    let inherited = named(
        ["Left-Cerebral-White-Matter", "Hippocampus L", "Right-Cerebral-White-Matter", "Hippocampus R"],
        [wm, hippocampus, wm_right, hippocampus],
    );
    assert_eq!(labels(&f), ("sidecar".to_string(), inherited.clone(), Vec::new()));
    // A nearer one is used alone: what the farther says of 53 is not read.
    std::fs::write(root.join("sub-01/sub-01_desc-aseg_dseg.tsv"), "index\tname\tcolor\n17\tNearer\t#0000ff\n").unwrap();
    let nearer =
        named(["Left-Cerebral-White-Matter", "Nearer", "Right-Cerebral-White-Matter", "Right-Hippocampus"], [wm, [0, 0, 255], wm_right, hippocampus]);
    assert_eq!(labels(&f), ("sidecar".to_string(), nearer, Vec::new()));
    // In one folder, the one that names more of the image.
    std::fs::write(anat.join("dseg.tsv"), "index\tname\n17\tOf every segmentation\n").unwrap();
    std::fs::write(anat.join("sub-01_desc-aseg_dseg.tsv"), "index\tname\n17\tThe image's own\n").unwrap();
    assert_eq!(labels(&f).1[1], (Some("The image's own".to_string()), hippocampus));
    // The nearest cannot be used: said, and no farther one in its place.
    std::fs::remove_file(anat.join("dseg.tsv")).unwrap();
    std::fs::write(anat.join("sub-01_desc-aseg_dseg.tsv"), "label\tname\n17\tx\n").unwrap();
    let said = vec!["The label table sub-01_desc-aseg_dseg.tsv is not used: no index and name columns.".to_string()];
    assert_eq!(labels(&f), ("freesurfer".to_string(), freesurfer, said));
    // A segmentation that is not FreeSurfer's: a label without a colour
    // keeps its generic one, one the table leaves out has no name.
    let tissues = image(&anat, "sub-01_dseg.nii.gz");
    std::fs::write(root.join("dseg.tsv"), "index\tname\tcolor\n1\tCSF\tn/a\n2\tGray Matter\t#808080\n").unwrap();
    let generic = gnome_nifti_preview::labels::label_color;
    let expected =
        vec![(Some("CSF".to_string()), generic(1)), (Some("Gray Matter".to_string()), [128, 128, 128]), (None, generic(3)), (None, generic(4))];
    assert_eq!(labels(&tissues), ("sidecar".to_string(), expected, Vec::new()));
    // A thumbnail is made of the image alone.
    std::fs::remove_file(anat.join("sub-01_desc-aseg_dseg.tsv")).unwrap();
    let mut alone = Volume::open_alone(&f, 1 << 30, Default::default()).unwrap();
    alone.ensure_data().unwrap();
    assert_eq!((view::label_rows(&mut alone).unwrap().scheme, alone.header_info()["bids"].clone()), ("freesurfer", Value::Null));
    std::fs::remove_dir_all(&dir).ok();
}

/// What is read for one image is bounded: the sidecars (the nearest are
/// kept), and the names of a folder.
#[test]
fn many_sidecars_and_large_folders() {
    let dir = tmpdir("bids-many");
    let root = dir.join("ds");
    let f = image(&root.join("sub-01"), "sub-01_a-1_b-1_c-1_d-1_bold.nii.gz");
    std::fs::write(root.join("dataset_description.json"), "{}").unwrap();
    // Twenty files of the root that fit the image, each naming itself as
    // the task: read from the fewest entities on, the last wins.
    let entities = ["sub-01", "a-1", "b-1", "c-1", "d-1"];
    let named = |mask: u32| -> String { entities.iter().enumerate().filter(|(i, _)| (mask >> i) & 1 == 1).flat_map(|(_, e)| [*e, "_"]).collect() };
    let mut names: Vec<String> = (0u32..20).map(named).collect();
    names.sort_by_key(|n| (n.matches('_').count(), n.clone()));
    for (n, name) in names.iter().enumerate() {
        std::fs::write(
            root.join(format!("{name}bold.json")),
            json!({"TaskName": format!("file {n}"), "RepetitionTime": if n < 4 { 9.0 } else { 2.0 }}).to_string(),
        )
        .unwrap();
    }
    let said = vec!["More than 16 sidecars tell of this image: the 4 farthest are not read.".to_string()];
    assert_eq!(acquisition(&f), (rows(&[("Task", "file 19"), ("TR", "2 s")]), said));
    for name in &names[..4] {
        std::fs::remove_file(root.join(format!("{name}bold.json"))).unwrap();
    }
    assert_eq!(acquisition(&f), (rows(&[("Task", "file 19"), ("TR", "2 s")]), Vec::new()));
    // A folder of more names than are read: nothing is looked for in it,
    // which is said; the other folders are.
    std::fs::write(root.join("sub-01/bold.json"), json!({"FlipAngle": 9}).to_string()).unwrap();
    let bounded = gnome_nifti_preview::bids::read_bounded(&f, 10);
    assert_eq!(bounded.rows, rows(&[("Flip angle", "9°")]));
    assert_eq!(bounded.notes, ["The folder ds holds more than 10 files: no sidecar is looked for in it."]);
    std::fs::remove_dir_all(&dir).ok();
}
