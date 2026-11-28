//! The interactive viewer in a pseudo-terminal: what it asks the terminal,
//! what it draws, how keys, the mouse, resizing and signals act, and that
//! the terminal is always given back as it was.

mod common;

use common::pty::{self, Answers, Pty};
use common::vt::{Colour, Term};
use common::{head, head_labels, island, tmpdir, within, Nifti};
use nitty::picture::MARK;

fn start(file: &std::path::Path, cols: usize, rows: usize, answers: Answers, args: &[&str]) -> Pty {
    let mut a: Vec<&str> = args.to_vec();
    a.push(file.to_str().unwrap());
    Pty::spawn(&a, &[], cols, rows, answers)
}

/// The bottom line (renderer, help) once the image is shown.
fn shown(p: &mut Pty) {
    p.expect("? help");
}

/// The voxel the status line shows.
fn voxel_shown(t: &Term) -> Option<[usize; 3]> {
    let text = t.text();
    let rest = &text[text.find("voxel ")? + 6..];
    let n: Vec<usize> = rest.split_whitespace().take(3).map(|x| x.parse().ok()).collect::<Option<_>>()?;
    n.try_into().ok()
}

/// The value the status line shows (what comes before the voxel).
fn value_shown(t: &Term) -> String {
    let text = t.text();
    let line = text.lines().find(|l| l.contains("voxel ")).unwrap_or("");
    line[..line.find("voxel").unwrap_or(0)].trim().to_string()
}

/// The cells of the axial view's image: first and last column, first and
/// last row.
fn image_box(t: &Term) -> (usize, usize, usize, usize) {
    let (x0, y0, w, h) = common::image_rect(t, "Axial");
    (x0, y0, x0 + w - 1, y0 + h - 1)
}

fn brightness(c: Colour) -> u32 {
    match c {
        Colour::Rgb([r, g, b]) => r as u32 + g as u32 + b as u32,
        _ => 0,
    }
}

/// An SGR mouse click (press and release) on cell (x, y), from 0.
fn click(p: &mut Pty, x: usize, y: usize) {
    p.send(format!("\x1b[<0;{};{}M\x1b[<0;{};{}m", x + 1, y + 1, x + 1, y + 1).as_bytes());
}

/// The panel starts with the warnings of the GNOME viewer.
#[test]
fn panel_shows_the_warnings() {
    if !pty::available() {
        return;
    }
    within(60, "panel warnings", || {
        let dir = tmpdir("tui-warnings");
        let mut n = Nifti::new(&[8, 8, 8], 2);
        n.sform_code = 0;
        n.qform_code = 0;
        let f = dir.join("plain.nii");
        std::fs::write(&f, n.file(&[7u8; 512])).unwrap();
        let mut p = start(&f, 140, 44, Answers::xterm(), &[]);
        shown(&mut p);
        p.send(b"\t");
        p.expect("No valid qform/sform");
        p.expect("Dimensions");
        p.send(b"q");
        assert!(p.wait(10).success());
    });
}

/// ... and shows what the JSON sidecar of a BIDS dataset tells of the
/// acquisition, in a section of its own.
#[test]
fn panel_shows_the_acquisition_of_a_sidecar() {
    if !pty::available() {
        return;
    }
    within(60, "panel acquisition", || {
        let dir = tmpdir("tui-bids");
        let f = head(&dir, "sub-01_T1w.nii.gz");
        std::fs::write(dir.join("sub-01_T1w.json"), r#"{"Manufacturer": "Siemens", "RepetitionTime": 2.3, "EchoTime": 0.00298}"#).unwrap();
        let mut p = start(&f, 140, 50, Answers::xterm(), &["--colormap", "gray"]);
        shown(&mut p);
        p.send(b"\t");
        p.expect("Acquisition (JSON sidecar)");
        // (The histogram of the head's grey levels too, after the sections.)
        p.expect("Histogram");
        p.expect("2.98 ms");
        p.until(0.5, |_| false);
        let t = &p.term;
        let row = |what: &str| t.find(what).unwrap_or_else(|| panic!("no {what} in\n{}", t.text())).1;
        assert!(row("Format") < row("Affine") && row("Affine") < row("Acquisition") && row("Acquisition") < row("Scanner"), "{}", t.text());
        p.send(b"q");
        assert!(p.wait(10).success());
        std::fs::remove_dir_all(&dir).ok();
    });
}

#[test]
fn draws_moves_and_gives_the_terminal_back() {
    if !pty::available() {
        return;
    }
    within(60, "interactive session", || {
        let dir = tmpdir("tui-basic");
        let f = head(&dir, "head.nii.gz");
        let mut p = start(&f, 140, 44, Answers::xterm(), &["--colormap", "gray"]);
        let before = p.initial;
        shown(&mut p);
        let t = &p.term;
        assert_eq!(t.modes.get("1049"), Some(&true), "alternate screen");
        assert_eq!(t.modes.get("25"), Some(&false), "cursor hidden");
        assert!(t.text().contains("Coronal 24/47") && t.text().contains("Sagittal 20/39") && t.text().contains("Axial 18/35"), "{}", t.text());
        assert!(t.text().contains("voxel 20 24 18"), "{}", t.text());
        assert!(t.text().contains("blocks truecolor"), "{}", t.text());
        // The terminal is raw while the viewer runs.
        assert_eq!(p.termios().c_lflag & libc::ICANON, 0);

        // Right in the axial view (active): +x. Page Up: the next slice up.
        p.send(b"\x1b[C");
        p.expect("voxel 21 24 18");
        p.send(b"\x1b[5~");
        p.expect("Axial 19/35");
        p.send(b"\x1b[1;2D"); // Shift+Left: 10 voxels
        p.expect("voxel 11 24 19");
        // The active view changes with V; Down in the coronal view goes inferior.
        p.send(b"v");
        p.send(b"\x1b[B");
        p.expect("voxel 11 24 18");
        // O: radiological, then the stored axes.
        p.send(b"o");
        p.expect("radiological");
        p.send(b"o");
        p.expect("· stored ·");
        p.send(b"o");
        p.expect("neurological");
        // C: back to the centre.
        p.send(b"c");
        p.expect("voxel 20 24 18");
        // The panel, the help, and back.
        p.send(b"\t");
        p.expect("Dimensions");
        p.send(b"?");
        p.expect("any key returns to the image");
        // Ctrl-L redraws, the help stays.
        p.send(b"\x0c");
        p.until(0.5, |_| false);
        assert!(p.term.text().contains("any key returns to the image"), "{}", p.term.text());
        p.send(b" ");
        p.expect("? help");
        p.send(b"q");
        assert!(p.wait(10).success());
        let after = p.termios();
        assert_eq!((after.c_lflag, after.c_iflag, after.c_oflag), (before.c_lflag, before.c_iflag, before.c_oflag), "settings put back");
        let t = &p.term;
        assert_eq!(t.modes.get("1049"), Some(&false), "main screen again");
        assert_eq!(t.modes.get("25"), Some(&true), "cursor shown again");
        assert_eq!(t.modes.get("1000"), Some(&false), "mouse given back");
        std::fs::remove_dir_all(&dir).ok();
    });
}

#[test]
fn mouse_resize_tiny_terminals_and_signals() {
    if !pty::available() {
        return;
    }
    within(60, "interactive resize", || {
        let dir = tmpdir("tui-resize");
        let f = head(&dir, "head.nii.gz");
        let mut p = start(&f, 120, 40, Answers::xterm(), &["--colormap", "gray", "--view", "axial"]);
        shown(&mut p);
        // A click places the cursor on the voxel under it. Neurological, RAS
        // stored: the first column of the image is the left (i = 0), its top
        // row the front (j = 47), its last cell the right back corner.
        let (x0, y0, x1, y1) = image_box(&p.term);
        click(&mut p, x0, y0);
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([0, 47, 18])), "{:?}\n{}", voxel_shown(&p.term), p.term.text());
        click(&mut p, x1, y1);
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([39, 0, 18])), "{:?}\n{}", voxel_shown(&p.term), p.term.text());
        // The brightest cells are the bright block (400), right hemisphere.
        let t = &p.term;
        let cells: Vec<(usize, usize)> = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x, y))).collect();
        let light = |&(x, y): &(usize, usize)| brightness(t.pixel(x, 2 * y)).min(brightness(t.pixel(x, 2 * y + 1)));
        let top = cells.iter().map(light).max().unwrap();
        let bright: Vec<_> = cells.iter().filter(|c| light(c) == top).copied().collect();
        let (bx, by) = bright[bright.len() / 2];
        click(&mut p, bx, by);
        assert!(p.until(5.0, |t| value_shown(t) == "400"), "{:?} at {bx},{by}\n{}", value_shown(&p.term), p.term.text());
        let v = voxel_shown(&p.term).unwrap();
        assert!((28..34).contains(&v[0]) && (18..30).contains(&v[1]) && v[2] == 18, "{v:?}");
        // A terminal that ignores mode 1006 reports in the X10 form: a click,
        // not keys (column 81 is the byte 'q', which would quit).
        p.send(&[0x1b, b'[', b'M', 32, 32 + x0 as u8 + 1, 32 + y0 as u8 + 1, 0x1b, b'[', b'M', 35, 32 + x0 as u8 + 1, 32 + y0 as u8 + 1]);
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([0, 47, 18])), "{}", p.term.text());
        p.send(&[0x1b, b'[', b'M', 32, b'q', 33, 0x1b, b'[', b'M', 35, b'q', 33]);
        p.until(0.5, |_| false);
        assert!(p.child.try_wait().unwrap().is_none(), "an X10 report read as q");
        // The wheel changes slices.
        p.send(format!("\x1b[<64;{};{}M", x0 + 5, y0 + 4).as_bytes());
        p.expect("Axial 19/35");
        // Smaller, tiny, bigger: no crash, the layout follows.
        // (The kernel signals the program when the size changes.)
        p.resize(60, 20);
        p.expect("Axial 19/35");
        p.resize(12, 5);
        p.expect("oo small");
        p.resize(200, 60);
        p.expect("Axial 19/35");
        // The sandbox holds while it runs. (Where seccomp filters are not
        // available, only NITTY_REQUIRE_SANDBOX, set in CI, makes it a failure.)
        assert_eq!(p.status_field("NoNewPrivs").as_deref(), Some("1"));
        let seccomp = p.status_field("Seccomp");
        if std::env::var_os("NITTY_REQUIRE_SANDBOX").is_some() || seccomp.as_deref() == Some("2") {
            assert_eq!(seccomp.as_deref(), Some("2"));
        } else {
            eprintln!("no seccomp filter here ({seccomp:?}): not checked");
        }
        // SIGTERM: quits, terminal given back.
        p.signal(libc::SIGTERM);
        assert!(p.wait(10).success());
        assert_eq!(p.term.modes.get("1049"), Some(&false));
        assert!(p.stderr().is_empty(), "{}", p.stderr());
        std::fs::remove_dir_all(&dir).ok();
    });
}

