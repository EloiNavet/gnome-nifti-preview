//! An image volume: header metadata, lazily loaded voxel data of the volume
//! shown (volume 0 first, any other of a 4D image on request), typed voxel
//! decoding and whole-volume statistics.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::error::{bail, PreviewError, Result};
use crate::header::{self, DType, Endian};
use crate::image::ImageHeader;
use crate::labels::{self, LabelInfo};
use crate::mrs::{Mrs, Spectrum};
use crate::orientation::{self, Grid, Mat4, ViewPlan};
use crate::source::{self, Opened, Storage, Stream};
use crate::store::{Fetch, VolumeStore};
use crate::voxel::VoxelValue;
use crate::window::{self, Window};

pub const DEFAULT_MAX_BYTES: u64 = 3 << 30;
/// Bounds of NIFTI_PREVIEW_MAX_BYTES (16 MiB to 64 GiB).
pub const MAX_BYTES_RANGE: (u64, u64) = (16 << 20, 64 << 30);
pub const MAX_SAMPLES: usize = 1_000_000;
/// Largest slice drawn: 16 megapixels (4096 × 4096), no side above 16384.
/// Bigger slices would need hundreds of MB per view in the previewer itself.
pub const MAX_SLICE_PIXELS: usize = 16 << 20;
pub const MAX_SLICE_SIDE: usize = 16384;
/// Labels listed by `label_counts`, at most.
pub const MAX_LISTED_LABELS: usize = 4096;

pub struct Data {
    storage: Storage,
    offset: usize,
    /// Bytes of the volume shown.
    len: usize,
    /// Spectroscopy: all the data are loaded (volume 0 is their beginning),
    /// or why they could not be.
    all: std::result::Result<(), PreviewError>,
}

pub struct Stats {
    pub window: Window,
    pub labels: LabelInfo,
    pub non_finite: u64,
    pub non_finite_exact: bool,
    pub min: Option<Value>,
    pub max: Option<Value>,
    pub notes: Vec<String>,
    /// The values of the sample, for grey levels (None for the colours of
    /// an RGB image).
    pub histogram: Option<Histogram>,
}

/// Classes of a histogram.
pub const HISTOGRAM_BINS: usize = 64;

/// How many values of the statistics' sample fall in each of
/// `HISTOGRAM_BINS` classes, from the smallest value (`low`) to the largest
/// (`high`, in the last class).
#[derive(Debug, Clone, PartialEq)]
pub struct Histogram {
    pub low: f64,
    pub high: f64,
    pub counts: Vec<u64>,
}

impl Histogram {
    /// The histogram of the finite values of `sample`; None for fewer than
    /// two different values.
    pub fn of(sample: &[f32]) -> Option<Histogram> {
        let finite = sample.iter().filter(|x| x.is_finite()).map(|&x| x as f64);
        let (low, high) = finite.clone().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(x), b.max(x)));
        // (No finite value: low is infinite and high below it.)
        if high <= low {
            return None;
        }
        let mut counts = vec![0u64; HISTOGRAM_BINS];
        for x in finite {
            // (In this order, as the reference computes it.)
            let k = ((x - low) / (high - low) * HISTOGRAM_BINS as f64).floor();
            counts[(k.max(0.0) as usize).min(HISTOGRAM_BINS - 1)] += 1;
        }
        Some(Histogram { low, high, counts })
    }
}

pub struct Volume {
    pub path: PathBuf,
    pub file_size: u64,
    pub compressed: bool,
    pub header: ImageHeader,
    pub affine: Mat4,
    pub orientation_known: bool,
    pub shape3: [usize; 3],
    /// Spectroscopy (NIfTI-MRS) metadata.
    pub mrs: Option<Mrs>,
    max_bytes: u64,
    file: std::fs::File,
    /// Where the voxel data are read from.
    stream: Stream,
    /// The other volumes of a 4D image (and every volume when the data must
    /// be read whole: interleaved, bits, detached files).
    store: VolumeStore,
    /// The volume shown (index over the dimensions after the third, Fortran order).
    current: usize,
    data: Option<Data>,
    /// Statistics per volume shown (the window follows the volume).
    stats: std::collections::HashMap<usize, Stats>,
    /// Voxel counts already computed by `count_equal`, keyed by volume and exact value.
    counts: std::collections::HashMap<(usize, (u8, u128)), u64>,
    /// Display: the percentiles of the automatic window, whether a 4D image
    /// keeps the window of its first volume, a window set by the user, and
    /// the palette of grey levels.
    percentiles: (f64, f64),
    window_policy: WindowPolicy,
    first_window: Option<Window>,
    /// Where the labels of a volume are, once counted (the volume, its answer).
    label_extent: Option<(usize, Option<LabelExtent>)>,
    window_override: Option<Window>,
    /// The window a DICOM file gives, used unless `use_file_window` is off.
    file_window: Option<Window>,
    use_file_window: bool,
    pub palette: &'static str,
    /// Colours of label maps: "auto" (FreeSurfer's when it looks like a
    /// FreeSurfer parcellation), "freesurfer" or "random"; a user table wins.
    label_colors: &'static str,
    custom_lut: Option<std::sync::Arc<crate::lut::Table>>,
    /// What a BIDS dataset keeps beside the image (`bids`).
    pub beside: crate::bids::Beside,
    /// The table of its labels: alone, and over FreeSurfer's (for a label
    /// map that looks like one of its parcellations).
    sidecar_luts: Option<Box<[crate::lut::Table; 2]>>,
    /// Local disk or network file system.
    pub storage: crate::storage::Storage,
}

/// Which window a 4D image is shown with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowPolicy {
    /// Each volume its own (a b=1000 volume of a diffusion series is darker).
    PerVolume,
    /// The window of volume 0 for all (no flicker while scrubbing an fMRI run).
    First,
}

/// Where the window shown comes from.
pub fn window_source(policy: WindowPolicy, overridden: bool) -> &'static str {
    match (overridden, policy) {
        (true, _) => "manual",
        (false, WindowPolicy::First) => "first",
        (false, WindowPolicy::PerVolume) => "auto",
    }
}

/// The centre of mass of the labels (voxel coordinates), and the labelled
/// voxels at each index of each axis.
pub type LabelExtent = ([f64; 3], [Vec<u64>; 3]);

/// How far apart the qform and the sform of a file may be when both are for
/// the same space, before it is said: the angle between an axis in one and in
/// the other (degrees), and the distance between their origins (mm). Rounding
/// to the 32 bits of the header moves them by hundredths of that.
const XFORM_DEGREES: f64 = 2.0;
const XFORM_MM: f64 = 2.0;
/// ...or this many of the image's smallest voxels, when that is less.
const XFORM_VOXELS: f64 = 2.0;

/// The share of the automatic window, from its dark end, under which a
/// voxel is background and not signal.
const SIGNAL_FLOOR: f64 = 0.05;

/// At most this many volumes keep their statistics.
const STATS_KEPT: usize = 64;

/// A byte count from the environment, clamped to `range`; the default when
/// unset or invalid (with a warning on stderr).
pub fn bytes_from_env(name: &str, default: u64, range: (u64, u64)) -> u64 {
    match std::env::var(name) {
        Err(_) => default,
        Ok(v) => match v.trim().parse::<u64>() {
            Ok(n) => n.clamp(range.0, range.1),
            Err(_) => {
                eprintln!("nifti-preview: ignoring {name}={v:?} (not a byte count)");
                default
            }
        },
    }
}

pub fn max_bytes_from_env() -> u64 {
    bytes_from_env("NIFTI_PREVIEW_MAX_BYTES", DEFAULT_MAX_BYTES, MAX_BYTES_RANGE)
}

