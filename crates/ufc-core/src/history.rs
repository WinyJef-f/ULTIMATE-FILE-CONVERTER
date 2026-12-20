//! Conversion history (SQLite, schema-versioned). It can be disabled and
//! cleared. It also drives crash recovery: jobs left `running` by a process
//! that no longer exists are marked interrupted, and their partial outputs
//! (`.ufc-partial-<pid>-*`) are removed.

use crate::error::{Result, UfcError};
use crate::jobs::{JobResult, JobSpec};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use std::path::{Path, PathBuf};

const SCHEMA_VERSION: i64 = 1;

pub struct History {
    conn: Connection,
    session: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub input: String,
    pub target: String,
    pub state: String,
    pub routes: Option<String>,
    pub output: Option<String>,
    pub error_kind: Option<String>,
    pub error: Option<String>,
    pub input_bytes: Option<i64>,
    pub output_bytes: Option<i64>,
    pub duration_ms: Option<i64>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct HistoryStats {
    pub total: i64,
    pub completed: i64,
    pub failed: i64,
    pub cancelled: i64,
    pub input_bytes: i64,
    pub output_bytes: i64,
    pub by_target: Vec<(String, i64)>,
}

fn db_err(e: rusqlite::Error) -> UfcError {
    UfcError::internal(format!("history database: {e}"))
}

impl History {
    pub fn open_default() -> Result<Self> {
        let dir = crate::config::data_dir()?;
        std::fs::create_dir_all(&dir).map_err(|e| UfcError::io_at(&dir, e))?;
        Self::open(&dir.join("history.sqlite3"))
    }

    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path).map_err(db_err)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(db_err)?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(db_err)?;
        let h = Self {
            conn,
            session: format!("{}-{}", std::process::id(), nanos()),
        };
        h.migrate()?;
        Ok(h)
    }

    fn migrate(&self) -> Result<()> {
        let v: i64 = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(db_err)?;
        if v > SCHEMA_VERSION {
            return Err(UfcError::invalid(format!(
                "history database version {v} is newer than this build supports"
            )));
        }
        if v < 1 {
            self.conn
                .execute_batch(
                    "CREATE TABLE IF NOT EXISTS jobs (
                        id INTEGER PRIMARY KEY AUTOINCREMENT,
                        session TEXT NOT NULL,
                        pid INTEGER NOT NULL,
                        job INTEGER NOT NULL,
                        input TEXT NOT NULL,
                        target TEXT NOT NULL,
                        output_dir TEXT,
                        state TEXT NOT NULL,
                        routes TEXT,
                        output TEXT,
                        error_kind TEXT,
                        error TEXT,
                        input_bytes INTEGER,
                        output_bytes INTEGER,
                        duration_ms INTEGER,
                        started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
                        finished_at TEXT
                    );
                    CREATE INDEX IF NOT EXISTS jobs_session ON jobs(session, job);
                    PRAGMA user_version = 1;",
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    pub fn record_start(&self, job: u64, spec: &JobSpec) -> Result<()> {
        let out_dir = spec
            .output_dir
            .clone()
            .or_else(|| spec.input.parent().map(Path::to_path_buf))
            .map(|p| p.to_string_lossy().into_owned());
        self.conn
            .execute(
                "INSERT INTO jobs (session, pid, job, input, target, output_dir, state) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'running')",
                params![self.session, std::process::id(), job as i64, spec.input.to_string_lossy(), spec.target, out_dir],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn record_result(&self, r: &JobResult) -> Result<()> {
        let state = serde_json::to_value(r.state)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        self.conn
            .execute(
                "UPDATE jobs SET state = ?1, routes = ?2, output = ?3, error_kind = ?4, error = ?5, input_bytes = ?6,
                 output_bytes = ?7, duration_ms = ?8, finished_at = strftime('%Y-%m-%dT%H:%M:%SZ','now')
                 WHERE session = ?9 AND job = ?10",
                params![
                    state,
                    r.plan.as_ref().map(|p| p.route_ids.join(" > ")),
                    r.output.as_ref().map(|p| p.to_string_lossy().into_owned()),
                    r.error.as_ref().map(|e| e.kind.as_str()),
                    r.error.as_ref().map(|e| e.message.clone()),
                    r.input_bytes as i64,
                    r.output_bytes.map(|b| b as i64),
                    r.duration_ms as i64,
                    self.session,
                    r.job as i64
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Mark jobs of dead processes as interrupted and delete their partial files.
    /// Returns the number of jobs recovered.
    pub fn recover_interrupted(&self) -> Result<usize> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, pid, output_dir FROM jobs WHERE state = 'running' AND session != ?1",
            )
            .map_err(db_err)?;
        let rows: Vec<(i64, i64, Option<String>)> = stmt
            .query_map(params![self.session], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(db_err)?
            .filter_map(|r| r.ok())
            .collect();
        let mut n = 0;
        for (id, pid, dir) in rows {
            if process_alive(pid as u32) {
                continue;
            }
            if let Some(d) = dir {
                remove_partials(Path::new(&d), pid as u32);
            }
            self.conn
                .execute(
                    "UPDATE jobs SET state = 'failed', error_kind = 'internal', error = 'interrupted (application exited during conversion)',
                     finished_at = strftime('%Y-%m-%dT%H:%M:%SZ','now') WHERE id = ?1",
                    params![id],
                )
                .map_err(db_err)?;
            n += 1;
        }
        Ok(n)
    }

    pub fn recent(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, input, target, state, routes, output, error_kind, error, input_bytes, output_bytes, duration_ms, started_at, finished_at
                 FROM jobs ORDER BY id DESC LIMIT ?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![limit as i64], |r| {
                Ok(HistoryEntry {
                    id: r.get(0)?,
                    input: r.get(1)?,
                    target: r.get(2)?,
                    state: r.get(3)?,
                    routes: r.get(4)?,
                    output: r.get(5)?,
                    error_kind: r.get(6)?,
                    error: r.get(7)?,
                    input_bytes: r.get(8)?,
                    output_bytes: r.get(9)?,
                    duration_ms: r.get(10)?,
                    started_at: r.get(11)?,
                    finished_at: r.get(12)?,
                })
            })
            .map_err(db_err)?
            .filter_map(|r| r.ok())
            .collect();
        Ok(rows)
    }

    pub fn get(&self, id: i64) -> Result<Option<HistoryEntry>> {
        Ok(self
            .recent(usize::MAX >> 1)?
            .into_iter()
            .find(|e| e.id == id))
    }

    pub fn delete(&self, id: i64) -> Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM jobs WHERE id = ?1", params![id])
            .map_err(db_err)?
            > 0)
    }

    pub fn clear(&self) -> Result<()> {
        self.conn
            .execute_batch("DELETE FROM jobs; VACUUM;")
            .map_err(db_err)
    }

    pub fn stats(&self) -> Result<HistoryStats> {
        let mut s: HistoryStats = self
            .conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(state='completed'),0), COALESCE(SUM(state='failed'),0), COALESCE(SUM(state='cancelled'),0),
                 COALESCE(SUM(CASE WHEN state='completed' THEN input_bytes END),0), COALESCE(SUM(output_bytes),0) FROM jobs",
                [],
                |r| {
                    Ok(HistoryStats {
                        total: r.get(0)?,
                        completed: r.get(1)?,
                        failed: r.get(2)?,
                        cancelled: r.get(3)?,
                        input_bytes: r.get(4)?,
                        output_bytes: r.get(5)?,
                        by_target: vec![],
                    })
                },
            )
            .optional()
            .map_err(db_err)?
            .unwrap_or_default();
        let mut stmt = self
            .conn
            .prepare("SELECT target, COUNT(*) FROM jobs WHERE state='completed' GROUP BY target ORDER BY 2 DESC LIMIT 10")
            .map_err(db_err)?;
        s.by_target = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(db_err)?
            .filter_map(|r| r.ok())
            .collect();
        Ok(s)
    }
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

pub fn partial_prefix() -> String {
    format!(".ufc-partial-{}-", std::process::id())
}

fn remove_partials(dir: &Path, pid: u32) {
    let prefix = format!(".ufc-partial-{pid}-");
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name();
            if name.to_string_lossy().starts_with(&prefix)
                && e.file_type().is_ok_and(|t| t.is_file())
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(unix)]
fn process_alive(pid: u32) -> bool {
    // SAFETY: signal 0 only checks for existence/permission.
    let r = unsafe { libc::kill(pid as i32, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: plain Win32 calls; the handle is closed if opened.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        CloseHandle(h);
        true
    }
}

pub fn default_path() -> Result<PathBuf> {
    Ok(crate::config::data_dir()?.join("history.sqlite3"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_and_recover() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("h.sqlite3");
        let h = History::open(&db).unwrap();
        let spec = JobSpec {
            input: d.path().join("a.png"),
            target: "jpeg".into(),
            route: None,
            options: Default::default(),
            experimental: false,
            output_dir: Some(d.path().to_path_buf()),
            collision: None,
            dry_run: false,
        };
        h.record_start(0, &spec).unwrap();
        // Simulate a crashed process: rewrite pid to one that cannot exist.
        let dead_pid = 0x7FFF_FFF0i64;
        h.conn
            .execute(
                "UPDATE jobs SET pid = ?1, session = 'dead'",
                params![dead_pid],
            )
            .unwrap();
        let partial = d.path().join(format!(".ufc-partial-{dead_pid}-abc.jpg"));
        std::fs::write(&partial, b"half").unwrap();
        let h2 = History::open(&db).unwrap();
        assert_eq!(h2.recover_interrupted().unwrap(), 1);
        assert!(!partial.exists());
        let e = &h2.recent(10).unwrap()[0];
        assert_eq!(e.state, "failed");
        assert!(e.error.as_ref().unwrap().contains("interrupted"));
        h2.clear().unwrap();
        assert!(h2.recent(10).unwrap().is_empty());
    }
}
