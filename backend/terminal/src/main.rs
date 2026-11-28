//! `nitty`: medical images in the terminal (see `nitty --help`).

use std::io::Write;
use std::process::ExitCode;

use gnome_nifti_preview::error::PreviewError;
use gnome_nifti_preview::{sandbox, volume};

use nitty::app::App;
use nitty::args::{self, Command, Options};
use nitty::caps::{self, Caps, Env, Probed, Replies};
use nitty::draw;
use nitty::glance::Block;
use nitty::screen::Screen;
use nitty::{glance, montage, raster, text, tty, viewer};

/// Exit codes, as nifti-preview's: an image that cannot be shown, a usage error.
const EXIT_IMAGE: u8 = 2;
const EXIT_USAGE: u8 = 64;

/// A signal asking to stop that arrived while the terminal was asked: the
/// usual exit status of a process it ends (128 + its number).
fn stopped_by(p: &Probed) -> Option<ExitCode> {
    p.signals.iter().find(|&&s| [libc::SIGTERM, libc::SIGHUP, libc::SIGINT, libc::SIGQUIT].contains(&s)).map(|&s| ExitCode::from(128 + s as u8))
}

fn report(file: &std::path::Path, e: &PreviewError, depth: nitty::color::Depth) {
    let name = nitty::text::clean(&file.display().to_string());
    eprintln!("nitty: {name}: error [{}]: {}", e.code, nitty::text::clean(&e.message));
    // What could be read of a file that has no image (a DICOM report, a surface).
    let about = viewer::about_of(e);
    if !about.is_empty() {
        let lines = draw::section_lines(&about);
        let mut s = Screen::new(100, lines.len());
        for (y, (l, st)) in lines.iter().enumerate() {
            s.put(0, y, l, *st, 100);
        }
        let mut out = Vec::new();
        s.lines(depth, &mut out);
        let _ = std::io::stdout().write_all(&out);
    }
}

/// Whether the terminal must be asked: something is left to choose, or an
/// image protocol needs the size of a cell in pixels.
fn needs_probe(o: &Options) -> bool {
    o.graphics.is_none() || o.depth.is_none() || o.graphics.is_some_and(|g| g.is_image())
}

/// The cell size the kernel reports, else the text area the terminal
/// answered divided by the cells.
fn cell_hint(fd: i32, r: &Replies) -> Option<(u32, u32)> {
    tty::cell_px(fd).or_else(|| {
        let (cols, rows, _, _) = tty::winsize(fd)?;
        let (w, h) = r.window_px?;
        Some((w / cols as u32, h / rows as u32))
    })
}

/// The columns of the picture a quick look or a montage is written as,
/// when --width does not say: 1440 and 1920 pixels.
const PNG_COLUMNS: (usize, usize) = (120, 160);

/// Write the quick look of the one file of `o`, or its montage, as a PNG
/// picture into `file` (opened before the sandbox, which lets no file be
/// made). A file that cannot be shown is said in the picture too.
fn picture(o: &Options, mut file: std::fs::File) -> ExitCode {
    let caps = raster::caps();
    let mut status = ExitCode::SUCCESS;
    let mut blocks: Vec<Block> = Vec::new();
    if let Some(view) = o.montage {
        let cols = o.width.unwrap_or(PNG_COLUMNS.1).clamp(1, 10_000);
        let (per_row, (_, h)) = montage::grid(o, o.files.len(), cols, caps.cell_aspect());
        let pixels = cols * raster::CELL.0 * o.files.len().div_ceil(per_row) * (h + 1) * raster::CELL.1;
        if pixels > raster::MAX_PIXELS {
            eprintln!(
                "nitty: a picture of {} megapixels is too large (at most {}): fewer files, more --columns or less --width",
                pixels >> 20,
                raster::MAX_PIXELS >> 20
            );
            return ExitCode::from(EXIT_USAGE);
        }
        let failed = montage::run(o, view, &caps, cols, &mut |b| {
            blocks.push(b);
            Ok(())
        });
        for (k, e) in failed.unwrap_or_default() {
            report(&o.files[k], &e, caps.depth);
            status = ExitCode::from(EXIT_IMAGE);
        }
    } else {
        let cols = o.width.unwrap_or(PNG_COLUMNS.0).clamp(1, 10_000);
        match glance::blocks(o, &o.files[0], &caps, cols, None) {
            Ok(b) => blocks = b,
            Err(e) => {
                report(&o.files[0], &e, caps.depth);
                status = ExitCode::from(EXIT_IMAGE);
                let lines = [text::clean(&o.files[0].display().to_string()), text::clean(&e.message)];
                let mut s = Screen::new(cols, lines.len());
                for (y, l) in lines.iter().enumerate() {
                    s.put(0, y, &text::fit(l, cols), nitty::screen::Style::default(), cols);
                }
                blocks.push(Block { screen: s, images: Vec::new() });
            }
        }
    }
    let (w, h, rgb) = raster::render(&blocks);
    let png = gnome_nifti_preview::png::encode_rgb(w, h, &rgb);
    if let Err(e) = file.write_all(&png).and_then(|_| file.flush()) {
        eprintln!("nitty: {}: {e}", text::clean(&o.png.as_deref().unwrap_or(std::path::Path::new("")).display().to_string()));
        return ExitCode::from(1);
    }
    status
}

