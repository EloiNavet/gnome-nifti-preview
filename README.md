<p align="center">
  <img src="docs/images/hero.png" alt="GNOME NIfTI Preview: press Space on a brain MRI in GNOME Files to see three views, its metadata and its labels">
</p>

<p align="center">
  <b>Press Space on a brain MRI in GNOME Files.</b><br>
  Three views, the metadata and the labels of a segmentation, in a fraction of a second.
</p>

## Install

Open a terminal (<kbd>Ctrl</kbd> <kbd>Alt</kbd> <kbd>T</kbd>) and paste:

```sh
wget -qO- https://raw.githubusercontent.com/EloiNavet/gnome-nifti-preview/main/get.sh | bash
```

That's all: nothing to compile, everything stays in your home folder (except, if you
accept, the program GNOME needs for thumbnails, in `/usr/local/bin`). If GNOME's
previewer (GNOME Sushi) is missing, the installer offers to add it.

## Use

Select a medical image in Files and press <kbd>Space</kbd>: NIfTI (`.nii`, `.nii.gz`), FreeSurfer
(`.mgh`, `.mgz`), MRtrix (`.mif`, `.mif.gz`), NRRD (`.nrrd`, `.nhdr`), MetaImage (`.mha`, `.mhd`)
or DICOM (`.dcm`, files without extension, `DICOMDIR`).

| | |
|---|---|
| <kbd>Scroll</kbd> | Move through the slices |
| <kbd>Shift</kbd> + <kbd>Scroll</kbd>, <kbd>,</kbd> <kbd>.</kbd>, <kbd>Home</kbd> <kbd>End</kbd> | 4D: move through the volumes (or drag the slider) |
| <kbd>P</kbd> | 4D: play the volumes, five a second (or the button beside the slider); again to stop |
| <kbd>[</kbd> <kbd>]</kbd> | DICOM: previous / next series of the same exam (or pick it in the menu) |
| Hover | The value under the pointer; on a segmentation, the label and its volume |
| <kbd>Click</kbd> | Navigate: the other views follow |
| <kbd>←</kbd> <kbd>→</kbd> | Previous / next file |
| Right-drag, double right-click | Adjust the brightness and contrast, back to automatic |
| <kbd>Ctrl</kbd> + <kbd>Scroll</kbd>, <kbd>+</kbd> <kbd>-</kbd> | Zoom the three views in and out, around the pointer |
| <kbd>Shift</kbd> + <kbd>M</kbd>, <kbd>&lt;</kbd> <kbd>&gt;</kbd> | Maximum intensity projection (or the toolbar button); a thinner, thicker slab |
| Middle-drag, <kbd>Ctrl</kbd> + drag; double click, <kbd>=</kbd> | Move what the zoomed views show; the whole image again |
| <kbd>O</kbd> | Neurological, radiological or stored orientation |
| <kbd>L</kbd> | Colours (segmentations, RGB images) or grayscale |
| <kbd>Space</kbd> | Close |

<p align="center">
  <img src="docs/images/demo.webp" alt="Pressing Space in Files, hovering to read values, scrolling, clicking, then switching to the lobe, mask and structure maps with the arrow keys" width="720">
</p>

## What you get

<p align="center">
  <img src="docs/images/t1.png" alt="T1 image: three views, the value under the pointer and the metadata panel" width="49%">
  <img src="docs/images/mask.png" alt="Brain mask: pointing at it shows label 1 and its volume, 1870 cm³" width="49%">
</p>

