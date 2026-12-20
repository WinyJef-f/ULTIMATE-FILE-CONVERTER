//! Mutation fuzzing of the in-process (Rust) routes on the stable toolchain.
//!
//! Each built-in route's fixture is mutated deterministically (bit flips,
//! byte overwrites with boundary values, truncation, duplication of a slice,
//! splicing with another fixture) and converted with tight resource limits.
//! A case passes if it finishes without a panic, inside the time budget,
//! leaves no partial files, and either succeeds or reports a typed error.
//! Detection is fuzzed on every mutant as well.
//!
//! `UFC_FUZZ_ITERS` sets mutants per route (default 12; CI default), and
//! `UFC_FUZZ_SEED` the starting seed, so a failure is reproducible:
//! the panic message names route, seed and iteration. External engines
//! (FFmpeg, Pandoc, LibreOffice) are separate processes and not fuzzed here.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use ufc_core::config::Limits;
use ufc_core::engines::{EngineKind, EngineSearch, Engines};
use ufc_core::route::RouteClass;
use ufc_core::{CancelToken, Config, Converter, ErrorKind, JobSpec, JobState, Registry};

/// SplitMix64: tiny, deterministic, good enough to pick mutations.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

const BOUNDARY: [u8; 8] = [0x00, 0x01, 0x7f, 0x80, 0xfe, 0xff, 0x20, 0x0a];

fn mutate(data: &[u8], other: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut d = data.to_vec();
    let rounds = 1 + rng.below(4);
    for _ in 0..rounds {
        if d.is_empty() {
            d.push(0);
        }
        match rng.below(7) {
            // Flip bits, biased towards the header where length fields live.
            0 | 1 => {
                let span = if rng.below(2) == 0 {
                    d.len().min(512)
                } else {
                    d.len()
                };
                for _ in 0..1 + rng.below(8) {
                    let i = rng.below(span);
                    d[i] ^= 1 << rng.below(8);
                }
            }
            // Overwrite with boundary values (also makes huge 32-bit lengths).
            2 => {
                let i = rng.below(d.len());
                let n = (1 + rng.below(4)).min(d.len() - i);
                let v = BOUNDARY[rng.below(BOUNDARY.len())];
                d[i..i + n].fill(v);
            }
            // Truncate.
            3 => {
                let keep = rng.below(d.len());
                d.truncate(keep);
            }
            // Duplicate a slice in place.
            4 => {
                let a = rng.below(d.len());
                let b = (a + 1 + rng.below(256)).min(d.len());
                let slice = d[a..b].to_vec();
                let at = rng.below(d.len());
                d.splice(at..at, slice);
            }
            // Splice the tail of another fixture.
            5 if !other.is_empty() => {
                let cut = rng.below(d.len());
                let from = rng.below(other.len());
                d.truncate(cut);
                d.extend_from_slice(&other[from..]);
            }
            // Insert random bytes.
            _ => {
                let at = rng.below(d.len());
                let n = 1 + rng.below(32);
                let bytes: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
                d.splice(at..at, bytes);
            }
        }
    }
    d
}

fn fixture_index() -> BTreeMap<String, PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/files");
    let mut m = BTreeMap::new();
    for e in std::fs::read_dir(dir).expect("fixtures/files missing") {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        m.insert(name.split('.').next().unwrap().to_string(), p);
    }
    m
}