/// Values on a surface rather than in a volume: CIFTI-2 files (NIfTI-2
/// with a CIFTI intent: grayordinates of the cortical surfaces and
/// subcortical structures) and 1-D images (FreeSurfer overlays: one value per
/// vertex). Slices cannot show them: say so instead of drawing grey.
pub fn surface_data(h: &ImageHeader) -> Result<()> {
    let n = h.shape.iter().skip(3).try_fold(1usize, |a, &d| a.checked_mul(d)).unwrap_or(usize::MAX).max(1);
    if let Some(nifti) = &h.nifti {
        if (3000..3100).contains(&nifti.intent_code) {
            let kind = if nifti.intent_name.is_empty() { "CIFTI".to_string() } else { nifti.intent_name.clone() };
            bail!(
                "unsupported_format",
                "This is a CIFTI-2 file ({kind}, {n} values): data on the brain's surfaces and structures, which slices cannot show. Open it with Connectome Workbench (wb_view)."
            );
        }
    }
    let s = h.shape3();
    let long = s.iter().copied().max().unwrap_or(1);
    let viewer = if h.format == crate::image::Format::Mgh { "Freeview, on its surface" } else { "a surface viewer (Freeview, Connectome Workbench)" };
    if s.iter().filter(|&&d| d == 1).count() == 2 && long >= 1000 {
        bail!(
            "unsupported_format",
            "This file holds one row of {long} values, most likely values on a surface (one per vertex), which slices cannot show. Open it with {viewer}."
        );
    }
    // FreeSurfer writes the 163842 vertices of an ico7 (fsaverage) surface,
    // too many for one NIfTI dimension, as 27307 × 1 × 6.
    if s == [27307, 1, 6] {
        bail!(
            "unsupported_format",
            "This file holds 163842 values stored as 27307 × 1 × 6, FreeSurfer's layout for the vertices of an fsaverage surface, which slices cannot show. Open it with {viewer}."
        );
    }
    Ok(())
}

/// Volumes of a time course, at most.
pub const MAX_TIMECOURSE: usize = 1 << 16;

/// What the panel shows of a file whose data cannot be shown (sections of
/// `crate::error::section`).
pub fn about(h: &ImageHeader, compressed: bool, file_size: u64) -> Value {
    // Trailing dimensions of 1 after the third are left out, as in the panel.
    let ndim = h.shape.iter().rposition(|&d| d > 1).map_or(3, |i| i + 1).max(3).min(h.shape.len());
    let mut rows = vec![
        (
            "Format".to_string(),
            format!("{}{}", h.format.label(compressed), if compressed && h.format != crate::image::Format::Mgh { ", gzip" } else { "" }),
        ),
        ("Size".to_string(), crate::error::size_text(file_size)),
        ("Dimensions".to_string(), h.shape[..ndim].iter().map(|d| d.to_string()).collect::<Vec<_>>().join(" × ")),
        ("Datatype".to_string(), h.dtype.label().to_string()),
    ];
    if let Some(n) = &h.nifti {
        let intent = if n.intent_name.is_empty() { header::intent_label(h.intent_code).to_string() } else { header::clean_text(&n.intent_name) };
        if h.intent_code != 0 {
            rows.push(("Intent".to_string(), intent));
        }
    }
    if !h.descrip.is_empty() {
        rows.push(("Description".to_string(), h.descrip.clone()));
    }
    rows.extend(h.fields.iter().cloned());
    Value::Array(crate::error::section("File", rows).into_iter().collect())
}

/// `too_large` when the largest slice of `shape` is above the slice limits.
pub fn check_slice_size(shape: [usize; 3]) -> Result<()> {
    let mut d = shape;
    d.sort_unstable();
    let (a, b) = (d[2], d[1]);
    if a > MAX_SLICE_SIDE || a.saturating_mul(b) > MAX_SLICE_PIXELS {
        bail!("too_large", "Image too large to preview (slices of {a} × {b} voxels, limit 4096 × 4096).");
    }
    Ok(())
}

impl Volume {
    pub fn open(path: &Path) -> Result<Volume> {
        Self::open_with_limit(path, max_bytes_from_env())
    }

    pub fn open_with_limit(path: &Path, max_bytes: u64) -> Result<Volume> {
        Self::open_with(path, max_bytes, source::ReadOptions::default())
    }

    pub fn open_with(path: &Path, max_bytes: u64, options: source::ReadOptions) -> Result<Volume> {
        let mut v = Self::open_alone(path, max_bytes, options)?;
        // What a BIDS dataset tells of a NIfTI image: its acquisition, the
        // names of its labels.
        if v.header.format.is_nifti() {
            // (Over the network, the image's own files only: no folder is listed.)
            v.beside = if v.storage.network { crate::bids::read_own(path) } else { crate::bids::read(path) };
            v.sidecar_luts =
                v.beside.labels.as_ref().map(|l| Box::new([crate::bids::table(l, None), crate::bids::table(l, Some(crate::lut::freesurfer()))]));
        }
        Ok(v)
    }

    /// The file alone: no other file of a BIDS dataset is looked for (a
    /// thumbnail, made where the image is the only file there is).
    pub fn open_alone(path: &Path, max_bytes: u64, options: source::ReadOptions) -> Result<Volume> {
        let opened = source::open_with(path, options)?;
        Self::from_opened(path, opened, max_bytes)
    }

    /// A volume from a header already read (a DICOM series chosen among
    /// those of a folder: `path` is the file it opens on, or the folder).
    pub fn from_opened(path: &Path, opened: Opened, max_bytes: u64) -> Result<Volume> {
        let Opened { header, extensions, compressed, file_size, file, storage } = opened;
        let storage_info = storage.clone();
        let mrs = header.nifti.as_ref().and_then(|n| Mrs::detect(n, &extensions));
        if mrs.is_none() {
            surface_data(&header).map_err(|e| e.with_about(about(&header, compressed, file_size)))?;
        }
        let affine = header.affine;
        let orientation_known = header.affine_source() != "none" && orientation::orientation_is_usable(&affine);
        let shape3 = header.shape3();
        let mut stream = Stream::of(&header, compressed, file_size)?;
        stream.network = storage.network;
        let store = VolumeStore::new(&file, file_size, compressed, &header, stream, max_bytes)?;
        let dicom = header.dicom.as_deref();
        let current = dicom.and_then(|d| d.start).map_or(0, |(_, t)| t).min(header.n_volumes().saturating_sub(1));
        let file_window = dicom.and_then(|d| d.window).map(|(low, high)| Window { low, high, status: window::Status::Ok });
        Ok(Volume {
            path: path.to_path_buf(),
            file_size,
            compressed,
            header,
            affine,
            orientation_known,
            shape3,
            mrs,
            max_bytes,
            file,
            stream,
            store,
            current,
            data: None,
            stats: std::collections::HashMap::new(),
            counts: std::collections::HashMap::new(),
            percentiles: (window::LOW_PERCENTILE, window::HIGH_PERCENTILE),
            window_policy: WindowPolicy::PerVolume,
            first_window: None,
            label_extent: None,
            window_override: None,
            file_window,
            use_file_window: true,
            palette: "gray",
            label_colors: "auto",
            custom_lut: None,
            beside: crate::bids::Beside::default(),
            sidecar_luts: None,
            storage: storage_info,
        })
    }

    pub fn n_voxels(&self) -> usize {
        self.shape3.iter().try_fold(1usize, |a, &d| a.checked_mul(d)).unwrap_or(usize::MAX)
    }

