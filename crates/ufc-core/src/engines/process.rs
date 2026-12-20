//! Child-process execution with explicit argv, cancellation of the whole
//! process tree, bounded output capture and no shell interpolation.

use crate::error::{Result, UfcError};
use crate::jobs::CancelToken;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const MAX_CAPTURE: usize = 256 * 1024;

fn base_command(program: &Path, args: &[OsString]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Own process group so cancellation can kill grandchildren too.
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    cmd
}

pub fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as i32;
        // SAFETY: kill(2) with a negative pid signals the process group we created.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Run a short command (version probes) and return stdout. Not cancellable.
pub fn run_simple(
    program: &Path,
    args: &[OsString],
    timeout: Duration,
) -> std::result::Result<Vec<u8>, String> {
    let mut child = base_command(program, args)
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let t_out = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = (&mut stdout)
            .take(MAX_CAPTURE as u64 * 4)
            .read_to_end(&mut v);
        v
    });
    let t_err = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = (&mut stderr).take(MAX_CAPTURE as u64).read_to_end(&mut v);
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = t_out.join().unwrap_or_default();
                let _ = t_err.join();
                return if status.success() {
                    Ok(out)
                } else {
                    Err(format!("exited with {status}"))
                };
            }
            Ok(None) if start.elapsed() > timeout => {
                kill_tree(&mut child);
                return Err("timed out".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

pub struct ProcessOutput {
    pub stdout: Vec<u8>,
    pub stderr_tail: String,
}

/// Run an engine with cancellation support. `on_line` receives stdout lines
/// (used for machine-readable progress such as `ffmpeg -progress pipe:1`).
pub fn run_engine(
    program: &Path,
    args: &[OsString],
    cwd: &Path,
    cancel: &CancelToken,
    mut on_line: impl FnMut(&str) + Send,
    stderr_line: impl Fn(&str) + Send + Sync + 'static,
) -> Result<ProcessOutput> {
    let mut cmd = base_command(program, args);
    cmd.current_dir(cwd);
    // Engines must never reach the network or pick up user configuration.
    cmd.env_remove("http_proxy")
        .env_remove("https_proxy")
        .env_remove("HTTP_PROXY")
        .env_remove("HTTPS_PROXY");
    let mut child = cmd.spawn().map_err(|e| {
        UfcError::dependency(format!(
            "could not start {}: {e}",
            program
                .file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default()
        ))
    })?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let err_thread = std::thread::spawn(move || {
        let mut tail: Vec<String> = Vec::new();
        let reader = BufReader::new(stderr);
        for line in reader.split(b'\n').map_while(|l| l.ok()) {
            let s = String::from_utf8_lossy(&line).trim_end().to_string();
            stderr_line(&s);
            tail.push(s);
            if tail.len() > 40 {
                tail.remove(0);
            }
        }
        tail.join("\n")
    });
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let out_thread = std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if tx.send(buf.clone()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let mut captured = Vec::new();
    let status = loop {
        while let Ok(line) = rx.try_recv() {
            if captured.len() < MAX_CAPTURE * 64 {
                captured.extend_from_slice(&line);
            }
            on_line(String::from_utf8_lossy(&line).trim_end());
        }
        if cancel.is_cancelled() {
            kill_tree(&mut child);
            let _ = out_thread.join();
            let _ = err_thread.join();
            return Err(UfcError::cancelled());
        }
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => return Err(UfcError::internal(e.to_string())),
        }
    };
    let _ = out_thread.join();
    while let Ok(line) = rx.try_recv() {
        if captured.len() < MAX_CAPTURE * 64 {
            captured.extend_from_slice(&line);
        }
        on_line(String::from_utf8_lossy(&line).trim_end());
    }
    let stderr_tail = err_thread.join().unwrap_or_default();
    if !status.success() {
        let last: Vec<&str> = stderr_tail
            .lines()
            .rev()
            .filter(|l| !l.trim().is_empty())
            .take(4)
            .collect();
        let msg: Vec<&str> = last.into_iter().rev().collect();
        return Err(UfcError::invalid(format!(
            "{} failed ({status}): {}",
            program
                .file_stem()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default(),
            msg.join(" | ")
        )));
    }
    Ok(ProcessOutput {
        stdout: captured,
        stderr_tail,
    })
}