/// The views show the part of the image that holds signal: a click lands
/// on the voxel under it all the same; the box grows where the cursor goes
/// and does not shrink back; `f` and `--no-crop` show the whole field.
#[test]
fn clicks_in_views_cropped_to_the_signal() {
    if !pty::available() {
        return;
    }
    within(60, "cropped views", || {
        let dir = tmpdir("tui-crop");
        let f = island(&dir, "island.nii");
        let corners = |p: &mut Pty, first: [usize; 3], last: [usize; 3]| {
            let (x0, y0, x1, y1) = image_box(&p.term);
            click(p, x0, y0);
            assert!(p.until(5.0, |t| voxel_shown(t) == Some(first)), "{:?}, not {first:?}\n{}", voxel_shown(&p.term), p.term.text());
            click(p, x1, y1);
            assert!(p.until(5.0, |t| voxel_shown(t) == Some(last)), "{:?}, not {last:?}\n{}", voxel_shown(&p.term), p.term.text());
            (x1 - x0 + 1, y1 - y0 + 1)
        };
        let mut p = start(&f, 120, 40, Answers::xterm(), &["--view", "axial"]);
        shown(&mut p);
        // The box of the signal: voxels 17 to 42 along x, 21 to 38 along y.
        // Neurological: the first column is the left, the top row the front.
        let cropped = corners(&mut p, [17, 38, 20], [42, 21, 20]);
        // The bright block under a click in its middle.
        let (x0, y0, x1, y1) = image_box(&p.term);
        click(&mut p, (x0 + x1) / 2, (y0 + y1) / 2);
        assert!(p.until(5.0, |t| value_shown(t) == "500.3"), "{:?}\n{}", value_shown(&p.term), p.term.text());
        // F: the whole field of view, in fewer cells a voxel; F again: the box.
        p.send(b"f");
        p.expect("The whole field of view.");
        // (The message is in the place of the readout until the cursor moves.)
        assert_eq!(voxel_shown(&p.term), None, "{}", p.term.text());
        let whole = corners(&mut p, [0, 59, 20], [59, 0, 20]);
        assert!(!p.term.text().contains("The whole field of view."), "{}", p.term.text());
        assert!(whole.0 * 26 < cropped.0 * 60 && whole.1 >= cropped.1, "{whole:?} for 60 mm, {cropped:?} for 26");
        // (From the middle: a cursor left outside the box would keep it large.)
        p.send(b"c");
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([30, 30, 20])));
        p.send(b"f");
        p.expect("The part of the image that holds signal");
        assert_eq!(corners(&mut p, [17, 38, 20], [42, 21, 20]), cropped);
        // The cursor leaves the box by its left side (10 voxels from 17):
        // the box grows to show it, with 4 voxels of room.
        let (x0, y0, _, _) = image_box(&p.term);
        click(&mut p, x0, y0);
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([17, 38, 20])));
        p.send(b"\x1b[1;2D");
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([7, 38, 20])), "{}", p.term.text());
        corners(&mut p, [3, 38, 20], [42, 21, 20]);
        // Back in the middle, it stays as large: the views do not jump back.
        p.send(b"c");
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([30, 30, 20])));
        corners(&mut p, [3, 38, 20], [42, 21, 20]);
        // F twice: the box of the signal again, without what it had grown by.
        p.send(b"c");
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([30, 30, 20])));
        p.send(b"f");
        p.expect("The whole field of view.");
        p.send(b"f");
        p.expect("The part of the image that holds signal");
        assert_eq!(corners(&mut p, [17, 38, 20], [42, 21, 20]), cropped);
        p.send(b"q");
        assert!(p.wait(10).success());
        assert!(p.stderr().is_empty(), "{}", p.stderr());
        // --no-crop: the whole field from the start.
        let mut p = start(&f, 120, 40, Answers::xterm(), &["--view", "axial", "--no-crop"]);
        shown(&mut p);
        assert_eq!(corners(&mut p, [0, 59, 20], [59, 0, 20]), whole);
        p.send(b"q");
        assert!(p.wait(10).success());
        std::fs::remove_dir_all(&dir).ok();
    });
}