#[test]
fn builtin_routes_survive_mutated_inputs() {
    let iters: u64 = std::env::var("UFC_FUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(12);
    let seed0: u64 = std::env::var("UFC_FUZZ_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0x5eed);
    let registry = Arc::new(Registry::new());
    let config = Config {
        experimental_enabled: true,
        history_enabled: false,
        limits: Limits {
            max_image_pixels: 4096 * 4096,
            max_alloc_bytes: 256 * 1024 * 1024,
            max_in_memory_input_bytes: 32 * 1024 * 1024,
            max_archive_entries: 2_000,
            max_archive_expanded_bytes: 64 * 1024 * 1024,
            max_render_pages: 50,
            ..Limits::default()
        },
        ..Config::default()
    };
    // No engine directories and no PATH lookup: only in-process routes run.
    let engines = Arc::new(Engines::discover(&EngineSearch {
        override_dir: None,
        bundled_dirs: vec![],
        allow_system: false,
    }));
    let conv = Converter::new(registry.clone(), config, engines);
    let fixtures = fixture_index();
    let all: Vec<Vec<u8>> = fixtures
        .values()
        .map(|p| std::fs::read(p).unwrap())
        .collect();
    let routes: Vec<_> = registry
        .routes()
        .iter()
        .filter(|r| r.engine == EngineKind::Builtin && !r.id.starts_with("exp-bytes-to-"))
        .collect();
    assert!(routes.len() > 100, "only {} built-in routes", routes.len());

    let work = tempfile::tempdir().unwrap();
    let next = Mutex::new(0usize);
    let failures = Mutex::new(Vec::<String>::new());
    let stats = Mutex::new(BTreeMap::<&'static str, u64>::new());
    let budget = Duration::from_secs(30);
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(2, 8);

    std::thread::scope(|s| {
        for w in 0..workers {
            let (conv, fixtures, all, routes, next, failures, stats, work) = (
                &conv,
                &fixtures,
                &all,
                &routes,
                &next,
                &failures,
                &stats,
                work.path(),
            );
            s.spawn(move || {
                loop {
                    let i = {
                        let mut n = next.lock().unwrap();
                        *n += 1;
                        *n - 1
                    };
                    let Some(r) = routes.get(i) else { break };
                    let fid = r.fixtures.first().copied().unwrap_or(r.from);
                    let Some(src) = fixtures.get(fid) else {
                        continue;
                    };
                    let base = std::fs::read(src).unwrap();
                    let ext = src.extension().map(|e| e.to_string_lossy().into_owned());
                    for it in 0..iters {
                        // Mix base seed, route and iteration so different base seeds give
                        // unrelated cases (a plain XOR only permutes the same set).
                        let seed = Rng(Rng(seed0).next() ^ ((i as u64) << 32 | it)).next();
                        let mut rng = Rng(seed);
                        let other = &all[rng.below(all.len())];
                        let data = mutate(&base, other, &mut rng);
                        let dir = work.join(format!("w{w}-{i}-{it}"));
                        std::fs::create_dir_all(&dir).unwrap();
                        let name = match &ext {
                            Some(e) => format!("in.{e}"),
                            None => "in".into(),
                        };
                        let input = dir.join(name);
                        std::fs::write(&input, &data).unwrap();
                        let _ = ufc_core::detect::detect_bytes(&data, "in");
                        let out = dir.join("out");
                        let t0 = Instant::now();
                        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            conv.run_job(
                                1,
                                &JobSpec {
                                    input: input.clone(),
                                    target: r.to.into(),
                                    route: Some(r.id.clone()),
                                    experimental: r.class == RouteClass::Experimental,
                                    output_dir: Some(out.clone()),
                                    ..Default::default()
                                },
                                &CancelToken::new(),
                                &|_| {},
                            )
                        }));
                        let took = t0.elapsed();
                        let tag = format!("route {} (UFC_FUZZ_SEED={seed0}, iteration {it})", r.id);
                        let fail = |m: String| failures.lock().unwrap().push(format!("{tag}: {m}"));
                        let res = match res {
                            Ok(res) => res,
                            Err(p) => {
                                let msg = p
                                    .downcast_ref::<String>()
                                    .cloned()
                                    .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                                    .unwrap_or_default();
                                fail(format!("PANIC: {msg}"));
                                *stats.lock().unwrap().entry("panic").or_default() += 1;
                                let _ = std::fs::remove_dir_all(&dir);
                                continue;
                            }
                        };
                        if took > budget {
                            fail(format!("took {took:?}"));
                        }
                        let outcome = match (&res.state, &res.error) {
                            (JobState::Completed, _) => "completed",
                            (_, Some(e)) if e.kind == ErrorKind::Internal => {
                                fail(format!("internal error: {}", e.message));
                                "internal"
                            }
                            (_, Some(_)) => "typed_error",
                            (s, None) => {
                                fail(format!("state {s:?} without error"));
                                "untyped"
                            }
                        };
                        *stats.lock().unwrap().entry(outcome).or_default() += 1;
                        if let Ok(rd) = std::fs::read_dir(&out) {
                            for e in rd.flatten() {
                                let n = e.file_name().to_string_lossy().into_owned();
                                if n.starts_with(".ufc-partial") {
                                    fail(format!("partial file left: {n}"));
                                }
                            }
                        }
                        // The mutated input must be untouched.
                        if std::fs::read(&input).ok().as_deref() != Some(&data[..]) {
                            fail("input was modified".into());
                        }
                        let _ = std::fs::remove_dir_all(&dir);
                    }
                }
            });
        }
    });
    let stats = stats.into_inner().unwrap();
    eprintln!(
        "fuzz: {} built-in routes x {iters} mutants (seed {seed0}): {stats:?}",
        routes.len()
    );
    let failures = failures.into_inner().unwrap();
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
