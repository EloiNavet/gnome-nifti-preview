//! Command-line options.

use std::path::PathBuf;

use gnome_nifti_preview::orientation::{MODES, VIEWS};
use gnome_nifti_preview::render::COLORMAPS;
use gnome_nifti_preview::window::PALETTES;

use crate::caps::Graphics;
use crate::color::Depth;

pub const USAGE: &str = "\
usage: nitty [OPTIONS] FILE...

Shows medical images in the terminal: NIfTI, FreeSurfer MGH/MGZ, MRtrix,
NRRD, MetaImage and DICOM (a file, its series, a folder or a DICOMDIR).
Interactive when run in a terminal; prints a quick look with -p, or when the
output is not a terminal.

  -p, --print            print the three views and return
      --montage V        print view V (coronal, sagittal or axial) of every
                         file as a sheet of tiles, each under its name
      --columns N        tiles in a row of the montage (default: what fits)
      --png FILE         write the quick look of one image, or the montage,
                         as a PNG picture into FILE instead of printing it
  -i, --interactive      the interactive viewer, even with -p
      --compare A B      two images side by side in the viewer, the cursor of
                         one on the same point of the other (a real and a
                         synthetic image, two sessions, an image and its
                         processed version)
      --view V           coronal, sagittal, axial or all (default)
      --at I,J,K         cursor at this voxel (default: the centre, or the
                         labels of a segmentation)
      --slice N          slice N of the view chosen with --view
      --volume K         volume K of a 4D image
      --mip              each view the maximum along its axis (a maximum
                         intensity projection) of the whole image
      --slab MM          ... of a slab MM thick about the cursor's slice
      --mode M           neurological (default), radiological or stored
      --colormap C       auto (default), gray, labels or rgb
      --palette P        gray (default), hot, inferno or viridis
      --window LOW,HIGH  grey levels from LOW to HIGH
      --percentiles L,H  automatic window between these percentiles (0.5,99.5)
      --labels L         label colours: auto, freesurfer or random
      --lut FILE         label colours and names (FreeSurferColorLUT format)
      --overlay FILE     a second image over the first, placed by its
                         orientation: a segmentation in its labels' colours,
                         or intensities (a PET over an MRI) in a palette
      --overlay-opacity X  how much of the overlay shows, 0 to 1 (0.5)
      --overlay-palette P  palette of an overlay of intensities (hot)
      --protocol P       auto, kitty, sixel, iterm2, octants, blocks or ascii
      --layout L         inline (default: the views in a row or stacked,
                         whichever shows them largest) or grid (coronal and
                         sagittal above, axial below, the panel beside it)
      --crosshair W      where an image protocol shows the crosshair: margins
                         (default: marks beside the views) or image (in the
                         pictures, sent again whenever the cursor moves)
      --colors C         auto, truecolor, 256 or 16
      --width COLS       width of the quick look (default: the terminal's)
      --info             also print the metadata
      --legend           also print the labels of a segmentation
      --patient          show who a DICOM image is of
      --no-series        a DICOM file alone, without its series
      --no-crop          the whole field of view (default: the part of the
                         image that holds signal, with a little room)
      --no-mouse         leave the mouse to the terminal
  -h, --help             this help
  -V, --version          the version

Environment: NITTY_PROTOCOL, NITTY_COLORS and NITTY_LAYOUT set the defaults
of --protocol, --colors and --layout; NIFTI_PREVIEW_MAX_BYTES bounds the
memory of an image, NIFTI_PREVIEW_CACHE_BYTES that of the slices kept for
each file (64 MiB).";

/// Options of a run.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub files: Vec<PathBuf>,
    pub print: bool,
    pub interactive: bool,
    /// The view every file is shown in, as a sheet of tiles.
    pub montage: Option<&'static str>,
    pub columns: Option<usize>,
    /// The picture file the quick look or the montage is written to.
    pub png: Option<PathBuf>,
    /// None: all views (or the one a single-slice image has).
    pub view: Option<&'static str>,
    pub at: Option<[i64; 3]>,
    pub slice: Option<usize>,
    pub volume: Option<usize>,
    pub mode: &'static str,
    pub colormap: &'static str,
    pub palette: &'static str,
    pub window: Option<(f64, f64)>,
    pub percentiles: Option<(f64, f64)>,
    pub labels: &'static str,
    pub lut: Option<PathBuf>,
    /// A second image laid over each image shown.
    pub overlay: Option<PathBuf>,
    /// The two files are shown side by side, their cursors linked.
    pub compare: bool,
    /// The views start as maximum projections: of the whole image
    /// (`Some(None)`, --mip) or of a slab so many mm thick (--slab).
    pub projection: Option<Option<f64>>,
    pub overlay_opacity: f32,
    pub overlay_palette: &'static str,
    pub graphics: Option<Graphics>,
    pub depth: Option<Depth>,
    pub width: Option<usize>,
    pub info: bool,
    pub legend: bool,
    pub patient: bool,
    pub no_series: bool,
    /// The whole field of view, not the box of the signal.
    pub no_crop: bool,
    pub no_mouse: bool,
    /// The three views of the viewer in a grid, its panel in the fourth cell.
    pub grid: bool,
    /// With an image protocol, the crosshair is drawn in the pictures (sent
    /// again at each move) and not marked in the margins.
    pub crosshair_in_image: bool,
    /// The panel and readout as JSON (for the tests against the Sushi viewer).
    pub panel_json: bool,
    /// Bytes of voxel data an image may take (NIFTI_PREVIEW_MAX_BYTES, read
    /// once by `main`, before the terminal is taken).
    pub max_bytes: u64,
    /// Bytes of drawn slices kept for each file (NIFTI_PREVIEW_CACHE_BYTES,
    /// read with `max_bytes`).
    pub cache_bytes: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            files: Vec::new(),
            print: false,
            interactive: false,
            montage: None,
            columns: None,
            png: None,
            view: None,
            at: None,
            slice: None,
            volume: None,
            mode: "neurological",
            colormap: "auto",
            palette: "gray",
            window: None,
            percentiles: None,
            labels: "auto",
            lut: None,
            overlay: None,
            compare: false,
            projection: None,
            overlay_opacity: 0.5,
            overlay_palette: "hot",
            graphics: None,
            depth: None,
            width: None,
            info: false,
            legend: false,
            patient: false,
            no_series: false,
            no_crop: false,
            no_mouse: false,
            grid: false,
            crosshair_in_image: false,
            panel_json: false,
            max_bytes: gnome_nifti_preview::volume::DEFAULT_MAX_BYTES,
            cache_bytes: gnome_nifti_preview::server::DEFAULT_CACHE_BYTES,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Run(Box<Options>),
    Help,
    Version,
}

