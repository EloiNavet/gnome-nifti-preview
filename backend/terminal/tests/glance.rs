//! The quick look (`nitty -p`, and any run whose output is not a
//! terminal), played on a strict terminal: what is drawn where, in which
//! colours, with which sequences; and how it fails.

mod common;

use common::vt::{Colour, Term};
use common::{aseg, head, head_labels, image_rect, island, nitty, stdout, tmpdir, Nifti};

fn play(out: &str, width: usize) -> Term {
    let mut t = Term::new(width, 1, true);
    t.feed(out.as_bytes());
    t
}

fn brightness(c: Colour) -> u32 {
    match c {
        Colour::Rgb([r, g, b]) => r as u32 + g as u32 + b as u32,
        Colour::Default => 0,
        Colour::Index(i) => panic!("index {i} in truecolor"),
    }
}

/// Mean brightness of the left and right halves of the image of the view
/// titled `title`, and the cells of that image.
fn halves(t: &Term, title: &str) -> (f64, f64, (usize, usize, usize, usize)) {
    let (x0, y0, w, h) = image_rect(t, title);
    assert!(w > 4 && h > 4, "image {w} × {h} at {x0},{y0}\n{}", t.text());
    let mean = |xs: std::ops::Range<usize>| {
        let mut s = 0.0;
        let mut n = 0.0;
        for y in 2 * y0..2 * (y0 + h) {
            for x in xs.clone() {
                s += brightness(t.pixel(x, y)) as f64;
                n += 1.0;
            }
        }
        s / n
    };
    (mean(x0..x0 + w / 2), mean(x0 + w - w / 2..x0 + w), (x0, y0, w, h))
}

