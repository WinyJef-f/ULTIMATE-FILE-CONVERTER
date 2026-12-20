import { useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api, baseName, dirName, errorText, type ToolRequest, type ToolResult } from "../api";

type ToolId = "pdf_merge" | "pdf_split" | "pdf_images" | "strip_metadata" | "resize" | "extract" | "checksum";

const TOOLS: { id: ToolId; title: string; text: string; filters?: { name: string; extensions: string[] }[]; multi: boolean }[] = [
  { id: "pdf_merge", title: "Merge PDFs", text: "Combine PDFs, in the order listed, into one document.", filters: [{ name: "PDF", extensions: ["pdf"] }], multi: true },
  { id: "pdf_split", title: "Split PDF", text: "Save every page, or chosen page ranges, as separate PDFs.", filters: [{ name: "PDF", extensions: ["pdf"] }], multi: false },
  { id: "pdf_images", title: "PDF to images", text: "Render every page, or chosen pages, as PNG or JPEG images.", filters: [{ name: "PDF", extensions: ["pdf"] }], multi: false },
  {
    id: "strip_metadata",
    title: "Remove metadata",
    text: "Remove EXIF (camera, location), XMP, IPTC and comments from JPEG, PNG and WebP without re-compressing.",
    filters: [{ name: "Images", extensions: ["jpg", "jpeg", "png", "webp"] }],
    multi: true,
  },
  { id: "resize", title: "Resize images", text: "Shrink images to fit a maximum size. Keeps format and proportions; never enlarges.", multi: true },
  { id: "extract", title: "Extract archives", text: "Unpack ZIP, TAR (gz/bz2/xz/zst) and 7z into a new folder. Unsafe paths and links are refused.", multi: true },
  { id: "checksum", title: "Checksums", text: "Compute SHA-256 checksums to verify files.", multi: true },
];

