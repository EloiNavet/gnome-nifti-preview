//! What a BIDS dataset keeps beside a NIfTI image: the acquisition in JSON
//! sidecars (the header of a NIfTI file has no echo time, flip angle or
//! scanner), and for a segmentation the names and colours of its labels in
//! a `_dseg.tsv`.
//!
//! Outside a dataset, the files looked for are the image's own: its name
//! with `.json` or `.tsv` instead of `.nii` or `.nii.gz`. In a dataset (a
//! folder with a `dataset_description.json`, the image's or one above it),
//! the inheritance principle of BIDS applies: a file in the image's folder
//! or in one above it, up to the dataset's root, is the image's too when
//! it has the image's suffix and no entity the image's name does not have
//! (`task-rest_bold.json` at the root for every
//! `sub-*_task-rest_bold.nii.gz`). JSON files are read from the root down,
//! a key of a nearer file replacing the same key of a farther one; of
//! label tables, the nearest alone is used.
//!
//! All are read when they are there, bounded, and never needed: a file
//! that cannot be used is said and left aside.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::header::clean_text;
use crate::lut::{Entry, Table, MAX_ENTRIES};
use crate::panel::format_number;

/// A sidecar larger than this is not read.
pub const MAX_JSON_BYTES: u64 = 1 << 20;
pub const MAX_TSV_BYTES: u64 = crate::lut::MAX_FILE_BYTES;
/// Characters kept of a value, and of a label's name.
const MAX_TEXT: usize = 64;
/// Folders looked at, the image's and those above it: the root of the
/// dataset is found among them, or the image is not in a dataset.
pub const MAX_LEVELS: usize = 6;
/// JSON sidecars read for one image (the specification allows one a folder).
pub const MAX_SIDECARS: usize = 16;
/// Names read in a folder; one that holds more is not looked in.
pub const MAX_NAMES: usize = 100_000;
/// The file that makes a folder the root of a dataset.
const ROOT_FILE: &str = "dataset_description.json";

/// A label of a `_dseg.tsv`: its name, and its colour when the table has one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Label {
    pub name: String,
    pub rgb: Option<[u8; 3]>,
}

pub type Labels = BTreeMap<i128, Label>;

/// What was found beside an image.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Beside {
    /// The acquisition, as rows of the panel (a name, a value with its unit).
    pub rows: Vec<(String, String)>,
    /// The names and colours of the labels of a segmentation.
    pub labels: Option<Labels>,
    /// Files that are there and could not be used, for the user to read.
    pub notes: Vec<String>,
}

/// The name of `image` without `.nii` or `.nii.gz`. None for an image of
/// another name.
fn stem(image: &Path) -> Option<&str> {
    let name = image.file_name()?.to_str()?;
    let lower = name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".nii.gz").or_else(|| lower.strip_suffix(".nii")).map(|s| &name[..s.len()])?;
    (!stem.is_empty()).then_some(stem)
}

/// A file name of a BIDS dataset without its extension:
/// `sub-01_task-rest_bold` is the entities `sub-01` and `task-rest`, and
/// the suffix `bold`.
struct Name<'a> {
    entities: Vec<&'a str>,
    suffix: &'a str,
}

