//! Route test-suite: converts a fixture through every registered route with
//! the real engine, then checks the job completed, its route-specific
//! validation passed (the converter runs it before committing), the output
//! is non-empty and the input is unchanged.
//!
//! Routes whose engine is not installed are reported as skipped. Set
//! `UFC_REQUIRE_ENGINES=1` (every engine) or a list such as
//! `UFC_REQUIRE_ENGINES=ffmpeg,pandoc` (release CI) to make those skips failures.
//! Set `UFC_ROUTE_REPORT=<path>` to write a JSON report of every result.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use ufc_core::engines::{EngineSearch, Engines};
use ufc_core::route::RouteClass;
use ufc_core::{CancelToken, Config, Converter, JobSpec, JobState, Registry};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/files")
}

/// Fixture files are named `<fixture-id>.<ext>`.
fn fixture_index() -> BTreeMap<String, PathBuf> {
    let mut m = BTreeMap::new();
    for e in std::fs::read_dir(fixtures_dir())
        .expect("fixtures/files missing; run tools/make-fixtures.sh")
    {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let id = name.split('.').next().unwrap().to_string();
        m.insert(id, p);
    }
    m
}

fn hash(p: &Path) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    Sha256::digest(std::fs::read(p).unwrap()).to_vec()
}

#[derive(Debug, serde::Serialize)]
struct Outcome {
    route: String,
    engine: String,
    status: &'static str,
    detail: String,
    output_bytes: u64,
    duration_ms: u64,
}

#[test]
fn every_route_converts_its_fixture() {
    let registry = Arc::new(Registry::new());
    let config = Config {
        experimental_enabled: true,
        ..Config::default()
    };
    let engines = Arc::new(Engines::discover(&EngineSearch::standard(
        std::env::var_os("UFC_ENGINE_DIR").map(Into::into),
        true,
    )));
    let conv = Converter::new(registry.clone(), config, engines.clone());
    let fixtures = fixture_index();
    let out_root = tempfile::tempdir().unwrap();
    let filter = std::env::var("UFC_ROUTE_FILTER").ok();

    let routes: Vec<_> = registry
        .routes()
        .iter()
        .filter(|r| filter.as_deref().is_none_or(|f| r.id.contains(f)))
        .collect();
    let next = Mutex::new(0usize);
    let results = Mutex::new(Vec::<Outcome>::new());
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(2, 8);

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let i = {
                        let mut n = next.lock().unwrap();
                        *n += 1;
                        *n - 1
                    };
                    let Some(r) = routes.get(i) else { break };
                    let fid = r.fixtures.first().copied().unwrap_or(r.from);
                    let engine = format!("{:?}", r.engine);
                    let mut o = Outcome {
                        route: r.id.clone(),
                        engine,
                        status: "failed",
                        detail: String::new(),
                        output_bytes: 0,
                        duration_ms: 0,
                    };
                    let Some(input) = fixtures.get(fid) else {
                        o.detail = format!("no fixture '{fid}'");
                        results.lock().unwrap().push(o);
                        continue;
                    };
                    if !engines.available(r.engine) {
                        o.status = "skipped";
                        o.detail = format!("{:?} engine not installed", r.engine);
                        results.lock().unwrap().push(o);
                        continue;
                    }
                    let before = hash(input);
                    let dir = out_root.path().join(&r.id);
                    let spec = JobSpec {
                        input: input.clone(),
                        target: r.to.to_string(),
                        route: Some(r.id.to_string()),
                        experimental: r.class == RouteClass::Experimental,
                        output_dir: Some(dir),
                        ..Default::default()
                    };
                    let res = conv.run_job(i as u64, &spec, &CancelToken::new(), &|_| {});
                    o.duration_ms = res.duration_ms;
                    match (&res.state, &res.output, &res.error) {
                        (JobState::Completed, Some(out), None) => {
                            o.output_bytes = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
                            if o.output_bytes == 0 && r.to != "txt" {
                                o.detail = "empty output".into();
                            } else if hash(input) != before {
                                o.detail = "input was modified".into();
                            } else {
                                o.status = "passed";
                                o.detail = res.warnings.join("; ");
                            }
                        }
                        (_, _, Some(e)) if e.kind == ufc_core::ErrorKind::DependencyUnavailable => {
                            o.status = "skipped";
                            o.detail = e.to_string();
                        }
                        _ => {
                            o.detail = format!(
                                "{:?}: {}",
                                res.state,
                                res.error.map(|e| e.to_string()).unwrap_or_default()
                            )
                        }
                    }
                    results.lock().unwrap().push(o);
                }
            });
        }
    });

    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| a.route.cmp(&b.route));
    if let Some(p) = std::env::var_os("UFC_ROUTE_REPORT") {
        std::fs::write(p, serde_json::to_vec_pretty(&results).unwrap()).unwrap();
    }
    let count = |s: &str| results.iter().filter(|o| o.status == s).count();
    eprintln!(
        "routes: {} passed, {} skipped, {} failed (of {})",
        count("passed"),
        count("skipped"),
        count("failed"),
        results.len()
    );
    // "1" requires every engine; otherwise a comma list such as "ffmpeg,pandoc".
    let norm = |s: &str| s.to_ascii_lowercase().replace(['_', '-', ' '], "");
    let require = std::env::var("UFC_REQUIRE_ENGINES").unwrap_or_default();
    let required = |engine: &str| {
        require == "1"
            || require
                .split(',')
                .any(|e| !e.trim().is_empty() && norm(e) == norm(engine))
    };
    let bad: Vec<_> = results
        .iter()
        .filter(|o| o.status == "failed" || (o.status == "skipped" && required(&o.engine)))
        .collect();
    for o in &bad {
        eprintln!("  {} {}: {}", o.status.to_uppercase(), o.route, o.detail);
    }
    for o in results.iter().filter(|o| o.status == "skipped") {
        eprintln!("  skipped {}: {}", o.route, o.detail);
    }
    assert!(bad.is_empty(), "{} route(s) failed", bad.len());
}