/// `+` and `-` zoom in and out around the cursor, Ctrl and an arrow move
/// what the zoomed views show, `=` shows the whole image again; a click
/// lands on the voxel under it all the while.
#[test]
fn zooming_in_and_moving_the_views() {
    if !pty::available() {
        return;
    }
    within(90, "zoom", || {
        let dir = tmpdir("tui-zoom");
        let f = island(&dir, "island.nii");
        // The voxels under the first and the last cell of the axial view
        // (clicked: the cursor is left on the last), and the size of the view.
        let corners = |p: &mut Pty, first: [usize; 3], last: [usize; 3]| {
            p.until(0.3, |_| false);
            let (x0, y0, x1, y1) = image_box(&p.term);
            click(p, x0, y0);
            assert!(p.until(5.0, |t| voxel_shown(t) == Some(first)), "{:?}, not {first:?}\n{}", voxel_shown(&p.term), p.term.text());
            click(p, x1, y1);
            assert!(p.until(5.0, |t| voxel_shown(t) == Some(last)), "{:?}, not {last:?}\n{}", voxel_shown(&p.term), p.term.text());
            (x1 - x0 + 1, y1 - y0 + 1)
        };
        let centre = |p: &mut Pty| {
            p.send(b"c");
            assert!(p.until(5.0, |t| voxel_shown(t) == Some([30, 30, 20])), "{}", p.term.text());
        };
        let mut p = start(&f, 120, 40, Answers::xterm(), &["--view", "axial", "--no-crop"]);
        shown(&mut p);
        // 60 × 60 voxels; neurological: the first column is the left, the top row the front.
        let whole = corners(&mut p, [0, 59, 20], [59, 0, 20]);
        assert!(!p.term.text().contains("zoom"), "{}", p.term.text());
        // Under the view: its colours between the window's ends, and a scale
        // (cells a mm: the view's 60 mm over its width).
        let scale = |t: &Term| -> Option<(usize, f64)> {
            let row = t.text().lines().find(|l| l.contains('━') && l.trim_end().ends_with(" mm"))?.to_string();
            let mm = row.trim_end().strip_suffix(" mm")?.rsplit(' ').next()?.parse().ok()?;
            Some((row.matches('━').count(), mm))
        };
        let (cells, mm) = scale(&p.term).unwrap_or_else(|| panic!("no scale\n{}", p.term.text()));
        assert!((cells as f64 - mm * whole.0 as f64 / 60.0).abs() <= 0.5, "{cells} cells for {mm} mm, {} for 60", whole.0);
        // + from the middle: 42 voxels a side (60 / √2) around it, in the same cells.
        centre(&mut p);
        p.send(b"+");
        p.expect("zoom ×1.4");
        assert_eq!(corners(&mut p, [9, 50, 20], [50, 9, 20]), whole);
        centre(&mut p);
        p.send(b"+");
        p.expect("zoom ×2 ");
        assert_eq!(corners(&mut p, [15, 44, 20], [44, 15, 20]), whole);
        // The scale follows the zoom: twice as many cells a mm.
        let (cells, mm) = scale(&p.term).unwrap();
        assert!((cells as f64 - mm * whole.0 as f64 / 30.0).abs() <= 0.5, "{cells} cells for {mm} mm zoomed, {} for 30", whole.0);
        // + with the cursor in a corner: the voxel under it stays under it.
        let (x0, y0, _, _) = image_box(&p.term);
        click(&mut p, x0, y0);
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([15, 44, 20])));
        p.send(b"+");
        p.expect("zoom ×2.8");
        corners(&mut p, [15, 44, 20], [35, 24, 20]);
        // Ctrl + arrows move what is shown, by an eighth of it (2 voxels of
        // 21): to the right, down (towards the back), and Alt + Left back.
        p.send(b"\x1b[1;5C");
        corners(&mut p, [17, 44, 20], [37, 24, 20]);
        p.send(b"\x1b[1;5B");
        corners(&mut p, [17, 42, 20], [37, 22, 20]);
        p.send(b"\x1b[1;3D");
        corners(&mut p, [15, 42, 20], [35, 22, 20]);
        // The cursor may be left beside what is shown: it stays on its voxel...
        let (x0, y0, _, _) = image_box(&p.term);
        click(&mut p, x0, y0);
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([15, 42, 20])));
        p.send(b"\x1b[1;5C\x1b[1;5C\x1b[1;5C");
        p.until(0.5, |_| false);
        assert_eq!(voxel_shown(&p.term), Some([15, 42, 20]), "{}", p.term.text());
        // ... and when it moves, the views go to where it is (2 voxels of room).
        p.send(b"\x1b[C");
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([16, 42, 20])), "{}", p.term.text());
        corners(&mut p, [14, 42, 20], [34, 22, 20]);
        // At the edge of the image the views stop.
        for _ in 0..12 {
            p.send(b"\x1b[1;5D");
        }
        corners(&mut p, [0, 42, 20], [20, 22, 20]);
        // - zooms out.
        p.send(b"-");
        p.expect("zoom ×2 ");
        // + as far as 8 voxels of the 60 allow: × 5.7 (2 to the 5 halves).
        for _ in 0..8 {
            p.send(b"+");
        }
        p.expect("Zoomed in as far as it goes (×5.7).");
        p.expect("zoom ×5.7");
        // Ctrl + wheel zooms too.
        let (x0, y0, _, _) = image_box(&p.term);
        p.send(format!("\x1b[<81;{};{}M", x0 + 3, y0 + 3).as_bytes());
        p.expect("zoom ×4 ");
        p.send(format!("\x1b[<80;{};{}M", x0 + 3, y0 + 3).as_bytes());
        p.expect("zoom ×5.7");
        // Another display mode: as much zoom.
        p.send(b"o");
        p.expect("radiological");
        p.expect("zoom ×5.7");
        p.send(b"oo");
        p.expect("neurological");
        // = : the whole image again.
        p.send(b"=");
        assert!(p.until(5.0, |t| !t.text().contains("zoom")), "{}", p.term.text());
        assert_eq!(corners(&mut p, [0, 59, 20], [59, 0, 20]), whole);
        // Nothing to move then, which is said.
        p.send(b"\x1b[1;5C");
        p.expect("The views are not zoomed in");
        corners(&mut p, [0, 59, 20], [59, 0, 20]);
        // The three views zoom together and keep one scale: half the voxels
        // of each in the cells it had.
        p.send(b"0");
        p.expect("Coronal");
        centre(&mut p);
        p.until(0.5, |_| false);
        let sizes = |t: &Term| ["Coronal", "Sagittal", "Axial"].map(|title| common::image_rect(t, title)).map(|(_, _, w, h)| (w, h));
        let before = sizes(&p.term);
        p.send(b"++");
        p.expect("zoom ×2 ");
        p.until(0.5, |_| false);
        assert_eq!(sizes(&p.term), before, "{}", p.term.text());
        // F (the part that holds signal) starts from no zoom.
        p.send(b"f");
        p.expect("The part of the image that holds signal");
        assert!(p.until(5.0, |t| !t.text().contains("zoom")), "{}", p.term.text());
        p.send(b"q");
        assert!(p.wait(10).success());
        assert!(p.stderr().is_empty(), "{}", p.stderr());
        std::fs::remove_dir_all(&dir).ok();
    });
}

/// The soft limit of the data segment of a running nitty (the sandbox's
/// memory cap), None when unlimited.
fn data_limit(p: &Pty) -> Option<u64> {
    let limits = std::fs::read_to_string(format!("/proc/{}/limits", p.pid())).ok()?;
    limits.lines().find(|l| l.starts_with("Max data size"))?.split_whitespace().nth(3)?.parse().ok()
}

/// What the status line reads of each file with --compare: the active
/// file's letter, its voxel, the other's letter, its voxel or None when
/// its cursor is beyond it.
type Readings = (char, [usize; 3], char, Option<[usize; 3]>);

fn readings(t: &Term) -> Option<Readings> {
    let text = t.text();
    let line = text.lines().find(|l| l.contains("voxel ") && l.contains('│'))?;
    let (mine, theirs) = line.split_once('│')?;
    let voxel = |s: &str| -> Option<[usize; 3]> {
        let rest = &s[s.find("voxel ")? + 6..];
        rest.split_whitespace().take(3).map(|x| x.parse().ok()).collect::<Option<Vec<usize>>>()?.try_into().ok()
    };
    let letter = |s: &str| s.trim_start().chars().next();
    Some((letter(mine)?, voxel(mine)?, letter(theirs)?, voxel(theirs)))
}

