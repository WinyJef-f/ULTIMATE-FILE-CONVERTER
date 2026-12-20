import { useEffect, useMemo, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { api, BLOCKED_LABEL, CATEGORY_LABEL, errorText, FIDELITY_LABEL, formatBytes, type InputInfo, type OptionSpec, type RouteInfo, type TargetOption } from "../api";
import { useStore } from "../App";

export function ConvertView() {
  const { config, submit, go, incoming, takeIncoming, announce } = useStore();
  const [inputs, setInputs] = useState<InputInfo[]>([]);
  const [targets, setTargets] = useState<TargetOption[]>([]);
  const [routes, setRoutes] = useState<Record<string, RouteInfo>>({});
  const [target, setTarget] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [showExp, setShowExp] = useState(false);
  const [options, setOptions] = useState<Record<string, string>>({});
  const [outDir, setOutDir] = useState<string | null>(null);
  const [dragging, setDragging] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const experimentalOn = !!config?.experimental_enabled;
  const exp = experimentalOn && showExp;

  const addPaths = async (paths: string[]) => {
    if (!paths.length) return;
    try {
      const infos = await api.inspectInputs(paths);
      setInputs((cur) => {
        const seen = new Set(cur.map((c) => c.path));
        const added = infos.filter((i) => !seen.has(i.path));
        announce(`${added.length} file${added.length === 1 ? "" : "s"} added`);
        return [...cur, ...added];
      });
    } catch (e) {
      setError(errorText(e));
    }
  };

  // Files from the context menu / a second launch.
  useEffect(() => {
    if (incoming.length) addPaths(takeIncoming());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [incoming]);

  useEffect(() => {
    const un = getCurrentWebview().onDragDropEvent((e) => {
      if (e.payload.type === "enter" || e.payload.type === "over") setDragging(true);
      else if (e.payload.type === "leave") setDragging(false);
      else if (e.payload.type === "drop") {
        setDragging(false);
        addPaths(e.payload.paths);
      }
    });
    return () => {
      un.then((f) => f());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    api.listRoutes().then((rs) => setRoutes(Object.fromEntries(rs.map((r) => [r.id, r]))));
  }, [config]);

  const usable = inputs.filter((i) => !i.error && (i.detected || exp));
  const formats = useMemo(() => [...new Set(usable.map((i) => i.detected ?? ""))], [usable]);

  useEffect(() => {
    if (!formats.length) {
      setTargets([]);
      return;
    }
    api.targets(formats, exp).then(setTargets).catch((e) => setError(errorText(e)));
  }, [formats.join(","), exp, config]);

  useEffect(() => {
    if (target && !targets.some((t) => t.format === target)) setTarget(null);
  }, [targets, target]);

  const selected = targets.find((t) => t.format === target) ?? null;
  const chain = (selected?.route_ids ?? []).map((id) => routes[id]).filter(Boolean);
  const optionSpecs: OptionSpec[] = chain.flatMap((r) => r.options).filter((o) => !o.advanced || config?.advanced_mode);

  useEffect(() => setOptions({}), [target]);

  const visible = targets
    .filter((t) => exp || !t.experimental)
    .filter((t) => {
      const q = query.trim().toLowerCase();
      return !q || t.name.toLowerCase().includes(q) || t.format.includes(q);
    });
  const groups = useMemo(() => {
    const m = new Map<string, TargetOption[]>();
    for (const t of visible) {
      const k = t.experimental ? "experimental" : t.category;
      m.set(k, [...(m.get(k) ?? []), t]);
    }
    return [...m.entries()];
  }, [visible]);

  const pickFiles = async () => {
    const r = await open({ multiple: true, directory: false, title: "Choose files to convert" });
    if (r) addPaths(Array.isArray(r) ? r : [r]);
  };
  const pickFolder = async () => {
    const r = await open({ multiple: false, directory: true, title: "Choose a folder to convert" });
    if (typeof r === "string") addPaths([r]);
  };
  const pickOut = async () => {
    const r = await open({ multiple: false, directory: true, title: "Choose output folder" });
    if (typeof r === "string") setOutDir(r);
  };

  const convert = async () => {
    if (!selected || selected.blocked) return;
    setError(null);
    try {
      const todo = usable.filter((i) => i.detected !== selected.format);
      if (todo.length < usable.length) announce(`${usable.length - todo.length} file(s) already in ${selected.name} skipped`);
      await submit(
        todo.map((i) => ({
          input: i.path,
          target: selected.format,
          options,
          experimental: selected.experimental,
          output_dir: outDir ?? config?.output_dir ?? null,
        })),
      );
      setInputs([]);
      setTarget(null);
      go("queue");
    } catch (e) {
      setError(errorText(e));
    }
  };

  const skipped = inputs.length - usable.length;

  return (
    <section className="view" aria-labelledby="convert-h">
      <header className="view-head">
        <h1 id="convert-h">Convert</h1>
        <div className="actions">
          <button onClick={pickFiles}>Add files…</button>
          <button onClick={pickFolder}>Add folder…</button>
          {inputs.length > 0 && (
            <button className="ghost" onClick={() => setInputs([])}>
              Clear
            </button>
          )}
        </div>
      </header>

      {error && (
        <div className="alert error" role="alert">
          {error}
          <button className="ghost small" onClick={() => setError(null)} aria-label="Dismiss">
            ×
          </button>
        </div>
      )}

      {inputs.length === 0 ? (
        <button className={dragging ? "dropzone over" : "dropzone"} onClick={pickFiles}>
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M12 16V4m0 0-4 4m4-4 4 4M4 16v4h16v-4" />
          </svg>
          <strong>Drop files or folders here</strong>
          <span className="muted">or click to choose. Files never leave this computer.</span>
        </button>
      ) : (
        <div className={dragging ? "split over" : "split"}>
          <div className="panel">
            <h2 className="panel-title">
              Files <span className="muted">({inputs.length})</span>
            </h2>
            <div className="table-wrap">
              <table className="table">
                <thead>
                  <tr>
                    <th scope="col">Name</th>
                    <th scope="col">Detected</th>
                    <th scope="col" className="num">
                      Size
                    </th>
                    <th scope="col">
                      <span className="sr-only">Remove</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {inputs.map((i) => (
                    <tr key={i.path} title={i.path}>
                      <td className="ellipsis">{i.name}</td>
                      <td>
                        {i.error ? (
                          <span className="tag bad">{i.error}</span>
                        ) : i.detected ? (
                          <span title={i.note ?? `identified by ${i.confidence}`}>
                            {i.detected_name}
                            {i.note && <span className="warn-dot" aria-label={i.note} />}
                          </span>
                        ) : (
                          <span className="tag bad" title={i.note ?? undefined}>
                            Unrecognised
                          </span>
                        )}
                      </td>
                      <td className="num">{formatBytes(i.size)}</td>
                      <td>
                        <button className="ghost small" aria-label={`Remove ${i.name}`} onClick={() => setInputs((c) => c.filter((x) => x.path !== i.path))}>
                          ×
                        </button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            {skipped > 0 && (
              <p className="muted small">
                {skipped} file{skipped === 1 ? "" : "s"} cannot be converted{experimentalOn ? " (unrecognised files need “Show experimental”)" : ""} and will be skipped.
              </p>
            )}
          </div>

          <div className="panel">
            <h2 className="panel-title">Convert to</h2>
            <div className="row">
              <input className="search" type="search" placeholder="Search formats" aria-label="Search target formats" value={query} onChange={(e) => setQuery(e.target.value)} />
              <label className={experimentalOn ? "check" : "check disabled"} title={experimentalOn ? "" : "Turn on experimental routes in Settings first"}>
                <input type="checkbox" checked={exp} disabled={!experimentalOn} onChange={(e) => setShowExp(e.target.checked)} />
                Show experimental
              </label>
            </div>
            {usable.length === 0 ? (
              <p className="muted">No convertible files.</p>
            ) : visible.length === 0 ? (
              <p className="muted">{query.trim() ? "No format matches your search." : "No format is available for all of these files. Remove some files" + (experimentalOn && !showExp ? " or show experimental routes" : "") + "."}</p>
            ) : (
              <div className="targets" role="radiogroup" aria-label="Target format">
                {groups.map(([cat, ts]) => (
                  <div key={cat} className="target-group">
                    <h3>{cat === "experimental" ? "Experimental" : (CATEGORY_LABEL[cat] ?? cat)}</h3>
                    <div className="chips">
                      {ts.map((t) => (
                        <button
                          key={t.format}
                          role="radio"
                          aria-checked={target === t.format}
                          className={["chip", target === t.format ? "selected" : "", t.blocked ? "blocked" : "", t.experimental ? "exp" : ""].join(" ")}
                          onClick={() => setTarget(t.format)}
                          title={t.blocked ? BLOCKED_LABEL[t.blocked] : t.description}
                        >
                          {t.name}
                          {t.fidelity === "lossless" && <span className="mini">lossless</span>}
                        </button>
                      ))}
                    </div>
                  </div>
                ))}
              </div>
            )}

            {selected && (
              <div className="route-card">
                <div className="row wrap">
                  {selected.experimental && <span className="tag exp">Experimental</span>}
                  <span className={`tag fid-${selected.fidelity}`}>{FIDELITY_LABEL[selected.fidelity]}</span>
                  {chain.map((r) => (
                    <span key={r.id} className="tag plain" title={r.engine_label}>
                      {r.id}
                    </span>
                  ))}
                </div>
                <p>{selected.description}</p>
                {usable.some((i) => i.detected === selected.format) && (
                  <p className="muted small">Files that are already {selected.name} will be skipped.</p>
                )}
                {selected.blocked && (
                  <p className="alert warn">
                    {BLOCKED_LABEL[selected.blocked]}.{" "}
                    {(selected.blocked === "disabled" || selected.blocked === "experimental_off") && (
                      <button className="link" onClick={() => go("settings")}>
                        Open Settings
                      </button>
                    )}
                  </p>
                )}
                {optionSpecs.length > 0 && (
                  <fieldset className="options">
                    <legend>Options</legend>
                    {optionSpecs.map((o) => (
                      <OptionField key={o.key} spec={o} value={options[o.key]} onChange={(v) => setOptions((c) => ({ ...c, [o.key]: v }))} />
                    ))}
                  </fieldset>
                )}
              </div>
            )}

            <div className="convert-bar">
              <div className="out">
                <span className="muted small">Save to</span>
                <span className="ellipsis" title={outDir ?? config?.output_dir ?? undefined}>
                  {outDir ?? config?.output_dir ?? "Same folder as each file"}
                </span>
                <button className="ghost small" onClick={pickOut}>
                  Change…
                </button>
                {outDir && (
                  <button className="ghost small" onClick={() => setOutDir(null)}>
                    Reset
                  </button>
                )}
              </div>
              <button className="primary nowrap" disabled={!selected || !!selected.blocked || usable.every((i) => i.detected === selected.format)} onClick={convert}>
                Convert{selected ? ` ${usable.filter((i) => i.detected !== selected.format).length > 1 ? usable.filter((i) => i.detected !== selected.format).length + " files" : ""}` : ""}
              </button>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}

function OptionField({ spec, value, onChange }: { spec: OptionSpec; value: string | undefined; onChange: (v: string) => void }) {
  const id = `opt-${spec.key}`;
  const v = value ?? spec.default;
  return (
    <div className="field">
      <label htmlFor={id}>{spec.label}</label>
      {spec.type === "choice" ? (
        <select id={id} value={v} onChange={(e) => onChange(e.target.value)}>
          {spec.values!.map((c) => (
            <option key={c} value={c}>
              {c}
            </option>
          ))}
        </select>
      ) : spec.type === "bool" ? (
        <input id={id} type="checkbox" checked={v === "true"} onChange={(e) => onChange(String(e.target.checked))} />
      ) : (
        <input id={id} type="number" min={spec.min} max={spec.max} step={spec.type === "float" ? "any" : 1} value={v} onChange={(e) => onChange(e.target.value)} />
      )}
      <small className="muted">{spec.help}</small>
    </div>
  );
}
