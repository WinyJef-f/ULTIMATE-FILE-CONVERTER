//! Malicious and malformed inputs (SECURITY.md), built in memory.
//! Every case must fail with a typed error (or succeed safely), never panic,
//! never write outside the output directory and never leave partial files.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use ufc_core::config::Limits;
use ufc_core::engines::{EngineSearch, Engines};
use ufc_core::{CancelToken, Config, Converter, ErrorKind, JobResult, JobSpec, JobState, Registry};

fn converter(config: Config) -> Converter {
    let engines = Engines::discover(&EngineSearch::standard(None, true));
    Converter::new(Arc::new(Registry::new()), config, Arc::new(engines))
}

fn run(conv: &Converter, input: &Path, to: &str, out: &Path) -> JobResult {
    run_spec(
        conv,
        JobSpec {
            input: input.into(),
            target: to.into(),
            output_dir: Some(out.into()),
            ..Default::default()
        },
    )
}

fn run_spec(conv: &Converter, spec: JobSpec) -> JobResult {
    conv.run_job(1, &spec, &CancelToken::new(), &|_| {})
}

fn kind(r: &JobResult) -> Option<ErrorKind> {
    r.error.as_ref().map(|e| e.kind)
}

/// Output directory must hold nothing but completed outputs.
fn assert_clean(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd {
            let n = e.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !n.starts_with(".ufc-partial"),
                "partial file left behind: {n}"
            );
        }
    }
}

fn write(dir: &Path, name: &str, data: &[u8]) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, data).unwrap();
    p
}

fn zip_with(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (n, d) in entries {
            z.start_file(*n, o).unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap();
    }
    buf.into_inner()
}

#[test]
fn zip_slip_is_rejected() {
    let t = tempfile::tempdir().unwrap();
    for evil in [
        "../evil.txt",
        "/abs/evil.txt",
        "a/../../evil.txt",
        "C:\\evil.txt",
    ] {
        let input = write(
            t.path(),
            "slip.zip",
            &zip_with(&[("ok.txt", b"ok"), (evil, b"pwned")]),
        );
        let out = t.path().join("out");
        let r = run(&converter(Config::default()), &input, "tar", &out);
        assert_eq!(r.state, JobState::Failed, "{evil}");
        assert_eq!(kind(&r), Some(ErrorKind::InvalidInput), "{evil}");
        assert!(!t.path().join("evil.txt").exists());
        assert_clean(&out);
    }
}

#[test]
fn zip_bomb_hits_expansion_limit() {
    let t = tempfile::tempdir().unwrap();
    let zeros = vec![0u8; 64 * 1024 * 1024];
    let input = write(t.path(), "bomb.zip", &zip_with(&[("zeros.bin", &zeros)]));
    let cfg = Config {
        limits: Limits {
            max_archive_expanded_bytes: 8 * 1024 * 1024,
            ..Limits::default()
        },
        ..Config::default()
    };
    let out = t.path().join("out");
    let r = run(&converter(cfg), &input, "7z", &out);
    assert_eq!(
        kind(&r),
        Some(ErrorKind::ResourceExhaustion),
        "{:?}",
        r.error
    );
    assert_clean(&out);
}

#[test]
fn compression_ratio_limit_applies_to_streams() {
    let t = tempfile::tempdir().unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    let block = vec![0u8; 1 << 20];
    for _ in 0..512 {
        gz.write_all(&block).unwrap();
    }
    let input = write(t.path(), "bomb.gz", &gz.finish().unwrap());
    let cfg = Config {
        limits: Limits {
            max_compression_ratio: 100,
            ..Limits::default()
        },
        ..Config::default()
    };
    let out = t.path().join("out");
    let r = run(&converter(cfg), &input, "xz", &out);
    assert_eq!(
        kind(&r),
        Some(ErrorKind::ResourceExhaustion),
        "{:?}",
        r.error
    );
    assert_clean(&out);
}

#[test]
fn too_many_entries_is_rejected() {
    let t = tempfile::tempdir().unwrap();
    let names: Vec<String> = (0..50).map(|i| format!("f{i}.txt")).collect();
    let entries: Vec<(&str, &[u8])> = names
        .iter()
        .map(|n| (n.as_str(), b"x".as_slice()))
        .collect();
    let input = write(t.path(), "many.zip", &zip_with(&entries));
    let cfg = Config {
        limits: Limits {
            max_archive_entries: 10,
            ..Limits::default()
        },
        ..Config::default()
    };
    let r = run(&converter(cfg), &input, "tar", &t.path().join("out"));
    assert_eq!(
        kind(&r),
        Some(ErrorKind::ResourceExhaustion),
        "{:?}",
        r.error
    );
}