/// `--compare`: two files side by side, each view's title after its file's
/// letter; the cursor of one is at the same point of the world in the
/// other, whatever their grids; the keys act on the file of the active
/// view; the orientation, the box shown and the zoom are the same in both.
#[test]
fn two_files_side_by_side() {
    if !pty::available() {
        return;
    }
    within(90, "compare", || {
        let dir = tmpdir("tui-compare");
        // A: the head, 1 mm voxels. B: a segmentation of it on a grid of
        // 2 mm voxels; A's voxel x is B's (x - 1) / 2, so B's voxel b is
        // under A's 2b + 1.
        let a = head(&dir, "head.nii.gz");
        let b = head_labels(&dir, "seg.nii.gz");
        let args = ["--compare", "--at", "28,24,18", a.to_str().unwrap(), b.to_str().unwrap()];
        let mut p = Pty::spawn(&args, &[], 200, 60, Answers::xterm());
        p.expect("B Axial");
        p.until(0.5, |_| false);
        for title in ["A Coronal", "A Sagittal", "A Axial 18/35", "B Coronal", "B Sagittal", "B Axial 9/17"] {
            assert!(p.term.find(title).is_some(), "no {title} in\n{}", p.term.text());
        }
        // Each of the two images at one scale: B's views as large as A's,
        // with half as many voxels.
        let (_, _, wa, ha) = common::image_rect(&p.term, "A Axial");
        let (_, _, wb, hb) = common::image_rect(&p.term, "B Axial");
        assert!(wa.abs_diff(wb) <= 1 && ha.abs_diff(hb) <= 1, "{wa}×{ha} and {wb}×{hb}\n{}", p.term.text());
        // The voxel of A asked for, and the one of B at the same place, in its label 53.
        assert_eq!(readings(&p.term), Some(('A', [28, 24, 18], 'B', Some([14, 12, 9]))), "{}", p.term.text());
        assert!(p.term.text().contains("B: label 53"), "{}", p.term.text());
        assert!(p.term.text().contains("A head.nii.gz · B seg.nii.gz"), "{}", p.term.text());
        // The keys move A's cursor; B's follows (30 in A is 14.75 in B).
        p.send(b"\x1b[C\x1b[C");
        assert!(p.until(5.0, |t| readings(t) == Some(('A', [30, 24, 18], 'B', Some([15, 12, 9])))), "{:?}\n{}", readings(&p.term), p.term.text());
        // A click in a view of B: B is the active file, A follows.
        let (x0, y0, w, h) = common::image_rect(&p.term, "B Axial");
        click(&mut p, x0 + w / 3, y0 + h / 3);
        assert!(p.until(5.0, |t| readings(t).is_some_and(|r| r.0 == 'B')), "{}", p.term.text());
        let (_, mine, _, theirs) = readings(&p.term).unwrap();
        assert_eq!(theirs, Some(mine.map(|x| 2 * x + 1)), "{}", p.term.text());
        // Its keys act on B: one voxel of B is two of A.
        p.send(b"\x1b[C");
        assert!(
            p.until(5.0, |t| readings(t).is_some_and(|r| r.1[0] == mine[0] + 1 && r.3 == Some([2 * mine[0] + 3, 2 * mine[1] + 1, 2 * mine[2] + 1])))
        );
        // V goes through the views of B, then back to those of A.
        for _ in 0..3 {
            p.send(b"v");
        }
        assert!(p.until(5.0, |t| readings(t).is_some_and(|r| r.0 == 'A')), "{}", p.term.text());
        // The orientation, for both.
        p.send(b"o");
        p.expect("radiological");
        p.until(0.5, |_| false);
        for title in ["A Axial", "B Axial"] {
            let (x, y, _, h) = common::image_rect(&p.term, title);
            assert_eq!(p.term.cell(x - 1, y + h / 2).ch, 'R', "{title} in radiological\n{}", p.term.text());
        }
        p.send(b"oo");
        p.expect("neurological");
        // The zoom, for both: the corner of B's axial view shows another voxel.
        let corner = |p: &mut Pty| {
            p.until(0.5, |_| false);
            let (x0, y0, _, _) = common::image_rect(&p.term, "B Axial");
            click(p, x0, y0);
            assert!(p.until(5.0, |t| readings(t).is_some_and(|r| r.0 == 'B')));
            p.until(0.3, |_| false);
            readings(&p.term).unwrap().1
        };
        let whole = corner(&mut p);
        p.send(b"c");
        p.send(b"++");
        p.expect("zoom ×2 ");
        let zoomed = corner(&mut p);
        assert!(zoomed[0] > whole[0] && zoomed[1] < whole[1], "{whole:?} then {zoomed:?}\n{}", p.term.text());
        // One cache of slices and one image limit for each file.
        if let Some(limit) = data_limit(&p) {
            let expected = 2 * gnome_nifti_preview::volume::DEFAULT_MAX_BYTES
                + 2 * gnome_nifti_preview::server::DEFAULT_CACHE_BYTES as u64
                + gnome_nifti_preview::sandbox::DATA_LIMIT_SLACK;
            assert_eq!(limit, expected);
        }
        p.send(b"q");
        assert!(p.wait(10).success());
        assert!(p.stderr().is_empty(), "{}", p.stderr());

        // B covers only a part of A (a cube of 10 mm about the world's
        // origin, A's voxel 20, 24, 18), its header in metres: beyond it,
        // B's cursor stays and says so, and B shows no crosshair.
        let mut n = Nifti::new(&[10, 10, 10], 4);
        n.xyzt_units = 1 | 8;
        n.pixdim[1..4].copy_from_slice(&[0.001, 0.001, 0.001]);
        n.srow = [[0.001, 0.0, 0.0, -0.005], [0.0, 0.001, 0.0, -0.005], [0.0, 0.0, 0.001, -0.005]];
        let small = dir.join("small.nii");
        std::fs::write(&small, n.file(&[1u8; 2000])).unwrap();
        let args = ["--compare", "--no-crop", "--at", "22,26,20", a.to_str().unwrap(), small.to_str().unwrap()];
        let mut p = Pty::spawn(&args, &[], 200, 60, Answers::xterm());
        p.expect("B Axial");
        // (2 mm from the origin: 0.002 m, B's voxel 7.)
        assert!(p.until(5.0, |t| readings(t) == Some(('A', [22, 26, 20], 'B', Some([7, 7, 7])))), "{}", p.term.text());
        // B, all of one value, shows A's whole field (fitted to it, B fills
        // its view): the crosshair is the only other colour in it.
        let colours = |t: &Term| {
            let (x0, y0, w, h) = common::image_rect(t, "B Axial");
            let mut c: Vec<(Colour, Colour)> =
                (y0..y0 + h).flat_map(|y| (x0..x0 + w).map(move |x| (x, y))).map(|(x, y)| (t.cell(x, y).fg, t.cell(x, y).bg)).collect();
            c.sort_by_key(|x| format!("{x:?}"));
            c.dedup();
            c.len()
        };
        p.until(0.5, |_| false);
        assert!(colours(&p.term) > 1, "a crosshair in B\n{}", p.term.text());
        p.send(b"\x1b[1;2D");
        assert!(p.until(5.0, |t| readings(t) == Some(('A', [12, 26, 20], 'B', None))), "{}", p.term.text());
        p.expect("B: beyond this image");
        p.until(0.5, |_| false);
        assert_eq!(colours(&p.term), 1, "no crosshair in B\n{}", p.term.text());
        p.send(b"\x1b[1;2C");
        assert!(p.until(5.0, |t| readings(t) == Some(('A', [22, 26, 20], 'B', Some([7, 7, 7])))), "{}", p.term.text());
        // Beyond its other side too (12 mm: B's voxel 17 of 10).
        p.send(b"\x1b[1;2C");
        assert!(p.until(5.0, |t| readings(t) == Some(('A', [32, 26, 20], 'B', None))), "{}", p.term.text());
        p.send(b"q");
        assert!(p.wait(10).success());

        // A second file that cannot be read: said, the first alone.
        let missing = dir.join("missing.nii");
        let args = ["--compare", a.to_str().unwrap(), missing.to_str().unwrap()];
        let mut p = Pty::spawn(&args, &[], 160, 50, Answers::xterm());
        p.expect("missing.nii:");
        p.until(0.5, |_| false);
        assert!(p.term.find("Axial 18/35").is_some() && p.term.find("A Axial").is_none() && p.term.find("B Axial").is_none(), "{}", p.term.text());
        p.send(b"q");
        assert!(p.wait(10).success());
        std::fs::remove_dir_all(&dir).ok();
    });
}

/// `M`: each view shows the maximum along its axis, of the whole image or
/// of a slab about the cursor (`<` thinner, `>` thicker); the status line
/// reads the maximum of the active view's ray, and a click goes to the
/// voxel where it is.
#[test]
fn maximum_intensity_projections() {
    if !pty::available() {
        return;
    }
    within(90, "projection", || {
        let dir = tmpdir("tui-mip");
        // The bright block of the island is in slices 14 to 25 along z;
        // the cursor starts in slice 5, in the noise.
        let f = island(&dir, "island.nii");
        let mut p = start(&f, 120, 40, Answers::xterm(), &["--view", "axial", "--no-crop", "--at", "30,30,5"]);
        shown(&mut p);
        let middle = |p: &mut Pty| {
            p.until(0.5, |_| false);
            let (x0, y0, x1, y1) = image_box(&p.term);
            let c = p.term.cell((x0 + x1) / 2, (y0 + y1) / 2);
            brightness(c.fg).max(brightness(c.bg))
        };
        assert!(value_shown(&p.term).parse::<f64>().unwrap() < 10.0, "{}", p.term.text());
        let dark = middle(&mut p);
        p.send(b"M");
        p.expect("of the whole image");
        p.expect("MIP ·");
        p.expect("Axial MIP");
        // The block, seen through the slices: bright; its first voxel along the ray.
        assert!(p.until(5.0, |t| value_shown(t) == "max 500.3" && voxel_shown(t) == Some([30, 30, 14])), "{}", p.term.text());
        let bright = middle(&mut p);
        assert!(bright > dark + 300, "{dark} then {bright}");
        // Thinner slabs about slice 5: 80, 40, 20 mm still reach the block, 10 mm does not.
        p.send(b"<");
        p.expect("MIP 80 mm");
        p.send(b"<<<");
        p.expect("MIP 10 mm");
        p.expect("Axial 5/39 · MIP 10 mm");
        assert!(p.until(5.0, |t| voxel_shown(t).is_some_and(|v| v[2] <= 10) && value_shown(t).starts_with("max ")), "{}", p.term.text());
        assert!(value_shown(&p.term)["max ".len()..].parse::<f64>().unwrap() < 10.0, "{}", p.term.text());
        assert!(middle(&mut p) < bright, "the block is not in that slab");
        // As thin as it goes, then back to the whole image.
        p.send(b"<<<");
        p.expect("MIP 5 mm");
        p.send(b">>>>>>");
        p.expect("of the whole image.");
        assert!(p.until(5.0, |t| value_shown(t) == "max 500.3"), "{}", p.term.text());
        // A click: the voxel of that ray where the maximum is.
        let (x0, y0, x1, y1) = image_box(&p.term);
        click(&mut p, (x0 + x1) / 2 + 2, (y0 + y1) / 2);
        assert!(p.until(5.0, |t| voxel_shown(t).is_some_and(|v| v[2] == 14 && v[0] > 30)), "{}", p.term.text());
        // M again: the slices, at the voxel the click went to.
        p.send(b"M");
        p.expect("Slices again");
        assert!(p.until(5.0, |t| !t.text().contains("MIP") && value_shown(t) == "500.3"), "{}", p.term.text());
        p.send(b">");
        p.expect("M first");
        p.send(b"q");
        assert!(p.wait(10).success());
        // Started as projections (--slab), as the quick look.
        let mut p = start(&f, 120, 40, Answers::xterm(), &["--view", "axial", "--no-crop", "--at", "30,30,5", "--slab", "40"]);
        shown(&mut p);
        p.expect("MIP 40 mm");
        assert!(p.until(5.0, |t| value_shown(t) == "max 500.3"), "{}", p.term.text());
        p.send(b"q");
        assert!(p.wait(10).success());
        assert!(p.stderr().is_empty(), "{}", p.stderr());
        assert_eq!(p.term.modes.get("1006"), Some(&false), "the mouse asked for and given back");

        // --no-mouse leaves the mouse to the terminal: never asked for.
        let mut p = start(&f, 120, 40, Answers::xterm(), &["--no-mouse"]);
        shown(&mut p);
        assert!(p.term.modes.get("1000") != Some(&true) && p.term.modes.get("1006") != Some(&true), "{:?}", p.term.modes);
        p.send(b"q");
        assert!(p.wait(10).success());

        // A colour image: refused, and said why.
        let rgb = dir.join("rgb.nii");
        std::fs::write(&rgb, Nifti::new(&[6, 6, 6], 128).file(&[90u8; 6 * 6 * 6 * 3])).unwrap();
        let mut p = start(&rgb, 120, 40, Answers::xterm(), &[]);
        shown(&mut p);
        p.send(b"M");
        p.expect("A colour image (L: its grey levels) has no maximum projection.");
        p.send(b"lM");
        p.expect("MIP ·");
        p.send(b"l");
        p.expect("Colours: slices again");
        assert!(p.until(5.0, |t| !t.text().contains("MIP")), "{}", p.term.text());
        p.send(b"q");
        assert!(p.wait(10).success());
        std::fs::remove_dir_all(&dir).ok();
    });
}