- **Instant.** The slices of a 1 mm T1 appear in about 0.2 s, even compressed.
- **The right way up.** Every view is labelled R/L, A/P, S/I from the file's own orientation; tilted acquisitions are resampled upright.
- **Segmentations.** Detected automatically and coloured; FreeSurfer parcellations (aseg, aparc, a2009s, wmparc) get FreeSurfer's colours and names. In a BIDS dataset, the `_dseg.tsv` of a segmentation gives its names and colours. Point at a structure to see its label, name and volume in cm³; the panel lists them all.
- **The essentials at a glance.** Dimensions, voxel size, orientation, datatype, value range, and the histogram of the values with the window shown on it; the rest on demand. In a BIDS dataset, what the JSON sidecars tell of the acquisition: scanner, field, TR, TE, flip angle, tracer.
- **fMRI and diffusion too.** A slider scrubs through the volumes of a 4D series, and the time course of the voxel under the pointer is drawn below it.
- **DICOM.** Space on one file of a series shows the whole series, on that slice: slices sorted in space, volumes in time, Siemens mosaics and enhanced multi-frame files rebuilt. Every common compression (JPEG, JPEG-LS, JPEG 2000, HTJ2K, RLE, deflate), colour and palettes, the window the file gives, a menu of the other series of the exam or of a DICOMDIR. Reports, radiotherapy plans and structure sets, and ECGs show what they hold. Patient details stay hidden unless you ask for them.
- **Files on servers.** Over sftp://, smb://, NFS or sshfs, the image is read in the background with its progress, and the preview asks before reading a large one.
- **Thumbnails in Files.** Each image shows a slice as its icon (a segmentation in colour, a spectrum for spectroscopy); the installer asks before it copies the one program this needs to `/usr/local/bin`.
- **Spectroscopy.** NIfTI-MRS files show their spectrum in ppm, all coils and averages combined; on spectroscopic imaging, click a voxel to see its spectrum.
- **One click to your viewer.** With ITK-SNAP installed (or FSLeyes, MRIcroGL, MRIcron), the preview's *Open With ITK-SNAP* opens the file in it. Without one, the button says what to install, rather than letting Files extract the `.nii.gz`.
- **Private.** Nothing leaves your computer: the preview uploads nothing and saves no copy of your images (GNOME keeps its usual caches).

Works with GNOME Files on Ubuntu 24.04, 26.04 and 26.10 (GNOME Sushi 46 to 51) and other
GNOME distributions, for NIfTI-1 and NIfTI-2, FreeSurfer MGH/MGZ, MRtrix, NRRD, MetaImage and DICOM files.
Prefer other defaults (radiological view, a colour palette, other panel rows, less memory…)? Open **NIfTI Preview**
in the applications menu, or the gear button of a preview: see [settings](docs/SETTINGS.md).

To remove it: `~/.local/share/gnome-nifti-preview/uninstall.sh`

## In a terminal

The same images over SSH, on a cluster or in a container, without GNOME: `nitty`.

```sh
wget -qO- https://raw.githubusercontent.com/EloiNavet/gnome-nifti-preview/main/get.sh | bash -s -- --terminal
```

It installs one static program in `~/.local/bin` (or `/usr/local/bin` as root), and nothing
else; with Rust and a C compiler (`build-essential`: two of the image decoders are in C),
`cargo install --locked --git https://github.com/EloiNavet/gnome-nifti-preview nitty` builds it
instead. Every format of the preview is read, DICOM series included.

```sh
nitty T1w.nii.gz            # the viewer (q quits, ? lists the keys)
nitty -p T1w.nii.gz         # a quick look: the three views, printed, and back to the prompt
nitty -p --info --legend aparc+aseg.mgz    # with the metadata and the labels' names and volumes
nitty T1w.nii.gz --overlay aparc+aseg.mgz  # a segmentation over its anatomy (or a PET over an MRI)
nitty --compare T1w.nii.gz synth_T1w.nii.gz   # two images side by side, their cursors linked
nitty --montage axial sub-*/anat/*_T1w.nii.gz   # the same view of every file: a corpus at a glance
nitty --montage axial --png sheet.png sub-*/anat/*_T1w.nii.gz   # the same sheet as a picture file
```