    /// What to tell of a NIfTI file whose qform and sform do not agree. The
    /// sform is the one shown (nibabel's rule), and other software reads the
    /// qform first: the same file then looks different there. Said when the
    /// two give the voxel axes different anatomical directions (left and
    /// right swapped...), whatever spaces they are for; and, when both are
    /// for the same space (the same code), when their axes are more than
    /// `XFORM_DEGREES` apart or their origins more than `XFORM_MM` (or than
    /// `XFORM_VOXELS` voxels, for an image of small voxels). Two transforms
    /// for different spaces (scanner and template) may differ.
    fn xform_conflict(&self) -> Option<String> {
        let n = self.header.nifti.as_ref()?;
        if n.qform_code == 0 || n.sform_code == 0 || !self.orientation_known {
            return None;
        }
        // A quaternion longer than 1 (nibabel refuses it), or numbers that
        // are not finite.
        let qform = n.qform_affine().ok().filter(|q| q.iter().take(3).flatten().all(|x| x.is_finite()));
        let Some(qform) = qform else {
            return Some(
                "The qform of this file is not valid. The sform is shown; software that reads the qform first may refuse the file or misplace the image."
                    .to_string(),
            );
        };
        let gap = orientation::gap(&qform, &n.sform_affine());
        let (q, s) = (&gap.codes.0, &gap.codes.1);
        if q != s || gap.mirrored {
            // Each voxel axis that the two point opposite ways along, and
            // whether that is all they disagree on.
            let pairs = [("LR", "left and right"), ("AP", "front and back"), ("IS", "top and bottom")];
            let mut swapped = Vec::new();
            let mut only_swaps = q != s;
            for (a, b) in q.chars().zip(s.chars()).filter(|(a, b)| a != b) {
                match pairs.iter().find(|(pair, _)| pair.contains(a) && pair.contains(b)) {
                    Some((_, name)) if !swapped.contains(name) => swapped.push(*name),
                    Some(_) => {}
                    None => only_swaps = false,
                }
            }
            let there = if only_swaps { format!("swaps {}", swapped.join(", ")) } else { "shows another orientation".to_string() };
            // (The same letters, mirrored: sheared so far that the nearest
            // anatomical directions do not tell.)
            let how = if q == s { "one is the mirror image of the other".to_string() } else { format!("qform {q}, sform {s}") };
            return Some(format!(
                "The qform and the sform of this file disagree on its orientation ({how}). The sform is shown; software that reads the qform first {there}."
            ));
        }
        if n.qform_code != n.sform_code {
            return None;
        }
        // The smallest voxel size the sform gives (mm), when it gives one.
        let unit = self.mm_per_unit();
        let sizes = (0..3).map(|c| (0..3).map(|r| n.srow[r][c] * unit).map(|x| x * x).sum::<f64>().sqrt());
        let voxel = sizes.filter(|x| x.is_finite() && *x > 0.0).fold(f64::INFINITY, f64::min);
        let mm = gap.origin * unit;
        let far = mm > XFORM_MM.min(XFORM_VOXELS * voxel);
        let mut apart = Vec::new();
        if gap.degrees > XFORM_DEGREES {
            apart.push(format!("their axes by {:.1}°", gap.degrees));
        }
        if far {
            // (To the micrometre under a millimetre: an image of small voxels.)
            apart.push(if mm >= 1.0 { format!("their origins by {mm:.1} mm") } else { format!("their origins by {mm:.3} mm") });
        }
        if apart.is_empty() {
            return None;
        }
        Some(format!(
            "The qform and the sform of this file are for the same space ({}) but differ: {}. The sform is shown; software that reads the qform first places the image differently.",
            header::xform_label(n.sform_code),
            apart.join(", ")
        ))
    }

    pub fn header_info(&self) -> Value {
        let h = &self.header;
        let zooms = h.zooms();
        let obliq = orientation::obliquity_degrees(&self.affine);
        let mut warnings = Vec::new();
        let single_voxel = self.mrs.is_some() && self.shape3 == [1, 1, 1];
        if single_voxel {
            // A single-voxel spectrum: no views, so nothing to say about them.
        } else if !self.orientation_known && h.format.is_nifti() {
            warnings.push("No valid qform/sform: anatomical orientation is unknown, showing stored voxel axes.".to_string());
        } else if !self.orientation_known {
            warnings.push("The header gives no orientation: anatomical orientation is unknown, showing stored voxel axes.".to_string());
        } else if obliq.is_finite() && obliq > orientation::RESAMPLE_ABOVE_DEGREES {
            let resampled = self.plans("neurological").map(|p| p[0].grid.resampled).unwrap_or(false);
            warnings.push(if resampled {
                format!(
                    "Oblique acquisition ({obliq:.1}°): views are resampled onto the anatomical axes; the stored mode shows the voxels as acquired."
                )
            } else {
                format!("Oblique acquisition ({obliq:.1}°): views follow the nearest anatomical axes, data are not resampled.")
            });
        }
        if !single_voxel {
            warnings.extend(self.xform_conflict());
        }
        warnings.extend(self.beside.notes.iter().cloned());
        let n_volumes = h.n_volumes();
        if let Some(m) = &self.mrs {
            let fixed = m.first_index_only();
            if !fixed.is_empty() {
                let list: Vec<String> = fixed.iter().map(|(t, n)| format!("{t} ({n})")).collect();
                warnings
                    .push(format!("The spectrum uses index 0 of {}: these dimensions hold different signals and are not averaged.", list.join(", ")));
            }
        }
        // What assembling a DICOM series found (images left out, slices
        // missing, echoes without times, a VOI LUT not applied...) is for the
        // user to read, not a repair of an out-of-spec header.
        let dicom = matches!(h.format, crate::image::Format::Dicom);
        let fixes = if dicom {
            warnings.extend(h.warnings.iter().cloned());
            Vec::new()
        } else {
            h.warnings.clone()
        };
        let name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (qform_code, sform_code) = h.nifti.as_ref().map_or((0, 0), |n| (n.qform_code, n.sform_code));
        let fields: Vec<Value> = h.fields.iter().map(|(k, v)| json!([k, v])).collect();
        // The acquisition a BIDS sidecar tells, as rows for the panel.
        let bids = match self.beside.rows.as_slice() {
            [] => Value::Null,
            rows => json!({"rows": rows.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()}),
        };
        let mut info = json!({
            "path": self.path.to_string_lossy(),
            "name": name,
            "file_size": self.file_size,
            "format": h.format.label(self.compressed),
            "compressed": self.data_compressed(),
            "shape": h.shape,
            "n_volumes": n_volumes,
            "zooms": zooms,
            "space_units": h.space_units(),
            "time_units": h.time_units(),
            // In spectroscopy, pixdim[4] is the dwell time.
            "repetition_time": if self.mrs.is_none() { json!(h.repetition_time) } else { Value::Null },
            "dtype": h.dtype.numpy_str(h.endian),
            "datatype": h.dtype.label(),
            "slope": h.slope,
            "inter": h.inter,
            "qform_code": qform_code,
            "qform": header::xform_label(qform_code),
            "sform_code": sform_code,
            "sform": header::xform_label(sform_code),
            "affine_source": h.affine_source(),
            "affine": self.affine,
            "orientation": if self.orientation_known { orientation::axis_codes(&self.affine) } else { "unknown".to_string() },
            "orientation_known": self.orientation_known,
            "obliquity_deg": if obliq.is_finite() { json!(obliq) } else { Value::Null },
            "intent": header::intent_label(h.intent_code),
            "intent_code": h.intent_code,
            "descrip": h.descrip,
            "format_fields": fields,
            "warnings": warnings,
            "header_fixes": fixes,
            "mrs": self.mrs.as_ref().map(|m| m.to_json(self.shape3)),
            "storage": {"network": self.storage.network, "fs": self.storage.fs, "bytes_to_read": self.bytes_to_read()},
            "dicom": h.dicom.as_ref().map(|d| json!({
                "inverted": d.inverted,
                "window": d.window.map(|(l, h)| json!([l, h])),
                "patient": d.patient.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
                "series_uid": d.series_uid,
                "files": d.files,
                "series_count": d.catalog.as_ref().map(|c| c.related(d.series_uid.as_deref()).len()),
                "dicomdir": d.catalog.as_ref().is_some_and(|c| c.dicomdir),
            })),
        });
        // (One key more than the macro takes at once.)
        info["bids"] = bids;
        info
    }

    pub fn plans(&self, mode: &str) -> Result<[ViewPlan; 3]> {
        // DICOM images are stored row by row from the top.
        let rows_down = self.header.format == crate::image::Format::Dicom;
        orientation::build_plans_with(&self.affine, self.shape3, mode, self.orientation_known, rows_down)
    }

    pub fn center(&self) -> [usize; 3] {
        [self.shape3[0] / 2, self.shape3[1] / 2, self.shape3[2] / 2]
    }

    // ----------------------------------------------------------------- data

    /// The voxel data of the volume shown are in memory.
    pub fn data_loaded(&self) -> bool {
        self.data.is_some()
    }

    /// About how many bytes loading the image reads from the file (the
    /// compressed share of a gzipped file, the files of a DICOM series).
    pub fn bytes_to_read(&self) -> u64 {
        let h = &self.header;
        if let Some(d) = &h.layout.decoder {
            return d.0.input_bytes();
        }
        let all = h.total_bytes().unwrap_or(u64::MAX);
        let wanted = if self.mrs.is_some() || self.store.reads_all() { all } else { h.volume_bytes().unwrap_or(u64::MAX) };
        if self.data_compressed() {
            (self.file_size as f64 * (wanted as f64 / all.max(1) as f64).min(1.0)) as u64
        } else {
            wanted
        }
    }

    /// The voxel data are gzip-compressed (the whole file, or after a text header).
    pub fn data_compressed(&self) -> bool {
        self.compressed || self.stream.gzip_at.is_some() || self.header.layout.files_gzip
    }

    /// The volume shown.
    pub fn current_volume(&self) -> usize {
        self.current
    }