/// Space plays the volumes of a 4D image, five a second, from the last back
/// to the first; Space again, or a volume chosen, stops.
#[test]
fn playing_the_volumes() {
    if !pty::available() {
        return;
    }
    within(60, "play", || {
        let dir = tmpdir("tui-play");
        let mut n = Nifti::new(&[8, 9, 7, 5], 2);
        n.pixdim[4] = 2.0;
        let data: Vec<u8> = (0..8 * 9 * 7 * 5).map(|i| (i / (8 * 9 * 7) * 40 + i % 7) as u8).collect();
        let f = dir.join("bold.nii.gz");
        std::fs::write(&f, common::gz(&n.file(&data))).unwrap();
        let mut p = start(&f, 120, 30, Answers::xterm(), &[]);
        shown(&mut p);
        let volume = |t: &Term| -> Option<usize> {
            let text = t.text();
            let rest = &text[text.find("Volume ")? + 7..];
            rest.split_whitespace().next()?.parse().ok()
        };
        assert_eq!(volume(&p.term), Some(0));
        let started = std::time::Instant::now();
        p.send(b" ");
        p.expect("▶ playing");
        assert!(p.until(5.0, |t| volume(t) == Some(2)), "{}", p.term.text());
        // (Two steps of 200 ms at least.)
        assert!(started.elapsed() >= std::time::Duration::from_millis(380), "{:?}", started.elapsed());
        // After the last, the first again.
        assert!(p.until(5.0, |t| volume(t) == Some(4)));
        assert!(p.until(5.0, |t| volume(t) == Some(0)), "{}", p.term.text());
        // Space stops it there.
        p.send(b" ");
        p.expect("Stopped.");
        let stopped = volume(&p.term).unwrap();
        p.until(0.7, |_| false);
        assert_eq!(volume(&p.term), Some(stopped), "no further");
        assert!(!p.term.text().contains("▶ playing"));
        // A volume chosen stops it too.
        p.send(b" ");
        p.expect("▶ playing");
        p.send(b"\x1b[H"); // Home
        assert!(p.until(5.0, |t| volume(t) == Some(0) && !t.text().contains("▶ playing")), "{}", p.term.text());
        p.until(0.7, |_| false);
        assert_eq!(volume(&p.term), Some(0));
        p.send(b"q");
        assert!(p.wait(10).success());
        // A 3D image has no volumes to play: said.
        let head3 = head(&dir, "head.nii.gz");
        let mut p = start(&head3, 120, 30, Answers::xterm(), &[]);
        shown(&mut p);
        p.send(b" ");
        p.expect("Space plays the volumes of a 4D image.");
        p.send(b"q");
        assert!(p.wait(10).success());
        std::fs::remove_dir_all(&dir).ok();
    });
}

/// NIFTI_PREVIEW_CACHE_BYTES sets the slices kept, as for the GNOME viewer:
/// the sandbox's memory cap counts that cache, one per file.
#[test]
fn the_slice_cache_follows_the_environment() {
    if !pty::available() {
        return;
    }
    within(60, "cache", || {
        let dir = tmpdir("tui-cache");
        let f = head(&dir, "head.nii.gz");
        for (cache, compare) in [(1u64 << 20, false), (0, false), (3 << 20, true)] {
            let value = cache.to_string();
            let mut args = vec!["--colormap", "gray"];
            if compare {
                args.extend_from_slice(&["--compare", f.to_str().unwrap()]);
            }
            args.push(f.to_str().unwrap());
            let mut p = Pty::spawn(&args, &[("NIFTI_PREVIEW_CACHE_BYTES", value.as_str())], 120, 30, Answers::xterm());
            shown(&mut p);
            p.send(b"zzxx");
            p.expect("Axial 18/35");
            if let Some(limit) = data_limit(&p) {
                let files = if compare { 2 } else { 1 };
                let expected = files * (gnome_nifti_preview::volume::DEFAULT_MAX_BYTES + cache) + gnome_nifti_preview::sandbox::DATA_LIMIT_SLACK;
                assert_eq!(limit, expected, "cache {cache}, compare {compare}");
            }
            p.send(b"q");
            assert!(p.wait(10).success());
            assert!(p.stderr().is_empty(), "{}", p.stderr());
        }
        std::fs::remove_dir_all(&dir).ok();
    });
}

/// The keys no other session presses: the window (w W b B r), the palette
/// (p), the crosshair (#), one view alone (1 2 3, 0), Page Down, the next
/// and previous file (n N), one volume more or less (, .), Esc.
#[test]
fn the_other_keys() {
    if !pty::available() {
        return;
    }
    within(90, "keys", || {
        let dir = tmpdir("tui-keys");
        let a = head(&dir, "head.nii.gz");
        let b = island(&dir, "island.nii");
        // (The island first: an image of intensities, whose panel gives the window.)
        let mut p = Pty::spawn(&["--colormap", "gray", b.to_str().unwrap(), a.to_str().unwrap()], &[], 140, 44, Answers::xterm());
        shown(&mut p);
        // The window, as the panel gives it: (low, high).
        let window = |t: &Term| -> Option<(f64, f64)> {
            let text = t.text();
            let line = text.lines().find(|l| l.contains("Window "))?;
            let rest = &line[line.find("Window ")? + 7..];
            let (lo, hi) = rest.trim().split_once(" – ")?;
            Some((lo.trim().parse().ok()?, hi.split_whitespace().next()?.parse().ok()?))
        };
        p.send(b"\t");
        assert!(p.until(5.0, |t| window(t).is_some()), "{}", p.term.text());
        let w0 = window(&p.term).unwrap();
        let centre = |w: (f64, f64)| (w.0 + w.1) / 2.0;
        let width = |w: (f64, f64)| w.1 - w.0;
        let changed = |p: &mut Pty, from: (f64, f64)| {
            assert!(p.until(5.0, |t| window(t).is_some_and(|w| w != from)), "{}", p.term.text());
            window(&p.term).unwrap()
        };
        p.send(b"w");
        let w1 = changed(&mut p, w0);
        assert!((width(w1) / width(w0) - 0.8).abs() < 0.02 && (centre(w1) - centre(w0)).abs() < 0.01 * width(w0), "{w0:?} {w1:?}");
        p.send(b"W");
        let w2 = changed(&mut p, w1);
        assert!((width(w2) / width(w0) - 1.0).abs() < 0.02, "{w0:?} {w2:?}");
        p.send(b"b");
        let w3 = changed(&mut p, w2);
        assert!(centre(w3) > centre(w2) && (width(w3) - width(w2)).abs() < 0.01 * width(w0), "darker: {w2:?} {w3:?}");
        p.send(b"B");
        let w4 = changed(&mut p, w3);
        assert!(centre(w4) < centre(w3), "brighter: {w3:?} {w4:?}");
        p.send(b"wr");
        assert!(p.until(5.0, |t| window(t) == Some(w0)), "r: the automatic window again\n{}", p.term.text());
        p.send(b"p");
        p.expect("Palette hot");
        p.send(b"\t");
        // The crosshair, hidden and shown: in hot, the only blue (the line
        // is blended into the image, not of its colour exactly).
        let bluish = |c: Colour| matches!(c, Colour::Rgb([r, g, b]) if b as u32 > r as u32 + 40 && b > g);
        let blue = |t: &Term| t.cells.iter().flatten().any(|c| bluish(c.fg) || bluish(c.bg));
        assert!(p.until(5.0, |t| !t.text().contains("Window ") && blue(t)), "{}", p.term.text());
        p.send(b"#");
        assert!(p.until(5.0, |t| !blue(t)), "crosshair hidden");
        p.send(b"#");
        assert!(p.until(5.0, blue), "crosshair shown");
        // One view alone, then all three.
        p.send(b"1");
        assert!(
            p.until(5.0, |t| t.text().contains("Coronal ") && !t.text().contains("Sagittal ") && !t.text().contains("Axial ")),
            "{}",
            p.term.text()
        );
        p.send(b"2");
        assert!(p.until(5.0, |t| t.text().contains("Sagittal ") && !t.text().contains("Coronal ")), "{}", p.term.text());
        p.send(b"3");
        assert!(p.until(5.0, |t| t.text().contains("Axial ") && !t.text().contains("Sagittal ")), "{}", p.term.text());
        p.send(b"0");
        assert!(p.until(5.0, |t| ["Coronal ", "Sagittal ", "Axial "].iter().all(|v| t.text().contains(v))), "{}", p.term.text());
        // Page Down: the next slice down in the active view.
        p.send(b"\x1b[6~");
        p.expect("Axial 19/39");
        // The next file, and back.
        p.send(b"n");
        p.expect("Axial 18/35");
        p.send(b"N");
        p.expect("/39");
        // Esc quits.
        p.send(b"\x1b");
        assert!(p.wait(10).success());

        // One volume more or less of a 4D image.
        let mut n = Nifti::new(&[8, 9, 7, 5], 2);
        n.pixdim[4] = 2.0;
        let data: Vec<u8> = (0..8 * 9 * 7 * 5).map(|i| (i / (8 * 9 * 7) * 40 + i % 7) as u8).collect();
        let f = dir.join("bold.nii.gz");
        std::fs::write(&f, common::gz(&n.file(&data))).unwrap();
        let mut p = start(&f, 120, 30, Answers::xterm(), &[]);
        shown(&mut p);
        p.send(b"..");
        p.expect("Volume 2");
        p.send(b",");
        p.expect("Volume 1");
        p.send(b"q");
        assert!(p.wait(10).success());
        std::fs::remove_dir_all(&dir).ok();
    });
}