fn quick_look(o: &Options, env: &Env) -> ExitCode {
    let stdout_tty = tty::is_tty(1);
    let size = if stdout_tty { tty::winsize(1) } else { None };
    sandbox::close_inherited_descriptors();
    // A picture file: made now (the sandbox lets no file be made later),
    // then nothing is asked of the terminal nor printed on it.
    if let Some(path) = &o.png {
        use std::os::unix::fs::OpenOptionsExt;
        let file = match std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o644).open(path) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("nitty: {}: {e}", text::clean(&path.display().to_string()));
                return ExitCode::from(1);
            }
        };
        let report_sandbox = sandbox::apply(sandbox::data_limit(images_bytes(o), raster::MAX_PIXELS as u64 * 4));
        if std::env::var_os("NIFTI_PREVIEW_DEBUG").is_some() {
            eprintln!("nitty: sandbox {report_sandbox:?}");
        }
        return picture(o, file);
    }
    // On a terminal, ask it what it can show (in raw mode, so that the
    // answers are not echoed), then give it back as it was.
    // (Keys typed meanwhile cannot be given back to the shell: they are lost.)
    let mut replies = Replies::default();
    if stdout_tty && !o.panel_json && needs_probe(o) {
        if let Ok(mut t) = tty::Tty::open() {
            if t.raw().is_ok() {
                let p = caps::probe(&mut t, env, caps::probe_timeout());
                if let Some(code) = stopped_by(&p) {
                    return code;
                }
                replies = p.replies;
            }
        }
    }
    let caps: Caps = caps::decide(env, &replies, o.graphics, o.depth, cell_hint(1, &replies));
    let cols = o.width.or(size.map(|s| s.0)).or_else(|| std::env::var("COLUMNS").ok()?.parse().ok()).unwrap_or(80).clamp(1, 10_000);
    let rows = size.map(|s| s.1);
    let report_sandbox = sandbox::apply(sandbox::data_limit(images_bytes(o), 0));
    if std::env::var_os("NIFTI_PREVIEW_DEBUG").is_some() {
        eprintln!("nitty: sandbox {report_sandbox:?}, terminal {replies:?}, caps {caps:?}");
    }
    let mut status = ExitCode::SUCCESS;
    let mut stdout = std::io::stdout().lock();
    if let Some(view) = o.montage {
        // Each row of tiles is printed as soon as it is made.
        let failed = montage::run(o, view, &caps, cols, &mut |b| {
            let mut out = Vec::new();
            glance::print(&b, &caps, &mut out);
            stdout.write_all(&out).and_then(|_| stdout.flush())
        });
        return match failed {
            Ok(failed) => {
                for (k, e) in &failed {
                    report(&o.files[*k], e, caps.depth);
                }
                if failed.is_empty() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(EXIT_IMAGE)
                }
            }
            // A closed pipe (`nitty --montage axial * | head`) ends the output quietly.
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("nitty: {e}");
                ExitCode::from(1)
            }
        };
    }
    for file in &o.files {
        let mut out = Vec::new();
        let result = glance::run(o, file, &caps, cols, rows, &mut out);
        if let Err(e) = stdout.write_all(&out).and_then(|_| stdout.flush()) {
            // A closed pipe (`nitty -p x | head`) ends the output quietly.
            if e.kind() == std::io::ErrorKind::BrokenPipe {
                return status;
            }
            eprintln!("nitty: {e}");
            return ExitCode::from(1);
        }
        if let Err(e) = result {
            report(file, &e, caps.depth);
            status = ExitCode::from(EXIT_IMAGE);
        }
    }
    status
}

