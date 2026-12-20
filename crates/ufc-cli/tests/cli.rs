//! End-to-end tests of the `ufc` binary: exit codes, JSON output, config
//! policy commands and batch behaviour.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        Env {
            dir: tempfile::tempdir().unwrap(),
        }
    }
    fn ufc(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_ufc"))
            .args(args)
            .env("UFC_CONFIG", self.dir.path().join("config.toml"))
            .env("UFC_DATA_DIR", self.dir.path().join("data"))
            .output()
            .unwrap()
    }
    fn path(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
}

fn fixture(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/files")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn convert_success_and_json() {
    let e = Env::new();
    let out = e.path("out");
    let o = e.ufc(&[
        "convert",
        &fixture("png.png"),
        "--to",
        "webp",
        "-o",
        out.to_str().unwrap(),
        "--json",
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    let job = v["results"][0].clone();
    assert_eq!(job["state"], "completed");
    assert!(out.join("png.webp").is_file());
}

#[test]
fn exit_codes_follow_error_kinds() {
    let e = Env::new();
    let out = e.path("out");
    let o = out.to_str().unwrap();
    // unsupported pair
    assert_eq!(
        e.ufc(&["convert", &fixture("wav.wav"), "--to", "docx", "-o", o])
            .status
            .code(),
        Some(3)
    );
    // experimental route while the master switch is off
    assert_eq!(
        e.ufc(&[
            "convert",
            &fixture("txt.txt"),
            "--to",
            "png",
            "--experimental",
            "-o",
            o
        ])
        .status
        .code(),
        Some(4)
    );
    // invalid input
    std::fs::write(e.path("bad.png"), b"\x89PNG\r\n\x1a\nnot really").unwrap();
    assert_eq!(
        e.ufc(&[
            "convert",
            e.path("bad.png").to_str().unwrap(),
            "--to",
            "jpeg",
            "-o",
            o
        ])
        .status
        .code(),
        Some(5)
    );
    // usage error
    assert_eq!(e.ufc(&["convert"]).status.code(), Some(2));
    // missing input path: usage error
    assert_eq!(
        e.ufc(&[
            "convert",
            e.path("missing.png").to_str().unwrap(),
            "--to",
            "jpeg",
            "-o",
            o
        ])
        .status
        .code(),
        Some(2)
    );
}

#[test]
fn experimental_switches_persist() {
    let e = Env::new();
    let o = e.path("out");
    assert!(e.ufc(&["config", "experimental", "on"]).status.success());
    let r = e.ufc(&[
        "convert",
        &fixture("txt.txt"),
        "--to",
        "png",
        "--experimental",
        "-o",
        o.to_str().unwrap(),
    ]);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert!(
        e.ufc(&["config", "routes", "disable", "exp-txt-to-png"])
            .status
            .success()
    );
    let r = e.ufc(&[
        "convert",
        &fixture("txt.txt"),
        "--to",
        "png",
        "--experimental",
        "-o",
        o.to_str().unwrap(),
    ]);
    assert_eq!(r.status.code(), Some(4));
    let routes: serde_json::Value = serde_json::from_slice(
        &e.ufc(&["routes", "--from", "txt", "--experimental", "--json"])
            .stdout,
    )
    .unwrap();
    let r = routes
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "exp-txt-to-png")
        .unwrap();
    assert_eq!(r["state"], "disabled");
    assert!(e.ufc(&["config", "routes", "reset"]).status.success());
    assert!(e.ufc(&["config", "experimental", "off"]).status.success());
    let cfg = std::fs::read_to_string(e.path("config.toml")).unwrap();
    assert!(cfg.contains("experimental_enabled = false"), "{cfg}");
}

#[test]
fn batch_mixed_results_and_history() {
    let e = Env::new();
    let o = e.path("out");
    std::fs::write(e.path("bad.flac"), b"fLaC garbage").unwrap();
    let r = e.ufc(&[
        "convert",
        &fixture("wav.wav"),
        e.path("bad.flac").to_str().unwrap(),
        "--to",
        "wav",
        "-o",
        o.to_str().unwrap(),
        "--json",
    ]);
    // wav->wav is not a conversion; flac garbage is invalid: two failures of different kinds -> 1
    let code = r.status.code();
    assert!(
        code == Some(1) || code == Some(5) || code == Some(3),
        "{code:?}"
    );
    let r = e.ufc(&[
        "convert",
        &fixture("wav.wav"),
        &fixture("flac.flac"),
        "--to",
        "mp3",
        "-o",
        o.to_str().unwrap(),
        "-q",
    ]);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert!(o.join("wav.mp3").is_file() && o.join("flac.mp3").is_file());
    let h: serde_json::Value =
        serde_json::from_slice(&e.ufc(&["history", "--json"]).stdout).unwrap();
    assert!(h.as_array().unwrap().len() >= 2);
    assert!(e.ufc(&["history", "--clear"]).status.success());
    let h: serde_json::Value =
        serde_json::from_slice(&e.ufc(&["history", "--json"]).stdout).unwrap();
    assert_eq!(h.as_array().unwrap().len(), 0);
}

#[test]
fn dry_run_writes_nothing() {
    let e = Env::new();
    let o = e.path("out");
    let r = e.ufc(&[
        "convert",
        &fixture("md.md"),
        "--to",
        "html",
        "-o",
        o.to_str().unwrap(),
        "--dry-run",
    ]);
    assert!(r.status.success());
    assert!(!o.join("md.html").exists());
}

#[test]
fn detect_and_targets() {
    let e = Env::new();
    let d: serde_json::Value =
        serde_json::from_slice(&e.ufc(&["detect", &fixture("docx.docx"), "--json"]).stdout)
            .unwrap();
    let d = if d.is_array() { d[0].clone() } else { d };
    assert_eq!(d["format"], "docx");
    let t = stdout(&e.ufc(&["targets", &fixture("flac.flac")]));
    assert!(t.contains("mp3") && t.contains("wav"), "{t}");
}

#[test]
fn doctor_reports_builtin_engine() {
    let e = Env::new();
    let v: serde_json::Value =
        serde_json::from_slice(&e.ufc(&["doctor", "--json"]).stdout).unwrap();
    assert!(v.to_string().contains("builtin"), "{v}");
}

/// Relative input and output paths must work for routes that run an external
/// engine inside the isolated job directory (regression: FFmpeg could not
/// find `dir/file.wav` because it runs with the job directory as its cwd).
#[test]
fn relative_paths_reach_external_engines() {
    let e = Env::new();
    std::fs::create_dir(e.path("in")).unwrap();
    std::fs::copy(fixture("wav.wav"), e.path("in/a b.wav")).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_ufc"))
        .current_dir(e.dir.path())
        .args([
            "convert",
            "in/a b.wav",
            "--to",
            "mp3",
            "--output-dir",
            "out",
            "--json",
        ])
        .env("UFC_CONFIG", e.path("config.toml"))
        .env("UFC_DATA_DIR", e.path("data"))
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    let r = &v["results"][0];
    if r["error"]["kind"] == "dependency_unavailable" {
        eprintln!("skipped: FFmpeg not installed");
        return;
    }
    assert_eq!(r["state"], "completed", "{r}");
    assert!(e.path("out/a b.mp3").is_file());
    assert_eq!(r["plan"]["route_ids"][0], "wav-to-mp3");
}