/// `[` and `]` go through the series of a DICOM folder; `--no-series`
/// shows the file alone.
#[test]
fn dicom_series_one_after_another() {
    if !pty::available() {
        return;
    }
    within(60, "series", || {
        let dir = tmpdir("tui-series");
        for k in 0..3 {
            std::fs::write(dir.join(format!("a{k}.dcm")), common::dicom_slice("1.2.3.1", k, "T1")).unwrap();
        }
        std::fs::write(dir.join("b0.dcm"), common::dicom_slice("1.2.3.2", 0, "FLAIR")).unwrap();
        let a1 = dir.join("a1.dcm");
        let mut p = start(&a1, 120, 30, Answers::xterm(), &[]);
        shown(&mut p);
        // (The panel gives the dimensions.)
        p.send(b"\t");
        p.expect("4 × 3 × 3");
        p.send(b"]");
        p.expect("Series 2 · FLAIR");
        p.expect("4 × 3 × 1");
        p.send(b"[");
        p.expect("Series 1 · T1");
        p.expect("4 × 3 × 3");
        p.send(b"q");
        assert!(p.wait(10).success());
        // The file alone.
        let mut p = start(&a1, 120, 30, Answers::xterm(), &["--no-series"]);
        shown(&mut p);
        p.send(b"\t");
        p.expect("4 × 3 × 1");
        p.send(b"q");
        assert!(p.wait(10).success());
        // Not a DICOM image: said.
        let f = head(&dir, "head.nii.gz");
        let mut p = start(&f, 120, 30, Answers::xterm(), &[]);
        shown(&mut p);
        p.send(b"]");
        p.expect("Not a DICOM image: no other series.");
        p.send(b"q");
        assert!(p.wait(10).success());
        std::fs::remove_dir_all(&dir).ok();
    });
}

/// `m` puts a mark at the cursor (again: none), Alt + click one where it
/// is clicked: the status line gives the distance from it to the cursor, in
/// mm, and the views that show it draw it.
#[test]
fn a_mark_and_the_distance_to_it() {
    if !pty::available() {
        return;
    }
    within(60, "mark", || {
        let dir = tmpdir("tui-mark");
        let f = head(&dir, "head.nii.gz");
        let mut p = start(&f, 140, 44, Answers::xterm(), &["--view", "axial", "--no-crop", "--at", "20,24,18"]);
        shown(&mut p);
        let distance = |t: &Term| -> Option<f64> {
            let text = t.text();
            let rest = &text[text.find("↔ ")? + "↔ ".len()..];
            rest.split_whitespace().next()?.parse().ok()
        };
        let marked = |t: &Term| t.cells.iter().flatten().any(|c| c.fg == Colour::Rgb(MARK) || c.bg == Colour::Rgb(MARK));
        assert!(distance(&p.term).is_none() && !marked(&p.term));
        p.send(b"m");
        p.expect("A mark at the cursor");
        // (The message gives way to the readout once the cursor moves.)
        p.send(b"\x1b[C\x1b[C\x1b[C");
        assert!(p.until(5.0, |t| distance(t) == Some(3.0)), "{}", p.term.text());
        assert!(marked(&p.term), "the mark drawn in the axial view\n{}", p.term.text());
        // 10 voxels to the front too: √(9 + 100).
        p.send(b"\x1b[1;2A");
        assert!(p.until(5.0, |t| distance(t).is_some_and(|d| (d - 109f64.sqrt()).abs() < 0.005)), "{:?}\n{}", distance(&p.term), p.term.text());
        // Another slice: the axial view does not show the mark; the distance counts it.
        p.send(b"zzzz");
        assert!(
            p.until(5.0, |t| distance(t).is_some_and(|d| (d - 125f64.sqrt()).abs() < 0.005) && !marked(t)),
            "{:?}\n{}",
            distance(&p.term),
            p.term.text()
        );
        // m again: none.
        p.send(b"m");
        p.expect("Mark removed.");
        p.send(b"\x1b[D");
        assert!(p.until(5.0, |t| voxel_shown(t).is_some() && distance(t).is_none()), "{}", p.term.text());
        // Alt + click on the first cell of the view (its corner voxel, 0, 47):
        // the mark there, the cursor where it was.
        p.send(b"xxxx");
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([22, 34, 18])), "{:?}\n{}", voxel_shown(&p.term), p.term.text());
        let (x0, y0, _, _) = image_box(&p.term);
        p.send(format!("\x1b[<8;{};{}M\x1b[<8;{};{}m", x0 + 1, y0 + 1, x0 + 1, y0 + 1).as_bytes());
        let want = ((22f64).powi(2) + (13f64).powi(2)).sqrt();
        assert!(p.until(5.0, |t| distance(t).is_some_and(|d| (d - want).abs() < 0.005)), "{:?} for {want}\n{}", distance(&p.term), p.term.text());
        assert_eq!(voxel_shown(&p.term), Some([22, 34, 18]), "the cursor stays");
        assert!(marked(&p.term));
        p.send(b"q");
        assert!(p.wait(10).success());
        std::fs::remove_dir_all(&dir).ok();
    });
}

