# Architecture

```
Nautilus ──Space──▶ GNOME Sushi (gjs) ──loads──▶ viewer plugin (GJS)
   (D-Bus ShowFile)                                 │  legacy/niftiPreview.js   Sushi 46–50, GTK 3
                                                    │  v1/niftiPreview.js       Sushi 51+,  GTK 4
                                                    │  common/niftiPreview/     shared client + view state
                                                    ▼  Gio.Subprocess, stdin/stdout, JSON lines + raw pixels
                                       nifti-preview serve   (Rust, one process per preview)

a terminal ◀──escape sequences──▶ nitty   (Rust, backend/terminal/: the same library, linked in)
```

## Why a Sushi plugin

Space in Nautilus always calls the D-Bus service `org.gnome.NautilusPreviewer`,
which is GNOME Sushi. A standalone application could only be reached through
"Open With"; replacing the service would mean reimplementing every other preview.
Sushi loads user viewers from `~/.local/share/sushi/viewers/` (versions 46–50)
and `~/.local/share/sushi/plugins-1/` (51+), so the plugin needs no patching.

Two facts about Sushi shaped the design:

* Sushi 46–50 import every viewer when they start, **without error handling**: a
  viewer that throws at import time breaks every preview. Our legacy viewer does
  nothing at import time except define its class inside a `try`, and it degrades
  to "no MIME types" on failure. `tests/gjs/sushi_mimehandler.js` loads the real
  Sushi registry and checks that built-in types are unaffected.
* Sushi is a D-Bus service that stays alive between previews (it exits after 12 s
  of inactivity). Every preview owns a backend process, closed when the preview
  is unloaded; Sushi 51 does not call `cleanup()` for a renderer that failed
  before being shown, so the plugin releases it itself.

## Components

**Backend (`backend/`, Rust, binary `nifti-preview`)**
* `header.rs` — NIfTI-1 (348 bytes) and NIfTI-2 (540 bytes) headers, both byte
  orders, nibabel-compatible repairs (invalid xform codes, qfac, zero/negative
  pixdims, unset `vox_offset`), qform quaternion → affine, sform/qform precedence,
  header extensions (the first MiB).
* `source.rs` — the file is opened once (non-blocking, checked with `fstat`)
  and every read uses that descriptor; gzip is detected by magic bytes.
  Uncompressed files up to 256 MB are read, larger ones memory-mapped.
  Single-volume `.nii.gz` are inflated in one call with libdeflate (the output
  size comes from the header, checked against the gzip trailer); 4D+ files and
  multi-member (bgzip) streams are inflated as a stream that stops at the end of
  volume 0. Every buffer is bounded by the image limit and allocated fallibly.
* `image.rs` — the format-neutral `ImageHeader` that readers produce (shape,
  datatype, scaling, RAS affine, data layout, format-specific fields), and the
  detection of the format from the content (never the file name: GNOME's
  thumbnail sandbox renames every file).
* `formats/` — `mgh.rs` (FreeSurfer MGH/MGZ: big-endian header, vox2ras with
  `c_ras` at voxel `dims / 2`, scan parameters after the data), `mif.rs` (MRtrix:
  text header, `layout`, `transform`, `Bit`, data files of a `.mih`), `nrrd.rs`
  (attached and detached data, raw, gzip, bzip2, ascii and hex, spaces converted
  to RAS, axes without direction as volumes), `bzip2.rs` (bzip2 decompression,
  written for this project), `metaimage.rs` (ITK MetaImage: `Key = Value`
  header, ITK geometry, zlib data decoded whole, channels). Spatial axes are put in their storage order by changing the affine
  (no copy); volumes interleaved with voxels, bits and detached files are read
  whole (bounded by the image limit) and each volume is copied out in order.
* `formats/dicom/` — `parse.rs` (data sets: meta group, transfer syntaxes,
  implicit and explicit VR, both byte orders, deflate, sequences, encapsulated
  fragments; stops at the pixel data), `series.rs` (where each frame is:
  classic files, enhanced functional groups, mosaics, RT dose grids; stacking
  into slices and volumes; LPS to RAS), `catalog.rs` (the series of a folder,
  DICOMDIR records), `pixels.rs` (native frames, colour, palettes, rescale),
  `rle.rs`, `jpeg.rs`, `jpegls.rs`, `j2k.rs` (OpenJPEG), `about.rs` (what a
  file without an image holds: a report's text, structures, a plan's beams, a
  waveform's channels, sent with the refusal for the viewer's panel), and
  `mod.rs`: the header and a decoding `Plan` (which file, frame and tile makes
  each slice) that the volume store runs once, frames decoded in parallel.