#[test]
fn right_is_right_in_neurological_left_in_radiological() {
    let dir = tmpdir("glance-lr");
    let p = head(&dir, "head.nii.gz");
    // (Its few distinct values make it look like a label map: grey asked.)
    let o = nitty(&["-p", "--width", "100", "--view", "axial", "--colormap", "gray", p.to_str().unwrap()], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let t = play(&stdout(&o), 100);
    let (left, right, (x0, y0, w, h)) = halves(&t, "Axial 18/35");
    assert!(right > 1.3 * left, "the bright right hemisphere on the right: {left} {right}\n{}", t.text());
    // The image starts under its title, after a row of letters. The letters
    // around it: L left, R right, A on top, P below.
    assert_eq!(t.find("Axial 18/35"), Some((x0, y0 - 2)));
    assert_eq!(t.cell(x0 - 1, y0 + h / 2).ch, 'L', "{}", t.text());
    assert_eq!(t.cell(x0 + w, y0 + h / 2).ch, 'R');
    assert_eq!(t.cell(x0 + w / 2, y0 - 1).ch, 'A');
    assert_eq!(t.cell(x0 + w / 2, y0 + h).ch, 'P');
    // The nose (front) is at the top.
    let top: u32 = (x0..x0 + w).map(|x| brightness(t.pixel(x, 2 * y0 + 1))).sum();
    let bottom: u32 = (x0..x0 + w).map(|x| brightness(t.pixel(x, 2 * (y0 + h) - 2))).sum();
    assert!(top > bottom, "front at the top: {top} {bottom}");

    let o = nitty(&["-p", "--width", "100", "--view", "axial", "--colormap", "gray", "--mode", "radiological", p.to_str().unwrap()], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let t = play(&stdout(&o), 100);
    let (left, right, (x0, y0, w, h)) = halves(&t, "Axial 18/35");
    assert!(left > 1.3 * right, "radiological: the right hemisphere on the left: {left} {right}");
    assert_eq!(t.cell(x0 - 1, y0 + h / 2).ch, 'R');
    assert_eq!(t.cell(x0 + w, y0 + h / 2).ch, 'L');
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn three_views_one_scale_and_a_summary() {
    let dir = tmpdir("glance-three");
    let p = head(&dir, "head.nii.gz");
    let o = nitty(&["-p", "--width", "120", p.to_str().unwrap()], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let t = play(&stdout(&o), 120);
    let first = t.row(0);
    assert!(first.starts_with("head.nii.gz") && first.contains("40 × 48 × 36") && first.contains("RAS") && first.contains("int16"), "{first}");
    let (cx, _) = t.find("Coronal 24/47").expect("coronal");
    let (sx, _) = t.find("Sagittal 20/39").expect("sagittal");
    let (ax, _) = t.find("Axial 18/35").expect("axial");
    assert!(cx < sx && sx < ax, "coronal, sagittal, axial from left to right");
    // The same scale: the axial view (40 mm wide) is as wide as the coronal
    // (40 mm), and taller (48 mm against 36).
    let (c, s, a) = (image_rect(&t, "Coronal"), image_rect(&t, "Sagittal"), image_rect(&t, "Axial"));
    assert!(c.2.abs_diff(a.2) <= 1 && c.3.abs_diff(s.3) <= 1 && a.3 > c.3 + 3, "{c:?} {s:?} {a:?}\n{}", t.text());
    // One figure: a black ground from edge to edge behind the three views
    // (no cell left to the terminal's own background), the shorter views in
    // the middle of its height, and grey titles.
    let ground = Colour::Rgb([0, 0, 0]);
    let (_, top) = t.find("Axial").unwrap();
    // (Its last row is the line under the views.)
    let line = a.1 + a.3 + 1;
    for y in top..line + 1 {
        assert!((0..120).all(|x| t.cell(x, y).bg != Colour::Default), "row {y} is not painted from edge to edge\n{}", t.text());
        assert!([0, 119].iter().all(|&x| t.cell(x, y).bg == ground) && t.cell(a.0 - 2, y).bg == ground, "row {y}: black around the views");
    }
    assert!((0..120).all(|x| t.cell(x, 0).bg == Colour::Default), "the summary line is not part of the figure");
    assert!(t.cells[line + 1..].iter().flatten().all(|c| c.bg == Colour::Default && c.ch == ' '), "nothing under the figure\n{}", t.text());
    // That line: a scale bar of a round length at the views' scale (the
    // axial view is 40 mm across); no colour bar for labels.
    let row = t.row(line);
    let bar = row.matches('━').count();
    let mm: f64 =
        row.trim_end().strip_suffix(" mm").and_then(|r| r.rsplit(' ').next()).and_then(|x| x.parse().ok()).unwrap_or_else(|| panic!("{row:?}"));
    assert!(bar >= 2 && (bar as f64 - mm * a.2 as f64 / 40.0).abs() <= 0.5, "{bar} cells for {mm} mm, {} cells for 40: {row:?}", a.2);
    assert!(row.trim_start().starts_with('━'), "no colour bar for labels: {row:?}");
    // In grey levels: the colours between the window's ends first.
    let o = nitty(&["-p", "--width", "120", "--colormap", "gray", p.to_str().unwrap()], &[]);
    let t = play(&stdout(&o), 120);
    let row = t.row(line);
    let ramp: Vec<Colour> = (0..120).map(|x| t.cell(x, line).bg).filter(|c| *c != ground).collect();
    assert!(row.trim_start().starts_with(|c: char| c.is_ascii_digit()) && ramp.len() == 16, "{row:?} {ramp:?}");
    assert!(brightness(ramp[0]) < brightness(ramp[15]), "dark to bright");
    let (above, below) = (c.1 - a.1, (a.1 + a.3) - (c.1 + c.3));
    assert!(above > 0 && (below == above || below == above + 1), "the coronal view {above} rows lower, {below} rows shorter below");
    assert_eq!(t.cell(a.0, top).fg, Colour::Rgb([0xa8, 0xa8, 0xa8]), "a grey title");
    assert_eq!(t.cell(a.0 - 1, a.1 + a.3 / 2).fg, Colour::Rgb([0x96, 0x96, 0x96]), "a grey letter");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn segmentations_in_freesurfer_colours_with_their_legend() {
    let dir = tmpdir("glance-aseg");
    let p = aseg(&dir, &[0, 2, 17, 41, 53]);
    let o = nitty(&["-p", "--width", "100", "--view", "axial", "--legend", p.to_str().unwrap()], &[]);
    assert!(o.status.success());
    let t = play(&stdout(&o), 100);
    let has = |c: [u8; 3]| t.cells.iter().flatten().any(|x| x.bg == Colour::Rgb(c) || x.fg == Colour::Rgb(c));
    assert!(has([220, 216, 20]), "Left-Hippocampus in its colour\n{}", t.text());
    assert!(t.text().contains("Left-Hippocampus") && t.text().contains("Right-Cerebral-White-Matter"), "{}", t.text());
    assert!(t.row(0).contains("4 labels"), "{}", t.row(0));
    let o = nitty(&["-p", "--width", "100", "--view", "axial", "--colors", "256", p.to_str().unwrap()], &[]);
    assert!(o.status.success());
    let t = play(&stdout(&o), 100);
    assert!(t.cells.iter().flatten().any(|x| x.bg == Colour::Index(184) || x.fg == Colour::Index(184)), "256 colours");
    assert!(!t.cells.iter().flatten().any(|x| matches!(x.bg, Colour::Rgb(_)) || matches!(x.fg, Colour::Rgb(_))));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn info_and_text_only_terminals() {
    let dir = tmpdir("glance-info");
    let p = head(&dir, "head.nii.gz");
    let o = nitty(&["-p", "--width", "90", "--info", "--colormap", "gray", p.to_str().unwrap()], &[("TERM", "dumb")]);
    assert!(o.status.success());
    let out = stdout(&o);
    assert!(!out.contains('\x1b'), "no escape sequence for a dumb terminal");
    assert!(out.contains("Geometry") && out.contains("Dimensions   40 × 48 × 36") && out.contains("Transform    sform (scanner)"), "{out}");
    assert!(out.contains('@') && out.contains('.'), "characters by brightness");
    // The histogram of the grey levels, after the sections: the head's
    // values from 0 to 400, the window marked under the bars.
    // (In grey levels: --colormap gray.)
    let at = out.find("Histogram").unwrap_or_else(|| panic!("no histogram in\n{out}"));
    assert!(at > out.find("Affine").unwrap(), "{out}");
    let lines: Vec<&str> = out[at..].lines().take(4).collect();
    assert!(
        lines[2].contains('▀')
            && lines[2].trim_start().len() + 2 < lines[2].len()
            && lines[3].trim().starts_with('0')
            && lines[3].trim_end().ends_with("400"),
        "{lines:?}"
    );
    // An unknown TERM is no obstacle: no terminfo is read.
    let o = nitty(&["-p", "--width", "90", p.to_str().unwrap()], &[("TERM", "frobnicator-9000")]);
    assert!(o.status.success());
    play(&stdout(&o), 90);
    // The Linux console: 16 colours, in front and behind.
    let o = nitty(&["-p", "--width", "90", p.to_str().unwrap()], &[("TERM", "linux"), ("COLORTERM", "")]);
    assert!(o.status.success());
    let t = play(&stdout(&o), 90);
    let sixteen = |c: Colour| !matches!(c, Colour::Rgb(_) | Colour::Index(16..));
    assert!(t.cells.iter().flatten().all(|c| sixteen(c.fg) && sixteen(c.bg)), "16 colours only");
    assert!(t.cells.iter().flatten().any(|c| c.ch == '▄' && matches!(c.fg, Colour::Index(_))), "the image in colours");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn image_protocols_when_asked() {
    let dir = tmpdir("glance-protocols");
    let p = head(&dir, "head.nii.gz");
    for (proto, kind, start) in
        [("kitty", "kitty", "Ga=T,f=100,t=d,q=2,C=1,"), ("sixel", "sixel", "0;1;0q\"1;1;"), ("iterm2", "iterm2", "1337;File=inline=1;")]
    {
        let o = nitty(&["-p", "--width", "100", "--protocol", proto, p.to_str().unwrap()], &[]);
        assert!(o.status.success(), "{proto}");
        let t = play(&stdout(&o), 100);
        assert_eq!(t.images.len(), 3, "{proto}: three pictures");
        for (img, title) in t.images.iter().zip(["Coronal", "Sagittal", "Axial"]) {
            assert_eq!(img.kind, kind);
            assert!(img.body.starts_with(start.as_bytes()), "{proto}: {}", String::from_utf8_lossy(&img.body[..40.min(img.body.len())]));
            // Drawn at the image's first cell.
            let (x0, y0, _, _) = image_rect(&t, title);
            assert_eq!((img.x, img.y), (x0, y0), "{proto} {title}");
        }
        // Text cells are left empty under the pictures.
        assert!(!t.text().contains('▄'), "{proto}");
    }
    // Kitty: sized in cells; through tmux when inside it.
    let o = nitty(&["-p", "--width", "100", "--protocol", "kitty", "--view", "axial", p.to_str().unwrap()], &[("TMUX", "/tmp/x,1,0")]);
    assert!(o.status.success());
    let t = play(&stdout(&o), 100);
    assert!(t.images.iter().all(|i| i.kind == "tmux"), "{:?}", t.images.iter().map(|i| i.kind).collect::<Vec<_>>());
    assert!(t.images[0].body.starts_with(b"\x1b_Ga=T,f=100"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn errors_and_hostile_files() {
    let dir = tmpdir("glance-hostile");
    // Missing file, a folder of nothing, a truncated image: exit 2 and a message.
    let missing = dir.join("missing.nii");
    let o = nitty(&["-p", missing.to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("missing.nii"));
    let o = nitty(&["-p", dir.to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(2));
    let full = Nifti::new(&[10, 10, 10], 2).file(&[7u8; 1000]);
    std::fs::write(dir.join("cut.nii"), &full[..600]).unwrap();
    let o = nitty(&["-p", dir.join("cut.nii").to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(2), "{}", stdout(&o));
    // Surface data: refused with what is known of the file.
    let mut n = Nifti::new(&[1, 1, 1, 1, 1, 500], 16).v2();
    n.intent = 3006;
    n.intent_name = b"ConnDenseScalar".to_vec();
    std::fs::write(dir.join("x.dscalar.nii"), n.file(&vec![0u8; 2000])).unwrap();
    let o = nitty(&["-p", dir.join("x.dscalar.nii").to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("CIFTI-2"));
    assert!(stdout(&o).contains("Dimensions"), "{}", stdout(&o));
    // A header and a file name trying to send escape sequences.
    let mut n = Nifti::new(&[4, 4, 4], 2);
    n.descrip = b"\x1b]52;c;cm0gLXJmIH4=\x07evil\x1b[2J".to_vec();
    let evil = dir.join("a\x1b]0;pwned\x07.nii");
    std::fs::write(&evil, n.file(&[5u8; 64])).unwrap();
    let o = nitty(&["-p", "--info", "--width", "80", evil.to_str().unwrap()], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = stdout(&o);
    assert!(!out.contains("\x1b]") && !out.contains("\x1b[2J") && !out.contains('\x07'), "{out:?}");
    play(&out, 80);
    assert!(out.contains("]52;c;cm0gLXJmIH4=evil"), "the text stays, without its controls");
    let o = nitty(&["-p", dir.join("nope\x1b[31m.nii").to_str().unwrap()], &[]);
    assert!(!String::from_utf8_lossy(&o.stderr).contains('\x1b'));
    // A terminal too narrow: said, not a crash.
    let p = head(&dir, "head.nii.gz");
    let o = nitty(&["-p", "--width", "5", p.to_str().unwrap()], &[]);
    assert!(o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("too narrow"), "{}", String::from_utf8_lossy(&o.stderr));
    // Several files: the good ones are shown, the exit status tells of the bad.
    let o = nitty(&["-p", "--width", "60", missing.to_str().unwrap(), p.to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stdout(&o).contains("head.nii.gz"));
    // Options checked against the image.
    for args in [&["--at", "40,0,0"][..], &["--view", "axial", "--slice", "36"], &["--volume", "1"]] {
        let mut a = vec!["-p"];
        a.extend_from_slice(args);
        a.push(p.to_str().unwrap());
        let o = nitty(&a, &[]);
        assert_eq!(o.status.code(), Some(2), "{args:?}");
    }
    let o = nitty(&["-p", "--bogus", p.to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(64));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_closed_pipe_ends_quietly() {
    let dir = tmpdir("glance-pipe");
    let p = head(&dir, "head.nii.gz");
    let mut c = std::process::Command::new(common::BIN)
        .args(["-p", "--width", "200", p.to_str().unwrap(), p.to_str().unwrap(), p.to_str().unwrap()])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(c.stdout.take());
    let o = c.wait_with_output().unwrap();
    assert!(o.status.success() || o.status.code() == Some(1), "{:?}", o.status);
    assert!(!String::from_utf8_lossy(&o.stderr).contains("panicked"), "{}", String::from_utf8_lossy(&o.stderr));
    std::fs::remove_dir_all(&dir).ok();
}

/// What a BIDS dataset keeps beside an image: the acquisition of its JSON
/// sidecar in the panel, the names and colours of a `_dseg.tsv` in the
/// legend and the image; a file that cannot be used is said, and the image
/// shown all the same.
#[test]
fn the_files_beside_a_bids_image() {
    let dir = tmpdir("glance-bids");
    let p = head(&dir, "sub-01_T1w.nii.gz");
    let sidecar = dir.join("sub-01_T1w.json");
    std::fs::write(&sidecar, r#"{"Manufacturer": "Siemens", "MagneticFieldStrength": 3, "RepetitionTime": 2.3, "EchoTime": 0.00298}"#).unwrap();
    let info = || {
        let o = nitty(&["-p", "--info", "--width", "90", p.to_str().unwrap()], &[("TERM", "dumb")]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        stdout(&o)
    };
    let out = info();
    let at = |what: &str| out.find(what).unwrap_or_else(|| panic!("no {what} in\n{out}"));
    assert!(at("Format") < at("Affine") && at("Affine") < at("Acquisition (JSON sidecar)"), "after the sections every image has: {out}");
    let row = |name: &str| out.lines().find_map(|l| l.trim().strip_prefix(name).map(|v| v.trim().to_string()));
    assert_eq!(
        (row("Scanner"), row("Field"), row("TR"), row("TE")),
        (Some("Siemens".into()), Some("3 T".into()), Some("2.3 s".into()), Some("2.98 ms".into()))
    );
    let o = nitty(&["-p", "--panel-json", p.to_str().unwrap()], &[]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let titles: Vec<&str> = v["sections"].as_array().unwrap().iter().map(|s| s["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Geometry", "Data", "File", "Affine", "Acquisition (JSON sidecar)"]);
    assert_eq!(v["sections"][4]["rows"][3], serde_json::json!(["TE", "2.98 ms"]));
    // A sidecar that is not JSON: said before the panel, and no section.
    std::fs::write(&sidecar, "{\"RepetitionTime\": ").unwrap();
    let out = info();
    let said = out.find("The sidecar sub-01_T1w.json is not used: not valid JSON.").unwrap_or_else(|| panic!("{out}"));
    assert!(said < out.find("Geometry").unwrap() && !out.contains("Acquisition"), "{out}");

    // A segmentation and its table: the hippocampi named and coloured by
    // the dataset, over FreeSurfer's table (whose numbers these are), which
    // still names and colours what the dataset's leaves out.
    let seg = dir.join("sub-01_desc-aseg_dseg.nii.gz");
    std::fs::rename(aseg(&dir, &[0, 2, 17, 41, 53]), &seg).unwrap();
    std::fs::write(dir.join("sub-01_desc-aseg_dseg.tsv"), "index\tname\tcolor\n17\tHippocampus (left)\t#0000ff\n53\tHippocampus (right)\t#00ffff\n")
        .unwrap();
    let legend = |more: &[&str]| {
        let mut args = vec!["-p", "--width", "100", "--view", "axial", "--legend"];
        args.extend_from_slice(more);
        args.push(seg.to_str().unwrap());
        let o = nitty(&args, &[]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        play(&stdout(&o), 100)
    };
    let has = |t: &Term, c: [u8; 3]| t.cells.iter().flatten().any(|x| x.bg == Colour::Rgb(c) || x.fg == Colour::Rgb(c));
    let t = legend(&[]);
    assert!(
        t.text().contains("Hippocampus (left)") && t.text().contains("Hippocampus (right)") && !t.text().contains("Left-Hippocampus"),
        "{}",
        t.text()
    );
    assert!(has(&t, [0, 0, 255]) && !has(&t, [220, 216, 20]), "the table's colour\n{}", t.text());
    assert!(t.text().contains("Right-Cerebral-White-Matter") && has(&t, [245, 245, 245]), "what the table leaves out, as without it\n{}", t.text());
    // FreeSurfer's colours when asked for.
    let t = legend(&["--labels", "freesurfer"]);
    assert!(t.text().contains("Left-Hippocampus") && !t.text().contains("Hippocampus (left)"), "{}", t.text());
    assert!(has(&t, [220, 216, 20]) && !has(&t, [0, 0, 255]), "FreeSurfer's colour\n{}", t.text());
    // In a dataset, what the folders above an image hold is the image's
    // too: a sidecar and a table at the root, for an image two folders down.
    let anat = dir.join("ds/sub-01/anat");
    std::fs::create_dir_all(&anat).unwrap();
    std::fs::write(dir.join("ds/dataset_description.json"), "{}").unwrap();
    std::fs::write(dir.join("ds/T1w.json"), r#"{"MagneticFieldStrength": 7, "Manufacturer": "Philips"}"#).unwrap();
    std::fs::write(anat.join("sub-01_T1w.json"), r#"{"MagneticFieldStrength": 3}"#).unwrap();
    let inherited = head(&anat, "sub-01_T1w.nii.gz");
    let o = nitty(&["-p", "--panel-json", inherited.to_str().unwrap()], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["sections"][4]["rows"], serde_json::json!([["Scanner", "Philips"], ["Field", "3 T"]]), "the nearer file's field");
    std::fs::write(dir.join("ds/desc-aseg_dseg.tsv"), "index\tname\n17\tOf the dataset\n").unwrap();
    std::fs::copy(&seg, anat.join("sub-01_desc-aseg_dseg.nii.gz")).unwrap();
    let o = nitty(&["-p", "--width", "100", "--view", "axial", "--legend", anat.join("sub-01_desc-aseg_dseg.nii.gz").to_str().unwrap()], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let t = play(&stdout(&o), 100);
    assert!(t.text().contains("Of the dataset") && t.text().contains("Right-Hippocampus") && has(&t, [220, 216, 20]), "{}", t.text());
    // In a sheet of several files too (they are read inside the sandbox).
    let o = nitty(&["--montage", "axial", "--width", "100", p.to_str().unwrap(), seg.to_str().unwrap()], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(has(&play(&stdout(&o), 100), [0, 0, 255]), "the table's colour in a sheet");
    std::fs::remove_dir_all(&dir).ok();
}

/// The sandbox caps the memory a little above what the images read at
/// once may take: the image, and an overlay as large as it may be.
#[test]
fn the_memory_cap_counts_every_image_read() {
    let dir = tmpdir("glance-memory");
    let base = head(&dir, "head.nii.gz");
    let seg = common::head_labels(&dir, "seg.nii.gz");
    let max: u64 = 256 << 20;
    let cap = |args: &[&str]| -> u64 {
        let mut a = vec!["-p", "--width", "60"];
        a.extend_from_slice(args);
        let o = nitty(&a, &[("NIFTI_PREVIEW_DEBUG", "1"), ("NIFTI_PREVIEW_MAX_BYTES", &max.to_string())]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        let at = err.find("data_limit: Some(").unwrap_or_else(|| panic!("no data limit in {err}")) + "data_limit: Some(".len();
        err[at..].split(')').next().unwrap().parse().unwrap()
    };
    let slack = gnome_nifti_preview::sandbox::DATA_LIMIT_SLACK;
    let current = std::fs::read_to_string("/proc/self/limits")
        .ok()
        .and_then(|l| l.lines().find(|l| l.starts_with("Max data size"))?.split_whitespace().nth(3)?.parse::<u64>().ok());
    let expected = |n: u64| current.map_or(n * max + slack, |c| c.min(n * max + slack));
    assert_eq!(cap(&[base.to_str().unwrap()]), expected(1));
    assert_eq!(cap(&["--overlay", seg.to_str().unwrap(), base.to_str().unwrap()]), expected(2));
    // --compare is for the viewer: refused when nothing is a terminal.
    let o = nitty(&["--compare", base.to_str().unwrap(), seg.to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(64), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--compare is for the viewer"));
    std::fs::remove_dir_all(&dir).ok();
}

/// --mip and --slab: the quick look and the sheet show maximum projections
/// (the titles say so); a colour image refuses them.
#[test]
fn projections_in_the_quick_look_and_the_sheet() {
    let dir = tmpdir("glance-mip");
    // The island's block is in slices 14 to 25 along z; slice 5 is noise.
    let f = island(&dir, "island.nii");
    let middle = |args: &[&str]| -> (String, u32) {
        let mut a = vec!["-p", "--width", "60", "--view", "axial", "--no-crop", "--at", "30,30,5"];
        a.extend_from_slice(args);
        a.push(f.to_str().unwrap());
        let o = nitty(&a, &[]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let t = play(&stdout(&o), 60);
        let (x0, y0, w, h) = image_rect(&t, "Axial");
        let c = t.cell(x0 + w / 2, y0 + h / 2);
        (t.text(), brightness(c.fg).max(brightness(c.bg)))
    };
    let (text, slice) = middle(&[]);
    assert!(text.contains("Axial 5/39"), "{text}");
    let (text, whole) = middle(&["--mip"]);
    assert!(text.contains("Axial MIP") && whole > slice + 300, "{slice} then {whole}\n{text}");
    let (text, slab) = middle(&["--slab", "10"]);
    assert!(text.contains("Axial 5/39 · MIP 10 mm") && slab < whole, "{text}");
    let (_, reaching) = middle(&["--slab", "40"]);
    assert!(reaching > slice + 300, "a slab of 40 mm reaches the block");
    // The sheet.
    let o = nitty(&["--montage", "axial", "--mip", "--width", "60", f.to_str().unwrap(), f.to_str().unwrap()], &[]);
    assert!(o.status.success() && stdout(&o).matches("Axial MIP").count() == 2, "{}", stdout(&o));
    // A colour image: refused with why, exit 2.
    let rgb = dir.join("rgb.nii");
    std::fs::write(&rgb, Nifti::new(&[6, 6, 6], 128).file(&[90u8; 6 * 6 * 6 * 3])).unwrap();
    let o = nitty(&["-p", "--mip", rgb.to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("no maximum projection"), "{}", String::from_utf8_lossy(&o.stderr));
    let o = nitty(&["-p", "--mip", "--colormap", "gray", "--width", "60", rgb.to_str().unwrap()], &[]);
    assert!(o.status.success() && stdout(&o).contains("Axial MIP"), "its grey levels");
    std::fs::remove_dir_all(&dir).ok();
}

/// The display options reach the pictures: --window and --percentiles
/// the window, --palette the colours of the grey levels, --lut the names
/// and colours of labels, --overlay-palette those of an overlay.
#[test]
fn display_options_reach_the_pictures() {
    let dir = tmpdir("glance-display");
    let f = island(&dir, "island.nii");
    let run = |args: &[&str], file: &std::path::Path| -> Term {
        let mut a = vec!["-p", "--width", "120", "--view", "axial"];
        a.extend_from_slice(args);
        a.push(file.to_str().unwrap());
        let o = nitty(&a, &[]);
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        play(&stdout(&o), 120)
    };
    let t = run(&["--window", "0,100"], &f);
    assert!(t.row(0).contains("window 0 – 100"), "{}", t.text());
    let t = run(&["--percentiles", "0,100"], &f);
    assert!(t.row(0).contains("window 0.37 – 500.3"), "{}", t.row(0));
    let reddish =
        |t: &Term| t.cells.iter().flatten().any(|c| [c.fg, c.bg].iter().any(|x| matches!(x, Colour::Rgb([r, g, _]) if *r as u32 > *g as u32 + 40)));
    let greenish =
        |t: &Term| t.cells.iter().flatten().any(|c| [c.fg, c.bg].iter().any(|x| matches!(x, Colour::Rgb([r, g, _]) if *g as u32 > *r as u32 + 40)));
    assert!(!reddish(&run(&["--window", "0,1000"], &f)), "grey levels");
    assert!(reddish(&run(&["--window", "0,1000", "--palette", "hot"], &f)), "in hot");
    // An overlay of intensities (a ramp along x, not of whole numbers,
    // which would make labels): hot by default, viridis
    // when asked. Hot is never greener than it is red; viridis is.
    let ramp = dir.join("ramp.nii");
    let mut data = Vec::new();
    for _ in 0..40 * 60 {
        for i in 0..60 {
            data.extend_from_slice(&(i as f32 * 1.37 + 0.25).to_le_bytes());
        }
    }
    std::fs::write(&ramp, Nifti::new(&[60, 60, 40], 16).file(&data)).unwrap();
    let over = ["--overlay", ramp.to_str().unwrap(), "--overlay-opacity", "1", "--colormap", "gray"];
    let t = run(&over, &f);
    assert!(reddish(&t) && !greenish(&t), "hot\n{}", t.text());
    let mut viridis = over.to_vec();
    viridis.extend_from_slice(&["--overlay-palette", "viridis"]);
    assert!(greenish(&run(&viridis, &f)), "viridis");
    // A table of labels of one's own: its names and colours.
    let seg = aseg(&dir, &[0, 2, 17, 41, 53]);
    let lut = dir.join("mine.lut");
    std::fs::write(&lut, "# mine\n17 MyHippocampus 1 2 3 0\n53 Other 4 5 6 0\n").unwrap();
    let t = run(&["--legend", "--lut", lut.to_str().unwrap()], &seg);
    assert!(t.text().contains("MyHippocampus") && !t.text().contains("Left-Hippocampus"), "{}", t.text());
    assert!(t.cells.iter().flatten().any(|c| c.bg == Colour::Rgb([1, 2, 3]) || c.fg == Colour::Rgb([1, 2, 3])), "its colour");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn panel_json_matches_the_panel() {
    let dir = tmpdir("glance-json");
    let p = aseg(&dir, &[0, 2, 17, 41, 53]);
    let o = nitty(&["-p", "--panel-json", "--at", "19,2,2", p.to_str().unwrap()], &[]);
    assert!(o.status.success());
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["sections"][0]["title"], "Geometry");
    assert_eq!(v["sections"][1]["rows"][1], serde_json::json!(["Labels", "4"]));
    assert_eq!(v["readout"], "label 17 · Left-Hippocampus · 1.92 cm³");
    assert_eq!(v["labels"][1], serde_json::json!(["Left-Hippocampus", "1.92 cm³"]));
    assert_eq!(v["volume"], serde_json::Value::Null, "one volume: no volume line");
    assert_eq!(v["histogram"], serde_json::Value::Null, "labels: no histogram");
    assert!(!v["sections"][1].to_string().contains("Window"), "labels in their colours: no window");
    // Shown in grey levels, a label map has its range and window too (W and w change it).
    let o = nitty(&["-p", "--panel-json", "--colormap", "gray", "--window", "0,40", p.to_str().unwrap()], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let rows = &v["sections"][1]["rows"];
    assert_eq!(
        (&rows[1], &rows[2], &rows[3]),
        (&serde_json::json!(["Labels", "4"]), &serde_json::json!(["Range", "0 – 53"]), &serde_json::json!(["Window", "0 – 40 (set by hand)"])),
        "{rows}"
    );
    // A 4D image: the volume line, at the volume asked.
    let mut n = Nifti::new(&[4, 4, 3, 6], 2);
    n.pixdim[4] = 2.5;
    let f = dir.join("bold.nii.gz");
    std::fs::write(&f, common::gz(&n.file(&[1u8; 4 * 4 * 3 * 6]))).unwrap();
    let o = nitty(&["-p", "--panel-json", "--volume", "3", f.to_str().unwrap()], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["volume"], "Volume 3 / 5 · 7.5 s");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn usage_edges() {
    let dir = tmpdir("glance-usage");
    // An option-looking file name with an escape sequence: the error is cleaned.
    let o = nitty(&["-p", "-\x1b]0;pwned\x07"], &[]);
    assert_eq!(o.status.code(), Some(64));
    assert!(!String::from_utf8_lossy(&o.stderr).contains('\x1b'));
    // The viewer is refused on a dumb terminal.
    let p = head(&dir, "head.nii.gz");
    let o = nitty(&["-i", p.to_str().unwrap()], &[("TERM", "dumb")]);
    assert_eq!(o.status.code(), Some(64));
    assert!(String::from_utf8_lossy(&o.stderr).contains("TERM=dumb"));
    // A folder without DICOM images: said so (not "not a regular file").
    let empty = dir.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let o = nitty(&["-p", empty.to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("No DICOM image in the folder"), "{}", String::from_utf8_lossy(&o.stderr));
    // --help into a pipe closed early: no panic.
    let mut c = std::process::Command::new(common::BIN)
        .arg("--help")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(c.stdout.take());
    let o = c.wait_with_output().unwrap();
    assert!(o.status.success() && !String::from_utf8_lossy(&o.stderr).contains("panicked"));
    std::fs::remove_dir_all(&dir).ok();
}

/// The views show the part of the image that holds signal, with a little
/// room, and not the whole field of view: the object is larger. `--no-crop`
/// shows the whole field.
#[test]
fn views_are_cropped_to_the_signal() {
    let dir = tmpdir("glance-crop");
    let p = island(&dir, "island.nii");
    // The bright cells of the image's middle row: where they start and end, of its width.
    let bright = |t: &Term, (x0, y0, w, h): (usize, usize, usize, usize)| {
        let lit: Vec<usize> = (0..w).filter(|&x| brightness(t.pixel(x0 + x, 2 * (y0 + h / 2))) > 3 * 200).collect();
        (*lit.first().expect("a bright cell") as f64 / w as f64, (*lit.last().unwrap() + 1) as f64 / w as f64)
    };
    let look = |options: &[&str]| {
        let mut args = vec!["-p", "--width", "106", "--view", "axial"];
        args.extend_from_slice(options);
        args.push(p.to_str().unwrap());
        let o = nitty(&args, &[]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        play(&stdout(&o), 106)
    };
    // The box of the signal: 26 × 18 mm (voxels 17 to 42 and 21 to 38) of a
    // field of 60 × 60 mm. 104 cells across: four cells a voxel.
    let t = look(&[]);
    let cropped = image_rect(&t, "Axial 20/39");
    assert_eq!((cropped.2, cropped.3), (104, 36), "26 × 18 mm\n{}", t.text());
    let (from, to) = bright(&t, cropped);
    assert!((from - 3.0 / 26.0).abs() < 0.01 && (to - 23.0 / 26.0).abs() < 0.01, "the block from {from} to {to} of the width\n{}", t.text());
    // The top row is 3 mm of room above the block: the faint noise, then the block.
    let down = |row: usize| brightness(t.pixel(cropped.0 + cropped.2 / 2, 2 * cropped.1 + row));
    assert!(down(0) < 30 && down(2 * 36 * 3 / 18 + 1) > 3 * 200, "room, then the block");
    // The whole field: the same block a third of the width.
    let t = look(&["--no-crop"]);
    let whole = image_rect(&t, "Axial 20/39");
    assert_eq!((whole.2, whole.3), (104, 52), "60 × 60 mm\n{}", t.text());
    let (from, to) = bright(&t, whole);
    assert!((from - 20.0 / 60.0).abs() < 0.01 && (to - 40.0 / 60.0).abs() < 0.01, "the block from {from} to {to} of the width");
    // The three views at one scale: 26 × 18, 18 × 18 and 26 × 18 mm.
    let o = nitty(&["-p", "--width", "150", p.to_str().unwrap()], &[]);
    let t = play(&stdout(&o), 150);
    let (c, s, a) = (image_rect(&t, "Coronal"), image_rect(&t, "Sagittal"), image_rect(&t, "Axial"));
    assert!((c.2 as f64 / s.2 as f64 - 26.0 / 18.0).abs() < 0.05 && c.2 == a.2 && c.3 == s.3 && s.3 == a.3, "{c:?} {s:?} {a:?}\n{}", t.text());
    // --at outside the box: the views grow to show the cursor (some room
    // further: 4 voxels), and --slice too.
    let t = look(&["--at", "5,30,20"]);
    let grown = image_rect(&t, "Axial 20/39");
    assert_eq!((grown.2, grown.3), (104, (104.0 * 18.0 / 42.0 / 2.0) as usize), "voxels 1 to 42: 42 × 18 mm\n{}", t.text());
    std::fs::remove_dir_all(&dir).ok();
}

/// `--overlay`: a segmentation on another grid over its anatomy, placed by
/// the world coordinates of both; in its labels' colours, mixed with the
/// image under it.
#[test]
fn a_segmentation_over_its_anatomy() {
    let dir = tmpdir("glance-overlay");
    let p = head(&dir, "head.nii.gz");
    let seg = head_labels(&dir, "seg.nii.gz");
    let look = |options: &[&str]| {
        // 82 columns: 80 cells for the 40 voxels of the axial view, two a voxel.
        let mut args = vec!["-p", "--width", "82", "--view", "axial", "--colormap", "gray", "--labels", "freesurfer"];
        args.extend_from_slice(options);
        args.push(p.to_str().unwrap());
        let o = nitty(&args, &[]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let t = play(&stdout(&o), 82);
        let (x0, y0, w, h) = image_rect(&t, "Axial");
        assert_eq!((w, h), (80, 48), "two cells a voxel across, one down\n{}", t.text());
        (t, x0, y0)
    };
    // The colour of the head's voxel (i, j) in slice 18: neurological, the
    // first column is i = 0, the top row j = 47.
    let voxel = |(t, x0, y0): &(Term, usize, usize), i: usize, j: usize| t.pixel(x0 + 2 * i, 2 * (y0 + 47 - j));
    let plain = look(&[]);
    let whole = look(&["--overlay", seg.to_str().unwrap(), "--overlay-opacity", "1"]);
    let (left, right) = (Colour::Rgb([220, 216, 20]), Colour::Rgb([220, 216, 20]));
    // The hippocampi where the segmentation has them, whole: their colour
    // (the same for both in FreeSurfer's table) over the head's voxels 8 to
    // 15 and 24 to 31 along x, 20 to 27 along y; the image everywhere else.
    for j in 0..48 {
        for i in 0..40 {
            let labelled = ((8..16).contains(&i) || (24..32).contains(&i)) && (20..28).contains(&j);
            let expected = if labelled {
                if i < 16 {
                    left
                } else {
                    right
                }
            } else {
                voxel(&plain, i, j)
            };
            assert_eq!(voxel(&whole, i, j), expected, "voxel {i},{j}\n{}", whole.0.text());
        }
    }
    // At half (the default): half its colour, half the image's grey (100
    // in the head, 400 in the bright block: white).
    let half = look(&["--overlay", seg.to_str().unwrap()]);
    let Colour::Rgb(under) = voxel(&plain, 10, 24) else { panic!() };
    let mixed = [220u8, 216, 20].iter().zip(under).map(|(c, u)| (*c as u32 + u as u32).div_ceil(2) as u8).collect::<Vec<_>>();
    assert_eq!(voxel(&half, 10, 24), Colour::Rgb([mixed[0], mixed[1], mixed[2]]), "over {under:?}");
    assert_eq!(voxel(&half, 2, 24), voxel(&plain, 2, 24));
    // Another slice of the head, above the labels (z from 14 to 21): none.
    let above = look(&["--overlay", seg.to_str().unwrap(), "--slice", "25"]);
    assert!(!above.0.cells.iter().flatten().any(|c| c.bg == left || c.fg == left), "{}", above.0.text());
    // Octants: a cell on the border of a label shows the label's colour and
    // the image's, never a blend of the two.
    let o = nitty(
        &[
            "-p",
            "--width",
            "52",
            "--view",
            "axial",
            "--colormap",
            "gray",
            "--labels",
            "freesurfer",
            "--protocol",
            "octants",
            "--overlay-opacity",
            "1",
        ]
        .iter()
        .copied()
        .chain(["--overlay", seg.to_str().unwrap(), p.to_str().unwrap()])
        .collect::<Vec<_>>(),
        &[],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let t = play(&stdout(&o), 52);
    let cells: Vec<_> = t.cells.iter().flatten().filter(|c| c.fg == left || c.bg == left).collect();
    assert!(cells.len() > 20, "{} cells of the label\n{}", cells.len(), t.text());
    let greys = |c: Colour| matches!(c, Colour::Rgb([r, g, b]) if r == g && g == b);
    assert!(cells.iter().all(|c| (c.fg == left || greys(c.fg) || c.ch == ' ') && (c.bg == left || greys(c.bg))), "a blend of a label and the image");
    assert!(cells.iter().any(|c| c.ch != ' ' && (greys(c.fg) || greys(c.bg))), "no cell across the border of a label");
    // An overlay that cannot be read or placed: said, exit 2.
    let missing = nitty(&["-p", "--overlay", dir.join("none.nii").to_str().unwrap(), p.to_str().unwrap()], &[]);
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("Overlay none.nii: "), "{}", String::from_utf8_lossy(&missing.stderr));
    let mut n = Nifti::new(&[4, 4, 4], 2);
    n.sform_code = 0;
    let plain_file = dir.join("plain.nii");
    std::fs::write(&plain_file, n.file(&[1u8; 64])).unwrap();
    let o = nitty(&["-p", "--overlay", plain_file.to_str().unwrap(), p.to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("The overlay has no orientation"), "{}", String::from_utf8_lossy(&o.stderr));
    let o = nitty(&["-p", "--overlay", seg.to_str().unwrap(), plain_file.to_str().unwrap()], &[]);
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("the overlay cannot be placed over it"), "{}", String::from_utf8_lossy(&o.stderr));
    std::fs::remove_dir_all(&dir).ok();
}

/// Octants: the same cells as half blocks, 2 × 4 pixels in each instead of
/// 1 × 2, of which a cell shows two colours.
#[test]
fn octants_draw_four_times_the_pixels() {
    let dir = tmpdir("glance-octants");
    let p = head(&dir, "head.nii.gz");
    let look = |protocol: &str, env: &[(&str, &str)]| {
        let o = nitty(&["-p", "--width", "100", "--view", "axial", "--colormap", "gray", "--protocol", protocol, p.to_str().unwrap()], env);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        play(&stdout(&o), 100)
    };
    let blocks = look("blocks", &[]);
    let t = look("octants", &[]);
    let (x0, y0, w, h) = image_rect(&t, "Axial 18/35");
    assert_eq!(image_rect(&blocks, "Axial 18/35"), (x0, y0, w, h), "the same cells");
    // Every cell of the image holds an octant (or a block Unicode had
    // before them), some of them octants proper; none is a half block's
    // lower half only because the two encoders agree.
    let cells: Vec<(usize, usize)> = (y0..y0 + h).flat_map(|y| (x0..x0 + w).map(move |x| (x, y))).collect();
    assert!(cells.iter().all(|&(x, y)| nitty::blocks::OCTANTS.contains(&t.cell(x, y).ch)), "{}", t.text());
    let proper = cells.iter().filter(|&&(x, y)| ('\u{1CD00}'..='\u{1CDE5}').contains(&t.cell(x, y).ch)).count();
    assert!(proper > 10, "{proper} octants in\n{}", t.text());
    // The two colours of a cell keep its mean: over a cell, the octants
    // are as bright as the half blocks (which show the mean of each half).
    let mut worst = 0.0f64;
    for &(x, y) in &cells {
        let fine: u32 = (0..8).map(|k| brightness(t.octant_pixel(2 * x + k % 2, 4 * y + k / 2).unwrap())).sum();
        let coarse = brightness(blocks.pixel(x, 2 * y)) + brightness(blocks.pixel(x, 2 * y + 1));
        worst = worst.max((fine as f64 / 8.0 - coarse as f64 / 2.0).abs());
    }
    assert!(worst < 3.0 * 255.0 * 0.12, "a cell {worst} away from its half blocks");
    // Finer than half blocks, which cannot tell the left of a cell from its
    // right: along the sides of the bright block, cells show both.
    let sides = |&&(x, y): &&(usize, usize)| {
        let c = t.cell(x, y);
        let pattern = nitty::blocks::OCTANTS.iter().position(|&o| o == c.ch).unwrap();
        ((pattern & 0x55) << 1) != (pattern & 0xaa) && brightness(c.fg).abs_diff(brightness(c.bg)) > 3 * 40
    };
    let sharp = cells.iter().filter(sides).count();
    assert!(sharp > 2 * h / 3, "{sharp} cells across the sides of the bright block\n{}", t.text());
    // Where the terminal is known to draw them (VTE 0.84), octants are the
    // default; not in an older VTE, nor in tmux.
    let default = |env: &[(&str, &str)]| {
        let o = nitty(&["-p", "--width", "100", "--view", "axial", "--colormap", "gray", p.to_str().unwrap()], env);
        stdout(&o).chars().any(|c| ('\u{1CD00}'..='\u{1CDE5}').contains(&c))
    };
    assert!(default(&[("VTE_VERSION", "8400")]));
    assert!(!default(&[("VTE_VERSION", "7600")]) && !default(&[]));
    assert!(!default(&[("VTE_VERSION", "8400"), ("TMUX", "/tmp/tmux-1000/default,1,0"), ("TERM", "tmux-256color")]));
    assert!(default(&[("NITTY_PROTOCOL", "octants")]));
    std::fs::remove_dir_all(&dir).ok();
}

/// A segmentation in octants: a cell on the border of two labels shows
/// both colours, and no colour that is not a label's.
#[test]
fn octants_never_blend_labels() {
    let dir = tmpdir("glance-octants-aseg");
    let p = aseg(&dir, &[0, 2, 17, 41, 53]);
    // 42 cells for 5 labels of 8 voxels: their borders fall inside cells.
    let o = nitty(&["-p", "--width", "44", "--view", "axial", "--protocol", "octants", p.to_str().unwrap()], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let t = play(&stdout(&o), 44);
    let (x0, y0, w, h) = image_rect(&t, "Axial");
    // Unknown (black), cerebral white matter left and right, the hippocampi.
    let labels = [[0, 0, 0], [245, 245, 245], [220, 216, 20], [0, 225, 0]].map(Colour::Rgb);
    let mut both = 0;
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let c = t.cell(x, y);
            assert!(labels.contains(&c.bg), "{:?} at {x},{y} is no label's colour\n{}", c.bg, t.text());
            if c.ch != ' ' {
                assert!(labels.contains(&c.fg) && c.fg != c.bg, "{:?} at {x},{y}", c.fg);
                both += 1;
            }
        }
    }
    assert!(both > 0, "no cell across two labels: choose another width\n{}", t.text());
    // Three labels in every cell (diagonal stripes one voxel wide, a pixel
    // per voxel): a cell shows two of them, and still no other colour.
    let n = Nifti::new(&[24, 24, 4], 4);
    let stripes: Vec<u8> = (0..24 * 24 * 4).flat_map(|v| [2i16, 17, 41][(v % 24 + v / 24 % 24) % 3].to_le_bytes()).collect();
    let f = dir.join("stripes.nii");
    std::fs::write(&f, n.file(&stripes)).unwrap();
    let o = nitty(&["-p", "--width", "14", "--view", "axial", "--colormap", "labels", "--protocol", "octants", f.to_str().unwrap()], &[]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let t = play(&stdout(&o), 14);
    let (x0, y0, w, h) = image_rect(&t, "Axial");
    assert_eq!((w, h), (12, 6), "a pixel per voxel\n{}", t.text());
    let mut colours = std::collections::BTreeSet::new();
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            let c = t.cell(x, y);
            assert!(c.ch != ' ', "one colour at {x},{y}\n{}", t.text());
            colours.extend([format!("{:?}", c.fg), format!("{:?}", c.bg)]);
        }
    }
    assert_eq!(colours.len(), 3, "the three labels' colours and no blend: {colours:?}");
    std::fs::remove_dir_all(&dir).ok();
}

/// The warnings the GNOME viewer shows above its panel (here: no orientation,
/// and NaN voxels) come before the sections of --info, cut to the width, and
/// in --panel-json.
#[test]
fn warnings_before_the_panel() {
    let dir = tmpdir("glance-warnings");
    let mut n = Nifti::new(&[6, 5, 4], 16);
    n.sform_code = 0;
    n.qform_code = 0;
    let mut data: Vec<u8> = (0..120).flat_map(|i| (i as f32).to_le_bytes()).collect();
    data[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
    let f = dir.join("plain.nii");
    std::fs::write(&f, n.file(&data)).unwrap();
    let o = nitty(&["-p", "--info", "--width", "40", f.to_str().unwrap()], &[("TERM", "dumb")]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = stdout(&o);
    let warning = out.find("No valid qform/sform:").expect("the orientation warning");
    assert!(out.contains("1 NaN/Inf voxels (shown black)."), "{out}");
    assert!(warning < out.find("Geometry").unwrap(), "before the panel: {out}");
    assert!(out.lines().all(|l| l.chars().count() <= 40), "cut to the width: {out}");
    let o = nitty(&["-p", "--panel-json", f.to_str().unwrap()], &[]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(
        v["warnings"],
        serde_json::json!(["No valid qform/sform: anatomical orientation is unknown, showing stored voxel axes.", "1 NaN/Inf voxels (shown black)."])
    );
}