/// `--overlay` in the viewer: the labels over the image, what the overlay
/// holds at the cursor in the status line, H to hide and show it, Shift+H
/// for more of it.
#[test]
fn an_overlay_shown_hidden_and_read_at_the_cursor() {
    if !pty::available() {
        return;
    }
    within(60, "overlay", || {
        let dir = tmpdir("tui-overlay");
        let f = head(&dir, "head.nii.gz");
        let seg = head_labels(&dir, "seg.nii.gz");
        let args = ["--colormap", "gray", "--labels", "freesurfer", "--view", "axial", "--overlay", seg.to_str().unwrap()];
        let mut p = start(&f, 120, 40, Answers::xterm(), &args);
        shown(&mut p);
        // The label's yellow (220, 216, 20), whole or mixed with the grey
        // of the head: cells much less blue than red and green.
        let yellow = |c: Colour| matches!(c, Colour::Rgb([r, g, b]) if r as u32 > b as u32 + 50 && g as u32 > b as u32 + 50);
        let whole = |c: Colour| c == Colour::Rgb([220, 216, 20]);
        let cells = |t: &Term, is: &dyn Fn(Colour) -> bool| t.cells.iter().flatten().filter(|x| is(x.bg) || is(x.fg)).count();
        // At half, two blocks of it, none in the label's whole colour.
        assert!(cells(&p.term, &yellow) > 40 && cells(&p.term, &whole) == 0, "{}", p.term.text());
        assert!(p.term.text().contains("over seg.nii.gz 50 %"), "{}", p.term.text());
        // The cursor in the middle of the head, between the two: no label.
        assert!(!p.term.text().contains("over:"), "{}", p.term.text());
        // Ten voxels to the left: in the left hippocampus.
        p.send(b"\x1b[1;2D");
        p.expect("voxel 10 24 18   -10.0, 0.0, 0.0 mm   over: label 17 · Left-Hippocampus");
        // H: hidden, and the status line no longer reads it; H: back.
        p.send(b"h");
        p.expect("Overlay seg.nii.gz hidden");
        assert!(p.until(5.0, |t| cells(t, &yellow) == 0), "{}", p.term.text());
        p.send(b"\x1b[C");
        p.expect("voxel 11 24 18");
        assert!(!p.term.text().contains("over:") && p.term.text().contains("over seg.nii.gz hidden"), "{}", p.term.text());
        p.send(b"h");
        p.expect("Overlay seg.nii.gz at 50 %");
        assert!(p.until(5.0, |t| cells(t, &yellow) > 40), "{}", p.term.text());
        // Shift+H: 75 %, 100 % (the label's own colour), then 25 %.
        p.send(b"HH");
        p.expect("Overlay seg.nii.gz at 100 %");
        assert!(p.until(5.0, |t| cells(t, &whole) > 40), "{}", p.term.text());
        p.send(b"H");
        p.expect("Overlay seg.nii.gz at 25 %");
        p.send(b"q");
        assert!(p.wait(10).success());
        assert!(p.stderr().is_empty(), "{}", p.stderr());
        // No overlay asked: H says so. An overlay that cannot be read: said,
        // and the image is shown without it.
        let mut p = start(&f, 120, 40, Answers::xterm(), &["--colormap", "gray"]);
        shown(&mut p);
        p.send(b"h");
        p.expect("No overlay (--overlay FILE).");
        p.send(b"q");
        assert!(p.wait(10).success());
        let missing = dir.join("none.nii");
        let mut p = start(&f, 120, 40, Answers::xterm(), &["--colormap", "gray", "--overlay", missing.to_str().unwrap()]);
        p.expect("Overlay none.nii: ");
        assert!(p.term.text().contains("Axial 18/35") && !p.term.text().contains("over none.nii"), "{}", p.term.text());
        p.send(b"q");
        assert!(p.wait(10).success());
        std::fs::remove_dir_all(&dir).ok();
    });
}

/// `--layout grid`: coronal and sagittal above, axial below, and the panel
/// in the cell beside the axial view, on the figure's ground. The views are
/// where they were without the panel, and clicks land on the same voxels.
#[test]
fn a_grid_with_the_panel_in_its_free_cell() {
    if !pty::available() {
        return;
    }
    within(60, "grid", || {
        let dir = tmpdir("tui-grid");
        let f = head(&dir, "head.nii.gz");
        let views = |t: &Term| ["Coronal", "Sagittal", "Axial"].map(|title| common::image_rect(t, title));
        let mut p = start(&f, 120, 40, Answers::xterm(), &["--colormap", "gray", "--layout", "grid"]);
        shown(&mut p);
        let [c, s, a] = views(&p.term);
        // (x, y, w, h) of each image: two above, side by side, the third
        // under the first; one scale (the head is 40 × 48 × 36 mm).
        assert!(c.1 + c.3 <= a.1 && s.1 + s.3 <= a.1 && c.0 + c.2 < s.0 && a.0 + a.2 < s.0, "{c:?} {s:?} {a:?}\n{}", p.term.text());
        assert!(c.2 == a.2 && c.3 == s.3 && a.3 > c.3 && s.2 > c.2, "{c:?} {s:?} {a:?}");
        // The panel: beside the axial view, from the row of its title, under
        // the sagittal view; black behind its text; the views do not move.
        // (The whole screen is written again when the panel opens: the
        // test waits for all of it.)
        p.send(b"\t");
        p.expect("Dimensions");
        p.until(0.5, |_| false);
        let (gx, gy) = p.term.find("Geometry").unwrap();
        assert!(gx > a.0 + a.2 && gx >= s.0 - 1 && gy == a.1 - 2 && gy > s.1 + s.3, "the panel at {gx},{gy}\n{}", p.term.text());
        assert_eq!(p.term.cell(gx, gy).bg, Colour::Rgb([0, 0, 0]));
        assert_eq!(views(&p.term), [c, s, a], "the views where they were");
        // (17 rows of cells for 48 voxels: the middle of the first row is
        // the second voxel from the front, that of the last the second from
        // the back.)
        assert_eq!((a.2, a.3), (28, 17));
        let (x0, y0, x1, y1) = image_box(&p.term);
        click(&mut p, x0, y0);
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([0, 46, 18])), "{:?}\n{}", voxel_shown(&p.term), p.term.text());
        click(&mut p, x1, y1);
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([39, 1, 18])), "{:?}\n{}", voxel_shown(&p.term), p.term.text());
        // One view alone (3), and all three again (0): the grid is back.
        p.send(b"\t3");
        assert!(p.until(5.0, |t| t.find("Coronal").is_none() && t.find("Axial").is_some()), "{}", p.term.text());
        p.send(b"0");
        assert!(p.until(5.0, |t| t.find("Coronal").is_some()), "{}", p.term.text());
        p.until(0.5, |_| false);
        assert_eq!(views(&p.term), [c, s, a]);
        p.send(b"q");
        assert!(p.wait(10).success());
        assert!(p.stderr().is_empty(), "{}", p.stderr());
        // Without the option the panel takes a column on the right, over
        // the whole height.
        let mut p = start(&f, 120, 40, Answers::xterm(), &["--colormap", "gray"]);
        shown(&mut p);
        p.send(b"\t");
        p.expect("Dimensions");
        p.until(0.5, |_| false);
        assert_eq!(p.term.find("Geometry"), Some((81, 0)), "{}", p.term.text());
        p.send(b"q");
        assert!(p.wait(10).success());
        // A terminal where the free cell is too narrow for the panel (23
        // columns): the grid, and with the panel what the viewer does
        // without the option (here: the panel alone).
        let mut p = Pty::spawn(&["--colormap", "gray", f.to_str().unwrap()], &[("NITTY_LAYOUT", "grid")], 44, 24, Answers::xterm());
        p.expect("voxel 20 24 18");
        p.until(0.5, |_| false);
        let [c, s, a] = views(&p.term);
        assert!(c.1 + c.3 <= a.1 && c.0 + c.2 < s.0, "{c:?} {s:?} {a:?}\n{}", p.term.text());
        p.send(b"\t");
        p.expect("Dimensions");
        p.until(0.5, |_| false);
        assert!(p.term.find("Axial").is_none() && p.term.find("Geometry") == Some((1, 0)), "{}", p.term.text());
        p.send(b"q");
        assert!(p.wait(10).success());
        std::fs::remove_dir_all(&dir).ok();
    });
}

/// GNOME Terminal and Ptyxis (VTE 0.84): no image protocol, but octants,
/// which VTE draws itself. Clicks land on the same voxels, and the
/// crosshair, one pixel of an octant wide, is whole.
#[test]
fn octants_in_a_vte_terminal() {
    if !pty::available() {
        return;
    }
    within(60, "octants", || {
        let dir = tmpdir("tui-octants");
        let f = head(&dir, "head.nii.gz");
        let vte = Answers { da1: Some("?65;1;9c"), ..Answers::default() };
        let mut p = Pty::spawn(&["--colormap", "gray", "--view", "axial", f.to_str().unwrap()], &[("VTE_VERSION", "8400")], 120, 40, vte);
        shown(&mut p);
        assert!(p.term.text().contains("octants truecolor"), "{}", p.term.text());
        let (x0, y0, x1, y1) = image_box(&p.term);
        click(&mut p, x0, y0);
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([0, 47, 18])), "{:?}\n{}", voxel_shown(&p.term), p.term.text());
        click(&mut p, x1, y1);
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([39, 0, 18])), "{:?}\n{}", voxel_shown(&p.term), p.term.text());
        // The cursor in the middle, its lines across the edges of the head
        // and of the bright block: the crosshair is whole. Down a column of
        // cells it fills one column of octant pixels (`▌` or `▐`); along a
        // row of cells, one row of them; all in a colour that leans to the
        // crosshair's blue.
        p.send(b"c");
        assert!(p.until(5.0, |t| voxel_shown(t) == Some([20, 24, 18])), "{}", p.term.text());
        let t = &p.term;
        let bluish = |x: usize, y: usize| matches!(t.cell(x, y).fg, Colour::Rgb([r, _, b]) if b as u32 > r as u32 + 40);
        let shown_as =
            |x: usize, y: usize, patterns: &[usize]| patterns.iter().any(|&p| nitty::blocks::OCTANTS[p] == t.cell(x, y).ch) && bluish(x, y);
        let column = (x0..=x1).filter(|&x| (y0..=y1).filter(|&y| shown_as(x, y, &[0x55, 0xaa])).count() >= y1 - y0).count();
        let row = (y0..=y1).filter(|&y| (x0..=x1).filter(|&x| shown_as(x, y, &[0x03, 0x0c, 0x30, 0xc0])).count() >= x1 - x0).count();
        assert_eq!((column, row), (1, 1), "a whole crosshair\n{}", t.text());
        p.send(b"q");
        assert!(p.wait(10).success());
        assert!(p.stderr().is_empty(), "{}", p.stderr());
        std::fs::remove_dir_all(&dir).ok();
    });
}

