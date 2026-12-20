import { useEffect, useMemo, useState } from "react";
import { api, CATEGORY_LABEL, FIDELITY_LABEL, type FormatInfo, type RouteInfo } from "../api";
import { useStore } from "../App";

export function FormatsView() {
  const { config } = useStore();
  const [formats, setFormats] = useState<FormatInfo[]>([]);
  const [routes, setRoutes] = useState<RouteInfo[]>([]);
  const [query, setQuery] = useState("");
  const [sel, setSel] = useState<string | null>(null);

  useEffect(() => {
    api.listFormats().then(setFormats);
    api.listRoutes().then(setRoutes);
  }, [config]);

  const q = query.trim().toLowerCase();
  const shown = formats.filter((f) => !q || f.name.toLowerCase().includes(q) || f.id.includes(q) || f.extensions.some((e) => e.includes(q)));
  const byCat = useMemo(() => {
    const m = new Map<string, FormatInfo[]>();
    for (const f of shown) m.set(f.category, [...(m.get(f.category) ?? []), f]);
    return [...m.entries()];
  }, [shown]);
  const out = routes.filter((r) => r.from === sel);
  const inc = routes.filter((r) => r.to === sel && r.from !== "bin");

  return (
    <section className="view" aria-labelledby="fmt-h">
      <header className="view-head">
        <h1 id="fmt-h">Formats</h1>
        <input className="search" type="search" placeholder="Search formats or extensions" aria-label="Search formats" value={query} onChange={(e) => setQuery(e.target.value)} />
      </header>
      <p className="muted small">
        {formats.length} formats, {routes.filter((r) => r.class === "standard").length} standard and {routes.filter((r) => r.class === "experimental").length} experimental routes. Engine availability is
        shown per route.
      </p>
      <div className="split">
        <div className="panel scroll">
          {byCat.map(([cat, fs]) => (
            <div key={cat} className="target-group">
              <h3>{CATEGORY_LABEL[cat] ?? cat}</h3>
              <div className="chips">
                {fs.map((f) => (
                  <button key={f.id} className={sel === f.id ? "chip selected" : "chip"} aria-pressed={sel === f.id} onClick={() => setSel(f.id)}>
                    {f.name}
                    <span className="mini">{f.read && f.write ? "read/write" : f.read ? "read" : "write"}</span>
                  </button>
                ))}
              </div>
            </div>
          ))}
        </div>
        <div className="panel scroll">
          {!sel ? (
            <p className="muted">Choose a format to see its conversions.</p>
          ) : (
            <>
              <h2 className="panel-title">{formats.find((f) => f.id === sel)?.name}</h2>
              <p className="muted small">Extensions: {formats.find((f) => f.id === sel)?.extensions.map((e) => "." + e).join(" ")}</p>
              <RouteTable title={`Converts to (${out.length})`} routes={out} side="to" />
              <RouteTable title={`Created from (${inc.length})`} routes={inc} side="from" />
            </>
          )}
        </div>
      </div>
    </section>
  );
}

function RouteTable({ title, routes, side }: { title: string; routes: RouteInfo[]; side: "to" | "from" }) {
  if (!routes.length) return null;
  return (
    <>
      <h3>{title}</h3>
      <table className="table compact">
        <thead>
          <tr>
            <th scope="col">{side === "to" ? "Target" : "Source"}</th>
            <th scope="col">Engine</th>
            <th scope="col">Fidelity</th>
            <th scope="col">Status</th>
          </tr>
        </thead>
        <tbody>
          {routes.map((r) => (
            <tr key={r.id} title={r.description}>
              <td>
                {(side === "to" ? r.to : r.from).toUpperCase()} {r.class === "experimental" && <span className="tag exp">Exp.</span>}
              </td>
              <td>{r.engine_label}</td>
              <td>{FIDELITY_LABEL[r.fidelity].split(" ")[0]}</td>
              <td>
                {!r.engine_available ? (
                  <span className="tag bad">Engine missing</span>
                ) : r.state === "enabled" ? (
                  <span className="tag ok">Available</span>
                ) : r.state === "disabled" ? (
                  <span className="tag">Off</span>
                ) : (
                  <span className="tag">Experimental off</span>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </>
  );
}
