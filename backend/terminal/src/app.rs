//! The interactive viewer: the views around a cursor, a side panel, a
//! status bar, keys and mouse. Keys follow the Sushi viewer where it has
//! them (O, L, C, V, `,` `.`, Home End, `[` `]`).
//!
//! Each frame is drawn into a grid of cells and only the cells that changed
//! are written, between the begin and end of a synchronized update (no
//! tearing where the terminal supports it); a picture is computed again only
//! when what it shows changed, and images sent with a protocol are sent
//! again only then. Keys that arrive together are handled before drawing,
//! so that a held key never queues frames. The image is read on a helper
//! thread, so that the viewer answers (and quits) while a large or remote
//! file is read.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gnome_nifti_preview::error::Result;
use gnome_nifti_preview::orientation::MODES;
use gnome_nifti_preview::panel::{self, Section};
use gnome_nifti_preview::render;
use gnome_nifti_preview::view::{self, LabelList, LoadState, Loading, Readout};
use gnome_nifti_preview::window::PALETTES;

use crate::args::Options;
use crate::caps::Caps;
use crate::draw;
use crate::graphics::{self, kitty};
use crate::input::{Event, Key, Mods, MouseKind, Parser};
use crate::layout::{self, Extent, ViewBox};
use crate::picture::{Crop, Picture};
use crate::screen::{Rect, Screen, Style};
use crate::text;
use crate::tty::{Tty, Wait};
use crate::viewer::{self, Over, Viewer};

/// Rows of the status bar.
const STATUS_ROWS: usize = 2;
/// The least room (columns, rows) the free cell of the grid must have for
/// the panel to go there.
const GRID_PANEL: (usize, usize) = (24, 6);
/// How long a message stays in the status bar.
const MESSAGE: Duration = Duration::from_secs(4);
/// Polling while something runs in the background (a load, a volume being
/// decompressed).
const TICK: Duration = Duration::from_millis(100);
/// Space plays the volumes of a 4D image at five a second.
const PLAY_STEP: Duration = Duration::from_millis(200);
/// An escape alone is the Esc key when nothing follows within this time.
const ESCAPE: Duration = Duration::from_millis(80);

const HELP: &[(&str, &str)] = &[
    ("← → ↑ ↓", "move the cursor in the active view (Shift: 10 voxels)"),
    ("PgUp PgDn  z x", "next / previous slice of the active view (Shift: 10)"),
    ("mouse", "click: place the cursor · wheel: slices · Shift+wheel: volumes"),
    ("v", "next view becomes the active one"),
    ("1 2 3 / 0", "coronal, sagittal or axial view alone / all three"),
    ("o", "neurological → radiological → stored voxel axes"),
    ("l", "labels or colour ↔ grey levels"),
    ("p", "palette of grey levels: gray, hot, inferno, viridis"),
    ("w W / b B / r", "window narrower, wider / darker, brighter / automatic"),
    (", .  Home End", "previous / next volume, first / last (4D)"),
    ("[ ]", "previous / next DICOM series"),
    ("n N", "next / previous file"),
    ("c", "back to the centre"),
    ("f", "the whole field of view ↔ the part of the image that holds signal"),
    ("+ - =", "zoom in, out (around the cursor; Ctrl+wheel too) / not zoomed"),
    ("Ctrl+← → ↑ ↓", "move what the zoomed views show (Alt too)"),
    ("h H", "overlay shown or hidden / more opaque (--overlay)"),
    ("M  < >", "maximum intensity projection / of a thinner, thicker slab about the cursor"),
    ("Space", "play the volumes of a 4D image, five a second (again: stop)"),
    ("m", "a mark at the cursor, or none: the status line gives the distance to it (Alt+click: a mark there)"),
    ("#", "crosshair shown or hidden"),
    ("Tab  i", "side panel: metadata, labels, time course"),
    ("--compare", "keys act on the file of the active view (v, click); the other follows its cursor, orientation, zoom"),
    ("?", "this help"),
    ("q  Esc", "quit · Ctrl-Z suspends · Ctrl-L redraws"),
];

/// Lines of text and their style.
type Lines = Vec<(String, Style)>;

/// The time course of the voxel under the cursor.
struct Timecourse {
    values: Vec<Option<f64>>,
    /// Every volume was decompressed when it was read.
    complete: bool,
    error: Option<String>,
}

/// What a picture shows (when it changes, the picture is computed again).
#[derive(Debug, Clone, Copy, PartialEq)]
struct PicKey {
    plan: usize,
    index: usize,
    volume: usize,
    mode: &'static str,
    generation: u64,
    size: (usize, usize),
    /// What the view shows of its slice.
    crop: Crop,
    cross: Option<(usize, usize)>,
    /// Where the distance mark is drawn, in pixels of the slice.
    mark: Option<(usize, usize)>,
}

enum State {
    /// Header read, data being read on a helper thread.
    Loading {
        job: Loading,
        path: PathBuf,
        started: Instant,
    },
    Failed {
        name: String,
        message: String,
        about: Vec<Section>,
    },
    Ready(Box<Viewer>),
}

/// What the viewer shows and keeps of one file.
struct Pane {
    state: State,
    /// First time a file is shown: the options place the cursor.
    placed: bool,
    /// The image shown while another series is read, shown again if that
    /// series cannot be.
    fallback: Option<Box<Viewer>>,
    /// The header as the protocol sends it, of the image shown.
    header: Option<serde_json::Value>,
    /// The panel's warnings and lines, for (generation, volume).
    sections: Option<(u64, usize, Vec<String>, Lines)>,
    volume_target: usize,
    volume_progress: Option<f64>,
    readout: Option<Readout>,
    labels: Option<(u64, usize, LabelList)>,
    timecourse: Option<([usize; 3], usize, Timecourse)>,
    pictures: [Option<(PicKey, Picture)>; 3],
    drawn: [Option<(Rect, PicKey)>; 3],
    /// The image protocol's bytes of each picture, to draw it again (after a
    /// full redraw) without encoding it again.
    encoded: [Option<(Rect, PicKey, Vec<u8>)>; 3],
    /// `--compare`: the place of the other file's cursor is beyond this
    /// image (its cursor stays where it was, without a crosshair).
    outside: bool,
}

impl Pane {
    fn new(state: State) -> Pane {
        Pane {
            state,
            placed: false,
            fallback: None,
            header: None,
            sections: None,
            volume_target: 0,
            volume_progress: None,
            readout: None,
            labels: None,
            timecourse: None,
            pictures: [None, None, None],
            drawn: [None, None, None],
            encoded: [None, None, None],
            outside: false,
        }
    }

    fn viewer(&self) -> Option<&Viewer> {
        match &self.state {
            State::Ready(v) => Some(v),
            _ => None,
        }
    }
}

pub struct App<'a> {
    o: &'a Options,
    caps: Caps,
    tty: Tty,
    files: Vec<PathBuf>,
    file: usize,
    /// The file of the active view.
    pane: Pane,
    /// `--compare`: the other file, and which of the two (0: the first, A;
    /// 1: the second, B) `pane` is. What the other's cursor reads, for the
    /// status line, and whether it was said that the two are linked by
    /// voxel indices (no orientation).
    other: Option<Pane>,
    cur: usize,
    other_line: Option<String>,
    linked_said: bool,
    /// The volumes are played (Space): when the last one was shown, and
    /// which file's (`cur`'s value then).
    playing: Option<(Instant, usize)>,
    /// The distance mark (m), a point of the world in mm: it stays from file
    /// to file, and is in both files of --compare.
    mark: Option<[f64; 3]>,
    /// Display mode and colormap asked for, kept from file to file, and
    /// whether the views show the signal alone or the whole field of view.
    mode: &'static str,
    colormap: &'static str,
    cropped: bool,
    /// The overlay asked for, once read (kept from file to file), and
    /// whether reading it was tried.
    over: Option<Over>,
    over_tried: bool,
    active: usize,
    single: Option<usize>,
    panel: bool,
    help: bool,
    crosshair: bool,
    message: Option<(String, Instant)>,
    /// Changes whenever what pictures show changes beyond their key.
    generation: u64,
    /// The views on the screen: their boxes, and which view each is (the
    /// plan, plus 3 for the second file of `--compare`).
    boxes: Vec<(ViewBox, usize)>,
    prev: Option<Screen>,
    quit: bool,
    /// NITTY_TIMING: the time and bytes of each frame on stderr.
    timing: bool,
}

