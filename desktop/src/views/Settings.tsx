import { useEffect, useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { api, errorText, type Collision, type RouteInfo, type ShellIntegration, type Theme } from "../api";
import { useStore } from "../App";

export function SettingsView() {
  const { config, info, updateConfig, reloadConfig } = useStore();
  const [routes, setRoutes] = useState<RouteInfo[]>([]);
  const [q, setQ] = useState("");
  const [onlyExp, setOnlyExp] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [shell, setShell] = useState<ShellIntegration[] | null>(null);
  const [shellBusy, setShellBusy] = useState(false);
  useEffect(() => {
    api.shellStatus().then(setShell).catch(() => setShell([]));
  }, []);
  const setShellEnabled = async (enabled: boolean) => {
    setShellBusy(true);
    try {
      setShell(await api.shellSet(enabled));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setShellBusy(false);
    }
  };
  const shellInstalled = !!shell?.some((i) => i.installed);

  const loadRoutes = () => api.listRoutes().then(setRoutes);
  useEffect(() => {
    loadRoutes();
  }, [config]);

  const shown = useMemo(() => {
    const s = q.trim().toLowerCase();
    return routes
      .filter((r) => !onlyExp || r.class === "experimental")
      .filter((r) => !s || r.id.includes(s) || r.description.toLowerCase().includes(s))
      .slice(0, 300);
  }, [routes, q, onlyExp]);

  if (!config) return null;
  const set = (p: Parameters<typeof updateConfig>[0]) => updateConfig(p).catch((e) => setError(errorText(e)));

  const toggleRoute = async (r: RouteInfo, enabled: boolean) => {
    try {
      await api.setRouteEnabled(r.id, enabled);
      await reloadConfig();
    } catch (e) {
      setError(errorText(e));
    }
  };

  return (
    <section className="view" aria-labelledby="set-h">
      <header className="view-head">
        <h1 id="set-h">Settings</h1>
      </header>
      {error && (
        <div className="alert error" role="alert">
          {error}
        </div>
      )}
      <div className="settings">
        <fieldset className="card">
          <legend>Appearance</legend>
          <div className="field inline">
            <label htmlFor="theme">Theme</label>
            <select id="theme" value={config.theme} onChange={(e) => set({ theme: e.target.value as Theme })}>
              <option value="system">Same as system</option>
              <option value="light">Light</option>
              <option value="dark">Dark</option>
            </select>
          </div>
          <label className="check">
            <input type="checkbox" checked={config.advanced_mode} onChange={(e) => set({ advanced_mode: e.target.checked })} />
            Advanced mode — show all conversion options
          </label>
        </fieldset>

        <fieldset className="card">
          <legend>Output</legend>
          <div className="field inline">
            <span className="label">Default folder</span>
            <span className="ellipsis">{config.output_dir ?? "Same folder as each file"}</span>
            <button
              className="ghost small"
              onClick={async () => {
                const d = await open({ directory: true, title: "Default output folder" });
                if (typeof d === "string") set({ output_dir: d });
              }}
            >
              Change…
            </button>
            {config.output_dir && (
              <button className="ghost small" onClick={() => set({ output_dir: null })}>
                Reset
              </button>
            )}
          </div>
          <div className="field inline">
            <label htmlFor="collision">If a file with the same name exists</label>
            <select id="collision" value={config.collision} onChange={(e) => set({ collision: e.target.value as Collision })}>
              <option value="rename">Keep both (add a number)</option>
              <option value="skip">Skip the file</option>
              <option value="overwrite">Replace the existing output</option>
            </select>
          </div>
          <p className="muted small">Original files are never replaced or modified.</p>
          <div className="field inline">
            <label htmlFor="conc">Simultaneous conversions</label>
            <select id="conc" value={config.concurrency} onChange={(e) => set({ concurrency: Number(e.target.value) })}>
              <option value={0}>Automatic</option>
              {[1, 2, 3, 4, 6, 8].map((n) => (
                <option key={n} value={n}>
                  {n}
                </option>
              ))}
            </select>
          </div>
        </fieldset>

        <fieldset className="card">
          <legend>Experimental routes</legend>
          <label className="check strong">
            <input type="checkbox" checked={config.experimental_enabled} onChange={(e) => set({ experimental_enabled: e.target.checked })} />
            Enable experimental routes
          </label>
          <p className="muted small">
            Experimental routes create a new kind of content (for example text rendered as an image, or a picture turned into sound) rather than converting a format. They are off by default, are always labelled,
            and still go through every safety check.
          </p>
        </fieldset>

        <fieldset className="card">
          <legend>Privacy</legend>
          <label className="check">
            <input type="checkbox" checked={config.history_enabled} onChange={(e) => set({ history_enabled: e.target.checked })} />
            Keep conversion history on this computer
          </label>
          <p className="muted small">No telemetry, accounts or network access. Conversions run entirely offline.</p>
        </fieldset>

        <fieldset className="card wide">
          <legend>Routes</legend>
          <div className="row">
            <input className="search" type="search" placeholder="Search routes (e.g. png-to, mp4)" aria-label="Search routes" value={q} onChange={(e) => setQ(e.target.value)} />
            <label className="check">
              <input type="checkbox" checked={onlyExp} onChange={(e) => setOnlyExp(e.target.checked)} /> Experimental only
            </label>
            <button
              className="ghost"
              onClick={async () => {
                await api.resetRoutes();
                await reloadConfig();
              }}
              disabled={config.disabled_routes.length === 0}
            >
              Turn all routes back on ({config.disabled_routes.length} off)
            </button>
          </div>
          <div className="table-wrap tall">
            <table className="table compact">
              <thead>
                <tr>
                  <th scope="col">On</th>
                  <th scope="col">Route</th>
                  <th scope="col">Engine</th>
                  <th scope="col">Description</th>
                </tr>
              </thead>
              <tbody>
                {shown.map((r) => {
                  const on = !config.disabled_routes.includes(r.id);
                  return (
                    <tr key={r.id}>
                      <td>
                        <input type="checkbox" checked={on} aria-label={`Enable ${r.id}`} onChange={(e) => toggleRoute(r, e.target.checked)} />
                      </td>
                      <td className="nowrap">
                        <code>{r.id}</code> {r.class === "experimental" && <span className="tag exp">Exp.</span>}
                      </td>
                      <td className="nowrap">
                        {r.engine_label}
                        {!r.engine_available && <span className="tag bad">missing</span>}
                      </td>
                      <td className="muted small">{r.description}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
          {routes.length > shown.length && <p className="muted small">Showing {shown.length} of {routes.length}. Search to narrow the list.</p>}
        </fieldset>

        <fieldset className="card wide">
          <legend>Engines</legend>
          <label className="check">
            <input type="checkbox" checked={config.allow_system_engines} onChange={(e) => set({ allow_system_engines: e.target.checked })} />
            Also use FFmpeg, Pandoc and LibreOffice installed on this system
          </label>
          <table className="table compact">
            <thead>
              <tr>
                <th scope="col">Engine</th>
                <th scope="col">Status</th>
                <th scope="col">Version</th>
                <th scope="col">Location</th>
              </tr>
            </thead>
            <tbody>
              {info?.engines.map((e) => (
                <tr key={e.engine}>
                  <td>{e.engine}</td>
                  <td>{e.available ? <span className="tag ok">Available{e.source ? ` (${e.source})` : ""}</span> : <span className="tag bad">Not found</span>}</td>
                  <td className="small">{e.version ?? "—"}</td>
                  <td className="small ellipsis" title={e.path ?? e.detail ?? ""}>
                    {e.path ?? e.detail ?? "—"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <p className="muted small">
            {info?.routes_usable} of {info?.routes_total} routes usable now. Configuration: <code>{info?.config_path}</code>
          </p>
        </fieldset>

        <fieldset className="card wide">
          <legend>Shell integration</legend>
          <p className="muted small">
            Adds “Convert with Ultimate File Converter” to your file manager’s context menu for your user account only. It just opens the selected files in this window. The command-line
            equivalents are <code>--install-shell-integration</code> and <code>--uninstall-shell-integration</code>.
          </p>
          {shell && shell.length === 0 && <p className="small">Not available on this platform.</p>}
          {shell && shell.length > 0 && (
            <>
              <ul className="small plain" aria-label="Context menu registration">
                {shell.map((i) => (
                  <li key={i.id}>
                    <strong>{i.name}</strong>: {i.installed ? "registered" : "not registered"}
                    {!i.detected && <span className="muted"> (file manager not detected)</span>}
                  </li>
                ))}
              </ul>
              <div className="row">
                <button type="button" disabled={shellBusy || (shellInstalled && shell.every((i) => i.installed))} onClick={() => setShellEnabled(true)}>
                  {shellInstalled ? "Repair registration" : "Add to context menu"}
                </button>
                <button type="button" disabled={shellBusy || !shellInstalled} onClick={() => setShellEnabled(false)}>
                  Remove from context menu
                </button>
              </div>
            </>
          )}
        </fieldset>

        <fieldset className="card wide">
          <legend>About and licences</legend>
          <p className="small">
            Ultimate File Converter {info?.version} ({info?.os}/{info?.arch}). MIT licence. Bundled components and their licences are listed in THIRD-PARTY-NOTICES, installed next to the application. No AI
            features, telemetry, accounts or advertising.
          </p>
        </fieldset>
      </div>
    </section>
  );
}
