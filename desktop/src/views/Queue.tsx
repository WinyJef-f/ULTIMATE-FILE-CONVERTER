import { openPath, revealItemInDir } from "@tauri-apps/plugin-opener";
import { api, baseName, formatBytes, type JobState } from "../api";
import { useStore, type Job } from "../App";

const STATE_LABEL: Record<JobState, string> = {
  queued: "Queued",
  planning: "Planning",
  running: "Converting",
  validating: "Checking output",
  completed: "Done",
  failed: "Failed",
  cancelled: "Cancelled",
  skipped: "Skipped",
};

const done = (j: Job) => ["completed", "failed", "cancelled", "skipped"].includes(j.state);

export function QueueView() {
  const { jobs, clearFinished, go } = useStore();
  const active = jobs.filter((j) => !done(j));
  const finished = jobs.filter(done);
  return (
    <section className="view" aria-labelledby="queue-h">
      <header className="view-head">
        <h1 id="queue-h">Queue</h1>
        <div className="actions">
          {active.length > 0 && (
            <button className="danger" onClick={() => api.cancelJobs()}>
              Cancel all
            </button>
          )}
          {finished.length > 0 && (
            <button className="ghost" onClick={clearFinished}>
              Clear finished
            </button>
          )}
        </div>
      </header>
      {jobs.length === 0 ? (
        <div className="empty">
          <p>No conversions in this session.</p>
          <button onClick={() => go("convert")}>Convert files</button>
        </div>
      ) : (
        <ul className="jobs" aria-label="Conversions">
          {[...jobs].reverse().map((j) => (
            <JobRow key={j.id} job={j} />
          ))}
        </ul>
      )}
    </section>
  );
}

function JobRow({ job }: { job: Job }) {
  const r = job.result;
  const pct = job.progress != null ? Math.round(job.progress * 100) : null;
  const running = !done(job);
  return (
    <li className={`job ${job.state}`}>
      <div className="job-main">
        <div className="job-name ellipsis" title={job.request.input}>
          {baseName(job.request.input)} <span className="muted">→ {job.request.target.toUpperCase()}</span>
          {job.request.experimental && <span className="tag exp">Experimental</span>}
        </div>
        <div className="job-state">
          <span className={`state ${job.state}`}>{STATE_LABEL[job.state]}</span>
          {running && pct != null && <span className="muted small">{pct}%</span>}
        </div>
      </div>
      {running && (
        <div
          className={pct == null ? "bar indeterminate" : "bar"}
          role="progressbar"
          aria-label={`Progress of ${baseName(job.request.input)}`}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={pct ?? undefined}
        >
          <div style={{ width: pct == null ? undefined : `${pct}%` }} />
        </div>
      )}
      {r?.error && (
        <p className="job-error" role="alert">
          {r.error.message} <span className="muted small">({r.error.kind.replace("_", " ")})</span>
        </p>
      )}
      {r && r.warnings.length > 0 && (
        <ul className="warnings">
          {r.warnings.map((w, i) => (
            <li key={i}>{w}</li>
          ))}
        </ul>
      )}
      <div className="job-foot">
        {r?.output && (
          <>
            <span className="muted small ellipsis" title={r.output}>
              {baseName(r.output)} · {formatBytes(r.output_bytes)} · {(r.duration_ms / 1000).toFixed(1)} s
              {r.plan && ` · ${r.plan.route_ids.join(" → ")}`}
            </span>
            <button className="ghost small" onClick={() => openPath(r.output!)}>
              Open
            </button>
            <button className="ghost small" onClick={() => revealItemInDir(r.output!)}>
              Show in folder
            </button>
          </>
        )}
        {running && (
          <button className="ghost small" onClick={() => api.cancelJobs([job.id])}>
            Cancel
          </button>
        )}
      </div>
    </li>
  );
}