* `storage.rs` — local disk or network file system (`statfs` magic, then the
  mount type in `/proc/self/mountinfo` for FUSE); `progress.rs` — the progress
  of a long load (bytes read or frames decoded), reported by the readers of the
  thread doing it, and its cancellation. The server runs such a load on a
  helper thread that owns the volume until it is done.
* `store.rs` — the other volumes of a 4D image: positional reads (or one shared
  mapping) for uncompressed files, and for gzip a background thread that inflates
  the stream once and hands over each volume as it arrives (all kept when they
  fit in the image limit, otherwise decoded towards the volume asked).
* `orientation.rs` — port of `nibabel.io_orientation` (polar decomposition then
  greedy axis assignment), the display grid (the voxel grid, or a world-aligned
  grid for oblique images, with trilinear and nearest sampling), view plans
  (sliced axis, screen axes, flips, edge labels, pixel size), obliquity.
* `volume.rs` statistics — the window, label detection, NaN count and a
  64-class histogram (`Histogram`), all from one strided sample of the
  volume shown.
* `window.rs`, `labels.rs`, `render.rs` — percentile window, label-map detection,
  categorical palette, slice → RGB8 (grayscale, label colours, or the colours of
  an RGB image); a maximum intensity projection of a range of slices (the
  largest value at each pixel, NaN ignored; the largest label of a label
  map), with `view::projected_slices` (the slices of a slab so many mm
  thick) and `view::ray_max` (the voxel of a ray where its maximum is, the
  value a projection shows).
* `mrs.rs` — NIfTI-MRS spectroscopy: detection, metadata from the JSON
  extension, combination of transients, FFT (radix 2, Bluestein for other
  lengths), chemical-shift axis and zero-order phase.