#[cfg(unix)]
#[test]
fn tar_symlinks_and_devices_are_not_followed() {
    let t = tempfile::tempdir().unwrap();
    let mut b = tar::Builder::new(Vec::new());
    let mut h = tar::Header::new_gnu();
    h.set_entry_type(tar::EntryType::Symlink);
    h.set_size(0);
    h.set_mode(0o777);
    b.append_link(&mut h, "link", "/etc/passwd").unwrap();
    let mut h = tar::Header::new_gnu();
    h.set_size(5);
    h.set_mode(0o644);
    b.append_data(&mut h, "real.txt", &b"hello"[..]).unwrap();
    let input = write(t.path(), "links.tar", &b.into_inner().unwrap());
    let out = t.path().join("out");
    let r = run(&converter(Config::default()), &input, "zip", &out);
    assert_eq!(r.state, JobState::Completed, "{:?}", r.error);
    assert!(
        r.warnings.iter().any(|w| w.contains("symbolic link")),
        "{:?}",
        r.warnings
    );
    let mut z = zip::ZipArchive::new(std::fs::File::open(r.output.unwrap()).unwrap()).unwrap();
    assert_eq!(z.len(), 1);
    assert_eq!(z.by_index(0).unwrap().name().unwrap(), "real.txt");
}

fn png_header(w: u32, h: u32) -> Vec<u8> {
    let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = b"IHDR".to_vec();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    v.extend_from_slice(&13u32.to_be_bytes());
    v.extend_from_slice(&ihdr);
    v.extend_from_slice(&crc32fast::hash(&ihdr).to_be_bytes());
    // One tiny IDAT and IEND so the header parses as a complete file.
    for chunk in [
        b"IDAT\x78\x9c\x03\x00\x00\x00\x00\x01".as_slice(),
        b"IEND".as_slice(),
    ] {
        v.extend_from_slice(&((chunk.len() - 4) as u32).to_be_bytes());
        v.extend_from_slice(chunk);
        v.extend_from_slice(&crc32fast::hash(chunk).to_be_bytes());
    }
    v
}

#[test]
fn decompression_bomb_image_is_rejected_before_allocation() {
    let t = tempfile::tempdir().unwrap();
    let input = write(t.path(), "huge.png", &png_header(100_000, 100_000));
    let out = t.path().join("out");
    let r = run(&converter(Config::default()), &input, "jpeg", &out);
    assert_eq!(
        kind(&r),
        Some(ErrorKind::ResourceExhaustion),
        "{:?}",
        r.error
    );
    assert_clean(&out);
}

#[test]
fn truncated_and_garbage_inputs_fail_cleanly() {
    let t = tempfile::tempdir().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/files");
    let conv = converter(Config::default());
    let cases = [
        ("png.png", "jpeg"),
        ("jpeg.jpg", "png"),
        ("gif.gif", "png"),
        ("webp.webp", "png"),
        ("flac.flac", "wav"),
        ("mp3.mp3", "wav"),
        ("wav.wav", "flac"),
        ("pdf.pdf", "png"),
        ("zip.zip", "tar"),
        ("7z.7z", "zip"),
        ("tgz.tar.gz", "zip"),
        ("xlsx.xlsx", "csv"),
        ("woff2.woff2", "ttf"),
        ("json.json", "yaml"),
        ("xml.xml", "json"),
    ];
    for (name, to) in cases {
        let data = std::fs::read(fixtures.join(name)).unwrap();
        for (label, bytes) in [
            ("half", data[..data.len() / 2].to_vec()),
            ("header-only", data[..data.len().min(24)].to_vec()),
        ] {
            let input = write(t.path(), name, &bytes);
            let out = t.path().join(format!("out-{label}"));
            let r = run(&conv, &input, to, &out);
            assert_clean(&out);
            if r.state == JobState::Completed {
                // Some decoders legitimately recover a prefix (e.g. audio, PNG rows);
                // the result must still have passed validation.
                continue;
            }
            let k = kind(&r).unwrap();
            assert!(
                matches!(
                    k,
                    ErrorKind::InvalidInput | ErrorKind::ValidationFailure | ErrorKind::Unsupported
                ),
                "{name} ({label}) -> {to}: unexpected {k:?}: {:?}",
                r.error
            );
        }
    }
}