Terminals that draw images (Kitty, Ghostty, WezTerm, iTerm2, Konsole, foot, xterm with Sixel...) get
real pictures, through whichever protocol they say they have (Kitty's, iTerm2's or Sixel). GNOME
Terminal and Ptyxis (VTE 0.84 or later) get octants: 2 × 4 coloured blocks in each character cell,
four times the detail of half-blocks. The others (an older VTE, the Linux console) get coloured
half-blocks, and so does tmux, which draws for a terminal nitty cannot see: there `--protocol sixel`
asks for pictures (a tmux built with Sixel, in a terminal that shows it). `--protocol octants` asks
for octants anywhere, in tmux and over SSH too (a terminal that cannot draw them shows boxes). A dumb terminal (`TERM=dumb`)
gets characters by brightness; a pipe or a file gets the half-blocks in colour, and `--protocol ascii`
plain text. See
[compatibility](docs/COMPATIBILITY.md#terminal-viewer-nitty).

| | |
|---|---|
| <kbd>←</kbd> <kbd>→</kbd> <kbd>↑</kbd> <kbd>↓</kbd>, click | Move the cursor in the active view (<kbd>Shift</kbd>: 10 voxels) |
| <kbd>PgUp</kbd> <kbd>PgDn</kbd>, <kbd>Z</kbd> <kbd>X</kbd>, wheel | Slices of the active view |
| <kbd>V</kbd>, <kbd>1</kbd> <kbd>2</kbd> <kbd>3</kbd> <kbd>0</kbd> | Next view; one view alone, all three |
| <kbd>F</kbd> | The whole field of view, or the part of the image that holds signal (the default) |
| <kbd>+</kbd> <kbd>-</kbd> <kbd>=</kbd>, <kbd>Ctrl</kbd> + wheel | Zoom in and out around the cursor; not zoomed |
| <kbd>Ctrl</kbd> + <kbd>←</kbd> <kbd>→</kbd> <kbd>↑</kbd> <kbd>↓</kbd> (or <kbd>Alt</kbd>) | Move what the zoomed views show |
| <kbd>H</kbd> | The overlay shown or hidden (<kbd>Shift</kbd>: more opaque) |
| <kbd>Shift</kbd> + <kbd>M</kbd>, <kbd>&lt;</kbd> <kbd>&gt;</kbd> | Maximum intensity projection; a thinner, thicker slab about the cursor |
| <kbd>O</kbd>, <kbd>L</kbd>, <kbd>P</kbd> | Orientation; labels or grayscale; palette |
| <kbd>W</kbd> <kbd>B</kbd> <kbd>R</kbd> | Window narrower and darker (<kbd>Shift</kbd>: wider, brighter); automatic again |
| <kbd>,</kbd> <kbd>.</kbd>, <kbd>[</kbd> <kbd>]</kbd>, <kbd>N</kbd> (<kbd>Shift</kbd>) | 4D volumes, DICOM series, next (previous) file |
| <kbd>Space</kbd> | 4D: play the volumes, five a second; again to stop |
| <kbd>m</kbd>, <kbd>Alt</kbd> + click | A mark at the cursor (again: none), or where clicked: the distance to it in mm |
| <kbd>Tab</kbd> | Metadata, labels and their volumes, time course of the voxel |

<kbd>m</kbd> puts a mark at the cursor (<kbd>Alt</kbd> + click: where clicked, when the terminal passes
the click on): the status line then gives the distance from it to the cursor in mm, in the world, so
that it can be measured across slices, views and the two files of `--compare`; the views that show the
mark draw it as a yellow plus.

Under the views, a line gives the colours of the grey levels between the values at the two ends of the
window, and a scale bar in mm that follows the zoom; it is under the quick look, under each tile of a
sheet, and in their pictures (`--png`) too.

The views are one figure on a black ground, and show the part of the image that holds signal, with a
little room around it: the head rather than the air around it, and for an oblique scan not the empty
corners of the grid it is resampled on. They grow to wherever the cursor goes; `--no-crop` shows the
whole field of view. The views are in a row, or stacked, whichever shows them largest, and the panel
(<kbd>Tab</kbd>) takes a column on the right; `--layout grid` (or `NITTY_LAYOUT=grid`) puts the coronal
and sagittal views above, the axial view below and the panel beside it, which keeps the views large in
a tall terminal when the panel is open.

`--overlay FILE` lays a second image over the first: a segmentation in its labels' colours, a mask
in one colour, or intensities (a PET over an MRI) in a palette (`--overlay-palette`, `hot` by
default), clear under their window. The two need not share a grid: the overlay is placed by the
orientation of both files, so a registration, or a segmentation, can be checked from a terminal
on a cluster. The status line reads what the overlay holds at the cursor ("over: label 17 ·
Left-Hippocampus"); `--overlay-opacity` sets how much of it shows (0.5).

<kbd>Shift</kbd>+<kbd>M</kbd> shows in each view the maximum along its axis, of the whole image, or
with <kbd>&lt;</kbd> and <kbd>&gt;</kbd> of a slab 80, 40, 20, 10 or 5 mm thick about the cursor:
vessels, a lesion or a tracer's uptake seen through the slices, and a segmentation's extent. The
status line reads the maximum of the active view's ray and where it is, and a click goes there. The
GNOME viewer has it too (<kbd>Shift</kbd>+<kbd>M</kbd>, or the toolbar's button). `--mip` (the whole
image) and `--slab MM` start with it, and give it to the quick look, the sheet (`--montage`) and their
pictures: `nitty -p --mip pet.nii.gz` on a cluster.

`--compare A B` shows two images side by side, a real and a synthetic one, two sessions of a subject,
an image and its processed version: each view's title starts with its file's letter, the cursor of
one is at the same point of the world in the other (by their orientations, so their grids may differ)
and the status line reads both. The keys act on the file of the active view (a click or
<kbd>V</kbd> makes a view active); the orientation, the part of the image shown and the zoom stay the
same in both, the second showing the part of the world the first shows.

`--montage VIEW` prints that view of every file given as a sheet of tiles, each under its file's name
and between its orientation letters (`--columns N` for N tiles in a row); a file that cannot be read
has a tile that says why. `--png FILE` writes the sheet, or the quick look of one image, as a picture
file instead of printing it, for a report or an e-mail: the same content, with its text drawn in a
small built-in font (ASCII; accents are dropped).

Of a NIfTI image of a BIDS dataset, nitty reads what the dataset tells, as the GNOME viewer does: the
JSON sidecars (`sub-01_T1w.json` beside `sub-01_T1w.nii.gz`, and those the folders above share
between images, such as `task-rest_bold.json` at the root) give the panel an "Acquisition" section,
and the `_dseg.tsv` of a segmentation gives its labels their names and colours (`--labels
freesurfer` or `--lut` come first when given).

`nitty --help` lists the options (`--protocol`, `--colors`, `--view`, `--at`, `--window`...). Ideas
were taken from [niicat](https://github.com/MIC-DKFZ/niicat) (the quick look) and
[headjack](https://github.com/childmindresearch/headjack) (the viewer in half blocks).

## More

[Troubleshooting](docs/TROUBLESHOOTING.md) ·
[Build from source](docs/DEVELOPMENT.md) ·
[How it works](docs/ARCHITECTURE.md) ·
[Display conventions](docs/DISPLAY_CONVENTIONS.md) ·
[Compatibility](docs/COMPATIBILITY.md) ·
[Benchmarks](docs/BENCHMARKS.md) ·
[Security](docs/SECURITY.md)

On macOS or Windows? Have a look at [MIQ](https://github.com/marcoduering/MIQ) and
[MIQ-Win](https://github.com/marcoduering/MIQ-Win) by Marco Düring, which bring the same
Space-bar preview of medical images to Finder and File Explorer and inspired this project.

GPL-2.0-or-later; the screenshots and videos (`docs/images`, `site/assets`) are CC BY 4.0.
A convenience tool for research, **not a medical device**.