* `view.rs` — what a viewer needs besides the slices, as typed functions:
  where the cursor starts (the image a DICOM series was opened on, the centre
  of a sparse segmentation's labels), the value under a grid point with the
  name, voxel count and volume of its label, the list of labels, a cursor
  carried to another display mode's grid, the DICOM series next to an image,
  the LRU slice cache, a volume read on a helper thread, and the box of the
  signal on the grid of the views (the labels of a segmentation; else the
  voxels above the darkest twentieth of the automatic window, but for a
  thousandth of them at each end of an axis; 3 mm of room; in an image of
  more than 16 million voxels one voxel in two, three... is read along each
  axis, and the box given as much more room). `server.rs` and nitty both
  build on it; the box is used by nitty only so far.
* `overlay.rs` — a second image over another: each pixel of a slice of the
  base image is a point of the world (the grid's affine), read in the
  overlay through the inverse of its own affine: the nearest voxel for
  labels (their colours, 0 clear; a binary mask in one colour), between
  voxels for intensities (its window and palette, clear at the dark end of
  the window). Used by nitty only so far.
* `bids.rs` — what a BIDS dataset tells of a NIfTI image: the acquisition
  in JSON sidecars (the fields shown become rows of the panel, with their
  units), the names and colours of the labels of a segmentation in a
  `_dseg.tsv`. Outside a dataset, the files of the image's own name; in one
  (a `dataset_description.json` in the image's folder or one of the five
  above), the inheritance principle: a file of a folder between the root
  and the image is the image's when it has its suffix and no entity its
  name has not; JSON files are read from the root down, a nearer key
  replacing a farther one, and of label tables the nearest alone is used.
  The table is laid over what the image has without it (FreeSurfer's names
  and colours for one of its parcellations). Read when the image is
  opened, bounded (1 MiB a sidecar, 16 sidecars, 4 MiB a table, 100 000
  names a folder), never needed: a file that cannot be used is said in the
  warnings. On a network file system only the image's own files are read
  (`read_own`: listing the root of a large dataset there takes seconds).
  `Volume::open_alone` reads none of this (thumbnails).
* `panel.rs` — the text of the side panel, of the readout and of the volume
  line, ported from `viewState.js` with JavaScript's number formatting, for
  viewers written in Rust (`tests/gjs` compares the two).
* `server.rs` — the protocol (below) over `view.rs`, `catch_unwind` per
  request, `PR_SET_PDEATHSIG` so that it dies with Sushi.
* `sandbox.rs` — applied by `serve`, `thumbnail` and nitty: inherited descriptors closed, memory cap
  (`RLIMIT_DATA`), no new privileges, no sockets (seccomp), Landlock read-only
  (see [SECURITY.md](SECURITY.md)).
* `main.rs` — `serve`, plus `info`, `render` and `bench` for debugging.

`backend/` is also a Cargo workspace whose default member is this crate:
`cargo build` there builds `nifti-preview` only, and the terminal viewer
(`backend/terminal/`) shares the lock file and the release profile.

**Viewers (`sushi/`, GJS)**
* `common/niftiPreview/backendClient.js` — spawns the backend, pipelines requests,
  matches responses by id, reads `bytes`-sized binary payloads (refused before
  any allocation when above the slice limits), maps errors, enforces deadlines,
  closes politely then kills after 1.5 s. After a protocol error it fails every
  request and stops the backend. Legacy module (GLib/Gio only) so that both viewers share it; the
  GTK 4 ES module reaches it through the global `imports` object.
* `common/niftiPreview/viewState.js` — cursor on the display grid, scroll/click → slice
  requests with "latest wins" coalescing (one request in flight per view),
  metadata formatting, spectrum requests.
* `common/niftiPreview/spectrumPlot.js` — the spectrum of a spectroscopy file,
  drawn with Cairo and Pango for both toolkits.
* `common/niftiPreview/noViewer.js` — a small GTK dialog that says which NIfTI
  viewer to install (see MIME below).
* `common/niftiPreview/settings.js` — optional `~/.config/gnome-nifti-preview/settings.ini`
  ([SETTINGS.md](SETTINGS.md)); display options go to the viewers, performance
  options to the backend's environment (`NIFTI_PREVIEW_MAX_BYTES`,
  `NIFTI_PREVIEW_CACHE_BYTES`).
* `legacy/niftiPreview.js` — GTK 3: `Gtk.DrawingArea` + Cairo (NEAREST filter for
  labels and voxels above 6 screen pixels), overlay labels, Sushi OSD toolbar, keyboard shortcuts on the window.
* `v1/niftiPreview.js` — GTK 4: `Gtk.Widget.vfunc_snapshot` with
  `Gdk.MemoryTexture` and `append_scaled_texture` (NEAREST/LINEAR), event
  controllers, `markReady/markFailed/cleanup`.

**MIME (`mime/gnome-nifti-preview.xml`)** — `image/x-nifti` (`*.nii`, alias
`image/x.nifti` as used by libmagic) and `image/x-compressed-nifti` (`*.nii.gz`,
sub-class of `application/gzip`, like `application/x-compressed-tar`). The longest
glob wins, so other `.gz` files keep their type. The sub-class is needed: from a
per-user definition, `*.gz` and `*.nii.gz` both match and GLib breaks the tie
with the content, a gzip stream. It also makes NIfTI files inherit the
applications of gzip archives (Files would extract them), so when no NIfTI
viewer is the default, `install.sh` hides those for `image/x-compressed-nifti`
(`[Removed Associations]` in `mimeapps.list`; `uninstall.sh` restores them).
That is not enough on GNOME: `gnome-mimeapps.list` makes Files the *default*
application of `application/gzip`, and a default inherited this way is not
removed by `[Removed Associations]`. So when it finds no viewer, the installer
also writes a hidden launcher, `gnome-nifti-preview-no-viewer.desktop`
("a NIfTI viewer…", running `noViewer.js`), and makes it the default: the
preview's button reads "Open With a NIfTI viewer…" and explains what to install.
A viewer found by a later install replaces it.

**Reference (`reference/`, Python + nibabel)** — the first implementation of the
backend, kept as a test oracle: CI checks that the Rust backend reproduces it
(metadata, affine, plans, statistics, pixels). It also generates every test
fixture. It is not installed for users.

## Terminal viewer (nitty)

`backend/terminal/` builds `nitty`, which links the library: every format,
orientation, window, palette and label colour comes from it; nitty only puts
its RGB8 slices on a terminal and handles the interaction. It depends on
`libc` and `serde_json`, both already in the lock file (memmap2, the library):
no TUI crate, no terminfo.

* `viewer.rs` — an opened image as both modes show it: the volume, the display
  mode and colormap, the three view plans, the cursor (a grid point), the
  cache of drawn slices; and what the views show of their slices: the box of
  the signal (`view::signal_box`, looked for once, on the grid of the views
  and in the volume shown then), grown to wherever the cursor goes and never
  shrunk back, so that the views do not jump (F: the whole field of view, or
  the signal again; `--no-crop`). Zooming (`+`, `-`, `=`, Ctrl + wheel) makes
  that box smaller by steps of √2 for the three views at once, which keep
  one scale: the voxel under the cursor stays where it is in each; the box
  then keeps its size, is moved by Ctrl + arrows and goes where the cursor
  goes. A cursor left beside what a view shows keeps the line of its
  crosshair that still crosses the view. M makes every view a maximum
  projection (`projection`: the whole image, or a slab about the cursor);
  the readout is then that of the active view's ray (`readout_in`), and a
  click goes to the voxel where its maximum is. The distance mark (m, Alt +
  click) is a point of the world in mm, kept from file to file; each view
  that shows it (`mark_shown`) draws it as a plus whose pixels are exact.
* `picture.rs` — `render_slice` (cached) → the part of the slice the view
  shows → `thumbnail::resample` to the pixels the terminal has for it
  (nearest voxel for labels) → the crosshair drawn at that size: thin
  lines, the image showing through. Clicks, the crosshair and the marks of
  the margins go through the same part (`Crop`). An overlay (`--overlay`)
  is laid on the picture once it is scaled, read at the nearest pixel of
  the slice, so that its colours are mixed with the image under them and
  never with each other.
* `layout.rs` — boxes of a title row, a row of orientation letters above and
  below the image and a column on each side; the views share one physical
  scale and are put in a row, a column or two rows, whichever shows them
  largest (the quick look: always a row); a view shorter than its row is in
  the middle of it. `--layout grid`: three views in a grid at one scale
  (the first two above, the third under the first) and the cell left free,
  where the viewer puts its panel instead of giving it a column, on the
  figure's ground; when that cell is too small for a panel (24 × 6 cells),
  the usual arrangement. `--compare`: the views of two files, a row for each
  file or a row for each view with the two side by side, whichever shows
  them largest.
* `draw.rs` (the line under the figure) — the colours of the grey levels
  between the window's values (a ramp through the palette, inverted for
  MONOCHROME1, characters in a text-only terminal) and a scale bar, the
  longest round length in mm within a sixth of the line at the views' scale
  (`Viewer::cells_per_mm`). The viewer keeps a row for it when the terminal
  has twelve or more; the quick look has it under its figure.