const LAYOUTS: [&str; 2] = ["inline", "grid"];

fn choice(value: &str, choices: &[&'static str], flag: &str) -> Result<&'static str, String> {
    choices.iter().find(|c| **c == value).copied().ok_or_else(|| format!("{flag} must be one of {}", choices.join(", ")))
}

fn pair(value: &str, flag: &str) -> Result<(f64, f64), String> {
    let p = value.split_once(',').and_then(|(a, b)| Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?)));
    match p {
        Some((a, b)) if a.is_finite() && b.is_finite() && a < b => Ok((a, b)),
        _ => Err(format!("{flag} must be LOW,HIGH with LOW < HIGH")),
    }
}

/// Parse the arguments (without the program name); `env` reads the
/// variables that set defaults.
pub fn parse(raw: &[String], env: impl Fn(&str) -> Option<String>) -> Result<Command, String> {
    let mut o = Options::default();
    let graphics = |v: &str, from: &str| -> Result<Option<Graphics>, String> {
        if v == "auto" {
            return Ok(None);
        }
        Graphics::from_name(v).map(Some).ok_or_else(|| format!("{from} must be auto, {}", Graphics::NAMES.join(", ")))
    };
    let depth = |v: &str, from: &str| -> Result<Option<Depth>, String> {
        if v == "auto" {
            return Ok(None);
        }
        Depth::from_name(v).map(Some).ok_or_else(|| format!("{from} must be auto, truecolor, 256 or 16"))
    };
    if let Some(v) = env("NITTY_PROTOCOL").filter(|v| !v.is_empty()) {
        o.graphics = graphics(&v, "NITTY_PROTOCOL")?;
    }
    if let Some(v) = env("NITTY_COLORS").filter(|v| !v.is_empty()) {
        o.depth = depth(&v, "NITTY_COLORS")?;
    }
    if let Some(v) = env("NITTY_LAYOUT").filter(|v| !v.is_empty()) {
        o.grid = choice(&v, &LAYOUTS, "NITTY_LAYOUT")? == "grid";
    }
    let mut it = raw.iter();
    let mut only_files = false;
    while let Some(a) = it.next() {
        if only_files || !a.starts_with('-') || a == "-" {
            o.files.push(PathBuf::from(a));
            continue;
        }
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        let mut value = || -> Result<String, String> {
            match &inline {
                Some(v) => Ok(v.clone()),
                None => it.next().cloned().ok_or_else(|| format!("{flag} needs a value")),
            }
        };
        match flag {
            "--" => only_files = true,
            "-h" | "--help" => return Ok(Command::Help),
            "-V" | "--version" => return Ok(Command::Version),
            "-p" | "--print" => o.print = true,
            "-i" | "--interactive" => o.interactive = true,
            "--montage" => o.montage = Some(choice(&value()?, &VIEWS, "--montage")?),
            "--columns" => {
                let n: usize = value()?.parse().map_err(|_| "--columns must be a number of tiles".to_string())?;
                if !(1..=100).contains(&n) {
                    return Err("--columns must be 1 to 100".into());
                }
                o.columns = Some(n);
            }
            "--png" => o.png = Some(PathBuf::from(value()?)),
            "--view" => {
                let v = value()?;
                o.view = if v == "all" { None } else { Some(choice(&v, &VIEWS, "--view")?) };
            }
            "--at" => {
                let v = value()?;
                let ijk: Vec<i64> =
                    v.split(',').map(|x| x.trim().parse::<i64>()).collect::<Result<_, _>>().map_err(|_| "--at must be I,J,K".to_string())?;
                let [i, j, k] = ijk[..] else { return Err("--at must be I,J,K".into()) };
                o.at = Some([i, j, k]);
            }
            "--slice" => o.slice = Some(value()?.parse().map_err(|_| "--slice must be a slice number".to_string())?),
            "--volume" => o.volume = Some(value()?.parse().map_err(|_| "--volume must be a volume number".to_string())?),
            "--mode" => o.mode = choice(&value()?, &MODES, "--mode")?,
            "--colormap" => o.colormap = choice(&value()?, &COLORMAPS, "--colormap")?,
            "--palette" => o.palette = choice(&value()?, &PALETTES, "--palette")?,
            "--window" => o.window = Some(pair(&value()?, "--window")?),
            "--percentiles" => {
                let (a, b) = pair(&value()?, "--percentiles")?;
                if a < 0.0 || b > 100.0 {
                    return Err("--percentiles must satisfy 0 <= LOW < HIGH <= 100".into());
                }
                o.percentiles = Some((a, b));
            }
            "--labels" => o.labels = choice(&value()?, &["auto", "freesurfer", "random"], "--labels")?,
            "--lut" => o.lut = Some(PathBuf::from(value()?)),
            "--overlay" => o.overlay = Some(PathBuf::from(value()?)),
            "--compare" => o.compare = true,
            "--mip" => o.projection = Some(o.projection.flatten()),
            "--slab" => {
                let mm: f64 = value()?.parse().map_err(|_| "--slab must be a thickness in mm".to_string())?;
                if !(mm.is_finite() && mm > 0.0) {
                    return Err("--slab must be more than 0 mm".into());
                }
                o.projection = Some(Some(mm));
            }
            "--overlay-opacity" => {
                let x: f32 = value()?.parse().map_err(|_| "--overlay-opacity must be a number from 0 to 1".to_string())?;
                if !(x > 0.0 && x <= 1.0) {
                    return Err("--overlay-opacity must be more than 0 and at most 1".into());
                }
                o.overlay_opacity = x;
            }
            "--overlay-palette" => o.overlay_palette = choice(&value()?, &PALETTES, "--overlay-palette")?,
            "--protocol" => o.graphics = graphics(&value()?, "--protocol")?,
            "--colors" | "--colours" => o.depth = depth(&value()?, "--colors")?,
            "--width" => {
                let w: usize = value()?.parse().map_err(|_| "--width must be a number of columns".to_string())?;
                if !(1..=10_000).contains(&w) {
                    return Err("--width must be 1 to 10000".into());
                }
                o.width = Some(w);
            }
            "--info" => o.info = true,
            "--legend" => o.legend = true,
            "--patient" => o.patient = true,
            "--no-series" => o.no_series = true,
            "--no-crop" => o.no_crop = true,
            "--no-mouse" => o.no_mouse = true,
            "--layout" => o.grid = choice(&value()?, &LAYOUTS, "--layout")? == "grid",
            "--crosshair" => o.crosshair_in_image = choice(&value()?, &["margins", "image"], "--crosshair")? == "image",
            "--panel-json" => o.panel_json = true,
            other => return Err(format!("unknown option {other}")),
        }
    }
    if o.files.is_empty() {
        return Err("no file given".into());
    }
    if let Some(view) = o.montage {
        if o.view.is_some_and(|v| v != view) {
            return Err("--montage names the view: no other --view".into());
        }
        if o.info || o.legend || o.panel_json {
            return Err("--montage shows the images only: no --info, --legend".into());
        }
        // (--slice then applies to that view, of every file.)
        o.view = Some(view);
    } else if o.columns.is_some() {
        return Err("--columns needs --montage".into());
    }
    if o.png.is_some() && o.montage.is_none() && o.files.len() > 1 {
        return Err("--png takes one image, or several with --montage".into());
    }
    if o.interactive && (o.montage.is_some() || o.png.is_some()) {
        return Err("--montage and --png print: no -i".into());
    }
    if o.png.is_some() && o.panel_json {
        return Err("--png writes a picture: no --panel-json".into());
    }
    if o.slice.is_some() && o.view.is_none() {
        return Err("--slice needs --view".into());
    }
    if o.compare {
        if o.files.len() != 2 {
            return Err("--compare takes two files".into());
        }
        if o.print || o.montage.is_some() || o.png.is_some() || o.panel_json {
            return Err("--compare is for the viewer (--montage prints several files side by side)".into());
        }
    }
    Ok(Command::Run(Box::new(o)))
}