    pub fn n_volumes(&self) -> usize {
        self.header.n_volumes()
    }

    /// Volumes can be browsed (not for spectroscopy, whose 4th dimension is
    /// the signal itself).
    pub fn browsable(&self) -> bool {
        self.mrs.is_none() && self.n_volumes() > 1
    }

    /// The index of the last volume, as a request gives it (a header can
    /// claim more volumes than an i64 counts).
    pub fn last_volume(&self) -> i64 {
        self.n_volumes().saturating_sub(1).min(i64::MAX as usize) as i64
    }

    /// Show volume `k` (clamped). Returns whether it is shown now; a volume
    /// still being decompressed is pending, with the fraction done, and the
    /// volume shown does not change.
    pub fn set_volume(&mut self, k: i64) -> Result<(bool, f64)> {
        if self.mrs.is_some() {
            bail!("bad_request", "Spectroscopy files have no volumes to browse");
        }
        let k = k.clamp(0, self.last_volume()) as usize;
        if k == self.current {
            self.ensure_data()?;
            return Ok((true, 1.0));
        }
        check_slice_size(self.shape3)?;
        if k == 0 {
            self.data = None;
            self.current = 0;
            self.ensure_data()?;
            return Ok((true, 1.0));
        }
        match self.store.volume(k)? {
            Fetch::Ready(storage, offset) => {
                let len = self.n_voxels() * self.header.dtype.itemsize();
                if storage.bytes().len() < offset + len {
                    bail!("corrupt_data", "Image data could not be read; the file is truncated.");
                }
                let all = Err(PreviewError::new("bad_request", "Not a spectroscopy (NIfTI-MRS) file"));
                self.data = Some(Data { storage, offset, len, all });
                self.current = k;
                if self.stats.len() >= STATS_KEPT {
                    self.stats.clear();
                    self.counts.clear();
                }
                Ok((true, 1.0))
            }
            Fetch::Pending(progress) => Ok((false, progress)),
        }
    }

    /// The stored bytes of volume `k` (waits for it to be decoded).
    pub fn volume_data(&mut self, k: usize) -> Result<Vec<u8>> {
        if self.mrs.is_none() && self.n_volumes() > 1 {
            while !self.set_volume(k as i64)?.0 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        self.ensure_data()?;
        Ok(self.raw().to_vec())
    }

    /// Fraction of the volumes decompressed in the background (1 when there
    /// is nothing to decompress).
    pub fn decoded_fraction(&self) -> f64 {
        self.store.progress()
    }

    /// Physical values (display precision) of `voxel` in every volume; None
    /// for NaN/Inf and for volumes not decompressed yet. Also returns whether
    /// every volume was available.
    pub fn timecourse(&mut self, voxel: [usize; 3]) -> Result<(Vec<Option<f64>>, bool)> {
        if self.mrs.is_some() {
            bail!("bad_request", "Spectroscopy files have no time course");
        }
        if (0..3).any(|a| voxel[a] >= self.shape3[a]) {
            bail!("bad_request", "Voxel {:?} outside image {:?}", voxel, self.shape3);
        }
        let s = self.strides();
        let index = (voxel[0] * s[0] + voxel[1] * s[1] + voxel[2] * s[2]) as u64;
        if self.n_volumes() == 1 {
            self.ensure_data()?;
            let v = self.scaled_f32(self.raw(), index as usize) as f64;
            return Ok((vec![Some(v).filter(|v| v.is_finite())], true));
        }
        // (A header can claim far more volumes than any file holds.)
        if self.n_volumes() > MAX_TIMECOURSE {
            bail!("too_large", "No time course for {} volumes (at most {MAX_TIMECOURSE}).", self.n_volumes());
        }
        let itemsize = self.header.dtype.itemsize();
        let mut items = Vec::new();
        let complete = self.store.timecourse(index, itemsize, &mut items)?;
        let values = items.iter().map(|item| item.and_then(|b| Some(self.scaled_f32(&b[..itemsize], 0) as f64).filter(|v| v.is_finite()))).collect();
        Ok((values, complete))
    }

    pub fn ensure_data(&mut self) -> Result<()> {
        if self.data.is_some() {
            return Ok(());
        }
        check_slice_size(self.shape3)?;
        if self.store.reads_all() {
            // Read whole (interleaved volumes, bits, detached files): the
            // volume shown is copied out of all the data.
            let Fetch::Ready(storage, offset) = self.store.volume(self.current)? else {
                bail!("internal", "volume not ready");
            };
            let len = self.n_voxels() * self.header.dtype.itemsize();
            let all = Err(PreviewError::new("bad_request", "Not a spectroscopy (NIfTI-MRS) file"));
            self.data = Some(Data { storage, offset, len, all });
            return Ok(());
        }
        let (h, f) = (&self.header, &self.file);
        // Spectroscopy needs every FID; when they cannot be read (too large,
        // truncated), the maps of volume 0 may still show. A spectrum that is
        // too long is refused before reading them.
        let all = match &self.mrs {
            Some(m) if m.points > crate::mrs::MAX_POINTS => Some(Err(too_long(m.points))),
            Some(_) => Some(source::load_all(f, h, self.stream, self.file_size, self.max_bytes)),
            None => None,
        };
        let (storage, offset, all) = match all {
            Some(Ok((storage, offset))) => (storage, offset, Ok(())),
            other => {
                let why = match other {
                    Some(Err(e)) => e,
                    _ => PreviewError::new("bad_request", "Not a spectroscopy (NIfTI-MRS) file"),
                };
                let (storage, offset) = source::load_volume0(f, h, self.stream, self.file_size, self.max_bytes)?;
                (storage, offset, Err(why))
            }
        };
        let len = self.n_voxels() * self.header.dtype.itemsize();
        if storage.bytes().len() < offset + len {
            bail!("corrupt_data", "Image data could not be read; the file is truncated.");
        }
        self.data = Some(Data { storage, offset, len, all });
        Ok(())
    }

    /// Bytes read from the file into memory (or mapped), once data are loaded.
    pub fn loaded_bytes(&self) -> Option<usize> {
        self.data.as_ref().map(|d| d.storage.bytes().len())
    }

    /// Spectrum of a voxel of a spectroscopy file.
    pub fn spectrum(&mut self, voxel: [usize; 3]) -> Result<Spectrum> {
        let Some(mrs) = self.mrs.clone() else { bail!("bad_request", "Not a spectroscopy (NIfTI-MRS) file") };
        if mrs.points > crate::mrs::MAX_POINTS {
            return Err(too_long(mrs.points));
        }
        if (0..3).any(|a| voxel[a] >= self.shape3[a]) {
            bail!("bad_request", "Voxel {:?} outside image {:?}", voxel, self.shape3);
        }
        self.ensure_data()?;
        let d = self.data.as_ref().expect("data loaded");
        if let Err(e) = &d.all {
            return Err(e.clone());
        }
        let raw = &d.storage.bytes()[d.offset..];
        Ok(Spectrum::compute(raw, self.header.dtype, self.header.endian, &self.header.shape, voxel, &mrs))
    }

    fn raw(&self) -> &[u8] {
        let d = self.data.as_ref().expect("data loaded");
        &d.storage.bytes()[d.offset..d.offset + d.len]
    }

    /// Complex data are shown as their magnitude (RGB is shown in colour).
    pub fn conversion_note(&self) -> Option<&'static str> {
        match self.header.dtype {
            DType::C64 | DType::C128 => Some("Complex data shown as magnitude."),
            _ => None,
        }
    }

    /// Converted datatypes (RGB luminance, complex magnitude) are display-only.
    fn converted(&self) -> bool {
        matches!(self.header.dtype, DType::Rgb24 | DType::Rgba32 | DType::C64 | DType::C128)
    }

    /// Scaled (physical) value as f32, the precision used for display.
    #[inline(always)]
    pub fn scaled_f32(&self, raw: &[u8], index: usize) -> f32 {
        if self.header.identity_scaling() || self.converted() {
            decode_f32(raw, index, self.header.dtype, self.header.endian)
        } else {
            let v = decode_f64(raw, index, self.header.dtype, self.header.endian);
            (v * self.header.slope + self.header.inter) as f32
        }
    }