export function ToolsView() {
  const [tool, setTool] = useState<ToolId>("pdf_merge");
  const [files, setFiles] = useState<string[]>([]);
  const [pages, setPages] = useState("");
  const [keepIcc, setKeepIcc] = useState(true);
  const [maxW, setMaxW] = useState(1920);
  const [maxH, setMaxH] = useState(0);
  const [imgFormat, setImgFormat] = useState<"png" | "jpeg">("png");
  const [dpi, setDpi] = useState(150);
  const [busy, setBusy] = useState(false);
  const [results, setResults] = useState<ToolResult[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const def = TOOLS.find((t) => t.id === tool)!;

  const choose = async () => {
    const r = await open({ multiple: def.multi, filters: def.filters, title: def.title });
    if (!r) return;
    const list = Array.isArray(r) ? r : [r];
    setFiles((f) => (def.multi ? [...f, ...list.filter((x) => !f.includes(x))] : list));
    setResults(null);
  };

  const move = (i: number, d: number) =>
    setFiles((f) => {
      const n = [...f];
      const j = i + d;
      if (j < 0 || j >= n.length) return f;
      [n[i], n[j]] = [n[j], n[i]];
      return n;
    });

  const run = async () => {
    if (!files.length) return;
    setError(null);
    let req: ToolRequest;
    const outDir = dirName(files[0]);
    switch (tool) {
      case "pdf_merge": {
        const out = await save({ title: "Save merged PDF", defaultPath: `${outDir}/merged.pdf`, filters: [{ name: "PDF", extensions: ["pdf"] }] });
        if (!out) return;
        req = { tool, inputs: files, output: out };
        break;
      }
      case "pdf_split":
        req = { tool, input: files[0], pages: pages.trim() || null, output_dir: outDir };
        break;
      case "pdf_images":
        req = { tool, input: files[0], pages: pages.trim() || null, format: imgFormat, dpi, output_dir: outDir };
        break;
      case "strip_metadata":
        req = { tool, inputs: files, keep_icc: keepIcc, output_dir: outDir };
        break;
      case "resize":
        req = { tool, inputs: files, max_width: maxW, max_height: maxH, output_dir: outDir };
        break;
      case "extract": {
        const d = await open({ directory: true, title: "Extract into folder", defaultPath: outDir });
        if (typeof d !== "string") return;
        req = { tool, inputs: files, output_dir: d };
        break;
      }
      default:
        req = { tool: "checksum", inputs: files };
    }
    setBusy(true);
    try {
      setResults(await api.runTool(req));
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="view" aria-labelledby="tools-h">
      <header className="view-head">
        <h1 id="tools-h">File Tools</h1>
      </header>
      <div className="tools">
        <div className="tool-list" role="tablist" aria-label="Tools" aria-orientation="vertical">
          {TOOLS.map((t) => (
            <button
              key={t.id}
              role="tab"
              aria-selected={tool === t.id}
              className={tool === t.id ? "tool-tab active" : "tool-tab"}
              onClick={() => {
                setTool(t.id);
                setFiles([]);
                setResults(null);
                setError(null);
              }}
            >
              {t.title}
            </button>
          ))}
        </div>
        <div className="panel" role="tabpanel" aria-label={def.title}>
          <h2 className="panel-title">{def.title}</h2>
          <p className="muted">{def.text}</p>
          <div className="row">
            <button onClick={choose}>{def.multi ? "Add files…" : "Choose file…"}</button>
            {files.length > 0 && (
              <button className="ghost" onClick={() => setFiles([])}>
                Clear
              </button>
            )}
          </div>
          {files.length > 0 && (
            <ol className="file-list">
              {files.map((f, i) => (
                <li key={f} title={f}>
                  <span className="ellipsis">{baseName(f)}</span>
                  {tool === "pdf_merge" && (
                    <>
                      <button className="ghost small" aria-label={`Move ${baseName(f)} up`} onClick={() => move(i, -1)} disabled={i === 0}>
                        ↑
                      </button>
                      <button className="ghost small" aria-label={`Move ${baseName(f)} down`} onClick={() => move(i, 1)} disabled={i === files.length - 1}>
                        ↓
                      </button>
                    </>
                  )}
                  <button className="ghost small" aria-label={`Remove ${baseName(f)}`} onClick={() => setFiles((x) => x.filter((y) => y !== f))}>
                    ×
                  </button>
                </li>
              ))}
            </ol>
          )}
          {tool === "pdf_split" && (
            <div className="field">
              <label htmlFor="pages">Pages (optional)</label>
              <input id="pages" placeholder="e.g. 1-3, 5, 8-" value={pages} onChange={(e) => setPages(e.target.value)} />
              <small className="muted">Empty: one PDF per page.</small>
            </div>
          )}
          {tool === "pdf_images" && (
            <>
              <div className="field">
                <label htmlFor="img-pages">Pages (optional)</label>
                <input id="img-pages" placeholder="e.g. 1-3, 5, 8-" value={pages} onChange={(e) => setPages(e.target.value)} />
                <small className="muted">Empty: every page.</small>
              </div>
              <div className="row">
                <div className="field">
                  <label htmlFor="img-format">Format</label>
                  <select id="img-format" value={imgFormat} onChange={(e) => setImgFormat(e.target.value as "png" | "jpeg")}>
                    <option value="png">PNG (lossless)</option>
                    <option value="jpeg">JPEG (smaller)</option>
                  </select>
                </div>
                <div className="field">
                  <label htmlFor="img-dpi">Resolution (DPI)</label>
                  <input id="img-dpi" type="number" min={36} max={600} value={dpi} onChange={(e) => setDpi(Math.min(600, Math.max(36, Number(e.target.value))))} />
                </div>
              </div>
            </>
          )}
          {tool === "strip_metadata" && (
            <label className="check">
              <input type="checkbox" checked={keepIcc} onChange={(e) => setKeepIcc(e.target.checked)} /> Keep colour profile (recommended)
            </label>
          )}
          {tool === "resize" && (
            <div className="row">
              <div className="field">
                <label htmlFor="mw">Max width (px)</label>
                <input id="mw" type="number" min={0} value={maxW} onChange={(e) => setMaxW(Math.max(0, Number(e.target.value)))} />
              </div>
              <div className="field">
                <label htmlFor="mh">Max height (px)</label>
                <input id="mh" type="number" min={0} value={maxH} onChange={(e) => setMaxH(Math.max(0, Number(e.target.value)))} />
              </div>
              <small className="muted">0 = no limit</small>
            </div>
          )}
          <div className="row">
            <button className="primary" onClick={run} disabled={busy || files.length < (tool === "pdf_merge" ? 2 : 1)}>
              {busy ? "Working…" : "Run"}
            </button>
            {tool !== "checksum" && tool !== "pdf_merge" && tool !== "extract" && files.length > 0 && <span className="muted small">Results are saved next to the originals.</span>}
          </div>
          {error && (
            <div className="alert error" role="alert">
              {error}
            </div>
          )}
          {results && (
            <ul className="results" aria-label="Results">
              {results.map((r, i) => (
                <li key={i} className={r.ok ? "ok" : "bad"}>
                  <strong>{baseName(r.input)}</strong>{" "}
                  {r.ok ? <ResultText r={r.result!} /> : <span>{r.error!.message}</span>}
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>
    </section>
  );
}

function ResultText({ r }: { r: Record<string, unknown> }) {
  if (typeof r.sha256 === "string") return <code className="hash">{r.sha256}</code>;
  const out = (r.output as string | undefined) ?? (r.outputs as string[] | undefined)?.[0];
  const extra = [
    r.pages != null ? `${r.pages} pages` : null,
    Array.isArray(r.outputs) ? `${(r.outputs as string[]).length} files` : null,
    r.files != null ? `${r.files} files` : null,
    Array.isArray(r.removed) ? ((r.removed as string[]).length ? `removed ${(r.removed as string[]).join(", ")}` : "nothing to remove") : null,
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <span>
      → {out ? baseName(out) : ""} {extra && <span className="muted">({extra})</span>}{" "}
      {out && (
        <button className="ghost small" onClick={() => revealItemInDir(out)}>
          Show in folder
        </button>
      )}
    </span>
  );
}