impl Options {
    /// How many images are read at once: the one shown, the overlay, the
    /// file compared with it. Each may take `max_bytes`.
    pub fn images(&self) -> u64 {
        1 + u64::from(self.overlay.is_some()) + u64::from(self.compare)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Command, String> {
        parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), |_| None)
    }

    #[test]
    fn options() {
        let Command::Run(o) =
            p(&["-p", "--view", "axial", "--slice=12", "--window", "0,100", "a.nii", "--mode", "radiological", "--", "-b.nii"]).unwrap()
        else {
            panic!()
        };
        assert!(o.print);
        assert_eq!((o.view, o.slice, o.window, o.mode), (Some("axial"), Some(12), Some((0.0, 100.0)), "radiological"));
        assert_eq!(o.files, [PathBuf::from("a.nii"), PathBuf::from("-b.nii")]);
        let Command::Run(o) = p(&["--at", "1, 2,3", "--protocol", "sixel", "--colors", "256", "x"]).unwrap() else { panic!() };
        assert_eq!((o.at, o.graphics, o.depth), (Some([1, 2, 3]), Some(Graphics::Sixel), Some(Depth::Ansi256)));
        let Command::Run(o) = p(&["--crosshair", "image", "--no-crop", "x"]).unwrap() else { panic!() };
        assert!(o.crosshair_in_image && o.no_crop);
        let Command::Run(o) = p(&["--crosshair=margins", "x"]).unwrap() else { panic!() };
        assert!(!o.crosshair_in_image);
        assert!(p(&["--crosshair", "none", "x"]).is_err());
        let Command::Run(o) = p(&["--overlay", "seg.mgz", "--overlay-opacity=0.8", "--overlay-palette", "viridis", "x"]).unwrap() else { panic!() };
        assert_eq!((o.overlay.as_deref(), o.overlay_opacity, o.overlay_palette), (Some(std::path::Path::new("seg.mgz")), 0.8, "viridis"));
        let Command::Run(o) = p(&["--no-series", "--no-mouse", "x"]).unwrap() else { panic!() };
        assert!(o.no_series && o.no_mouse);
        let Command::Run(o) = p(&["x"]).unwrap() else { panic!() };
        assert!(!o.no_series && !o.no_mouse);
        assert_eq!((o.images(), o.compare), (1, false));
        assert_eq!((o.overlay, o.overlay_opacity, o.overlay_palette), (None, 0.5, "hot"));
        let Command::Run(o) = p(&["--mip", "x"]).unwrap() else { panic!() };
        assert_eq!(o.projection, Some(None));
        let Command::Run(o) = p(&["--slab", "20", "--mip", "x"]).unwrap() else { panic!() };
        assert_eq!(o.projection, Some(Some(20.0)), "--mip keeps the slab");
        let Command::Run(o) = p(&["--mip", "--slab=7.5", "x"]).unwrap() else { panic!() };
        assert_eq!(o.projection, Some(Some(7.5)));
        for bad in [&["--slab", "0", "x"][..], &["--slab", "-3", "x"], &["--slab", "thick", "x"], &["--slab", "inf", "x"]] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
        let Command::Run(o) = p(&["--compare", "real.nii", "synth.nii", "--overlay", "seg.nii"]).unwrap() else { panic!() };
        assert_eq!((o.compare, o.files.len(), o.images()), (true, 2, 3));
        for bad in [
            &["--compare", "a"][..],
            &["--compare", "a", "b", "c"],
            &["--compare", "-p", "a", "b"],
            &["--compare", "--montage", "axial", "a", "b"],
            &["--compare", "--panel-json", "a", "b"],
            &["--compare", "--png", "x.png", "a", "b"],
        ] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
        for bad in [
            &["--overlay-opacity", "0", "x"][..],
            &["--overlay-opacity", "1.5", "x"],
            &["--overlay-opacity", "half", "x"],
            &["--overlay-palette", "jet", "x"],
        ] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
        let Command::Run(o) = p(&["--montage", "axial", "--columns", "6", "--png", "sheet.png", "--slice", "40", "a", "b"]).unwrap() else {
            panic!()
        };
        assert_eq!(
            (o.montage, o.columns, o.png.as_deref(), o.view, o.slice),
            (Some("axial"), Some(6), Some(std::path::Path::new("sheet.png")), Some("axial"), Some(40))
        );
        let Command::Run(o) = p(&["--png", "one.png", "--info", "a"]).unwrap() else { panic!() };
        assert_eq!((o.png.as_deref(), o.montage, o.info), (Some(std::path::Path::new("one.png")), None, true));
        for bad in [
            &["--montage", "top", "a"][..],
            &["--montage", "axial", "--view", "coronal", "a"],
            &["--montage", "axial", "--info", "a"],
            &["--montage", "axial", "-i", "a"],
            &["--columns", "3", "a"],
            &["--montage", "axial", "--columns", "0", "a"],
            &["--png", "x.png", "a", "b"],
            &["--png", "x.png", "-i", "a"],
            &["--png", "x.png", "--panel-json", "a"],
            &["--png"],
        ] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
        let Command::Run(o) = p(&["--layout", "grid", "x"]).unwrap() else { panic!() };
        assert!(o.grid);
        let Command::Run(o) = p(&["--layout=inline", "x"]).unwrap() else { panic!() };
        assert!(!o.grid);
        assert!(p(&["--layout", "columns", "x"]).is_err());
        assert_eq!(p(&["--help", "x"]), Ok(Command::Help));
        assert_eq!(p(&["-V"]), Ok(Command::Version));
    }

    #[test]
    fn mistakes_are_refused() {
        for bad in [
            &["--view", "top", "x"][..],
            &["--mode"],
            &["--window", "5,1", "x"],
            &["--window", "a,b", "x"],
            &["--at", "1,2", "x"],
            &["--percentiles", "-1,50", "x"],
            &["--protocol", "png", "x"],
            &["--width", "0", "x"],
            &["--slice", "3", "x"],
            &["--frobnicate", "x"],
            &[],
        ] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn environment_defaults() {
        let env = |k: &str| match k {
            "NITTY_PROTOCOL" => Some("blocks".to_string()),
            "NITTY_COLORS" => Some("16".to_string()),
            _ => None,
        };
        let Command::Run(o) = parse(&["x".to_string()], env).unwrap() else { panic!() };
        assert_eq!((o.graphics, o.depth), (Some(Graphics::Blocks), Some(Depth::Ansi16)));
        let Command::Run(o) = parse(&["--protocol".into(), "auto".into(), "x".into()], env).unwrap() else { panic!() };
        assert_eq!(o.graphics, None);
        let Command::Run(o) = parse(&["--protocol=octants".into(), "x".into()], env).unwrap() else { panic!() };
        assert_eq!(o.graphics, Some(Graphics::Octants));
        let Command::Run(o) = parse(&["x".to_string()], |k| (k == "NITTY_PROTOCOL").then(|| "octants".to_string())).unwrap() else { panic!() };
        assert_eq!(o.graphics, Some(Graphics::Octants));
        assert!(parse(&["x".to_string()], |k| (k == "NITTY_COLORS").then(|| "lots".to_string())).is_err());
        let grid = |k: &str| (k == "NITTY_LAYOUT").then(|| "grid".to_string());
        let Command::Run(o) = parse(&["x".to_string()], grid).unwrap() else { panic!() };
        assert!(o.grid);
        let Command::Run(o) = parse(&["--layout".into(), "inline".into(), "x".into()], grid).unwrap() else { panic!() };
        assert!(!o.grid, "the option over the environment");
        assert!(parse(&["x".to_string()], |k| (k == "NITTY_LAYOUT").then(|| "2x2".to_string())).is_err());
    }
}
