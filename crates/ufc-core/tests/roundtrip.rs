//! Lossless and reversible routes must round-trip exactly (ENGINE.md).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use ufc_core::engines::{EngineSearch, Engines};
use ufc_core::{CancelToken, Config, Converter, JobSpec, JobState, Registry};

fn conv() -> Converter {
    let cfg = Config {
        experimental_enabled: true,
        ..Config::default()
    };
    Converter::new(
        Arc::new(Registry::new()),
        cfg,
        Arc::new(Engines::discover(&EngineSearch::standard(None, true))),
    )
}

fn fixture(n: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/files")
        .join(n)
}

fn go(c: &Converter, input: &Path, to: &str, route: Option<&str>, out: &Path) -> PathBuf {
    let spec = JobSpec {
        input: input.into(),
        target: to.into(),
        route: route.map(Into::into),
        experimental: route.is_some_and(|r| r.starts_with("exp-")),
        output_dir: Some(out.into()),
        ..Default::default()
    };
    let r = c.run_job(0, &spec, &CancelToken::new(), &|_| {});
    assert_eq!(
        r.state,
        JobState::Completed,
        "{} -> {to}: {:?}",
        input.display(),
        r.error
    );
    r.output.unwrap()
}

#[test]
fn image_lossless_round_trips_preserve_pixels() {
    let c = conv();
    let t = tempfile::tempdir().unwrap();
    let orig = image::open(fixture("png.png")).unwrap().to_rgba8();
    for fmt in ["webp", "tiff", "bmp", "qoi", "tga", "png"] {
        let dir = t.path().join(fmt);
        let mid = if fmt == "png" {
            fixture("png.png")
        } else {
            go(&c, &fixture("png.png"), fmt, None, &dir)
        };
        let back = if fmt == "png" {
            mid
        } else {
            go(&c, &mid, "png", None, &dir.join("back"))
        };
        assert_eq!(
            image::open(back).unwrap().to_rgba8(),
            orig,
            "png -> {fmt} -> png"
        );
    }
}

#[test]
fn audio_lossless_round_trip_preserves_samples() {
    let c = conv();
    let t = tempfile::tempdir().unwrap();
    let flac = go(
        &c,
        &fixture("wav.wav"),
        "flac",
        Some("wav-to-flac"),
        t.path(),
    );
    let wav = go(&c, &flac, "wav", Some("flac-to-wav"), &t.path().join("b"));
    let samples = |p: &Path| {
        hound::WavReader::open(p)
            .unwrap()
            .into_samples::<i32>()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
    };
    assert_eq!(samples(&wav), samples(&fixture("wav.wav")));
}

#[test]
fn data_round_trips_preserve_values() {
    let c = conv();
    let t = tempfile::tempdir().unwrap();
    let orig: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture("json.json")).unwrap()).unwrap();
    for fmt in ["yaml", "toml"] {
        let mid = go(&c, &fixture("json.json"), fmt, None, &t.path().join(fmt));
        let back = go(&c, &mid, "json", None, &t.path().join(fmt).join("b"));
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(back).unwrap()).unwrap();
        assert_eq!(v, orig, "json -> {fmt} -> json");
    }
}

#[test]
fn archive_round_trip_preserves_tree() {
    let c = conv();
    let t = tempfile::tempdir().unwrap();
    let read = |p: &Path| {
        let mut z = zip::ZipArchive::new(std::fs::File::open(p).unwrap()).unwrap();
        let mut m = std::collections::BTreeMap::new();
        for i in 0..z.len() {
            let mut e = z.by_index(i).unwrap();
            let mut b = Vec::new();
            std::io::Read::read_to_end(&mut e, &mut b).unwrap();
            m.insert(e.name().unwrap().trim_end_matches('/').to_string(), b);
        }
        m
    };
    for fmt in ["7z", "tar", "tgz", "tbz2", "txz", "tzst"] {
        let mid = go(&c, &fixture("zip.zip"), fmt, None, &t.path().join(fmt));
        let back = go(&c, &mid, "zip", None, &t.path().join(fmt).join("b"));
        assert_eq!(
            read(&back),
            read(&fixture("zip.zip")),
            "zip -> {fmt} -> zip"
        );
    }
}

#[test]
fn byte_representations_are_reversible() {
    let c = conv();
    let t = tempfile::tempdir().unwrap();
    let orig = std::fs::read(fixture("bin.bin")).unwrap();
    for (to, back) in [
        ("png", "exp-png-to-bytes"),
        ("wav", "exp-wav-to-bytes"),
        ("txt", "exp-txt-to-bytes"),
    ] {
        let fwd = format!("exp-bytes-to-{to}");
        let mid = go(&c, &fixture("bin.bin"), to, Some(&fwd), &t.path().join(to));
        let out = go(&c, &mid, "bin", Some(back), &t.path().join(to).join("b"));
        assert_eq!(std::fs::read(out).unwrap(), orig, "{fwd} / {back}");
    }
}

#[test]
fn font_containers_round_trip_tables() {
    let c = conv();
    let t = tempfile::tempdir().unwrap();
    let orig = std::fs::read(fixture("ttf.ttf")).unwrap();
    for fmt in ["woff", "woff2"] {
        let mid = go(&c, &fixture("ttf.ttf"), fmt, None, &t.path().join(fmt));
        let back = go(&c, &mid, "ttf", None, &t.path().join(fmt).join("b"));
        let a = ttf_parser::Face::parse(&orig, 0).unwrap();
        let bb = std::fs::read(back).unwrap();
        let b = ttf_parser::Face::parse(&bb, 0).unwrap();
        assert_eq!(a.number_of_glyphs(), b.number_of_glyphs());
        assert_eq!(a.tables().glyf.is_some(), b.tables().glyf.is_some());
    }
}