    /// Fill `out` with the scaled values of a view slice (rows = screen y).
    /// On a resampled grid, values are interpolated trilinearly, or taken
    /// from the nearest voxel when `nearest` (labels); outside the image they
    /// are NaN (black).
    pub fn slice_values(&self, plan: &ViewPlan, index: usize, nearest: bool, out: &mut Vec<f32>) -> Result<()> {
        let raw = self.raw();
        let e = self.header.endian;
        let identity = self.header.identity_scaling() || self.converted();
        let (slope, inter) = (self.header.slope, self.header.inter);
        // Monomorphised fast paths for the common datatypes.
        macro_rules! typed {
            ($t:ty, $n:expr) => {{
                let get = |i: usize| -> f32 {
                    let mut a = [0u8; $n];
                    a.copy_from_slice(&raw[i * $n..i * $n + $n]);
                    let v = if e == Endian::Little { <$t>::from_le_bytes(a) } else { <$t>::from_be_bytes(a) };
                    if identity {
                        v as f32
                    } else {
                        (v as f64 * slope + inter) as f32
                    }
                };
                self.gather(plan, index, nearest, get, out)
            }};
        }
        match self.header.dtype {
            DType::U8 => typed!(u8, 1),
            DType::I8 => typed!(i8, 1),
            DType::I16 => typed!(i16, 2),
            DType::U16 => typed!(u16, 2),
            DType::I32 => typed!(i32, 4),
            DType::U32 => typed!(u32, 4),
            DType::F32 => typed!(f32, 4),
            DType::F64 => typed!(f64, 8),
            _ => self.gather(plan, index, nearest, |i| self.scaled_f32(raw, i), out),
        }
    }

    fn strides(&self) -> [usize; 3] {
        [1, self.shape3[0], self.shape3[0] * self.shape3[1]]
    }

    fn gather<F: Fn(usize) -> f32>(&self, plan: &ViewPlan, index: usize, nearest: bool, get: F, out: &mut Vec<f32>) -> Result<()> {
        let strides = self.strides();
        out.clear();
        out.try_reserve_exact(plan.width * plan.height).map_err(|_| out_of_memory())?;
        let grid = &plan.grid;
        if grid.resampled {
            let at = |v: [usize; 3]| v[0] * strides[0] + v[1] * strides[1] + v[2] * strides[2];
            for row in 0..plan.height {
                for col in 0..plan.width {
                    let v = grid.to_voxel(plan.grid_point(index, col, row));
                    let x = if nearest {
                        grid.nearest(v).map(|ijk| get(at(ijk)))
                    } else {
                        grid.taps(v).map(|t| t.trilinear(strides, |i| get(i) as f64) as f32)
                    };
                    out.push(x.unwrap_or(f32::NAN));
                }
            }
            return Ok(());
        }
        let base = index * strides[plan.slice_axis];
        let (sh, sv) = (strides[plan.h_axis], strides[plan.v_axis]);
        for row in 0..plan.height {
            let v = if plan.v_flip { plan.height - 1 - row } else { row };
            let row_base = base + v * sv;
            if plan.h_flip {
                for col in (0..plan.width).rev() {
                    out.push(get(row_base + col * sh));
                }
            } else {
                for col in 0..plan.width {
                    out.push(get(row_base + col * sh));
                }
            }
        }
        Ok(())
    }

    pub fn is_rgb(&self) -> bool {
        matches!(self.header.dtype, DType::Rgb24 | DType::Rgba32)
    }

    /// RGB8 pixels of a view slice of an RGB image (interpolated per channel
    /// on a resampled grid, black outside the image).
    pub fn slice_rgb(&self, plan: &ViewPlan, index: usize, out: &mut Vec<u8>) -> Result<()> {
        let raw = self.raw();
        let n = self.header.dtype.itemsize();
        let strides = self.strides();
        let grid = &plan.grid;
        out.clear();
        out.try_reserve_exact(plan.width * plan.height * 3).map_err(|_| out_of_memory())?;
        for row in 0..plan.height {
            for col in 0..plan.width {
                let g = plan.grid_point(index, col, row);
                if !grid.resampled {
                    let o = (g[0] * strides[0] + g[1] * strides[1] + g[2] * strides[2]) * n;
                    out.extend_from_slice(&raw[o..o + 3]);
                } else if let Some(t) = grid.taps(grid.to_voxel(g)) {
                    for ch in 0..3 {
                        let c = t.trilinear(strides, |i| raw[i * n + ch] as f64);
                        out.push((c + 0.5).floor().clamp(0.0, 255.0) as u8);
                    }
                } else {
                    out.extend_from_slice(&[0, 0, 0]);
                }
            }
        }
        Ok(())
    }

    /// The R, G, B bytes of a voxel of an RGB image.
    pub fn rgb_at(&mut self, ijk: [usize; 3]) -> Result<Option<[u8; 3]>> {
        self.ensure_data()?;
        if !self.is_rgb() || (0..3).any(|a| ijk[a] >= self.shape3[a]) {
            return Ok(None);
        }
        let s = self.strides();
        let o = (ijk[0] * s[0] + ijk[1] * s[1] + ijk[2] * s[2]) * self.header.dtype.itemsize();
        let raw = self.raw();
        Ok(Some([raw[o], raw[o + 1], raw[o + 2]]))
    }

    /// Approximate numeric value for callers using the grayscale pipeline.
    /// Readouts and categorical operations must use `exact_value_at`.
    pub fn value_at(&mut self, ijk: [i64; 3]) -> Result<Option<f64>> {
        Ok(self.exact_value_at(ijk)?.map(VoxelValue::as_f64))
    }

    pub fn exact_value_at(&mut self, ijk: [i64; 3]) -> Result<Option<VoxelValue>> {
        self.ensure_data()?;
        let mut idx = 0usize;
        let strides = [1usize, self.shape3[0], self.shape3[0] * self.shape3[1]];
        for a in 0..3 {
            if ijk[a] < 0 || ijk[a] as usize >= self.shape3[a] {
                bail!("bad_request", "Voxel {:?} outside image {:?}", ijk, self.shape3);
            }
            idx += ijk[a] as usize * strides[a];
        }
        let v = self.exact_value(self.raw(), idx);
        Ok(if v.is_finite() { Some(v) } else { None })
    }

    /// Stored scalars retain their integer type, including all 64-bit values.
    fn stored_value(&self, raw: &[u8], i: usize) -> VoxelValue {
        let e = self.header.endian;
        let integer = match self.header.dtype {
            DType::I64 => Some(if e == Endian::Little {
                i64::from_le_bytes(raw[i * 8..i * 8 + 8].try_into().unwrap())
            } else {
                i64::from_be_bytes(raw[i * 8..i * 8 + 8].try_into().unwrap())
            } as i128),
            DType::U64 => Some(if e == Endian::Little {
                u64::from_le_bytes(raw[i * 8..i * 8 + 8].try_into().unwrap())
            } else {
                u64::from_be_bytes(raw[i * 8..i * 8 + 8].try_into().unwrap())
            } as i128),
            DType::U8 | DType::I8 | DType::I16 | DType::U16 | DType::I32 | DType::U32 => Some(decode_f64(raw, i, self.header.dtype, e) as i128),
            _ => None,
        };
        integer.map(VoxelValue::Integer).unwrap_or_else(|| VoxelValue::Float(decode_f64(raw, i, self.header.dtype, e)))
    }

    /// Unscaled scalars retain their stored precision; converted/scaled data
    /// use the float32 physical values of the display pipeline.
    #[inline(always)]
    fn exact_value(&self, raw: &[u8], i: usize) -> VoxelValue {
        if self.header.identity_scaling() && !self.converted() {
            self.stored_value(raw, i)
        } else {
            VoxelValue::Float(self.scaled_f32(raw, i) as f64)
        }
    }

    /// Exact nearest-voxel label values, streamed directly to the renderer.
    /// No expanded scalar buffer is allocated for a large slice.
    pub fn slice_labels<'a>(&'a self, plan: &'a ViewPlan, index: usize) -> impl ExactSizeIterator<Item = VoxelValue> + 'a {
        let raw = self.raw();
        let strides = self.strides();
        let grid = &plan.grid;
        (0..plan.width * plan.height).map(move |i| {
            let g = plan.grid_point(index, i % plan.width, i / plan.width);
            let v = if grid.resampled { grid.nearest(grid.to_voxel(g)) } else { Some(g) };
            v.map_or(VoxelValue::Float(f64::NAN), |v| self.exact_value(raw, v[0] * strides[0] + v[1] * strides[1] + v[2] * strides[2]))
        })
    }