#[test]
fn xml_entities_are_not_expanded() {
    let t = tempfile::tempdir().unwrap();
    let lol = r#"<?xml version="1.0"?>
<!DOCTYPE lolz [<!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;">
<!ENTITY lol3 "&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;&lol2;">]>
<lolz>&lol3;</lolz>"#;
    let xxe =
        r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY e SYSTEM "file:///etc/passwd">]><x>&e;</x>"#;
    for (n, d) in [("lol.xml", lol), ("xxe.xml", xxe)] {
        let input = write(t.path(), n, d.as_bytes());
        let r = run(
            &converter(Config::default()),
            &input,
            "json",
            &t.path().join("out"),
        );
        assert_eq!(
            kind(&r),
            Some(ErrorKind::InvalidInput),
            "{n}: {:?}",
            r.error
        );
    }
}

#[test]
fn svg_external_references_are_not_loaded() {
    let t = tempfile::tempdir().unwrap();
    // A local PNG next to the SVG: if it were loaded the output would be red.
    let red = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]));
    red.save(t.path().join("secret.png")).unwrap();
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="8" height="8">
<image width="8" height="8" xlink:href="{}"/><image width="8" height="8" href="secret.png"/></svg>"#,
        t.path().join("secret.png").display()
    );
    let input = write(t.path(), "ext.svg", svg.as_bytes());
    let r = run(
        &converter(Config::default()),
        &input,
        "png",
        &t.path().join("out"),
    );
    assert_eq!(r.state, JobState::Completed, "{:?}", r.error);
    let img = image::open(r.output.unwrap()).unwrap().to_rgba8();
    assert!(
        img.pixels().all(|p| p[0] != 255 || p[3] == 0),
        "external image was embedded"
    );
}

#[test]
fn pandoc_does_not_read_local_files() {
    let t = tempfile::tempdir().unwrap();
    let secret = write(t.path(), "secret.txt", b"TOP-SECRET-CONTENT");
    let md = format!(
        "# x\n\n```{{include={}}}\n```\n\n![img]({})\n",
        secret.display(),
        secret.display()
    );
    let input = write(t.path(), "doc.md", md.as_bytes());
    let conv = converter(Config::default());
    if !conv
        .engines
        .available(ufc_core::engines::EngineKind::Pandoc)
    {
        eprintln!("pandoc not installed; skipped");
        return;
    }
    let r = run_spec(
        &conv,
        JobSpec {
            input,
            target: "rst".into(),
            route: Some("md-to-rst".into()),
            output_dir: Some(t.path().join("out")),
            ..Default::default()
        },
    );
    if let Some(out) = r.output {
        assert!(!std::fs::read_to_string(out).unwrap().contains("TOP-SECRET"));
    }
}

#[test]
fn output_never_replaces_input_and_collisions_rename() {
    let t = tempfile::tempdir().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/files");
    let input = t.path().join("a.png");
    std::fs::copy(fixtures.join("png.png"), &input).unwrap();
    std::fs::write(t.path().join("a.jpg"), b"existing").unwrap();
    let conv = converter(Config::default());
    let r = run(&conv, &input, "jpeg", t.path());
    assert_eq!(r.state, JobState::Completed, "{:?}", r.error);
    assert_eq!(
        r.output.as_deref(),
        Some(t.path().join("a (1).jpg").as_path())
    );
    assert_eq!(std::fs::read(t.path().join("a.jpg")).unwrap(), b"existing");
    // Same-format target into the same directory is refused rather than overwriting.
    let r = run_spec(
        &conv,
        JobSpec {
            input: input.clone(),
            target: "png".into(),
            output_dir: Some(t.path().into()),
            collision: Some(ufc_core::config::Collision::Overwrite),
            ..Default::default()
        },
    );
    assert_eq!(r.state, JobState::Failed);
    assert!(input.exists());
}

#[test]
fn cancellation_leaves_no_partial_output() {
    let t = tempfile::tempdir().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/files");
    let conv = converter(Config::default());
    let cancel = CancelToken::new();
    cancel.cancel();
    let out = t.path().join("out");
    let r = conv.run_job(
        1,
        &JobSpec {
            input: fixtures.join("wav.wav"),
            target: "flac".into(),
            output_dir: Some(out.clone()),
            ..Default::default()
        },
        &cancel,
        &|_| {},
    );
    assert_eq!(r.state, JobState::Cancelled);
    assert_eq!(kind(&r), Some(ErrorKind::Cancelled));
    assert_clean(&out);
    assert!(
        std::fs::read_dir(&out)
            .map(|d| d.count() == 0)
            .unwrap_or(true)
    );
}

