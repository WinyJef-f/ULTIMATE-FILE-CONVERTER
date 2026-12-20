import { useEffect, useState } from "react";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api, baseName, errorText, formatBytes, type HistoryEntry, type HistoryStats } from "../api";
import { useStore } from "../App";

export function HistoryView() {
  const { config, updateConfig, jobs } = useStore();
  const [entries, setEntries] = useState<HistoryEntry[]>([]);
  const [stats, setStats] = useState<HistoryStats | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirm, setConfirm] = useState(false);

  const load = () =>
    api
      .historyList(500)
      .then((h) => {
        setEntries(h.entries);
        setStats(h.stats);
      })
      .catch((e) => setError(errorText(e)));

  const finishedCount = jobs.filter((j) => j.result).length;
  useEffect(() => {
    load();
  }, [finishedCount]);

  return (
    <section className="view" aria-labelledby="hist-h">
      <header className="view-head">
        <h1 id="hist-h">History</h1>
        <div className="actions">
          <label className="check">
            <input type="checkbox" checked={!!config?.history_enabled} onChange={(e) => updateConfig({ history_enabled: e.target.checked })} />
            Keep history
          </label>
          {entries.length > 0 &&
            (confirm ? (
              <>
                <span>Delete all history?</span>
                <button
                  className="danger"
                  onClick={async () => {
                    await api.historyClear();
                    setConfirm(false);
                    load();
                  }}
                >
                  Delete
                </button>
                <button className="ghost" onClick={() => setConfirm(false)}>
                  Keep
                </button>
              </>
            ) : (
              <button className="ghost" onClick={() => setConfirm(true)}>
                Clear history…
              </button>
            ))}
        </div>
      </header>
      <p className="muted small">History is stored only on this computer and records file paths, formats and results — never file contents.</p>
      {error && <div className="alert error">{error}</div>}
      {stats && stats.total > 0 && (
        <div className="stats">
          <div>
            <strong>{stats.completed}</strong>
            <span>completed</span>
          </div>
          <div>
            <strong>{stats.failed}</strong>
            <span>failed</span>
          </div>
          <div>
            <strong>{formatBytes(stats.input_bytes)}</strong>
            <span>processed</span>
          </div>
        </div>
      )}
      {entries.length === 0 ? (
        <div className="empty">
          <p>No history yet.</p>
        </div>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th scope="col">File</th>
                <th scope="col">To</th>
                <th scope="col">Result</th>
                <th scope="col">When</th>
                <th scope="col">
                  <span className="sr-only">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {entries.map((e) => (
                <tr key={e.id}>
                  <td className="ellipsis" title={e.input}>
                    {baseName(e.input)}
                  </td>
                  <td>{e.target.toUpperCase()}</td>
                  <td title={e.error ?? e.routes ?? undefined}>
                    <span className={`state ${e.state}`}>{e.state}</span>
                    {e.error && <span className="muted small"> {e.error.slice(0, 80)}</span>}
                  </td>
                  <td className="muted small">{new Date(e.started_at).toLocaleString()}</td>
                  <td className="nowrap">
                    {e.output && (
                      <button className="ghost small" onClick={() => revealItemInDir(e.output!).catch(() => setError("The output file no longer exists."))}>
                        Show
                      </button>
                    )}
                    <button className="ghost small" aria-label={`Delete history entry for ${baseName(e.input)}`} onClick={() => api.historyDelete(e.id).then(load)}>
                      ×
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