* `draw.rs` — the views as one figure: a black ground across their rows
  (not islands on the terminal's own background), grey titles and
  orientation letters, the active view's title white and bold; the stroke of
  the crosshair (in text cells one pixel, drawn stronger in octants where a
  pixel is finer; in a picture the terminal draws, a fifth of a cell wide);
  the marks of the margins.
* `blocks.rs`, `graphics/` — the encoders: half blocks `▄` (upper pixel as
  background, lower as foreground; a space when both are equal), octants (the
  256 patterns of 2 × 4 blocks: the 230 octants of Unicode 16 and the 26
  block characters Unicode already had; a cell has two colours: its 8 pixels
  are put in order along the line between the two colours furthest apart,
  cut in two where each group is closest to its mean, and each group shows
  its mean; in a label map the two colours most pixels have, never a blend;
  in a cell with a label laid over an image, the groups of an image, each as
  the colour of one of its pixels; the pixels of the crosshair are a group
  of their own, so that a line one pixel wide is never lost to an edge of
  the image), characters by
  brightness, Kitty's graphics protocol (the PNG of `png.rs`, transmitted in the
  escape codes, `t=d`, chunks of 4096 bytes, sized in cells), iTerm2's inline
  images, Sixel (an exact palette when the colours fit the registers, median
  cut otherwise; run-length encoded), and tmux's passthrough for Kitty and
  iTerm2.