    /// Where the labels of a segmentation are: the centre of mass of its
    /// labelled voxels (voxel coordinates), and how many labelled voxels each
    /// index along each axis holds. None for an image that is not a label
    /// map, or has no label. Counted once per volume shown.
    pub fn label_extent(&mut self) -> Result<Option<LabelExtent>> {
        if !self.stats()?.labels.is_labels {
            return Ok(None);
        }
        if let Some((volume, extent)) = &self.label_extent {
            if *volume == self.current {
                return Ok(extent.clone());
            }
        }
        let extent = self.count_label_extent();
        self.label_extent = Some((self.current, extent.clone()));
        Ok(extent)
    }

    fn count_label_extent(&self) -> Option<LabelExtent> {
        let raw = self.raw();
        let [nx, ny, _] = self.shape3;
        let mut planes = [vec![0u64; self.shape3[0]], vec![0u64; self.shape3[1]], vec![0u64; self.shape3[2]]];
        let mut sum = [0f64; 3];
        let mut n = 0u64;
        for i in 0..self.n_voxels() {
            let v = self.exact_value(raw, i);
            if !v.is_finite() || v.is_zero() {
                continue;
            }
            let ijk = [i % nx, i / nx % ny, i / (nx * ny)];
            for a in 0..3 {
                planes[a][ijk[a]] += 1;
                sum[a] += ijk[a] as f64;
            }
            n += 1;
        }
        if n == 0 {
            return None;
        }
        Some((sum.map(|s| s / n as f64), planes))
    }

    /// How many voxels of the volume shown hold signal, at each index along
    /// each axis of `grid` (the grid of the views: the voxels' own, or for
    /// an oblique image the one along the anatomical axes, where a voxel is
    /// counted at the grid point nearest to its centre). In a label map: the
    /// labelled voxels. In any other image: the voxels above the darkest
    /// twentieth of the automatic window (not of a window set by hand, which
    /// would move them). None when no voxel does, for an image of one value,
    /// and for one drawn inverted (a DICOM image in MONOCHROME1, whose
    /// background is its brightest value).
    ///
    /// One voxel in `stride` is read along each axis (all of them with 1):
    /// a large image is not read whole for this. (The labels of a
    /// segmentation on its own grid are counted once for several uses, all
    /// of them.)
    pub fn signal_profiles(&mut self, grid: &Grid, stride: usize) -> Result<Option<[Vec<u64>; 3]>> {
        let stride = stride.max(1);
        let inverted = self.inverted();
        let stats = self.stats()?;
        let labels = stats.labels.is_labels;
        if !labels && (stats.window.status != crate::window::Status::Ok || inverted) {
            return Ok(None);
        }
        let edge = (stats.window.low + SIGNAL_FLOOR * (stats.window.high - stats.window.low)) as f32;
        if labels && !grid.resampled {
            return Ok(self.label_extent()?.map(|(_, planes)| planes));
        }
        let raw = self.raw();
        // (A NaN is not above the edge: no signal.)
        let signal = |i: usize| {
            if labels {
                let v = self.exact_value(raw, i);
                v.is_finite() && !v.is_zero()
            } else {
                self.scaled_f32(raw, i) > edge
            }
        };
        let [nx, ny, nz] = self.shape3;
        let mut planes = grid.shape.map(|n| vec![0u64; n]);
        let mut any = false;
        if !grid.resampled {
            for z in (0..nz).step_by(stride) {
                for y in (0..ny).step_by(stride) {
                    let first = nx * (y + ny * z);
                    let mut row = 0u64;
                    for x in (0..nx).step_by(stride) {
                        if signal(first + x) {
                            planes[0][x] += 1;
                            row += 1;
                        }
                    }
                    planes[1][y] += row;
                    planes[2][z] += row;
                    any |= row > 0;
                }
            }
            return Ok(any.then_some(planes));
        }
        // Voxel coordinates to grid coordinates: through the world, along
        // whose axes the grid lies.
        let (a, g) = (&self.affine, &grid.affine);
        let to_grid = |r: usize, v: [f64; 3]| (a[r][0] * v[0] + a[r][1] * v[1] + a[r][2] * v[2] + a[r][3] - g[r][3]) / g[r][r];
        let step = [0, 1, 2].map(|r| a[r][0] / g[r][r]);
        let last = grid.shape.map(|n| (n - 1) as f64);
        for z in (0..nz).step_by(stride) {
            for y in (0..ny).step_by(stride) {
                let first = nx * (y + ny * z);
                let start = [0, 1, 2].map(|r| to_grid(r, [0.0, y as f64, z as f64]));
                for x in (0..nx).step_by(stride) {
                    if signal(first + x) {
                        for r in 0..3 {
                            let at = (start[r] + step[r] * x as f64).round();
                            // (A NaN from a degenerate affine counts at 0.)
                            planes[r][at.clamp(0.0, last[r]) as usize] += 1;
                        }
                        any = true;
                    }
                }
            }
        }
        Ok(any.then_some(planes))
    }

    /// The exact value of voxel `ijk` of the volume shown (its data loaded,
    /// the voxel inside the image).
    pub fn exact_at(&self, ijk: [usize; 3]) -> VoxelValue {
        let s = self.strides();
        self.exact_value(self.raw(), ijk[0] * s[0] + ijk[1] * s[1] + ijk[2] * s[2])
    }

    /// The physical value between voxels of the volume shown (its data
    /// loaded), at the weights `taps` of its own voxel grid.
    pub fn interpolated(&self, taps: &orientation::Taps) -> f32 {
        let raw = self.raw();
        taps.trilinear(self.strides(), |i| self.scaled_f32(raw, i) as f64) as f32
    }

    /// Every label of the volume shown with its number of voxels (one pass;
    /// at most `MAX_LISTED_LABELS` different values are counted). Returns
    /// whether every label was counted.
    pub fn label_counts(&mut self) -> Result<(Vec<(VoxelValue, u64)>, bool)> {
        self.ensure_data()?;
        let raw = self.raw();
        let mut counts: std::collections::HashMap<(u8, u128), (VoxelValue, u64)> = std::collections::HashMap::new();
        let mut complete = true;
        for i in 0..self.n_voxels() {
            let v = self.exact_value(raw, i);
            if !v.is_finite() || v.is_zero() {
                continue;
            }
            let full = counts.len() >= MAX_LISTED_LABELS;
            match counts.get_mut(&v.key()) {
                Some(c) => c.1 += 1,
                None if !full => {
                    counts.insert(v.key(), (v, 1));
                }
                None => complete = false,
            }
        }
        let mut out: Vec<(VoxelValue, u64)> = counts.into_values().collect();
        out.sort_by(|a, b| {
            if a.0.less_than(b.0) {
                std::cmp::Ordering::Less
            } else if b.0.less_than(a.0) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        Ok((out, complete))
    }

    /// Volume of one voxel in mm³ (|det| of the affine; spatial units taken
    /// as mm when the header does not give them).
    pub fn voxel_volume_mm3(&self) -> f64 {
        let a = &self.affine;
        let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1]) - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
            + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
        let mm = self.mm_per_unit();
        det.abs() * mm * mm * mm
    }

    /// Millimetres per spatial unit of the header (mm when it gives none).
    pub fn mm_per_unit(&self) -> f64 {
        match self.header.space_units() {
            "meter" => 1e3,
            "micron" => 1e-3,
            _ => 1.0,
        }
    }