impl<'a> App<'a> {
    pub fn new(o: &'a Options, tty: Tty, caps: Caps) -> App<'a> {
        App {
            o,
            caps,
            tty,
            // (With --compare, the second file is not one to go on to.)
            files: if o.compare { o.files[..1].to_vec() } else { o.files.clone() },
            file: 0,
            pane: Pane::new(State::Failed { name: String::new(), message: String::new(), about: Vec::new() }),
            other: None,
            cur: 0,
            other_line: None,
            linked_said: false,
            playing: None,
            mark: None,
            mode: o.mode,
            colormap: o.colormap,
            cropped: !o.no_crop,
            over: None,
            over_tried: false,
            active: 2,
            single: None,
            panel: false,
            help: false,
            crosshair: true,
            message: None,
            generation: 0,
            boxes: Vec::new(),
            prev: None,
            quit: false,
            timing: std::env::var_os("NITTY_TIMING").is_some(),
        }
    }

    fn say(&mut self, m: impl Into<String>) {
        self.message = Some((m.into(), Instant::now()));
    }

    /// What the pictures show changed (palette, window, colormap, mode,
    /// volume, file): every picture is computed again.
    fn changed(&mut self) {
        self.generation += 1;
        self.pane.readout = None;
        self.pane.timecourse = None;
    }

    /// Only the cursor moved: the readout follows (a message shown in its
    /// place gives way to it); a picture is computed again only if its slice
    /// (or, in text cells, its crosshair) changed.
    fn moved(&mut self) {
        self.pane.readout = None;
        self.message = None;
    }

    /// Open file number `k` and start reading it.
    fn open(&mut self, k: usize) {
        self.file = k;
        self.playing = None;
        self.pane.placed = false;
        self.pane.fallback = None;
        self.pane.header = None;
        let path = self.files[k].clone();
        let name = text::clean(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        // Something on screen at once: opening a DICOM folder takes a moment.
        self.pane.state = State::Failed { name: name.clone(), message: "Opening…".into(), about: Vec::new() };
        let _ = self.draw();
        self.pane.state = match viewer::open_volume(&path, self.o) {
            Ok(vol) => self.start_loading(vol, path),
            Err(e) => State::Failed { name, message: text::clean(&e.message), about: viewer::about_of(&e) },
        };
        self.changed();
    }

    fn start_loading(&mut self, vol: gnome_nifti_preview::volume::Volume, path: PathBuf) -> State {
        match Loading::start(Box::new(vol)) {
            Ok(job) => State::Loading { job, path, started: Instant::now() },
            // No thread could be started: read here.
            Err(mut vol) => match vol.ensure_data().and_then(|_| vol.stats().map(|_| ())) {
                Ok(()) => self.ready(*vol, path),
                Err(e) => State::Failed { name: path.display().to_string(), message: e.message, about: Vec::new() },
            },
        }
    }

    fn ready(&mut self, vol: gnome_nifti_preview::volume::Volume, path: PathBuf) -> State {
        let mut v = match Viewer::new(vol, &path, self.mode, self.colormap, self.o.cache_bytes) {
            Ok(v) => v,
            Err(e) => return State::Failed { name: path.display().to_string(), message: e.message, about: Vec::new() },
        };
        v.cropped = self.cropped;
        // Maximum projections asked for (--mip, --slab): said when refused.
        if let Err(e) = v.set_projection(self.o.projection) {
            self.say(text::clean(&e.message));
        }
        // The overlay is read with the first image (here, not on the helper
        // thread: it is small beside what was just read).
        if !self.over_tried {
            self.over_tried = true;
            match viewer::open_overlay(self.o) {
                Ok(over) => self.over = over,
                Err(e) => self.say(text::clean(&e.message)),
            }
        }
        if self.over.is_some() && !v.vol.orientation_known {
            self.say(viewer::NO_PLACE);
        }
        if !self.pane.placed {
            self.pane.placed = true;
            if let Err(e) = v.place_cursor(self.o) {
                self.say(e.message);
            }
            let views = v.views(self.o.view);
            self.single = (views.len() == 1).then(|| views[0]);
            self.active = self.single.unwrap_or(2);
            self.pane.volume_target = match self.o.volume {
                Some(k) => k.min(v.vol.n_volumes().saturating_sub(1)),
                None => v.vol.current_volume(),
            };
        } else {
            // Another series: it opens on its own volume.
            self.pane.volume_target = v.vol.current_volume();
        }
        self.pane.volume_progress = None;
        self.pane.header = Some(v.header());
        self.pane.fallback = None;
        State::Ready(Box::new(v))
    }

    /// Poll the background work: the load, a volume being decompressed.
    fn poll(&mut self) -> bool {
        let mut changed = self.poll_file();
        // --compare: the other file too, once it is the one in `pane`.
        if self.other.is_some() {
            let was_ready = self.other.as_ref().is_some_and(|o| o.viewer().is_some());
            self.swap_files();
            changed |= self.poll_file();
            self.swap_files();
            let other = self.other.as_ref().map(|o| &o.state);
            if let Some(State::Failed { name, message, .. }) = other {
                // (Not readable: the first file alone, and why.)
                let m = format!("{}: {message}", if name.is_empty() { "The second file" } else { name.as_str() });
                self.other = None;
                self.say(m);
                self.redraw_all();
            } else if !was_ready && self.other.as_ref().is_some_and(|o| o.viewer().is_some()) {
                self.follow();
                self.redraw_all();
            }
        }
        changed |= self.play();
        if self.message.as_ref().is_some_and(|(_, t)| t.elapsed() > MESSAGE) {
            self.message = None;
            changed = true;
        }
        // The time course is read again until every volume is in.
        changed |= self.panel && self.pane.timecourse.as_ref().is_some_and(|(_, _, t)| !t.complete);
        changed
    }

    /// Poll what is read for the file in `pane`: its load, a volume being
    /// decompressed.
    fn poll_file(&mut self) -> bool {
        let mut changed = false;
        if let State::Loading { job, path, .. } = &self.pane.state {
            match job.poll() {
                LoadState::Running => changed = true, // the progress moved
                LoadState::Done(vol, result) => {
                    let path = path.clone();
                    self.pane.state = match (result, self.pane.fallback.take()) {
                        (Ok(()), _) => self.ready(*vol, path),
                        // A series that cannot be read: back to the one shown.
                        (Err(e), Some(previous)) => {
                            self.say(text::clean(&e.message));
                            State::Ready(previous)
                        }
                        (Err(e), None) => {
                            State::Failed { name: path.display().to_string(), message: text::clean(&e.message), about: viewer::about_of(&e) }
                        }
                    };
                    self.changed();
                    self.prev = None;
                    changed = true;
                }
                LoadState::Lost => {
                    let message = "Internal error while reading the image.";
                    self.pane.state = match self.pane.fallback.take() {
                        Some(previous) => {
                            self.say(message);
                            State::Ready(previous)
                        }
                        None => State::Failed { name: path.display().to_string(), message: message.into(), about: Vec::new() },
                    };
                    self.redraw_all();
                    changed = true;
                }
            }
        }
        let target = self.pane.volume_target;
        if let State::Ready(v) = &mut self.pane.state {
            if v.vol.browsable() && target != v.vol.current_volume() {
                let before = v.vol.current_volume();
                match v.vol.set_volume(target as i64) {
                    Ok((true, _)) => {
                        let now = v.vol.current_volume();
                        // (A volume past the last one is clamped to it.)
                        self.pane.volume_target = now;
                        self.pane.volume_progress = None;
                        if now != before {
                            self.changed();
                        }
                    }
                    Ok((false, p)) => self.pane.volume_progress = Some(p),
                    Err(e) => {
                        let shown = v.vol.current_volume();
                        self.pane.volume_target = shown;
                        self.pane.volume_progress = None;
                        self.say(e.message);
                    }
                }
                changed = true;
            }
        }
        changed
    }

    /// Playing: the next volume (the first after the last) once the one
    /// asked is shown, decompressed, and `PLAY_STEP` after it was.
    fn play(&mut self) -> bool {
        let Some((last, file)) = self.playing else { return false };
        let swapped = file != self.cur && self.other.is_some();
        if swapped {
            self.swap_files();
        }
        let mut next = None;
        match &self.pane.state {
            State::Ready(v) if v.vol.browsable() => {
                let shown = v.vol.current_volume();
                if self.pane.volume_target == shown && last.elapsed() >= PLAY_STEP {
                    next = Some((shown + 1) % v.vol.n_volumes());
                }
            }
            // (Another file, a series being read, a 3D image: no more.)
            _ => self.playing = None,
        }
        if let Some(k) = next {
            self.pane.volume_target = k;
            self.playing = Some((Instant::now(), file));
        }
        if swapped {
            self.swap_files();
        }
        next.is_some()
    }

    fn busy(&self) -> bool {
        let decompressing = self.panel && self.pane.timecourse.as_ref().is_some_and(|(_, _, t)| !t.complete);
        let reading = |p: &Pane| matches!(p.state, State::Loading { .. }) || p.volume_progress.is_some();
        reading(&self.pane) || self.other.as_ref().is_some_and(reading) || self.message.is_some() || decompressing || self.playing.is_some()
    }

    // ------------------------------------------------------------ --compare

    /// Exchange the file in `pane` and the other one of `--compare`.
    fn swap_files(&mut self) {
        if let Some(other) = &mut self.other {
            std::mem::swap(&mut self.pane, other);
            self.cur = 1 - self.cur;
        }
    }

    /// Start reading the second file of `--compare` (on a helper thread,
    /// as the first): its cursor will follow the first's.
    fn open_other(&mut self, path: PathBuf) {
        self.other = Some(Pane { placed: true, ..Pane::new(State::Failed { name: String::new(), message: String::new(), about: Vec::new() }) });
        self.swap_files();
        let name = text::clean(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        self.pane.state = match viewer::open_volume(&path, self.o) {
            Ok(vol) => self.start_loading(vol, path),
            Err(e) => State::Failed { name, message: text::clean(&e.message), about: Vec::new() },
        };
        self.swap_files();
    }

    /// The letter of a file of `--compare`: A for the first, B for the second.
    fn letter(file: usize) -> char {
        if file == 0 {
            'A'
        } else {
            'B'
        }
    }

    /// The other file of `--compare` keeps what lets the two be compared
    /// (the display mode, the box of the signal, the zoom) and goes to the
    /// place of the active one's cursor, by the world; beyond its image its
    /// cursor stays where it was and shows no crosshair.
    fn follow(&mut self) {
        let (State::Ready(a), Some(o)) = (&mut self.pane.state, &mut self.other) else { return };
        let State::Ready(b) = &mut o.state else { return };
        let mut moved = false;
        if b.cropped != a.cropped {
            b.set_cropped(a.cropped);
        }
        if b.projection != a.projection {
            // (Not of the colours of an RGB image.)
            let colours = b.effective_colormap().is_ok_and(|c| c == "rgb");
            let wanted = if colours { None } else { a.projection };
            moved |= b.projection != wanted;
            b.projection = wanted;
        }
        if b.mode != a.mode {
            if let Err(e) = b.set_mode(a.mode) {
                self.message = Some((text::clean(&e.message), Instant::now()));
            }
            moved = true;
        }
        // (B shows the part of the world A does, as the cursor left it.)
        let _ = a.frame();
        let _ = b.frame();
        if self.cur == 0 {
            b.fit_to(Some(a));
        } else {
            a.fit_to(Some(b));
        }
        match a.cursor_in(b) {
            Some(c) => {
                moved |= b.cursor != c || o.outside;
                b.cursor = c;
                o.outside = false;
            }
            None => {
                moved |= !o.outside;
                o.outside = true;
            }
        }
        // (Around its own cursor, now at the same place.)
        if b.zoom_steps() != a.zoom_steps() {
            let _ = b.zoom(a.zoom_steps() as i64 - b.zoom_steps() as i64);
        }
        if moved {
            o.readout = None;
        }
        self.pane.outside = false;
        let unlinked = !(a.vol.orientation_known && b.vol.orientation_known);
        if unlinked && !self.linked_said {
            self.linked_said = true;
            self.message = Some(("An image has no orientation: the two cursors are on the same voxel indices.".into(), Instant::now()));
        }
    }

    /// Run until the user quits.
    pub fn run(mut self, early: Vec<Event>) -> std::io::Result<()> {
        self.tty.raw()?;
        self.tty.enter(!self.o.no_mouse)?;
        self.open(0);
        if self.o.compare {
            self.open_other(self.o.files[1].clone());
        }
        let mut parser = Parser::new();
        for e in early {
            self.event(e);
        }
        let mut dirty = true;
        while !self.quit {
            if dirty {
                self.draw()?;
                dirty = false;
            }
            let timeout = if parser.pending() {
                Some(ESCAPE)
            } else if self.busy() {
                Some(TICK)
            } else {
                None
            };
            match self.tty.wait(timeout)? {
                Wait::Input(bytes) => {
                    for e in parser.feed(&bytes) {
                        self.event(e);
                    }
                    dirty = true;
                }
                Wait::Signals(signals) => {
                    for s in signals {
                        match s {
                            libc::SIGTERM | libc::SIGHUP | libc::SIGINT | libc::SIGQUIT => self.quit = true,
                            // Stopped from outside (kill -TSTP): as Ctrl-Z.
                            libc::SIGTSTP => {
                                self.tty.suspend(!self.o.no_mouse)?;
                                self.redraw_all();
                            }
                            // Continued after a stop from outside: take the terminal again.
                            libc::SIGCONT => {
                                self.tty.raw()?;
                                self.tty.enter(!self.o.no_mouse)?;
                                self.redraw_all();
                            }
                            _ => self.redraw_all(), // SIGWINCH
                        }
                    }
                    dirty = true;
                }
                Wait::Timeout => {
                    for e in parser.flush() {
                        self.event(e);
                    }
                    dirty |= self.poll();
                }
            }
            dirty |= self.poll();
        }
        Ok(())
    }

    /// Forget what the terminal shows: everything is written again.
    fn redraw_all(&mut self) {
        self.prev = None;
        self.pane.drawn = [None, None, None];
        if let Some(o) = &mut self.other {
            o.drawn = [None, None, None];
        }
    }

    // ------------------------------------------------------------ events

    fn event(&mut self, e: Event) {
        match e {
            Event::Key(k, m) => self.key(k, m),
            Event::Mouse { kind, x, y, mods } => self.mouse(kind, x, y, mods),
            Event::Reply(_) => return,
        }
        if self.other.is_some() {
            self.follow();
        }
    }

    fn key(&mut self, k: Key, m: Mods) {
        // Any key but q and the Ctrl ones (quit, suspend, redraw) closes the help.
        if self.help && !m.ctrl && k != Key::Char('q') {
            self.help = false;
            return;
        }
        let step = if m.shift { 10 } else { 1 };
        // Ctrl or Alt and an arrow: what the zoomed views show moves.
        if (m.ctrl || m.alt) && matches!(k, Key::Left | Key::Right | Key::Up | Key::Down) {
            let (dx, dy) = match k {
                Key::Left => (-step, 0),
                Key::Right => (step, 0),
                Key::Up => (0, -step),
                _ => (0, step),
            };
            let active = self.active;
            if let State::Ready(v) = &mut self.pane.state {
                if v.zoom_factor() == 1.0 {
                    self.say("The views are not zoomed in: nothing to move (+ zooms in).");
                } else {
                    v.pan(active, dx, dy);
                    // --compare: the other's views move with them.
                    if let Some(State::Ready(b)) = self.other.as_mut().map(|o| &mut o.state) {
                        b.pan(active, dx, dy);
                    }
                }
            }
            return;
        }
        match (k, m.ctrl) {
            (Key::Char('c'), true) | (Key::Char('q'), false) | (Key::Esc, _) => self.quit = true,
            (Key::Char('z'), true) => {
                if self.tty.suspend(!self.o.no_mouse).is_err() {
                    self.quit = true;
                }
                self.redraw_all();
            }
            (Key::Char('l'), true) => self.redraw_all(),
            (_, true) => {}
            (Key::Char('?'), _) => self.help = matches!(self.pane.state, State::Ready(_)),
            (Key::Tab | Key::Char('i'), _) => {
                self.panel = !self.panel;
                self.redraw_all();
            }
            // --compare: after the last view of one file, the first of the other.
            (Key::Char('v'), _) if self.other.as_ref().is_some_and(|o| o.viewer().is_some()) && matches!(self.pane.state, State::Ready(_)) => {
                let shown = self.shown();
                match shown.iter().position(|&p| p == self.active) {
                    Some(i) if i + 1 < shown.len() => self.active = shown[i + 1],
                    _ => {
                        self.swap_files();
                        self.active = shown[0];
                    }
                }
                if self.single.is_some() {
                    self.single = Some(self.active);
                    self.redraw_all();
                }
                self.pane.readout = None;
            }
            (Key::Char('n'), _) if self.files.len() > 1 => self.open((self.file + 1) % self.files.len()),
            (Key::Char('N'), _) if self.files.len() > 1 => self.open((self.file + self.files.len() - 1) % self.files.len()),
            _ => {
                if let Err(e) = self.viewer_key(k, step) {
                    self.say(text::clean(&e.message));
                }
            }
        }
    }

    fn viewer_key(&mut self, k: Key, step: i64) -> Result<()> {
        let State::Ready(v) = &mut self.pane.state else { return Ok(()) };
        let active = self.active;
        let cursor = v.cursor;
        let mut note = None;
        match k {
            Key::Left => move_cursor(v, active, -step, 0),
            Key::Right => move_cursor(v, active, step, 0),
            Key::Up => move_cursor(v, active, 0, -step),
            Key::Down => move_cursor(v, active, 0, step),
            Key::PageUp | Key::Char('z') => scroll(v, active, step),
            Key::PageDown | Key::Char('x') => scroll(v, active, -step),
            Key::Char('Z') => scroll(v, active, 10),
            Key::Char('X') => scroll(v, active, -10),
            Key::Char('c') => v.cursor = v.grid().center(),
            Key::Char('v') => {
                let shown = self.shown();
                let i = shown.iter().position(|&p| p == active).map_or(0, |i| (i + 1) % shown.len());
                self.active = shown[i];
                // (In a projection, the value shown is that of the active view's ray.)
                self.pane.readout = None;
                if self.single.is_some() {
                    self.single = Some(self.active);
                    self.redraw_all();
                }
                return Ok(());
            }
            Key::Char(c @ '1'..='3') => {
                let p = c as usize - '1' as usize;
                self.single = Some(p);
                self.active = p;
                self.redraw_all();
                return Ok(());
            }
            Key::Char('0') => {
                self.single = None;
                self.redraw_all();
                return Ok(());
            }
            Key::Char('o') => {
                let i = MODES.iter().position(|m| *m == v.mode).unwrap_or(0);
                v.set_mode(MODES[(i + 1) % MODES.len()])?;
                let m = v.effective_mode();
                let asked = v.mode;
                self.mode = asked;
                self.redraw_all();
                self.changed();
                if m != asked {
                    self.say("No orientation in this file: the stored voxel axes are shown.");
                }
                return Ok(());
            }
            Key::Char('l') => {
                let choices = render::colormap_choices(&mut v.vol)?;
                let shown = v.effective_colormap()?;
                if choices.len() < 2 {
                    self.say("Grey levels are the only colours of this image.");
                    return Ok(());
                }
                let i = choices.iter().position(|c| *c == shown).unwrap_or(0);
                v.colormap = choices[(i + 1) % choices.len()];
                self.colormap = v.colormap;
                // (Colours have no maximum projection.)
                if v.projection.is_some() && v.effective_colormap()? == "rgb" {
                    v.projection = None;
                    note = Some("Colours: slices again (a colour image has no maximum projection).".to_string());
                }
            }
            Key::Char('p') => {
                let i = PALETTES.iter().position(|p| *p == v.vol.palette).unwrap_or(0);
                v.vol.palette = PALETTES[(i + 1) % PALETTES.len()];
                v.cache.clear();
                let grey = if v.effective_colormap()? != "gray" { " (shown on grey levels)" } else { "" };
                note = Some(format!("Palette {}{grey}", v.vol.palette));
            }
            Key::Char(c @ ('w' | 'W' | 'b' | 'B')) => {
                let w = v.vol.display_window()?;
                let width = if w.high > w.low { w.high - w.low } else { w.low.abs().max(1.0) * 0.1 };
                let centre = (w.low + w.high) / 2.0;
                let (centre, width) = match c {
                    'w' => (centre, width * 0.8),
                    'W' => (centre, width * 1.25),
                    'b' => (centre + 0.1 * width, width),
                    _ => (centre - 0.1 * width, width),
                };
                v.vol.set_window(Some((centre - width / 2.0, centre + width / 2.0)))?;
                v.cache.clear();
            }
            Key::Char('r') => {
                v.vol.set_window(None)?;
                v.vol.set_use_file_window(true);
                v.cache.clear();
            }
            Key::Char('m') => {
                if self.mark.take().is_some() {
                    note = Some("Mark removed.".to_string());
                } else {
                    self.mark = Some(v.world_mm(v.cursor));
                    note = Some("A mark at the cursor (m: none); the status line gives the distance to it.".to_string());
                }
            }
            Key::Char(' ') => {
                if !v.vol.browsable() {
                    self.say("Space plays the volumes of a 4D image.");
                    return Ok(());
                }
                if self.playing.take().is_none() {
                    self.playing = Some((Instant::now(), self.cur));
                    self.say("Playing the volumes, five a second (Space stops).");
                } else {
                    self.say("Stopped.");
                }
                return Ok(());
            }
            Key::Char(',') | Key::Char('.') | Key::Home | Key::End => {
                if !v.vol.browsable() {
                    return Ok(());
                }
                // (A volume chosen stops the playing.)
                self.playing = None;
                let last = v.vol.n_volumes() - 1;
                self.pane.volume_target = match k {
                    Key::Char(',') => self.pane.volume_target.saturating_sub(step as usize),
                    Key::Char('.') => (self.pane.volume_target + step as usize).min(last),
                    Key::Home => 0,
                    _ => last,
                };
                return Ok(());
            }
            Key::Char('[') | Key::Char(']') => return self.step_series(if k == Key::Char('[') { -1 } else { 1 }),
            Key::Char('#') => {
                self.crosshair = !self.crosshair;
                return Ok(());
            }
            Key::Char('h' | 'H') => {
                let Some(over) = &mut self.over else {
                    self.say("No overlay (--overlay FILE).");
                    return Ok(());
                };
                if k == Key::Char('h') {
                    over.shown = !over.shown;
                } else {
                    let i = viewer::OPACITIES.iter().position(|x| *x > over.opacity + 1e-3).unwrap_or(0);
                    over.opacity = viewer::OPACITIES[i];
                    over.shown = true;
                }
                note = Some(if over.shown {
                    format!("Overlay {} at {} %", over.name, (over.opacity * 100.0).round())
                } else {
                    format!("Overlay {} hidden", over.name)
                });
            }
            Key::Char(c @ ('+' | '-')) => {
                let before = v.zoom_factor();
                let now = v.zoom(if c == '+' { 1 } else { -1 })?;
                if now == before && c == '+' {
                    self.say(if now == 1.0 {
                        "This image is too small to zoom in.".to_string()
                    } else {
                        format!("Zoomed in as far as it goes (×{}).", panel::format_number(now, 2))
                    });
                }
                return Ok(());
            }
            Key::Char('=') => {
                v.zoom(-(viewer::ZOOM_STEPS as i64))?;
                return Ok(());
            }
            Key::Char('M') => {
                if v.projection.is_some() {
                    v.projection = None;
                    note = Some("Slices again (M: the maximum projection).".to_string());
                } else if v.vol.mrs.is_some() || v.effective_colormap()? == "rgb" {
                    let what = if v.vol.mrs.is_some() { "A spectrum" } else { "A colour image (L: its grey levels)" };
                    self.say(format!("{what} has no maximum projection."));
                    return Ok(());
                } else {
                    v.projection = Some(None);
                    note = Some("The maximum along each view, of the whole image (< > a slab about the cursor).".to_string());
                }
            }
            Key::Char(c @ ('<' | '>')) => {
                let Some(slab) = v.projection else {
                    self.say("< and > set how thick a maximum projection is (M first).");
                    return Ok(());
                };
                let i = view::SLABS_MM.iter().position(|s| *s == slab).unwrap_or(0);
                let j = if c == '<' { (i + 1).min(view::SLABS_MM.len() - 1) } else { i.saturating_sub(1) };
                v.projection = Some(view::SLABS_MM[j]);
                note = Some(match view::SLABS_MM[j] {
                    None => "The maximum along each view, of the whole image.".to_string(),
                    Some(mm) => format!("The maximum along each view, of a slab {} mm thick about the cursor.", panel::format_number(mm, 3)),
                });
            }
            Key::Char('f') => {
                v.set_cropped(!v.cropped);
                self.cropped = v.cropped;
                let m = if v.cropped { "The part of the image that holds signal (f: the whole field of view)." } else { "The whole field of view." };
                self.say(m);
                return Ok(());
            }
            _ => return Ok(()),
        }
        let now = v.cursor;
        if let Some(n) = note {
            self.say(n);
        }
        if now != cursor {
            self.moved();
        } else if !matches!(k, Key::Left | Key::Right | Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Char('z' | 'x' | 'Z' | 'X' | 'c')) {
            self.changed();
        }
        Ok(())
    }

    fn step_series(&mut self, d: i64) -> Result<()> {
        let State::Ready(v) = &mut self.pane.state else { return Ok(()) };
        if v.vol.header.dicom.is_none() {
            self.say("Not a DICOM image: no other series.");
            return Ok(());
        }
        let (catalog, current) = view::series_catalog(&mut v.vol)?;
        let list = catalog.related(current.as_deref());
        if list.len() < 2 {
            self.say("No other series here.");
            return Ok(());
        }
        let i = list.iter().position(|s| Some(s.uid.as_str()) == current.as_deref()).unwrap_or(0) as i64;
        let next = list[(i + d).rem_euclid(list.len() as i64) as usize];
        let label = panel::series_label(next, false);
        let mut vol = view::open_series_with(&v.vol, &next.uid, self.o.max_bytes)?;
        viewer::apply_options(&mut vol, self.o)?;
        let path = v.path.clone();
        self.say(format!("Series {}", text::clean(&label)));
        let shown = std::mem::replace(&mut self.pane.state, State::Failed { name: String::new(), message: String::new(), about: Vec::new() });
        if let State::Ready(previous) = shown {
            self.pane.fallback = Some(previous);
        }
        self.pane.state = self.start_loading(vol, path);
        self.changed();
        Ok(())
    }

    fn mouse(&mut self, kind: MouseKind, x: usize, y: usize, mods: Mods) {
        let Some(&(b, view)) = self.boxes.iter().find(|(b, _)| b.frame.contains(x, y)) else { return };
        // --compare: a view of the other file makes it the active one.
        let (file, plan) = (view / 3, view % 3);
        if file != self.cur {
            self.swap_files();
        }
        let State::Ready(v) = &mut self.pane.state else { return };
        match kind {
            // Alt + click: the distance mark there (the cursor stays).
            MouseKind::Press(0) if mods.alt && b.image.contains(x, y) => {
                let (col, row) =
                    v.crop(plan).at(((x - b.image.x) as f64 + 0.5) / b.image.w as f64, ((y - b.image.y) as f64 + 0.5) / b.image.h as f64);
                let g = v.plans[plan].grid_point(v.index(plan), col, row);
                self.mark = Some(v.world_mm(g));
                self.changed();
                return;
            }
            MouseKind::Press(0) | MouseKind::Drag(0) if b.image.contains(x, y) => {
                self.active = plan;
                // The middle of the cell, across and down what the view shows.
                let (col, row) =
                    v.crop(plan).at(((x - b.image.x) as f64 + 0.5) / b.image.w as f64, ((y - b.image.y) as f64 + 0.5) / b.image.h as f64);
                v.cursor = v.plans[plan].grid_point(v.index(plan), col, row);
                // In a projection: the voxel of that ray where the maximum is.
                if let Some(slab) = v.projection {
                    match v.max_under(plan, v.cursor, slab) {
                        Ok(g) => v.cursor = g,
                        Err(e) => self.message = Some((text::clean(&e.message), Instant::now())),
                    }
                }
            }
            MouseKind::Press(0) => self.active = plan,
            MouseKind::WheelUp | MouseKind::WheelDown => {
                let d = if kind == MouseKind::WheelUp { 1 } else { -1 };
                // Ctrl + wheel zooms, as in the GNOME viewer (around the cursor here).
                if mods.ctrl {
                    if let Err(e) = v.zoom(d) {
                        self.say(text::clean(&e.message));
                    }
                    return;
                }
                if mods.shift && v.vol.browsable() {
                    let last = v.vol.n_volumes() - 1;
                    self.pane.volume_target = (self.pane.volume_target as i64 + d).clamp(0, last as i64) as usize;
                    self.playing = None;
                    return;
                }
                scroll(v, plan, d);
            }
            _ => return,
        }
        self.moved();
    }

    /// The views shown (plan indices).
    fn shown(&self) -> Vec<usize> {
        match (&self.pane.state, self.single) {
            (_, Some(p)) => vec![p],
            (State::Ready(v), None) => v.views(None),
            _ => vec![0, 1, 2],
        }
    }

    // ------------------------------------------------------------ drawing

    fn draw(&mut self) -> std::io::Result<()> {
        let started = Instant::now();
        let (cols, rows, _, _) = self.tty.size();
        let mut s = Screen::new(cols, rows);
        let mut images: Vec<(usize, Rect, PicKey)> = Vec::new();
        let mut boxes = Vec::new();
        match &self.pane.state {
            State::Loading { job, path, started } => {
                let name = text::clean(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
                let p = job.fraction();
                let rate = job.rate().map(|r| format!(" · {}/s", panel::format_bytes(r as u64))).unwrap_or_default();
                let spin = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"][(started.elapsed().as_millis() / 100) as usize % 10];
                let lines = [name, format!("{spin} Reading… {} %{rate}", (p * 100.0).floor()), String::new(), "q quits".into()];
                centre_lines(&mut s, &lines);
            }
            State::Failed { name, message, about } => {
                let mut lines = vec![(name.clone(), Style::default().bold()), (message.clone(), Style::default())];
                lines.push((String::new(), Style::default()));
                lines.extend(draw::section_lines(about));
                lines.push((String::new(), Style::default()));
                lines.push((if self.files.len() > 1 { "n N other files · q quits" } else { "q quits" }.into(), Style::default().dim()));
                for (y, (l, st)) in lines.iter().enumerate().take(rows) {
                    s.put(1, y, &text::fit(l, cols.saturating_sub(2)), *st, cols);
                }
            }
            State::Ready(_) if self.help => {
                let w = HELP.iter().map(|(k, _)| text::str_width(k)).max().unwrap_or(0);
                s.put(1, 0, "nitty — keys", Style::default().bold(), cols);
                for (y, (k, d)) in HELP.iter().enumerate() {
                    s.put(2, y + 2, k, Style::default().bold(), cols);
                    s.put(4 + w, y + 2, d, Style::default(), cols.saturating_sub(4 + w));
                }
                s.put(1, HELP.len() + 3, "any key returns to the image", Style::default().dim(), cols);
            }
            State::Ready(_) => {
                if let Err(e) = self.draw_viewer(&mut s, &mut images, &mut boxes) {
                    s = Screen::new(cols, rows);
                    s.put(1, 0, &text::clean(&e.message), Style::default(), cols.saturating_sub(1));
                    images.clear();
                    boxes.clear();
                }
            }
        }
        // A new layout: everything is drawn again (and Kitty's images removed).
        let rects: Vec<Rect> = boxes.iter().map(|(b, _): &(ViewBox, usize)| b.image).collect();
        let old: Vec<Rect> = self.boxes.iter().map(|(b, _)| b.image).collect();
        if rects != old {
            self.redraw_all();
        }
        self.boxes = boxes;
        let mut out = b"\x1b[?2026h".to_vec();
        if self.prev.is_none() && self.caps.graphics == crate::caps::Graphics::Kitty {
            graphics::put(&kitty::delete_all(), &self.caps, &mut out);
        }
        s.diff(self.prev.as_ref(), self.caps.depth, &mut out);
        // (With --compare, the pictures of the other file are in its pane:
        // it is swapped in to send them, and back.)
        let cur = self.cur;
        for (view, r, key) in images {
            let (file, plan) = (view / 3, view % 3);
            if file != self.cur {
                self.swap_files();
            }
            if self.pane.drawn[plan] == Some((r, key)) {
                continue;
            }
            let Some((_, pic)) = &self.pane.pictures[plan] else { continue };
            out.extend_from_slice(format!("\x1b[{};{}H", r.y + 1, r.x + 1).as_bytes());
            let id = view as u32 + 1;
            if self.caps.graphics == crate::caps::Graphics::Kitty && self.pane.drawn[plan].is_some() {
                graphics::put(&kitty::delete(id), &self.caps, &mut out);
            }
            if !matches!(&self.pane.encoded[plan], Some((er, ek, _)) if *er == r && *ek == key) {
                self.pane.encoded[plan] = Some((r, key, graphics::encode(pic, r, &self.caps, id)));
            }
            if let Some((_, _, bytes)) = &self.pane.encoded[plan] {
                out.extend_from_slice(bytes);
            }
            self.pane.drawn[plan] = Some((r, key));
        }
        if self.cur != cur {
            self.swap_files();
        }
        out.extend_from_slice(b"\x1b[?2026l");
        self.prev = Some(s);
        let computed = started.elapsed();
        self.tty.write(&out)?;
        if self.timing {
            eprintln!(
                "nitty: frame {:.2} ms to compute, {:.2} ms in all, {} bytes",
                computed.as_secs_f64() * 1e3,
                started.elapsed().as_secs_f64() * 1e3,
                out.len()
            );
        }
        Ok(())
    }

    fn draw_viewer(&mut self, s: &mut Screen, images: &mut Vec<(usize, Rect, PicKey)>, boxes: &mut Vec<(ViewBox, usize)>) -> Result<()> {
        let (cols, rows) = (s.w, s.h);
        let shown = self.shown();
        if !shown.contains(&self.active) {
            self.active = shown[0];
        }
        let State::Ready(v) = &mut self.pane.state else { return Ok(()) };
        if self.pane.readout.is_none() {
            self.pane.readout = Some(v.readout_in(self.active)?.0);
        }
        // A single-voxel spectrum has no views: its plot.
        if v.vol.mrs.is_some() && v.vol.shape3 == [1, 1, 1] {
            let panel_w = if self.panel { 48.min(cols) } else { 0 };
            let area = Rect { x: 0, y: 0, w: cols.saturating_sub(panel_w + usize::from(self.panel)), h: rows.saturating_sub(STATUS_ROWS) };
            if let Some(b) = layout::arrange_in(area, &[Extent { w: 4.0, h: 3.0 }], self.caps.cell_aspect(), &layout::arrangements(1)) {
                let b = b[0];
                let size = draw::picture_size(&self.caps, b.image, (1024, 768));
                let crop = Crop { x: 0, y: 0, w: size.0, h: size.1 };
                let key = PicKey { plan: 0, index: 0, volume: 0, mode: "spectrum", generation: self.generation, size, crop, cross: None, mark: None };
                if self.pane.pictures[0].as_ref().map(|(k, _)| *k) != Some(key) {
                    let opts = gnome_nifti_preview::thumbnail::Options { size: size.0.clamp(16, 2048), ..Default::default() };
                    let p = gnome_nifti_preview::thumbnail::render(&mut v.vol, &opts)?;
                    let rgb = gnome_nifti_preview::thumbnail::resample(&p.rgb, p.width, p.height, size.0, size.1, false)?;
                    self.pane.pictures[0] = Some((key, Picture::new(size.0, size.1, rgb)));
                }
                s.put(b.frame.x, b.frame.y, " Spectrum ", Style::default().bold(), b.frame.w);
                if let Some((_, pic)) = &self.pane.pictures[0] {
                    draw::view_cells(s, &self.caps, b.image, pic);
                }
                images.push((0, b.image, key));
                boxes.push((b, 0));
            }
            if self.panel {
                self.draw_panel(s, Rect { x: cols - panel_w, y: 0, w: panel_w, h: rows.saturating_sub(STATUS_ROWS) })?;
            }
            self.draw_status(s)?;
            if !self.caps.graphics.is_image() {
                images.clear();
            }
            return Ok(());
        }
        // --compare: the views of both files side by side, once both are read.
        let compare = self.other.as_ref().is_some_and(|o| o.viewer().is_some());
        let extent = |v: &Viewer, p: usize| {
            let (w, h) = v.extent(p);
            Extent { w, h }
        };
        // What each view shows: the signal, grown to where the cursor went.
        v.frame()?;
        let mut extents: Vec<Extent> = shown.iter().map(|&p| extent(v, p)).collect();
        if let Some(State::Ready(b)) = self.other.as_mut().map(|o| &mut o.state) {
            b.frame()?;
            // B shows the part of the world A does.
            if self.cur == 0 {
                b.fit_to(Some(v));
            } else {
                v.fit_to(Some(b));
            }
            // (In the order of the files: A's views, then B's.)
            extents = shown.iter().map(|&p| extent(v, p)).collect();
            let theirs: Vec<Extent> = shown.iter().map(|&p| extent(b, p)).collect();
            extents = if self.cur == 0 { [extents, theirs].concat() } else { [theirs, extents].concat() };
        }
        let panel_w = if self.panel { (cols / 3).clamp(30, 48).min(cols) } else { 0 };
        let full_panel = self.panel && cols.saturating_sub(panel_w) < 30;
        // A row under the figure for its colour bar and scale, when there is room.
        let bar_row = rows >= 12;
        let whole = Rect { x: 0, y: 0, w: cols, h: rows.saturating_sub(STATUS_ROWS + usize::from(bar_row)) };
        // The grid, when asked for, keeps the whole width: its panel goes in
        // the cell it leaves free (unless that cell is too small for one).
        let gridded = if self.o.grid && !compare { layout::grid(whole, &extents, self.caps.cell_aspect()) } else { None };
        let gridded = gridded.filter(|(_, free)| !self.panel || (free.w >= GRID_PANEL.0 && free.h >= GRID_PANEL.1));
        let in_grid = gridded.is_some();
        let arrangements = if compare { layout::compared(shown.len()) } else { layout::arrangements(shown.len()) };
        let (area, arranged, panel_at) = match gridded {
            Some((list, free)) => (whole, Some(list), free),
            None => {
                let area = Rect { w: if full_panel { 0 } else { cols.saturating_sub(panel_w + usize::from(self.panel)) }, ..whole };
                let arranged = if area.w > 0 { layout::arrange_in(area, &extents, self.caps.cell_aspect(), &arrangements) } else { None };
                let (x, w) = if full_panel { (0, cols) } else { (cols - panel_w, panel_w) };
                (area, arranged, Rect { x, y: 0, w, h: whole.h })
            }
        };
        let ground = draw::ground(&self.caps);
        self.other_line = None;
        match arranged {
            None if !full_panel => {
                let m = if cols >= 40 { format!("The terminal is too small ({cols} × {rows}).") } else { format!("Too small {cols}×{rows}") };
                s.put(0, 0, &text::fit(&m, cols), Style::default(), cols);
            }
            None => {}
            Some(list) => {
                draw::ground_rows(s, area, &list, ground);
                let n = shown.len();
                // The views of the file in `pane` (its box `view` counts
                // the views of the files before it), then the other's.
                let of = |file: usize| list.iter().filter(move |b| b.view / n == file).map(move |b| (*b, b.view % n));
                let letter = |file: usize| compare.then(|| Self::letter(file));
                let cur = self.cur;
                for (b, i) in of(cur).collect::<Vec<_>>() {
                    self.draw_box(s, b, shown[i], letter(cur), true, n, ground, images, boxes)?;
                }
                if compare {
                    self.swap_files();
                    let drawn = of(self.cur)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .try_for_each(|(b, i)| self.draw_box(s, b, shown[i], letter(self.cur), false, n, ground, images, boxes))
                        .and_then(|_| self.reading_line());
                    self.swap_files();
                    self.other_line = Some(drawn?);
                }
                // Under the figure: the colours of the grey levels and a scale in mm.
                let bottom = list.iter().map(|b| b.frame.y + b.frame.h).max().unwrap_or(0);
                if bar_row && bottom < rows.saturating_sub(STATUS_ROWS) {
                    if let State::Ready(v) = &mut self.pane.state {
                        let first = list.iter().find(|b| b.view / n == self.cur);
                        let cpm = first.and_then(|b| v.cells_per_mm(shown[b.view % n], b.image.w));
                        let shades = v.shades()?;
                        s.fill(
                            Rect { x: area.x, y: bottom, w: area.w, h: 1 },
                            crate::screen::Cell { glyph: crate::screen::Glyph::Char(' '), style: Style { bg: ground, ..Style::default() } },
                        );
                        let ascii = self.caps.graphics == crate::caps::Graphics::Ascii || self.caps.depth == crate::color::Depth::Mono;
                        draw::scale_line(s, area.x + 1, bottom, area.w.saturating_sub(2), ground, shades, cpm, ascii);
                    }
                }
            }
        }
        if self.panel {
            self.draw_panel(s, panel_at)?;
            if in_grid {
                // In the grid the panel is a part of the figure: on its ground.
                for y in panel_at.y..(panel_at.y + panel_at.h).min(s.h) {
                    for x in panel_at.x..(panel_at.x + panel_at.w).min(s.w) {
                        let mut cell = s.get(x, y);
                        if cell.style.bg == crate::color::Color::Default {
                            cell.style.bg = ground;
                            s.set(x, y, cell);
                        }
                    }
                }
            }
        }
        self.draw_status(s)?;
        if !self.caps.graphics.is_image() {
            images.clear();
        }
        Ok(())
    }

    /// Draw view `plan` of the file in `pane` in box `b` (its title after
    /// the file's letter with --compare, bold in the active view of the
    /// active file): its picture, computed again when what it shows
    /// changed, and its crosshair; and list it among the views on the
    /// screen.
    #[allow(clippy::too_many_arguments)]
    fn draw_box(
        &mut self,
        s: &mut Screen,
        b: ViewBox,
        plan: usize,
        letter: Option<char>,
        active_file: bool,
        n_shown: usize,
        ground: crate::color::Color,
        images: &mut Vec<(usize, Rect, PicKey)>,
        boxes: &mut Vec<(ViewBox, usize)>,
    ) -> Result<()> {
        let State::Ready(v) = &mut self.pane.state else { return Ok(()) };
        let (mode, volume, index) = (v.effective_mode(), v.vol.current_volume(), v.index(plan));
        let active = active_file && plan == self.active && (n_shown > 1 || letter.is_some());
        draw::view_frame_of(s, &b, &v.plans[plan], index, active, ground, letter, v.projection);
        let crop = v.crop(plan);
        let size = draw::picture_size(&self.caps, b.image, (crop.w, crop.h));
        // With an image protocol the crosshair is marked in the margins, so
        // that a picture only changes with its slice (unless it is asked
        // for in the pictures). None where the other file's cursor is
        // beyond this image.
        let crosshair = self.crosshair && !self.pane.outside;
        let images_drawn = self.caps.graphics.is_image();
        let burnt = crosshair && (!images_drawn || self.o.crosshair_in_image);
        let cross = burnt.then(|| v.plans[plan].screen_point(v.cursor));
        // The distance mark, where this file's grid has it and the view shows it.
        let marked = self.mark.and_then(|w| v.grid_point_of(w)).filter(|g| v.mark_shown(plan, *g));
        let key =
            PicKey { plan, index, volume, mode, generation: self.generation, size, crop, cross, mark: marked.map(|g| v.plans[plan].screen_point(g)) };
        if self.pane.pictures[plan].as_ref().map(|(k, _)| *k) != Some(key) {
            let stroke = burnt.then(|| draw::stroke(&self.caps, b.image, size));
            // (About a cell on each side.)
            let arm = (size.0 / b.image.w.max(1)).max(1);
            let pic = v.picture_marked(plan, size.0, size.1, stroke, self.over.as_mut(), marked.map(|g| (g, arm)))?;
            self.pane.pictures[plan] = Some((key, pic));
        }
        if let Some((_, pic)) = &self.pane.pictures[plan] {
            draw::view_cells(s, &self.caps, b.image, pic);
        }
        if crosshair && !burnt {
            draw::margin_marks(s, b.image, &crop, v.plans[plan].screen_point(v.cursor));
        }
        let view = self.cur * 3 + plan;
        images.push((view, b.image, key));
        boxes.push((b, view));
        Ok(())
    }

    /// What the cursor of the file in `pane` reads, for the status line of
    /// --compare when the other file is active: "B: 412   voxel 30 30 20".
    fn reading_line(&mut self) -> Result<String> {
        let letter = Self::letter(self.cur);
        let State::Ready(v) = &mut self.pane.state else { return Ok(String::new()) };
        if self.pane.outside {
            return Ok(format!("{letter}: beyond this image"));
        }
        if self.pane.readout.is_none() {
            self.pane.readout = Some(v.readout_in(self.active)?.0);
        }
        let (cmap, _) = v.shown()?;
        let max = if v.projection.is_some() { "max " } else { "" };
        let Some(r) = &self.pane.readout else { return Ok(String::new()) };
        let mut line = format!("{letter}: {max}{}", panel::readout_text(r, cmap, true, false));
        if let Some(p) = r.voxel {
            line += &format!("   voxel {} {} {}", p[0], p[1], p[2]);
        }
        Ok(line)
    }

    /// The side panel. A part that cannot be computed (a time course of too
    /// many volumes...) says so in its place; the rest is shown.
    fn draw_panel(&mut self, s: &mut Screen, r: Rect) -> Result<()> {
        let State::Ready(v) = &mut self.pane.state else { return Ok(()) };
        let volume = v.vol.current_volume();
        let note = |e: gnome_nifti_preview::error::PreviewError| vec![(text::clean(&e.message), Style::default().dim())];
        let fresh = self.pane.sections.as_ref().is_some_and(|(g, k, _, _)| *g == self.generation && *k == volume);
        if !fresh {
            let warnings = v.warnings().unwrap_or_default();
            let lines = v.sections(self.o.patient).map(|x| draw::section_lines(&x)).unwrap_or_else(note);
            self.pane.sections = Some((self.generation, volume, warnings, lines));
        }
        // Labels: counted once per volume and display (not per cursor move).
        let stale = self.pane.labels.as_ref().is_none_or(|(g, k, _)| *g != self.generation || *k != volume);
        if stale {
            match view::label_rows(&mut v.vol) {
                Ok(list) => self.pane.labels = Some((self.generation, volume, list)),
                Err(e) => {
                    self.pane.labels = None;
                    self.say(text::clean(&e.message));
                    return Ok(());
                }
            }
        }
        let State::Ready(v) = &mut self.pane.state else { return Ok(()) };
        let mut y = 0;
        let w = r.w.saturating_sub(1);
        // The warnings first, as in the GNOME viewer, cut to the panel's width.
        let warnings = self.pane.sections.as_ref().map(|(_, _, x, _)| draw::warning_lines(x, w)).unwrap_or_default();
        for (l, st) in warnings.iter().chain(self.pane.sections.iter().flat_map(|(_, _, _, lines)| lines)) {
            if y >= r.h {
                break;
            }
            s.put(r.x + 1, r.y + y, &text::fit(l, w), *st, w);
            y += 1;
        }
        // The histogram of the grey levels, the window under it.
        if let Some((h, window)) = v.histogram()? {
            let lines = draw::histogram_lines(&h, window, w);
            if y + lines.len() < r.h {
                for (l, st) in &lines {
                    s.put(r.x + 1, r.y + y, l, *st, w);
                    y += 1;
                }
            }
        }
        // A 4D image: the values of the voxel under the cursor over time,
        // read again while volumes are still being decompressed.
        if v.vol.browsable() && y + 3 < r.h {
            let voxel = v.grid().voxel_at(v.cursor);
            let fresh = self.pane.timecourse.as_ref().is_some_and(|(c, k, t)| Some(*c) == voxel && *k == volume && t.complete);
            if !fresh {
                if let Some(p) = voxel {
                    self.pane.timecourse = Some((
                        p,
                        volume,
                        match v.vol.timecourse(p) {
                            Ok((values, complete)) => Timecourse { values, complete, error: None },
                            Err(e) => Timecourse { values: Vec::new(), complete: true, error: Some(text::clean(&e.message)) },
                        },
                    ));
                }
            }
            if let Some((_, _, t)) = &self.pane.timecourse {
                s.put(r.x + 1, r.y + y, "Time course", Style::default().bold(), w);
                if let Some(e) = &t.error {
                    s.put(r.x + 1, r.y + y + 1, &text::fit(e, w), Style::default().dim(), w);
                } else {
                    let line = sparkline(&t.values, w, volume);
                    s.put(r.x + 1, r.y + y + 1, &line.0, Style::default(), w);
                    s.put(r.x + 1 + line.1, r.y + y + 2, "^", Style::default().bold(), 1);
                }
                y += 3;
            }
        }
        if let Some((_, _, list)) = &self.pane.labels {
            if !list.rows.is_empty() && y + 2 < r.h {
                s.put(r.x + 1, r.y + y, "Labels", Style::default().bold(), w);
                y += 1;
                let here = self.pane.readout.as_ref().and_then(|x| x.value).map(|v| v.label_id());
                let room = r.h - y;
                let at = here.and_then(|h| list.rows.iter().position(|row| row.value.label_id() == h)).unwrap_or(0);
                let first = at.saturating_sub(room / 2).min(list.rows.len().saturating_sub(room));
                for row in list.rows.iter().skip(first).take(room) {
                    let highlight = Some(row.value.label_id()) == here;
                    draw::label_line(s, r.x + 1, r.y + y, w, row, self.caps.depth, highlight);
                    y += 1;
                }
            }
        }
        Ok(())
    }

    fn draw_status(&mut self, s: &mut Screen) -> Result<()> {
        let (cols, rows) = (s.w, s.h);
        if rows < STATUS_ROWS {
            return Ok(());
        }
        let State::Ready(v) = &mut self.pane.state else { return Ok(()) };
        let (cmap, (lo, hi, src)) = v.shown()?;
        let r = self.pane.readout.clone();
        let mut first = String::new();
        if let Some(r) = &r {
            first = panel::readout_text(r, cmap, true, false);
            // In a projection: what it shows, the largest value of the ray.
            if v.projection.is_some() {
                first = format!("max {first}");
            }
            if let Some(p) = r.voxel {
                first += &format!("   voxel {} {} {}", p[0], p[1], p[2]);
            }
            if v.vol.orientation_known && r.voxel.is_some() {
                let w: Vec<String> = r.world_mm.iter().map(|c| if c.is_finite() { panel::to_fixed(*c, 1) } else { "?".into() }).collect();
                first += &format!("   {} mm", w.join(", "));
            }
            // The distance from the mark to the cursor, in the world.
            if let Some(m) = self.mark {
                let c = v.world_mm(v.cursor);
                let d = ((c[0] - m[0]).powi(2) + (c[1] - m[1]).powi(2) + (c[2] - m[2]).powi(2)).sqrt();
                first += &format!("   ↔ {} mm", panel::format_number(d, 4));
            }
        }
        // What the overlay holds at the cursor, after the image's own value.
        if let Some(under) = self.over.as_ref().filter(|x| x.shown).and_then(|x| v.under(x)) {
            first += &format!("   over: {under}");
        }
        // --compare: whose reading this is, and what the other file reads.
        if let Some(o) = &self.other {
            let them = Self::letter(1 - self.cur);
            match &o.state {
                State::Ready(_) => {
                    first = format!("{}: {first}", Self::letter(self.cur));
                    if let Some(line) = &self.other_line {
                        first += &format!("   │ {line}");
                    }
                }
                State::Loading { job, .. } => first += &format!("   {them}: reading… {} %", (job.fraction() * 100.0).floor()),
                State::Failed { .. } => {}
            }
        }
        if let Some((m, _)) = &self.message {
            first = m.clone();
        }
        s.put(0, rows - 2, &text::fit(&text::clean(&first), cols), Style::default().bold(), cols);
        // (--compare: the two files, A then B.)
        let name = match self.other.as_ref().and_then(|o| o.viewer()) {
            Some(b) if self.cur == 0 => format!("A {} · B {}", v.name(), b.name()),
            Some(b) => format!("A {} · B {}", b.name(), v.name()),
            None => v.name(),
        };
        let mut parts = vec![name, v.effective_mode().to_string()];
        parts.push(if cmap == "gray" && v.vol.palette != "gray" { format!("gray/{}", v.vol.palette) } else { cmap.to_string() });
        if cmap != "rgb" && cmap != "labels" {
            let how = match src {
                "manual" => " (set)",
                "file" => " (file)",
                _ => "",
            };
            parts.push(format!("window {} – {}{how}", panel::format_number(lo, 4), panel::format_number(hi, 4)));
        }
        if v.zoom_factor() > 1.0 {
            parts.push(format!("zoom ×{}", panel::format_number(v.zoom_factor(), 2)));
        }
        match v.projection {
            Some(None) => parts.push("MIP".into()),
            Some(Some(mm)) => parts.push(format!("MIP {} mm", panel::format_number(mm, 3))),
            None => {}
        }
        if let Some(over) = &self.over {
            parts.push(if over.shown {
                format!("over {} {} %", over.name, (over.opacity * 100.0).round())
            } else {
                format!("over {} hidden", over.name)
            });
        }
        if v.vol.browsable() {
            let progress = self.pane.volume_progress.filter(|_| self.pane.volume_target != v.vol.current_volume());
            if let Some(h) = &self.pane.header {
                parts.push(panel::volume_text(h, self.pane.volume_target, v.vol.current_volume(), progress));
            }
            if self.playing.is_some_and(|(_, f)| f == self.cur) {
                parts.push("▶ playing".into());
            }
        }
        parts.push(format!("{} {}", self.caps.graphics.name(), self.caps.depth.name()));
        parts.push("? help".into());
        s.put(0, rows - 1, &text::fit(&parts.join(" · "), cols), Style::default().dim(), cols);
        Ok(())
    }
}

/// Move the cursor in the plane of view `plan`, by image pixels.
fn move_cursor(v: &mut Viewer, plan: usize, dx: i64, dy: i64) {
    let p = &v.plans[plan];
    let (col, row) = p.screen_point(v.cursor);
    let col = (col as i64 + dx).clamp(0, p.width as i64 - 1) as usize;
    let row = (row as i64 + dy).clamp(0, p.height as i64 - 1) as usize;
    v.cursor = p.grid_point(v.index(plan), col, row);
}

/// Move the slice of view `plan` by `steps` (positive: towards the letter
/// of `slice_up_label`); a step is one voxel of a resampled grid.
fn scroll(v: &mut Viewer, plan: usize, steps: i64) {
    let p = &v.plans[plan];
    let axis = p.slice_axis;
    let next = v.cursor[axis] as i64 + steps * p.slice_step as i64 * p.slice_up as i64;
    v.cursor[axis] = next.clamp(0, p.n_slices as i64 - 1) as usize;
}

fn centre_lines(s: &mut Screen, lines: &[String]) {
    let top = s.h.saturating_sub(lines.len()) / 2;
    for (k, l) in lines.iter().enumerate() {
        let w = text::str_width(l).min(s.w);
        s.put((s.w - w) / 2, top + k, &text::fit(l, s.w), Style::default(), s.w);
    }
}

/// A line of `▁▂▃▄▅▆▇█` for the values (gaps for missing ones) at most
/// `width` wide, and the column of volume `current`.
fn sparkline(values: &[Option<f64>], width: usize, current: usize) -> (String, usize) {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let n = values.len().max(1);
    let w = width.min(n).max(1);
    let finite = values.iter().flatten().copied().filter(|x| x.is_finite());
    let (lo, hi) = finite.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(x), b.max(x)));
    let line: String = (0..w)
        .map(|i| {
            let k = i * n / w;
            match values.get(k).copied().flatten() {
                Some(x) if hi > lo => BARS[(((x - lo) / (hi - lo)) * 7.0).round().clamp(0.0, 7.0) as usize],
                Some(_) => BARS[3],
                None => ' ',
            }
        })
        .collect();
    (line, (current * w / n).min(w - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparklines() {
        let v: Vec<Option<f64>> = (0..8).map(|x| Some(x as f64)).collect();
        assert_eq!(sparkline(&v, 20, 3), ("▁▂▃▄▅▆▇█".to_string(), 3));
        let (l, at) = sparkline(&v, 4, 7);
        assert_eq!((l.chars().count(), at), (4, 3));
        assert_eq!(sparkline(&[None, Some(1.0), Some(1.0)], 10, 0).0, " ▄▄");
    }
}