* `color.rs`, `screen.rs`, `text.rs` — colours in 24-bit, 256 (as tmux reduces
  them) or 16; a grid of cells written as lines (the quick look) or as the
  difference from the previous frame (the viewer: only changed cells, minimal
  SGR); every character written passes one filter that drops control
  characters, so that a file name or a header field cannot send escape
  sequences.
* `tty.rs`, `input.rs` — the terminal over libc: `/dev/tty` opened once, raw
  mode, the alternate screen, mouse reports (SGR, or X10 from a terminal that
  ignores mode 1006), signals through a pipe, the terminal restored on return,
  on a panic of the viewer's own thread (a panic the library catches on one of
  its threads is held and printed afterwards), on SIGTERM/SIGHUP/SIGINT/SIGQUIT
  and around Ctrl-Z; bytes parsed into keys, mouse events and query answers,
  sequences cut between reads kept until complete.
* `caps.rs` — the queries sent once: Kitty's (a 1 × 1 image, `a=q`; not in
  tmux, which never answers it and would take it for a title of its pane), XTVERSION,
  the cell size (`CSI 16 t`) and the text area (`CSI 14 t`), the Sixel colour
  registers, then DA1, which every terminal answers: its reply ends the wait
  after one round trip, over SSH too (at most 1 s, `NITTY_PROBE_MS`; answers
  later than that are dropped from the input, not left to the shell). Kitty
  when it answers OK; iTerm2 when its XTVERSION says so, or when `TERM_PROGRAM`
  or `LC_TERMINAL` name it outside tmux and screen (SSH forwards
  `LC_TERMINAL`); Sixel when DA1 lists 4; otherwise text cells: octants when
  `VTE_VERSION` is 8400 or more (VTE 0.84 draws them itself, whatever the
  font; a terminal does not say whether it shows these characters, so they
  are chosen only where known) outside tmux and screen, half blocks
  elsewhere. In tmux the queries reach tmux, which answers for itself: it
  never passes Kitty or iTerm2 images on unasked, and a tmux built with
  Sixel lists it in DA1 whatever the terminal it is shown in, which may
  show none. So no image protocol is chosen in tmux unless asked for: half
  blocks (tmux draws the cells itself and inherits `VTE_VERSION` from the
  terminal it was started in, which may not be the one it is shown in). The Linux console and GNU screen get
  DA1 only. Colours: 24-bit when `COLORTERM` or XTVERSION says so; otherwise
  16 for `TERM` `linux`, `vt*` and `ansi`, 256 for Apple's Terminal and GNU
  screen, 24-bit for the rest.
* `glance.rs` — the quick look (`-p`, or any output that is not a terminal):
  a summary line, the views in a row, `--info`, `--legend`, as blocks (a
  grid of cells and the pictures an image protocol draws into them); with
  an image protocol, the rows are printed first and each picture drawn into
  them, so that the output scrolls with the shell.
* `montage.rs` — `--montage VIEW`: that view of every file in rows of
  tiles, a block for each row, printed as it is made; a file is opened,
  drawn and dropped before the next one.
* `raster.rs`, `font.rs` — `--png FILE`: the same blocks as pixels, for a
  "terminal" of cells of 12 × 16 pixels whose pictures are drawn pixel for
  pixel; the text with a font of 5 × 7 dots drawn for this program (no
  font file, no dependency), at twice its size. The file is opened before
  the sandbox (`main.rs`), which lets no file be made.