/// FFmpeg builds without libvpx (the pinned Windows ARM64 build) must still
/// produce WebM, as AV1, and say so. Simulated by hiding the VP8/VP9 encoders.
#[test]
fn webm_falls_back_to_av1_without_libvpx() {
    let engines = Engines::discover(&EngineSearch::standard(
        std::env::var_os("UFC_ENGINE_DIR").map(Into::into),
        true,
    ));
    let Some(ffmpeg) = engines
        .path(ufc_core::engines::EngineKind::Ffmpeg)
        .map(Path::to_path_buf)
    else {
        assert!(
            std::env::var("UFC_REQUIRE_ENGINES")
                .unwrap_or_default()
                .to_lowercase()
                .contains("ffmpeg"),
            "FFmpeg required but not found"
        );
        eprintln!("skipped: FFmpeg not installed");
        return;
    };
    // Hidden encoders per case. The expected codec follows the converter's
    // fallback order (libvpx, then libsvtav1, then librav1e) over what this
    // FFmpeg build really has: e.g. the Windows arm64 build lacks libvpx, so
    // hiding only VP9 must give AV1 there and VP8 elsewhere.
    for hide in [
        &["libvpx-vp9", "libvpx"][..],
        &["libvpx-vp9", "libvpx", "libsvtav1"][..],
        &["libvpx-vp9"][..],
    ] {
        let e = Engines::discover(&EngineSearch::standard(
            std::env::var_os("UFC_ENGINE_DIR").map(Into::into),
            true,
        ))
        .without_ffmpeg_encoders(hide);
        let Some(enc) = ["libvpx", "libsvtav1", "librav1e"]
            .into_iter()
            .find(|n| e.has_ffmpeg_encoder(n))
        else {
            eprintln!("skipped {hide:?}: this FFmpeg has no fallback encoder");
            continue;
        };
        let want = if enc == "libvpx" { "vp8" } else { "av1" };
        let conv = Converter::new(
            Arc::new(Registry::new()),
            Config {
                history_enabled: false,
                ..Config::default()
            },
            Arc::new(e),
        );
        // Every WebM source for the first (SVT-AV1) case; mp4 for the others.
        let sources: Vec<PathBuf> = if hide.len() == 2 {
            let idx = fixture_index();
            ["mp4", "gif", "avi", "mkv", "mov", "mpeg", "ts"]
                .iter()
                .map(|f| idx[*f].clone())
                .collect()
        } else {
            vec![fixtures_dir().join("mp4.mp4")]
        };
        for input in sources {
            let out = tempfile::tempdir().unwrap();
            let r = conv.run_job(
                1,
                &JobSpec {
                    input: input.clone(),
                    target: "webm".into(),
                    output_dir: Some(out.path().into()),
                    ..Default::default()
                },
                &CancelToken::new(),
                &|_| {},
            );
            assert_eq!(
                r.state,
                JobState::Completed,
                "{hide:?} {}: {:?}",
                input.display(),
                r.error
            );
            let codec = if want == "av1" { "AV1" } else { "VP8" };
            assert!(
                r.warnings
                    .iter()
                    .any(|w| w.contains(&format!("video encoded as {codec}"))),
                "{hide:?}: {:?}",
                r.warnings
            );
            let probe = std::process::Command::new(&ffmpeg)
                .args(["-hide_banner", "-i"])
                .arg(r.output.as_ref().unwrap())
                .output()
                .unwrap();
            let info = String::from_utf8_lossy(&probe.stderr);
            assert!(info.contains("Input #0, matroska,webm"), "{info}");
            assert!(info.contains(&format!("Video: {want}")), "{hide:?}: {info}");
            // GIF has no audio track; every other fixture does.
            assert!(
                input.extension().unwrap() == "gif" || info.contains("Audio: opus"),
                "{info}"
            );
        }
    }
}