#[test]
fn image_protocols_are_detected() {
    if !pty::available() {
        return;
    }
    within(60, "detection", || {
        let dir = tmpdir("tui-detect");
        let f = head(&dir, "head.nii.gz");
        // Kitty answers its query: Kitty images, sized in cells.
        let kitty = Answers { kitty: true, version: Some("kitty(0.39.1)"), cell: Some((10, 20)), ..Answers::xterm() };
        let mut p = start(&f, 120, 40, kitty.clone(), &[]);
        shown(&mut p);
        assert!(p.term.text().contains("kitty truecolor"), "{}", p.term.text());
        let sent = |t: &common::vt::Term| t.images.iter().filter(|i| i.kind == "kitty" && i.body.starts_with(b"Ga=T")).count();
        assert!(p.until(5.0, |t| sent(t) >= 3));
        // The crosshair is marked in the margins, in its colour: four marks
        // a view, half a cell against the image. In the middle of a side
        // the mark is where the letter is: the letter takes the colour.
        // Moving the cursor in the axial plane sends only the sagittal view
        // again.
        let blue = common::vt::Colour::Rgb([0x61, 0xad, 0xff]);
        let marks = |t: &Term, shapes: &str| t.cells.iter().flatten().filter(|c| c.fg == blue && shapes.contains(c.ch)).count();
        let (letters, halves) = (marks(&p.term, "LRAPSI"), marks(&p.term, "▄▀▐▌"));
        assert!(letters + halves == 12 && letters >= 6, "{letters} letters and {halves} half cells as marks\n{}", p.term.text());
        assert!(!p.term.cells.iter().flatten().any(|c| c.bg == blue), "no block of the crosshair's colour");
        p.until(0.5, |_| false);
        p.term.images.clear();
        p.send(b"\x1b[C");
        assert!(p.until(5.0, |t| sent(t) >= 1));
        p.until(0.5, |_| false);
        assert_eq!(sent(&p.term), 1, "one view sent again, not three");
        // Three voxels to the right of the middle: the marks above and below
        // the coronal and axial views are now beside their letters.
        p.send(b"\x1b[C");
        p.send(b"\x1b[C");
        assert!(p.until(5.0, |t| marks(t, "▄▀") >= 4 && marks(t, "LRAPSI") + marks(t, "▄▀▐▌") == 12), "{}", p.term.text());
        p.send(b"q");
        assert!(p.wait(10).success());
        // The crosshair asked for in the pictures: no mark in the margins,
        // and a move in the axial plane sends the three views again (two
        // for their crosshair, one for its slice).
        let mut p = start(&f, 120, 40, kitty.clone(), &["--crosshair", "image"]);
        shown(&mut p);
        assert!(p.until(5.0, |t| sent(t) >= 3));
        assert!(!p.term.cells.iter().flatten().any(|c| c.fg == blue || c.bg == blue), "no mark\n{}", p.term.text());
        p.until(0.5, |_| false);
        p.term.images.clear();
        p.send(b"\x1b[C");
        assert!(p.until(5.0, |t| sent(t) >= 3), "{} views sent again", sent(&p.term));
        p.send(b"q");
        assert!(p.wait(10).success());
        // Sixel in DA1.
        let mut p = start(&f, 120, 40, Answers { da1: Some("?62;4;22c"), registers: Some(256), ..Answers::default() }, &[]);
        shown(&mut p);
        assert!(p.term.text().contains("sixel"), "{}", p.term.text());
        assert!(p.until(5.0, |t| t.images.iter().filter(|i| i.kind == "sixel").count() >= 3));
        p.send(b"q");
        assert!(p.wait(10).success());
        // A terminal that answers nothing: text cells, after the wait.
        let t0 = std::time::Instant::now();
        let mut p = start(&f, 120, 40, Answers::default(), &[]);
        shown(&mut p);
        assert!(p.term.text().contains("blocks"), "{}", p.term.text());
        assert!(t0.elapsed().as_secs_f64() < 5.0);
        p.send(b"q");
        assert!(p.wait(10).success());
        // Forced: no query at all.
        let mut p = start(&f, 120, 40, Answers::default(), &["--protocol", "blocks", "--colors", "256"]);
        shown(&mut p);
        assert!(p.term.text().contains("blocks 256"));
        p.send(b"\x03"); // Ctrl-C
        assert!(p.wait(10).success());
        std::fs::remove_dir_all(&dir).ok();
    });
}

#[test]
fn volumes_errors_and_suspend() {
    if !pty::available() {
        return;
    }
    within(60, "4D and errors", || {
        let dir = tmpdir("tui-4d");
        let mut n = Nifti::new(&[8, 9, 7, 5], 2);
        n.pixdim[4] = 2.0;
        let data: Vec<u8> = (0..8 * 9 * 7 * 5).map(|i| (i / (8 * 9 * 7) * 40 + i % 7) as u8).collect();
        let f = dir.join("bold.nii.gz");
        std::fs::write(&f, common::gz(&n.file(&data))).unwrap();
        let mut p = start(&f, 100, 30, Answers::xterm(), &[]);
        shown(&mut p);
        assert!(p.term.text().contains("Volume 0 / 4"), "{}", p.term.text());
        p.send(b".");
        p.expect("Volume 1 / 4 · 2 s");
        p.send(b"\x1b[F"); // End
        p.expect("Volume 4 / 4");
        // The panel: the time course of the voxel.
        p.send(b"i");
        p.expect("Time course");
        // Ctrl-Z gives the terminal back and takes it again (here, outside
        // job control, the stop is ignored by the kernel: it resumes at once).
        let since = p.term.mode_changes.len();
        p.send(b"\x1a");
        assert!(p.until(5.0, |t| t.left_and_came_back("1049", since)), "{:?}", &p.term.mode_changes[since..]);
        assert_eq!(p.termios().c_lflag & libc::ICANON, 0, "raw again");
        // So does a SIGTSTP from elsewhere (kill -TSTP).
        let since = p.term.mode_changes.len();
        p.signal(libc::SIGTSTP);
        assert!(p.until(5.0, |t| t.left_and_came_back("1049", since)), "{:?}", &p.term.mode_changes[since..]);
        p.expect("Volume 4 / 4");
        p.send(b"q");
        assert!(p.wait(10).success());

        // A file that cannot be shown: said in the viewer, q quits.
        let bad = dir.join("bad.nii");
        std::fs::write(&bad, b"not an image at all, but long enough to be read as one maybe").unwrap();
        let mut p = start(&bad, 80, 24, Answers::xterm(), &[]);
        p.expect("q quits");
        // No help there: ? does nothing, and q still quits.
        p.send(b"?q");
        assert!(p.wait(10).success());
        std::fs::remove_dir_all(&dir).ok();
    });
}

#[test]
fn signals_while_asking_and_running() {
    if !pty::available() {
        return;
    }
    within(60, "signals", || {
        let dir = tmpdir("tui-signals");
        let f = head(&dir, "head.nii.gz");
        // SIGTERM while the terminal is asked (it answers nothing): nitty
        // ends at once with the usual status, the terminal given back.
        let mut p = start(&f, 100, 30, Answers::default(), &[]);
        let before = p.initial;
        // (The wait for answers lasts 1 s and more.)
        p.until(0.4, |_| false);
        p.signal(libc::SIGTERM);
        let status = p.wait(5);
        assert_eq!(status.code(), Some(128 + libc::SIGTERM), "{status:?}");
        assert_eq!(p.termios().c_lflag, before.c_lflag);
        // SIGQUIT while it runs: quits like q.
        let mut p = start(&f, 100, 30, Answers::xterm(), &[]);
        shown(&mut p);
        p.signal(libc::SIGQUIT);
        assert!(p.wait(10).success());
        assert_eq!(p.term.modes.get("1049"), Some(&false));
        std::fs::remove_dir_all(&dir).ok();
    });
}