// ------------------------------------------------------------ policy

#[test]
fn experimental_policy_matrix() {
    let t = tempfile::tempdir().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/files");
    let txt = fixtures.join("txt.txt");
    let job = |experimental: bool, route: Option<&str>| JobSpec {
        input: txt.clone(),
        target: "png".into(),
        experimental,
        route: route.map(Into::into),
        output_dir: Some(t.path().join("out")),
        ..Default::default()
    };
    // Master off (default): standard planning finds no txt->png route, explicit requests are disabled.
    // The only txt->png route is experimental, so the answer is "disabled" (with
    // a hint to enable experimental routes) rather than "unsupported".
    let off = converter(Config::default());
    assert_eq!(
        kind(&run_spec(&off, job(false, None))),
        Some(ErrorKind::Disabled)
    );
    assert_eq!(
        kind(&run_spec(&off, job(true, None))),
        Some(ErrorKind::Disabled)
    );
    assert_eq!(
        kind(&run_spec(&off, job(false, Some("exp-txt-to-png")))),
        Some(ErrorKind::Disabled)
    );

    // Master on, but the job does not ask for experimental routes.
    let on = converter(Config {
        experimental_enabled: true,
        ..Config::default()
    });
    assert_eq!(
        kind(&run_spec(&on, job(false, None))),
        Some(ErrorKind::Disabled)
    );
    assert_eq!(run_spec(&on, job(true, None)).state, JobState::Completed);

    // Master on, route switched off individually.
    let mut cfg = Config {
        experimental_enabled: true,
        ..Config::default()
    };
    cfg.set_route_enabled("exp-txt-to-png", false);
    let r = run_spec(&converter(cfg), job(true, None));
    assert_eq!(kind(&r), Some(ErrorKind::Disabled), "{:?}", r.error);

    // Standard routes can be switched off too; the planner may not route around them silently via a chain that uses it.
    let mut cfg = Config::default();
    cfg.set_route_enabled("png-to-jpeg", false);
    let r = run_spec(
        &converter(cfg),
        JobSpec {
            input: fixtures.join("png.png"),
            target: "jpeg".into(),
            route: Some("png-to-jpeg".into()),
            output_dir: Some(t.path().join("out2")),
            ..Default::default()
        },
    );
    assert_eq!(kind(&r), Some(ErrorKind::Disabled));
}

#[test]
fn unknown_input_needs_experimental_mode() {
    let t = tempfile::tempdir().unwrap();
    let input = write(
        t.path(),
        "blob.dat",
        &[0x00, 0xFF, 0x13, 0x37, 0x42, 0x00, 0x99, 0x01],
    );
    let r = run(
        &converter(Config {
            experimental_enabled: true,
            ..Config::default()
        }),
        &input,
        "png",
        &t.path().join("o"),
    );
    assert_eq!(kind(&r), Some(ErrorKind::InvalidInput), "{:?}", r.error);
    let r = run_spec(
        &converter(Config {
            experimental_enabled: true,
            ..Config::default()
        }),
        JobSpec {
            input,
            target: "png".into(),
            experimental: true,
            output_dir: Some(t.path().join("o")),
            ..Default::default()
        },
    );
    assert_eq!(r.state, JobState::Completed, "{:?}", r.error);
}

#[test]
fn tampered_byte_container_is_rejected() {
    let t = tempfile::tempdir().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/files");
    let mut txt = std::fs::read_to_string(fixtures.join("txt-packed.txt")).unwrap();
    // Flip one base64 character in the body.
    let pos = txt.rfind("\n\n").unwrap() + 5;
    let c = txt.as_bytes()[pos];
    txt.replace_range(pos..pos + 1, if c == b'A' { "B" } else { "A" });
    let input = write(t.path(), "packed.txt", txt.as_bytes());
    let out = t.path().join("o");
    let r = run_spec(
        &converter(Config {
            experimental_enabled: true,
            ..Config::default()
        }),
        JobSpec {
            input,
            target: "bin".into(),
            route: Some("exp-txt-to-bytes".into()),
            output_dir: Some(out.clone()),
            ..Default::default()
        },
    );
    assert_eq!(kind(&r), Some(ErrorKind::InvalidInput), "{:?}", r.error);
    assert_clean(&out);
}