/// The memory the images read at once may take (each up to `max_bytes`):
/// the sandbox caps the process a little above it.
fn images_bytes(o: &Options) -> u64 {
    o.max_bytes.saturating_mul(o.images())
}

/// The interactive viewer, on the controlling terminal.
fn interactive(o: &Options, env: &Env) -> ExitCode {
    sandbox::close_inherited_descriptors();
    let mut t = match tty::Tty::open() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("nitty: no terminal to show the image on ({e}); try -p");
            return ExitCode::from(1);
        }
    };
    // Ask the terminal what it can show, in raw mode (the answers are not echoed).
    let (replies, early) = if !needs_probe(o) {
        (Replies::default(), Vec::new())
    } else {
        if let Err(e) = t.raw() {
            eprintln!("nitty: {e}");
            return ExitCode::from(1);
        }
        let p = caps::probe(&mut t, env, caps::probe_timeout());
        if let Some(code) = stopped_by(&p) {
            return code;
        }
        (p.replies, p.events)
    };
    let caps = caps::decide(env, &replies, o.graphics, o.depth, cell_hint(t.fd(), &replies));
    // (A cache of slices for each image shown.)
    let caches = o.cache_bytes as u64 * (1 + u64::from(o.compare));
    let report = sandbox::apply(sandbox::data_limit(images_bytes(o), caches));
    let result = App::new(o, t, caps).run(early);
    if std::env::var_os("NIFTI_PREVIEW_DEBUG").is_some() {
        eprintln!("nitty: sandbox {report:?}, terminal {replies:?}, caps {caps:?}");
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nitty: {e}");
            ExitCode::from(1)
        }
    }
}

fn main() -> ExitCode {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let mut o = match args::parse(&raw, |k| std::env::var(k).ok()) {
        Ok(Command::Run(o)) => *o,
        // (A closed pipe, `nitty --help | head -1`, is not an error.)
        Ok(Command::Help) => {
            let _ = writeln!(std::io::stdout(), "{}", args::USAGE);
            return ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            let _ = writeln!(std::io::stdout(), "nitty {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            // An argument is a file name, which may hold anything.
            eprintln!("nitty: {}\n\n{}", nitty::text::clean(&e), args::USAGE);
            return ExitCode::from(EXIT_USAGE);
        }
    };
    // Read (and warned about) once, before the terminal is taken.
    o.max_bytes = volume::max_bytes_from_env();
    o.cache_bytes = gnome_nifti_preview::server::cache_bytes_from_env();
    let env = Env::from_process();
    if env.dumb() && o.interactive {
        eprintln!("nitty: TERM=dumb: this terminal cannot show the viewer; use -p (or set TERM)");
        return ExitCode::from(EXIT_USAGE);
    }
    let prints = o.print || o.panel_json || o.montage.is_some() || o.png.is_some();
    let wanted = !prints && !env.dumb() && (o.interactive || (tty::is_tty(0) && tty::is_tty(1)));
    if wanted || (o.interactive && !o.panel_json) {
        return interactive(&o, &env);
    }
    if o.compare {
        eprintln!("nitty: --compare is for the viewer, in a terminal (--montage prints several files side by side)");
        return ExitCode::from(EXIT_USAGE);
    }
    quick_look(&o, &env)
}