    /// Number of voxels of volume 0 whose displayed value equals `value`
    /// (one pass over the data, cached per value).
    pub fn count_equal(&mut self, value: impl Into<VoxelValue>) -> Result<u64> {
        self.ensure_data()?;
        let value = value.into();
        let key = value.key();
        if let Some(&n) = self.counts.get(&(self.current, key)) {
            return Ok(n);
        }
        let raw = self.raw();
        let e = self.header.endian;
        let identity = self.header.identity_scaling() && !self.converted();
        macro_rules! typed {
            ($t:ty, $n:expr, $target:expr) => {{
                let target: $t = $target;
                raw.chunks_exact($n)
                    .filter(|c| {
                        let a: [u8; $n] = (*c).try_into().unwrap();
                        let v = if e == Endian::Little { <$t>::from_le_bytes(a) } else { <$t>::from_be_bytes(a) };
                        v == target
                    })
                    .count() as u64
            }};
        }
        macro_rules! integer {
            ($t:ty, $n:expr) => {{
                if key.0 == 0 {
                    match <$t>::try_from(key.1 as i128) {
                        Ok(target) => typed!($t, $n, target),
                        Err(_) => 0,
                    }
                } else {
                    0
                }
            }};
        }
        let target = value.as_f64();
        let n = match self.header.dtype {
            DType::U8 if identity => integer!(u8, 1),
            DType::I8 if identity => integer!(i8, 1),
            DType::I16 if identity => integer!(i16, 2),
            DType::U16 if identity => integer!(u16, 2),
            DType::I32 if identity => integer!(i32, 4),
            DType::U32 if identity => integer!(u32, 4),
            DType::I64 if identity => integer!(i64, 8),
            DType::U64 if identity => integer!(u64, 8),
            DType::F64 if identity && VoxelValue::Float(target) == value => typed!(f64, 8, target),
            _ if VoxelValue::Float(target as f32 as f64) != value => 0,
            DType::F32 if identity => typed!(f32, 4, target as f32),
            _ => (0..self.n_voxels()).filter(|&i| self.scaled_f32(raw, i) == target as f32).count() as u64,
        };
        self.counts.insert((self.current, key), n);
        Ok(n)
    }

    // (The entry API cannot hold the map while the statistics are computed on self.)
    #[allow(clippy::map_entry)]
    pub fn stats(&mut self) -> Result<&Stats> {
        if !self.stats.contains_key(&self.current) {
            self.ensure_data()?;
            let s = self.compute_stats()?;
            if self.current == 0 {
                self.first_window = Some(s.window);
            }
            self.stats.insert(self.current, s);
        }
        Ok(&self.stats[&self.current])
    }

    /// Percentiles of the automatic window (0 ≤ low < high ≤ 100).
    pub fn set_percentiles(&mut self, low: f64, high: f64) -> Result<()> {
        if !(low.is_finite() && high.is_finite() && 0.0 <= low && low < high && high <= 100.0) {
            bail!("bad_request", "Window percentiles must satisfy 0 <= low < high <= 100");
        }
        if (low, high) != self.percentiles {
            self.percentiles = (low, high);
            self.stats.clear();
            self.first_window = None;
        }
        Ok(())
    }

    /// How label maps are coloured (see `label_colors`), and a user table.
    pub fn set_label_colors(&mut self, scheme: &'static str, table: Option<crate::lut::Table>) {
        self.label_colors = scheme;
        self.custom_lut = table.map(std::sync::Arc::new);
        self.stats.clear();
    }

    /// The colour table of the label map shown (FreeSurfer's, the user's,
    /// or the `_dseg.tsv` of the dataset), None for the generic palette.
    pub fn label_table(&self) -> Option<&crate::lut::Table> {
        let labels = &self.stats.get(&self.current)?.labels;
        match labels.scheme {
            "freesurfer" => Some(crate::lut::freesurfer()),
            "custom" => self.custom_lut.as_deref(),
            // Over what the image has without it: FreeSurfer's table for one
            // of its parcellations.
            "sidecar" => self.sidecar_luts.as_deref().map(|t| &t[crate::lut::looks_like_freesurfer(&labels.ids) as usize]),
            _ => None,
        }
    }

    pub fn set_window_policy(&mut self, policy: WindowPolicy) {
        self.window_policy = policy;
    }

    pub fn window_policy(&self) -> WindowPolicy {
        self.window_policy
    }

    /// A window chosen by the user (None: back to the automatic one).
    pub fn set_window(&mut self, window: Option<(f64, f64)>) -> Result<()> {
        self.window_override = match window {
            None => None,
            Some((low, high)) if low.is_finite() && high.is_finite() && low < high => Some(Window { low, high, status: window::Status::Ok }),
            Some(_) => bail!("bad_request", "A window needs finite low < high"),
        };
        Ok(())
    }

    pub fn window_overridden(&self) -> bool {
        self.window_override.is_some()
    }

    /// Whether the window a DICOM file gives is used (else the automatic one).
    pub fn set_use_file_window(&mut self, on: bool) {
        self.use_file_window = on;
    }

    fn file_window(&self) -> Option<Window> {
        self.file_window.filter(|_| self.use_file_window)
    }

    /// Where the window shown comes from: "manual", "file", "first" or "auto".
    pub fn window_source(&self) -> &'static str {
        if self.window_override.is_none() && self.file_window().is_some() {
            return "file";
        }
        window_source(self.window_policy, self.window_overridden())
    }

    /// Low values are shown white (DICOM MONOCHROME1).
    pub fn inverted(&self) -> bool {
        self.header.dicom.as_ref().is_some_and(|d| d.inverted)
    }

    /// The window grey levels are drawn with: the user's, else the file's
    /// (DICOM), else that of the first volume (policy First), else that of
    /// the volume shown.
    pub fn display_window(&mut self) -> Result<Window> {
        if let Some(w) = self.window_override {
            return Ok(w);
        }
        if let Some(w) = self.file_window() {
            return Ok(w);
        }
        let own = self.stats()?.window;
        Ok(match (self.window_policy, self.first_window) {
            (WindowPolicy::First, Some(first)) if first.status == window::Status::Ok => first,
            _ => own,
        })
    }

    pub fn stats_if_loaded(&self) -> Option<&Stats> {
        self.stats.get(&self.current)
    }

    fn compute_stats(&self) -> Result<Stats> {
        let raw = self.raw();
        let n = self.n_voxels();
        let dtype = self.header.dtype;
        let e = self.header.endian;
        let step = n.div_ceil(MAX_SAMPLES).max(1);
        let sample_scaled = self.sample(raw, n, step)?;

        // The window, the label detection and the NaN count are independent:
        // run the last two on helper threads.
        let float_like = dtype.is_float() || self.converted();
        let identity = self.header.identity_scaling() && !self.converted();
        let detect = || {
            labels::detect(
                |i| self.stored_value(raw, i),
                self.shape3,
                (0..n).step_by(step).map(|i| self.stored_value(raw, i)),
                identity,
                self.header.intent_code,
            )
        };
        let count_nan = || {
            if !float_like {
                (0, true)
            } else if n <= 64 << 20 {
                (count_non_finite(raw, n, dtype, e), true)
            } else {
                let bad = sample_scaled.iter().filter(|v| !v.is_finite()).count() as f64;
                ((bad * n as f64 / sample_scaled.len().max(1) as f64).round() as u64, false)
            }
        };
        // A thread that cannot start (memory or thread limits) runs here instead.
        let (window, label_info, (non_finite, exact)) = std::thread::scope(|scope| {
            let labels = std::thread::Builder::new().spawn_scoped(scope, detect);
            let nan = std::thread::Builder::new().spawn_scoped(scope, count_nan);
            let window = window::compute_with(&sample_scaled, self.percentiles.0, self.percentiles.1);
            let label_info = match labels {
                Ok(t) => t.join().unwrap_or(labels::NOT_LABELS),
                Err(_) => detect(),
            };
            let nan = match nan {
                Ok(t) => t.join().unwrap_or((0, false)),
                Err(_) => count_nan(),
            };
            (window, label_info, nan)
        });
        let window = window?;
        // DICOM images are intensities (few distinct values in a small or
        // quantised image are not labels), except segmentations (SEG).
        let mut label_info =
            if self.header.format == crate::image::Format::Dicom && self.header.intent_code != 1002 { labels::NOT_LABELS } else { label_info };
        if label_info.is_labels && !label_info.binary {
            label_info.scheme = if self.custom_lut.is_some() {
                "custom"
            } else {
                match self.label_colors {
                    "freesurfer" => "freesurfer",
                    "random" => "random",
                    // The dataset's own table, when it has one.
                    _ if self.beside.labels.is_some() => "sidecar",
                    _ if crate::lut::looks_like_freesurfer(&label_info.ids) => "freesurfer",
                    _ => "random",
                }
            };
        }

        let mut min: Option<VoxelValue> = None;
        let mut max: Option<VoxelValue> = None;
        for (j, &scaled) in sample_scaled.iter().enumerate() {
            let v = if identity { self.stored_value(raw, j * step) } else { VoxelValue::Float(scaled as f64) };
            if v.is_finite() {
                if min.is_none_or(|m| v.less_than(m)) {
                    min = Some(v);
                }
                if max.is_none_or(|m| m.less_than(v)) {
                    max = Some(v);
                }
            }
        }
        let mut notes: Vec<String> = match (&self.mrs, self.conversion_note()) {
            (Some(_), _) if n == 1 => Vec::new(),
            (Some(_), _) => vec!["Maps show the magnitude of the first time point.".to_string()],
            (None, note) => note.map(|s| vec![s.to_string()]).unwrap_or_default(),
        };
        if let Some(d) = &self.header.layout.decoder {
            notes.extend(d.0.notes());
        }
        match window.status {
            _ if self.mrs.is_some() && n == 1 => {} // a single voxel is "constant"
            window::Status::NoFinite => notes.push("Volume contains no finite values.".into()),
            window::Status::Constant if min != max => {
                if !label_info.is_labels {
                    notes.push("Values differ below grayscale display precision.".into());
                }
            }
            window::Status::Constant => {
                let value = min
                    .map(VoxelValue::to_json)
                    .map(|v| match v {
                        Value::String(s) => s,
                        _ => fmt_g(window.low),
                    })
                    .unwrap_or_else(|| fmt_g(window.low));
                notes.push(format!("Constant volume (value {value})."));
            }
            window::Status::Ok => {}
        }
        if non_finite > 0 {
            notes.push(format!("{}{} NaN/Inf voxels (shown black).", if exact { "" } else { "≈" }, non_finite));
        }
        let json_value = |v: VoxelValue| if label_info.is_labels { v.to_label_json() } else { v.to_json() };
        let (min, max) = (min.map(json_value), max.map(json_value));
        // The values, for grey levels (a label map may be shown in them too);
        // not the colours of an RGB image.
        let histogram = if self.is_rgb() { None } else { Histogram::of(&sample_scaled) };
        Ok(Stats { window, labels: label_info, non_finite, non_finite_exact: exact, min, max, notes, histogram })
    }

    /// Strided sample of physical values (f32, for the window).
    #[allow(clippy::int_plus_one)] // `off + $n <= len` reads as "one more item fits"
    fn sample(&self, raw: &[u8], n: usize, step: usize) -> Result<Vec<f32>> {
        let count = n.div_ceil(step);
        let mut scaled: Vec<f32> = Vec::new();
        scaled.try_reserve_exact(count).map_err(|_| out_of_memory())?;
        let identity = self.header.identity_scaling() || self.converted();
        let (slope, inter) = (self.header.slope, self.header.inter);
        let e = self.header.endian;
        macro_rules! typed {
            ($t:ty, $n:expr) => {{
                let mut off = 0usize;
                let stride = step * $n;
                while off + $n <= raw.len() {
                    let mut a = [0u8; $n];
                    a.copy_from_slice(&raw[off..off + $n]);
                    let v = if e == Endian::Little { <$t>::from_le_bytes(a) } else { <$t>::from_be_bytes(a) };
                    scaled.push(if identity { v as f32 } else { (v as f64 * slope + inter) as f32 });
                    off += stride;
                }
            }};
        }
        match self.header.dtype {
            DType::U8 => typed!(u8, 1),
            DType::I8 => typed!(i8, 1),
            DType::I16 => typed!(i16, 2),
            DType::U16 => typed!(u16, 2),
            DType::I32 => typed!(i32, 4),
            DType::U32 => typed!(u32, 4),
            DType::F32 => typed!(f32, 4),
            _ => {
                for i in (0..n).step_by(step) {
                    scaled.push(self.scaled_f32(raw, i));
                }
            }
        }
        Ok(scaled)
    }
}