* `app.rs` — the viewer: the image read on a helper thread (`view::Loading`,
  progress shown), keys read together handled before drawing, pictures
  computed again only when what they show changes, images sent again only then
  (each view's encoded sequence kept; with an image protocol the crosshair is
  marked in the margins, half a cell against the image on each side, so
  moving it within a slice resends no picture; `--crosshair image` draws it
  in the pictures instead, which are then sent again at every move),
  frames inside synchronized updates (`CSI ?2026`), 4D volumes decompressed in
  the background, played with Space (a volume five times a second, the next
  asked once the one asked is shown), a panel (metadata, labels counted once
  per volume, the time course of a voxel). What it keeps of a file is a `Pane`; with `--compare`
  the second file's pane is read on its own helper thread and swapped with
  the active one when its view is clicked or chosen (V), or drawn. After
  every key or click the other file follows: the same display mode, the
  box of the signal and the zoom; its cursor at the same point of the world
  (`Viewer::cursor_in`, in mm whatever each header's unit) or, beyond its
  image, where it was and without a crosshair; and the second file's views
  show the part of the world the first's show (`Viewer::fit_to`), so that
  the two are side by side at one scale.
* `main.rs` — options, the mode, and the library's sandbox: applied once the
  terminal is opened and asked, so that its descriptor keeps its ioctls
  (Landlock decides at open time).

## Data flow of one preview

1. Sushi constructs the viewer; the window appears immediately with a spinner.
2. The client spawns `nifti-preview serve` and writes, without waiting:
   `open`, `load`, then one `slice` per view once `open` has answered.
3. `open` parses the header only (≈0.1 ms) → view geometry and edge labels.
4. `load` reads volume 0 (read, mmap, or inflate; all the data for spectroscopy) and computes the window and
   the label detection (on a 1 M-voxel strided sample, three threads). The
   metadata panel is filled once, now, complete; the slices come right after.
   For a 4D image the client then asks for the time course of the cursor voxel,
   and `set_volume` when the slider moves (asked again while a volume is being
   decompressed, see [PROTOCOL.md](PROTOCOL.md)).
5. Each `slice` is rendered at native resolution (≈1 ms) and sent as raw RGB;
   the viewer wraps it in a pixbuf/texture without copying it again and scales
   it with the physical voxel aspect ratio.
6. Scrolling and clicking move the cursor; only the latest wanted slice of each
   view is requested. The value under the cursor is fetched the same way.
7. Closing the preview sends `close`, closes stdin, and kills the process if it
   is still alive 1.5 s later.

## Installation layout

```
~/.local/share/gnome-nifti-preview/bin/nifti-preview
~/.local/share/gnome-nifti-preview/gjs/niftiPreview/{backendClient,viewState,settings,spectrumPlot,noViewer}.js
~/.local/share/applications/gnome-nifti-preview-no-viewer.desktop   (only without a viewer)
~/.local/share/gnome-nifti-preview/{manifest.txt,state}
~/.local/share/sushi/viewers/niftiPreview.js        (Sushi 46–50)
~/.local/share/sushi/plugins-1/niftiPreview.js      (Sushi 51+)
~/.local/share/mime/packages/gnome-nifti-preview.xml
~/.local/share/thumbnailers/gnome-nifti-preview.thumbnailer   (thumbnails, when enabled)
/usr/local/bin/gnome-nifti-preview-thumbnailer                 (the backend; only with --thumbnails or a yes)
```

The terminal viewer is installed on its own, by `install.sh --terminal` or
`get.sh --terminal`: one file, `$XDG_BIN_HOME/nitty` or `~/.local/bin/nitty`
(`/usr/local/bin/nitty` as root), static on the release archive. Neither
installation reads or removes the other's files.

**Thumbnails.** GNOME Files (gnome-desktop's thumbnail factory) runs the
program of a `.thumbnailer` entry for each file in a bubblewrap sandbox that
mounts `/usr` read-only, a private `/tmp` with the file (named
`gnome-desktop-file-to-thumbnail.<extension>`, so the format is recognised from
the content) and the output, and nothing of the home folder. Hence the copy of
the backend in `/usr/local/bin`, and the options written into the entry's
`Exec` line (`thumbnailer.js`, from the settings): `nifti-preview thumbnail`
draws the centre slice of one view of volume 0 (or the spectrum of a
single-voxel NIfTI-MRS file) at its physical aspect ratio, scaled to the
requested size (average when shrinking, bilinear when enlarging, nearest voxel
for segmentations), and writes a PNG.

Both viewers are always installed, so an Ubuntu upgrade from Sushi 50 to 51 keeps
working. `install.sh` writes every file atomically, removes files that an older
version installed and this one does not ship, and records whether it created the
user MIME database so that `uninstall.sh` restores the exact previous state.

## Decisions

* [ADR 0001 — Rust backend, nibabel as test oracle](decisions/0001-backend-language.md)
* [ADR 0002 — The terminal viewer](decisions/0002-terminal-viewer.md)