impl<'a> Name<'a> {
    fn of(stem: &'a str) -> Name<'a> {
        let mut entities: Vec<&str> = stem.split('_').collect();
        let suffix = entities.pop().unwrap_or("");
        Name { entities, suffix }
    }

    /// Whether a file of this name is also `data`'s: the same suffix, and
    /// no entity `data` does not have.
    fn applies_to(&self, data: &Name) -> bool {
        self.suffix == data.suffix && self.entities.iter().all(|e| data.entities.contains(e))
    }
}

/// The folders of the dataset `image` is in, from its root down to the
/// image's own; empty when the image is in no dataset (no root among its
/// folder and the `MAX_LEVELS - 1` above). The image's name is taken as
/// given (in a git-annex dataset it is a link into the store), its folder
/// as it really is.
fn dataset_folders(image: &Path) -> Vec<PathBuf> {
    let folder = image.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let Ok(folder) = std::fs::canonicalize(folder) else { return Vec::new() };
    let mut folders = Vec::new();
    let mut at = Some(folder.as_path());
    while let Some(dir) = at.filter(|_| folders.len() < MAX_LEVELS) {
        folders.push(dir.to_path_buf());
        if std::fs::symlink_metadata(dir.join(ROOT_FILE)).is_ok() {
            folders.reverse();
            return folders;
        }
        at = dir.parent();
    }
    Vec::new()
}

/// The files of an image, where they are looked for.
#[derive(Debug, Default, PartialEq)]
struct Files {
    /// JSON sidecars in the order they are read: from the root down, in one
    /// folder those of fewer entities first.
    json: Vec<PathBuf>,
    /// The label table of a segmentation: the nearest, in one folder the
    /// one of most entities.
    table: Option<PathBuf>,
    notes: Vec<String>,
}

/// The files that may tell of `image`; in a folder of more than `max_names`
/// names none is looked for (0: no folder is looked in, the image's own
/// files alone).
fn files_of(image: &Path, max_names: usize) -> Files {
    let mut found = Files::default();
    let Some(stem) = stem(image) else { return found };
    let data = Name::of(stem);
    let segmentation = data.suffix == "dseg";
    let folders = if max_names == 0 { Vec::new() } else { dataset_folders(image) };
    if folders.is_empty() {
        found.json.push(image.with_file_name(format!("{stem}.json")));
        found.table = segmentation.then(|| image.with_file_name(format!("{stem}.tsv")));
        return found;
    }
    for dir in folders {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        // (How many entities, then the name: the order within a folder.)
        let mut json: Vec<(usize, String)> = Vec::new();
        let mut tables: Vec<(usize, String)> = Vec::new();
        for (n, entry) in entries.enumerate() {
            if n >= max_names {
                let name = clean_text(&dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                found.notes.push(format!("The folder {name} holds more than {max_names} files: no sidecar is looked for in it."));
                json.clear();
                tables.clear();
                break;
            }
            let Ok(entry) = entry else { continue };
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let of = |stem: &str| Some(Name::of(stem)).filter(|n| n.applies_to(&data)).map(|n| (n.entities.len(), name.to_string()));
            if let Some(stem) = name.strip_suffix(".json") {
                json.extend(of(stem));
            } else if let Some(stem) = name.strip_suffix(".tsv").filter(|_| segmentation) {
                tables.extend(of(stem));
            }
        }
        json.sort();
        found.json.extend(json.into_iter().map(|(_, name)| dir.join(name)));
        if let Some((_, name)) = tables.into_iter().max() {
            found.table = Some(dir.join(name));
        }
    }
    found
}

/// The text of `path`, a regular file of at most `max` bytes. `Ok(None)`
/// when there is no such file (or a link to content that is not there, as
/// in a git-annex dataset not fetched); an error says why one that is
/// there cannot be used.
fn text_of(path: &Path, max: u64) -> Result<Option<String>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let file = crate::source::open_data_file(path).map_err(|_| "not a file that can be read".to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > max {
        return Err(format!("larger than {}", crate::panel::format_bytes(max)));
    }
    let mut text = String::new();
    file.take(max + 1).read_to_string(&mut text).map_err(|_| "not text (UTF-8)".to_string())?;
    // (A byte order mark, as some editors write first, is not part of the text.)
    Ok(Some(text.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(text)))
}

/// What a BIDS dataset tells of the NIfTI file `image`.
pub fn read(image: &Path) -> Beside {
    read_bounded(image, MAX_NAMES)
}

/// The files of the image's own name alone, as outside a dataset: no
/// folder is listed (an image on a network file system, where listing the
/// root of a large dataset takes seconds).
pub fn read_own(image: &Path) -> Beside {
    read_bounded(image, 0)
}

/// As [`read`], looking in no folder of more than `max_names` names.
pub fn read_bounded(image: &Path, max_names: usize) -> Beside {
    let files = files_of(image, max_names);
    let mut found = Beside { notes: files.notes, ..Beside::default() };
    let mut said = |path: &Path, what: &str, why: String| {
        let name = clean_text(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        found.notes.push(format!("The {what} {name} is not used: {why}."));
    };
    // The nearest are read when there are too many.
    let far = files.json.len().saturating_sub(MAX_SIDECARS);
    let mut fields = Map::new();
    for path in &files.json[far..] {
        match text_of(path, MAX_JSON_BYTES)
            .and_then(|t| t.map(|t| serde_json::from_str::<Value>(&t).map_err(|_| "not valid JSON".to_string())).transpose())
        {
            // A key of a nearer file replaces the same key of a farther one.
            Ok(Some(Value::Object(o))) => fields.extend(o),
            Ok(_) => {}
            Err(why) => said(path, "sidecar", why),
        }
    }
    let rows = rows(&Value::Object(fields));
    let labels = files.table.and_then(|path| match text_of(&path, MAX_TSV_BYTES).and_then(|t| t.map(|t| labels(&t)).transpose()) {
        Ok(table) => table,
        Err(why) => {
            said(&path, "label table", why);
            None
        }
    });
    if far > 0 {
        found.notes.push(format!("More than {MAX_SIDECARS} sidecars tell of this image: the {far} farthest are not read."));
    }
    Beside { rows, labels, ..found }
}

/// The rows of the panel a sidecar gives: the fields of the BIDS
/// specification that tell an acquisition, with their units. Anything else,
/// and a value of another type than the specification's, is left out.
pub fn rows(json: &Value) -> Vec<(String, String)> {
    let text = |key: &str| {
        let s: String = clean_text(json.get(key)?.as_str()?).trim().chars().take(MAX_TEXT).collect();
        (!s.is_empty()).then_some(s)
    };
    let number = |key: &str| json.get(key)?.as_f64().filter(|x| x.is_finite());
    let with = |x: f64, unit: &str| format!("{}{unit}", format_number(x, 4));
    let mut out = Vec::new();
    let mut row = |name: &str, value: Option<String>| out.extend(value.map(|v| (name.to_string(), v)));
    let scanner: Vec<String> = ["Manufacturer", "ManufacturersModelName"].into_iter().filter_map(text).collect();
    row("Scanner", (!scanner.is_empty()).then(|| scanner.join(" ")));
    row("Field", number("MagneticFieldStrength").map(|x| with(x, " T")));
    row("Protocol", text("ProtocolName").or_else(|| text("SeriesDescription")));
    row("Sequence", text("PulseSequenceType").or_else(|| text("SequenceName")));
    row("Task", text("TaskName"));
    row("TR", number("RepetitionTime").map(|x| with(x, " s")));
    // (Seconds in BIDS; echo times are told in milliseconds.)
    row("TE", number("EchoTime").map(|x| with(x * 1000.0, " ms")));
    row("TI", number("InversionTime").map(|x| with(x, " s")));
    row("Flip angle", number("FlipAngle").map(|x| with(x, "°")));
    row("Phase encoding", text("PhaseEncodingDirection"));
    row(
        "Tracer",
        text("TracerName").map(|t| match text("TracerRadionuclide") {
            Some(n) => format!("{t} ({n})"),
            None => t,
        }),
    );
    row(
        "Injected",
        number("InjectedRadioactivity").map(|x| with(x, &text("InjectedRadioactivityUnits").map(|u| format!(" {u}")).unwrap_or_default())),
    );
    row("Units", text("Units"));
    out
}

/// The labels of a `_dseg.tsv`: tab-separated columns named on the first
/// line, of which `index` and `name` are needed and `color` (`#rrggbb`) is
/// used.
pub fn labels(text: &str) -> Result<Labels, String> {
    let mut lines = text.lines().map(|l| l.trim_end_matches('\r')).filter(|l| !l.trim().is_empty());
    let columns: Vec<&str> = lines.next().ok_or("empty")?.split('\t').map(str::trim).collect();
    let column = |name: &str| columns.iter().position(|c| c.eq_ignore_ascii_case(name));
    let (Some(index), Some(name)) = (column("index"), column("name")) else { return Err("no index and name columns".into()) };
    let colour = column("color");
    let mut table = Labels::new();
    for line in lines {
        let fields: Vec<&str> = line.split('\t').map(str::trim).collect();
        let Some(label) = fields.get(index).and_then(|f| f.parse::<i128>().ok()) else { continue };
        if table.len() >= MAX_ENTRIES {
            return Err(format!("more than {MAX_ENTRIES} labels"));
        }
        let hex = colour.and_then(|c| fields.get(c)).map(|c| c.trim_start_matches('#')).filter(|c| c.len() == 6 && c.is_ascii());
        let rgb = hex.and_then(|c| {
            Some([u8::from_str_radix(&c[0..2], 16).ok()?, u8::from_str_radix(&c[2..4], 16).ok()?, u8::from_str_radix(&c[4..6], 16).ok()?])
        });
        let name: String = clean_text(fields.get(name).copied().unwrap_or("")).chars().take(MAX_TEXT).collect();
        table.insert(label, Label { name, rgb });
    }
    if table.is_empty() {
        return Err("no label".into());
    }
    Ok(table)
}

/// The table shown for a segmentation that has `labels`: what they say,
/// over `base` (FreeSurfer's for an image that looks like one of its
/// parcellations). A label they leave out, or give no name or no colour,
/// keeps what it has without them.
pub fn table(labels: &Labels, base: Option<&Table>) -> Table {
    let mut out = base.cloned().unwrap_or_default();
    for (&label, l) in labels {
        let under = out.get(&label);
        let name = if l.name.is_empty() { under.map(|e| e.name.clone()).unwrap_or_default() } else { l.name.clone() };
        let rgb = l.rgb.or(under.map(|e| e.rgb)).unwrap_or_else(|| crate::labels::label_color(label));
        out.insert(label, Entry { name, rgb });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_acquisition_of_a_sidecar() {
        let mri = json!({
            "Manufacturer": "Siemens", "ManufacturersModelName": "Prisma", "MagneticFieldStrength": 3, "ProtocolName": "t1_mprage_sag",
            "RepetitionTime": 2.3, "EchoTime": 0.00298, "InversionTime": 0.9, "FlipAngle": 9, "PhaseEncodingDirection": "j-",
            "InstitutionName": "Somewhere", "SliceTiming": [0.0, 0.5], "ImageType": ["ORIGINAL"],
        });
        let got: Vec<(&str, &str)> = [
            ("Scanner", "Siemens Prisma"),
            ("Field", "3 T"),
            ("Protocol", "t1_mprage_sag"),
            ("TR", "2.3 s"),
            ("TE", "2.98 ms"),
            ("TI", "0.9 s"),
            ("Flip angle", "9°"),
            ("Phase encoding", "j-"),
        ]
        .to_vec();
        assert_eq!(rows(&mri).iter().map(|(k, v)| (k.as_str(), v.as_str())).collect::<Vec<_>>(), got);
        let pet = json!({"Manufacturer": "GE", "TracerName": "FDG", "TracerRadionuclide": "F18", "InjectedRadioactivity": 185.5,
            "InjectedRadioactivityUnits": "MBq", "Units": "Bq/mL", "TaskName": "rest"});
        let got = rows(&pet);
        assert_eq!(
            got,
            [("Scanner", "GE"), ("Task", "rest"), ("Tracer", "FDG (F18)"), ("Injected", "185.5 MBq"), ("Units", "Bq/mL")]
                .map(|(k, v)| (k.to_string(), v.to_string()))
        );
        // Values of another type, empty, not finite, with control
        // characters or too long: left out, cleaned, cut.
        let odd = json!({"Manufacturer": 12, "MagneticFieldStrength": "3T", "RepetitionTime": null, "EchoTime": [0.01], "FlipAngle": {},
            "ProtocolName": "a\u{1b}[31mb\nc", "TaskName": "  ", "SequenceName": "x".repeat(200)});
        assert_eq!(rows(&odd), [("Protocol".to_string(), "a[31mb c".to_string()), ("Sequence".to_string(), "x".repeat(64))]);
        for nothing in [json!({}), json!([1, 2]), json!("text"), json!(null), json!({"Unknown": 1})] {
            assert!(rows(&nothing).is_empty(), "{nothing}");
        }
    }

    #[test]
    fn the_labels_of_a_dseg_table() {
        let t = labels("index\tname\tabbreviation\tcolor\n1\tGray Matter\tGM\t#ff5500\n2\tWhite Matter\tWM\t00ff00\r\n\n3\tCSF\tCSF\tn/a\n").unwrap();
        assert_eq!(t.len(), 3);
        assert_eq!((t[&1].name.as_str(), t[&1].rgb), ("Gray Matter", Some([255, 85, 0])));
        assert_eq!((t[&2].name.as_str(), t[&2].rgb), ("White Matter", Some([0, 255, 0])));
        assert_eq!((t[&3].name.as_str(), t[&3].rgb), ("CSF", None));
        // Columns in any order and case; rows without an index are skipped;
        // names are cleaned and cut.
        let t = labels("Name\tINDEX\n\x1b[2Jevil\t7\nheader again\tindex\n\t8\n").unwrap();
        assert_eq!((t.len(), t[&7].name.as_str(), t[&8].name.as_str()), (2, "[2Jevil", ""));
        assert_eq!(labels(&format!("index\tname\n1\t{}\n", "n".repeat(300))).unwrap()[&1].name.len(), 64);
        for (bad, why) in [
            ("", "empty"),
            ("label\tname\n1\ta\n", "no index and name columns"),
            ("index\tname\n", "no label"),
            ("index name\n1 a\n", "no index and name columns"),
        ] {
            assert_eq!(labels(bad).unwrap_err(), why, "{bad:?}");
        }
    }

    #[test]
    fn a_table_over_the_one_an_image_has_without_it() {
        let labels = labels("index\tname\tcolor\n17\tHippocampus (left)\tn/a\n53\t\t#0000ff\n9000\tMine\tn/a\n").unwrap();
        // Alone: a label without a colour has its generic one.
        let alone = table(&labels, None);
        assert_eq!(alone.len(), 3);
        assert_eq!(alone[&17], Entry { name: "Hippocampus (left)".into(), rgb: crate::labels::label_color(17) });
        assert_eq!(alone[&53], Entry { name: String::new(), rgb: [0, 0, 255] });
        // Over FreeSurfer's: its colour where the table has none, its name
        // where the table has none, its other labels as they are.
        let fs = crate::lut::freesurfer();
        let over = table(&labels, Some(fs));
        assert_eq!(over[&17], Entry { name: "Hippocampus (left)".into(), rgb: [220, 216, 20] });
        assert_eq!(over[&53], Entry { name: "Right-Hippocampus".into(), rgb: [0, 0, 255] });
        assert_eq!(over[&9000], Entry { name: "Mine".into(), rgb: crate::labels::label_color(9000) });
        assert_eq!((over[&2].clone(), over.len()), (fs[&2].clone(), fs.len() + 1));
    }

    #[test]
    fn names_of_a_dataset() {
        let applies = |file: &str, data: &str| Name::of(file).applies_to(&Name::of(data));
        let bold = "sub-01_ses-02_task-rest_run-1_bold";
        for file in ["bold", "task-rest_bold", "sub-01_bold", "sub-01_ses-02_task-rest_run-1_bold", "run-1_task-rest_bold"] {
            assert!(applies(file, bold), "{file}");
        }
        // Another suffix, an entity the image has not, or another value of one it has.
        for file in
            ["T1w", "task-rest_events", "task-nback_bold", "sub-02_bold", "acq-x_bold", "sub-01_ses-02_task-rest_run-1_echo-1_bold", "", "_bold_"]
        {
            assert!(!applies(file, bold), "{file}");
        }
        assert!(applies("dseg", "dseg") && !applies("desc-aseg_dseg", "dseg"));
        assert_eq!(stem(Path::new("/d/sub-01_T1w.nii.gz")), Some("sub-01_T1w"));
        assert_eq!(stem(Path::new("sub-01_dseg.NII")), Some("sub-01_dseg"));
        assert_eq!(stem(Path::new("a.b.nii")), Some("a.b"));
        for other in ["/d/brain.mgz", "/d/x.nii.gz.bak", "/d/nii", "/d/", "/d/.nii"] {
            assert_eq!(stem(Path::new(other)), None, "{other}");
        }
    }
}