fn count_non_finite(raw: &[u8], n: usize, dtype: DType, e: Endian) -> u64 {
    match dtype {
        DType::F32 => raw
            .chunks_exact(4)
            .filter(|c| {
                let a = [c[0], c[1], c[2], c[3]];
                !(if e == Endian::Little { f32::from_le_bytes(a) } else { f32::from_be_bytes(a) }).is_finite()
            })
            .count() as u64,
        DType::F64 => raw
            .chunks_exact(8)
            .filter(|c| {
                let a: [u8; 8] = (*c).try_into().unwrap();
                !(if e == Endian::Little { f64::from_le_bytes(a) } else { f64::from_be_bytes(a) }).is_finite()
            })
            .count() as u64,
        _ => (0..n).filter(|&i| !decode_f32(raw, i, dtype, e).is_finite()).count() as u64,
    }
}

/// Python's `format(x, "g")`.
pub fn fmt_g(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    let exp = x.abs().log10().floor() as i32;
    if (-4..6).contains(&exp) {
        let decimals = (5 - exp).max(0) as usize;
        let s = format!("{:.*}", decimals, x);
        let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
        s
    } else {
        let s = format!("{:.5e}", x);
        let (m, ex) = s.split_once('e').unwrap();
        let m = if m.contains('.') { m.trim_end_matches('0').trim_end_matches('.') } else { m };
        let ex: i32 = ex.parse().unwrap();
        format!("{m}e{}{:02}", if ex < 0 { '-' } else { '+' }, ex.abs())
    }
}

macro_rules! read_le_be {
    ($raw:expr, $off:expr, $t:ty, $n:expr, $e:expr) => {{
        let mut a = [0u8; $n];
        a.copy_from_slice(&$raw[$off..$off + $n]);
        if $e == Endian::Little {
            <$t>::from_le_bytes(a)
        } else {
            <$t>::from_be_bytes(a)
        }
    }};
}

/// Stored value of voxel `i` as f32 (display precision). RGB → luminance,
/// complex → magnitude.
#[inline(always)]
fn out_of_memory() -> PreviewError {
    PreviewError::new("too_large", "Not enough memory to preview this image.")
}

fn too_long(points: usize) -> PreviewError {
    PreviewError::new("too_large", format!("Spectrum too long to preview ({points} points, limit {}).", crate::mrs::MAX_POINTS))
}

pub fn decode_f32(raw: &[u8], i: usize, dtype: DType, e: Endian) -> f32 {
    let o = i * dtype.itemsize();
    match dtype {
        DType::U8 => raw[o] as f32,
        DType::I8 => raw[o] as i8 as f32,
        DType::I16 => read_le_be!(raw, o, i16, 2, e) as f32,
        DType::U16 => read_le_be!(raw, o, u16, 2, e) as f32,
        DType::I32 => read_le_be!(raw, o, i32, 4, e) as f32,
        DType::U32 => read_le_be!(raw, o, u32, 4, e) as f32,
        DType::I64 => read_le_be!(raw, o, i64, 8, e) as f32,
        DType::U64 => read_le_be!(raw, o, u64, 8, e) as f32,
        DType::F32 => read_le_be!(raw, o, f32, 4, e),
        DType::F64 => read_le_be!(raw, o, f64, 8, e) as f32,
        DType::C64 => {
            let re = read_le_be!(raw, o, f32, 4, e);
            let im = read_le_be!(raw, o + 4, f32, 4, e);
            re.hypot(im)
        }
        DType::C128 => {
            let re = read_le_be!(raw, o, f64, 8, e);
            let im = read_le_be!(raw, o + 8, f64, 8, e);
            re.hypot(im) as f32
        }
        DType::Rgb24 | DType::Rgba32 => 0.299f32 * raw[o] as f32 + 0.587f32 * raw[o + 1] as f32 + 0.114f32 * raw[o + 2] as f32,
    }
}

/// Stored value of voxel `i` as f64 (used for label detection, like numpy).
#[inline(always)]
pub fn decode_f64(raw: &[u8], i: usize, dtype: DType, e: Endian) -> f64 {
    let o = i * dtype.itemsize();
    match dtype {
        DType::I32 => read_le_be!(raw, o, i32, 4, e) as f64,
        DType::U32 => read_le_be!(raw, o, u32, 4, e) as f64,
        DType::I64 => read_le_be!(raw, o, i64, 8, e) as f64,
        DType::U64 => read_le_be!(raw, o, u64, 8, e) as f64,
        DType::F64 => read_le_be!(raw, o, f64, 8, e),
        DType::C128 => {
            let re = read_le_be!(raw, o, f64, 8, e);
            let im = read_le_be!(raw, o + 8, f64, 8, e);
            re.hypot(im) as f32 as f64
        }
        _ => decode_f32(raw, i, dtype, e) as f64,
    }
}

impl From<std::num::TryFromIntError> for PreviewError {
    fn from(_: std::num::TryFromIntError) -> Self {
        PreviewError::new("too_large", "Value out of range")
    }
}
