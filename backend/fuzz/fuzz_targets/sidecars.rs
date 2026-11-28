//! What a BIDS dataset keeps beside an image: any JSON sidecar and any
//! label table, beside it and inherited from a folder above, read as a
//! preview reads them. Must never crash, hang or exhaust memory; and the
//! histogram of any values.
//!
//!   cargo +nightly fuzz run sidecars -- -max_total_time=600

#![no_main]

use gnome_nifti_preview::bids;
use gnome_nifti_preview::volume::Histogram;
use libfuzzer_sys::fuzz_target;

struct Cleanup(std::path::PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fuzz_target!(|data: &[u8]| {
    // The input in three: a sidecar, a label table, and a name's entities
    // (the sidecar is parsed and read through `bids::read`, below).
    let third = data.len() / 3;
    let (json, rest) = data.split_at(third);
    let (tsv, name) = rest.split_at(third);
    let _ = bids::labels(&String::from_utf8_lossy(tsv));
    let values: Vec<f32> = data.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    if let Some(h) = Histogram::of(&values) {
        assert_eq!(h.counts.iter().sum::<u64>(), values.iter().filter(|x| x.is_finite()).count() as u64);
    }
    // In a dataset on disk: the files beside the image and at its root.
    let dir = std::env::temp_dir().join(format!("np-fuzz-bids-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let _cleanup = Cleanup(dir.clone());
    let sub = dir.join("sub-01").join("anat");
    if std::fs::create_dir_all(&sub).is_err() {
        return;
    }
    let entity: String = String::from_utf8_lossy(name).chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(12).collect();
    let stem = format!("sub-01_{entity}_dseg");
    let _ = std::fs::write(dir.join("dataset_description.json"), b"{}");
    let _ = std::fs::write(dir.join("dseg.json"), json);
    let _ = std::fs::write(dir.join("dseg.tsv"), tsv);
    let _ = std::fs::write(sub.join(format!("{stem}.json")), json);
    let _ = std::fs::write(sub.join(format!("{stem}.tsv")), tsv);
    let image = sub.join(format!("{stem}.nii.gz"));
    let _ = bids::read(&image);
});
