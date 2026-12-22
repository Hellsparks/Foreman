/**
 * Settings → Slicing: the OrcaSlicer Foreman slices with (found, version, how;
 * re-scan; a manual path), presets (copy from this computer's Orca, upload a file),
 * and each printer's profile per nozzle size (machine preset, default and allowed
 * qualities, the swatch quality). The owner's Orca folders are only ever read.
 */
import { createContext, useCallback, useContext, useEffect, useMemo, useState } from "react";
import { api, type PrinterWithStatus } from "../api/client";
import { slicing, type GcodeView, type MappingView, type PresetEntry, type PrinterGcode, type PrinterMapping } from "../api/slicing";
import StatusChip from "../ui/StatusChip";
import Select from "../ui/Select";
import SuggestInput from "../ui/SuggestInput";
import Checkbox from "../ui/Checkbox";
import { SUGGESTED_BY, suggestionOf } from "./slicerLogic";
import type { NozzleView } from "../api/types/NozzleView";
import type { SlicingStatus } from "../api/types/SlicingStatus";
import "./slicer.css";
import "./SlicingSettings.css";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Every machine preset's name: what the nozzle editors' profile fields suggest. */
const Machines = createContext<string[]>([]);

export default function SlicingSettings() {
  const [status, setStatus] = useState<SlicingStatus | null>(null);
  const [path, setPath] = useState("");
  const [presets, setPresets] = useState<PresetEntry[]>([]);
  const [printers, setPrinters] = useState<PrinterWithStatus[]>([]);
  const [msg, setMsg] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  const load = useCallback(() => {
    slicing.status().then(
      (s) => {
        setStatus(s);
        setPath(s.orca_path ?? "");
      },
      (e) => setError(errText(e)),
    );
    slicing.presets().then(setPresets, () => {});
  }, []);
  useEffect(() => {
    load();
    api.listPrinters().then(setPrinters, (e) => setError(errText(e)));
  }, [load]);

  const run = async (f: () => Promise<string>) => {
    setBusy(true);
    setError("");
    setMsg("");
    try {
      setMsg(await f());
      load();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const machines = useMemo(() => presets.filter((p) => p.kind === "machine").map((p) => p.name).sort(), [presets]);
  const processes = useMemo(() => presets.filter((p) => p.kind === "process").map((p) => p.name), [presets]);
  const o = status?.orca;

  return (
    <section aria-labelledby="slicing-heading" className="ss">
      <h2 id="slicing-heading" className="slicer-h2">
        Slicing (OrcaSlicer)
      </h2>
      <p className="slicer-muted">Foreman slices with an OrcaSlicer installed on this server. It only reads your own Orca folders.</p>
      {error && (
        <p role="alert" className="slicer-error">
          {error}
        </p>
      )}
      {msg && (
        <p role="status" className="slicer-muted">
          {msg}
        </p>
      )}

      <div className="slicer-box" role="group" aria-label="OrcaSlicer">
        <h3 className="slicer-h3">OrcaSlicer</h3>
        {!status ? (
          <p className="slicer-muted">Looking…</p>
        ) : o?.found ? (
          <dl className="slicer-sends">
            <dt>Found</dt>
            <dd>
              OrcaSlicer {o.version} · {o.how}
            </dd>
            <dt>Profiles</dt>
            <dd>
              {status.preset_count} presets{status.profiles_version ? ` (Orca ${status.profiles_version})` : ""}
            </dd>
            <dt>Now</dt>
            <dd>{status.running ? "Slicing" : "Idle"}{status.queued ? ` · ${status.queued} waiting` : ""}</dd>
          </dl>
        ) : (
          <p className="slicer-error">Not found{o?.reason ? `: ${o.reason}` : "."} Foreman needs OrcaSlicer {o?.min_version ?? ""} or newer.</p>
        )}
        {o && o.candidates.length > 0 && (
          <details className="slicer-others">
            <summary>What was looked at ({o.candidates.length})</summary>
            <ul className="ss-list">
              {o.candidates.map((c, i) => (
                <li key={i}>
                  {c.how}: {c.outcome}
                </li>
              ))}
            </ul>
          </details>
        )}
        <div className="ss-row">
          <button type="button" className="ui-btn ui-btn--secondary" disabled={busy} onClick={() => void run(async () => ((await slicing.rescan()).found ? "Found it." : "Still not found."))}>
            Search again
          </button>
        </div>
        <label className="ss-field">
          <span className="slicer-muted">Program path (optional; searched first)</span>
          <span className="ss-row">
            <input className="ss-input" value={path} placeholder="/usr/bin/orca-slicer" onChange={(e) => setPath(e.target.value)} />
            <button type="button" className="ui-btn ui-btn--secondary" disabled={busy} onClick={() => void run(async () => ((await slicing.setOrcaPath(path)).found ? "Saved; found it." : "Saved; not found there."))}>
              Save path
            </button>
          </span>
        </label>
      </div>

      <div className="slicer-box" role="group" aria-label="Presets">
        <h3 className="slicer-h3">Presets</h3>
        <p className="slicer-muted">Orca's own presets come with it. Copy your own (they stay untouched in Orca), or upload a preset file or bundle.</p>
        <div className="ss-row">
          <button
            type="button"
            className="ui-btn ui-btn--secondary"
            disabled={busy}
            onClick={() =>
              void run(async () => {
                const r = await slicing.importPresets();
                return `Copied ${r.imported.length} preset${r.imported.length === 1 ? "" : "s"}${r.skipped.length ? `; skipped ${r.skipped.length}` : ""}.`;
              })
            }
          >
            Copy my presets from OrcaSlicer
          </button>
          <label className="ui-btn ui-btn--secondary ss-upload">
            Upload a preset…
            <input
              type="file"
              accept=".json,.orca_printer,.orca_filament,.zip"
              hidden
              onChange={(e) => {
                const f = e.target.files?.[0];
                e.target.value = "";
                if (f)
                  void run(async () => {
                    const r = await slicing.uploadPreset(f);
                    return r.imported.length ? `Added ${r.imported.map((p) => p.name).join(", ")}.` : `Nothing added${r.skipped.length ? `: ${r.skipped.join("; ")}` : "."}`;
                  });
              }}
            />
          </label>
        </div>
      </div>

      <h3 className="slicer-h3 ss-h3">Printers</h3>
      <p className="slicer-muted">Each nozzle size has its own Orca profile. Setting up one size also sets up the sizes Orca has for the same printer.</p>
      <Machines.Provider value={machines}>
        <PrinterList printers={printers} processes={processes} />
      </Machines.Provider>
      {printers.length === 0 && <p className="slicer-muted">Add a printer first.</p>}
    </section>
  );
}

/** One collapsed row per printer, those not set up first; one open at a time. */
function PrinterList({ printers, processes }: { printers: PrinterWithStatus[]; processes: string[] }) {
  const [views, setViews] = useState<Record<number, MappingView>>({});
  const [errors, setErrors] = useState<Record<number, string>>({});
  // "?printer=3" (from Send's "Start G-code settings") opens that printer's row.
  const [open, setOpen] = useState<number | null>(() => {
    const n = Number(new URLSearchParams(window.location.search).get("printer"));
    return Number.isFinite(n) && n > 0 ? n : null;
  });
  useEffect(() => {
    for (const p of printers)
      slicing.mapping(p.id).then(
        (v) => setViews((x) => ({ ...x, [p.id]: v })),
        (e) => setErrors((x) => ({ ...x, [p.id]: errText(e) })),
      );
  }, [printers]);
  const setUp = (id: number) => views[id]?.nozzles.some((n) => n.mapping) ?? false;
  // Not set up first, then by name; the order is kept while one is edited.
  const order = useMemo(
    () => [...printers].sort((a, b) => Number(setUp(a.id)) - Number(setUp(b.id)) || a.name.localeCompare(b.name)),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [printers, Object.keys(views).length],
  );
  const put = (id: number, v: MappingView) => {
    setViews((x) => ({ ...x, [id]: v }));
    setErrors((x) => ({ ...x, [id]: "" }));
  };
  return (
    <ul className="ss-printers" aria-label="Printers">
      {order.map((p) => (
        <PrinterRow
          key={p.id}
          printer={p}
          view={views[p.id] ?? null}
          error={errors[p.id] ?? ""}
          open={open === p.id}
          onToggle={() => setOpen(open === p.id ? null : p.id)}
          processes={processes}
          onView={(v) => put(p.id, v)}
          onError={(e) => setErrors((x) => ({ ...x, [p.id]: e }))}
        />
      ))}
    </ul>
  );
}

function PrinterRow({
  printer,
  view,
  error,
  open,
  onToggle,
  processes,
  onView,
  onError,
}: {
  printer: PrinterWithStatus;
  view: MappingView | null;
  error: string;
  open: boolean;
  onToggle: () => void;
  processes: string[];
  onView: (v: MappingView) => void;
  onError: (e: string) => void;
}) {
  const [busy, setBusy] = useState(false);
  const s = summaryOf(view);
  const sug = suggestionOf(view);
  const bodyId = `ss-printer-${printer.id}`;
  const useIt = async () => {
    if (!sug) return;
    setBusy(true);
    try {
      onView(await slicing.putMapping(printer.id, sug.mapping));
    } catch (e) {
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <li className="ss-printer" data-setup={s.setUp ? "yes" : "no"}>
      <div className="ss-printer__head">
        <button type="button" className="ss-printer__toggle" aria-expanded={open} aria-controls={bodyId} onClick={onToggle}>
          <span className="ss-printer__caret" aria-hidden="true">
            {open ? "▾" : "▸"}
          </span>
          <span className="ss-printer__name">{printer.name}</span>
          <span className="ss-printer__sum">{view ? s.text : "Loading…"}</span>
          <StatusChip tone={s.setUp ? "ok" : "warn"} symbol={s.setUp ? "●" : "○"} word={s.setUp ? "Set up" : "Not set up"} />
        </button>
        {!s.setUp && sug && (
          <span className="ss-printer__sug">
            <span className="slicer-muted">
              Suggested: <strong>{sug.mapping.machine_preset}</strong> (from {SUGGESTED_BY[sug.by]})
            </span>
            <button type="button" className="ui-btn ui-btn--primary ui-btn--small" disabled={busy} onClick={() => void useIt()}>
              Use it
            </button>
          </span>
        )}
      </div>
      {error && <p className="slicer-error">{error}</p>}
      {open && (
        <div id={bodyId} className="ss-printer__body">
          <p className="slicer-muted">{view?.installed != null ? `${view.installed} mm nozzle fitted.` : "The printer reports no nozzle size."}</p>
          {view?.nozzles.map((n) => (
            <NozzleEditor key={n.nozzle} printerId={printer.id} nv={n} processes={processes} onView={onView} onError={onError} />
          ))}
          {s.setUp && <GcodeEditor printerId={printer.id} nozzle={view?.current ?? null} />}
        </div>
      )}
    </li>
  );
}

/** "A1 machine · 3 nozzles · 0.20mm Standard @BBL A1 default" or "Not set up". */
export function summaryOf(view: MappingView | null): { setUp: boolean; text: string } {
  const mapped = view?.nozzles.filter((n) => n.mapping) ?? [];
  if (!mapped.length) return { setUp: false, text: "Not set up" };
  const cur = mapped.find((n) => Math.abs(n.nozzle - (view?.current ?? 0)) < 0.001) ?? mapped[0];
  const m = cur.mapping!;
  return {
    setUp: true,
    text: [m.machine_preset, `${mapped.length} nozzle${mapped.length === 1 ? "" : "s"}`, m.default_process ? `${m.default_process} default` : null]
      .filter(Boolean)
      .join(" · "),
  };
}

/** Start / end G-code for one printer: the preset's, or the printer's own; offers
 *  the printer's own macro names when the G-code calls one it lacks. */
function GcodeEditor({ printerId, nozzle }: { printerId: number; nozzle: number | null }) {
  const [v, setV] = useState<GcodeView | null>(null);
  const [start, setStart] = useState("");
  const [end, setEnd] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [msg, setMsg] = useState("");
  const show = (g: GcodeView) => {
    setV(g);
    setStart(g.saved.start ?? g.preset_start ?? "");
    setEnd(g.saved.end ?? g.preset_end ?? "");
  };
  useEffect(() => {
    slicing.gcode(printerId, nozzle).then(show, (e) => setError(errText(e)));
  }, [printerId, nozzle]);
  const save = async (g: PrinterGcode, done: string) => {
    setBusy(true);
    setError("");
    setMsg("");
    try {
      show(await slicing.putGcode(printerId, g));
      setMsg(done);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };
  // Saved only when it differs from the preset's own.
  const own = (text: string, preset: string | null) => (text.trim() === (preset ?? "").trim() ? null : text);
  const fixable = v && (v.fixed_start || v.fixed_end);
  return (
    <details className="slicer-others ss-gcode">
      <summary>
        Start / end G-code{v ? (v.saved.start || v.saved.end ? " · this printer's own" : " · the preset's") : ""}
        {v?.problem ? " · needs a fix" : ""}
      </summary>
      {!v && !error && <p className="slicer-muted">Reading the preset…</p>}
      {error && <p className="slicer-error">{error}</p>}
      {v?.problem && (
        <div className="ss-gcode__warn" role="alert">
          <span>{v.problem}</span>
          {fixable && (
            <button
              type="button"
              className="ui-btn ui-btn--primary ui-btn--small"
              disabled={busy}
              onClick={() =>
                void save(
                  { start: own(v.fixed_start ?? start, v.preset_start), end: own(v.fixed_end ?? end, v.preset_end) },
                  "Now uses the printer's own macros. Slice again for files made before.",
                )
              }
            >
              Use the printer's own macros
            </button>
          )}
        </div>
      )}
      {v && (
        <>
          {v.macros.length > 0 && <p className="slicer-muted">Macros on the printer: {v.macros.join(", ")}</p>}
          <label className="ss-field">
            <span className="slicer-muted">Start G-code</span>
            <textarea className="ss-input ss-code" rows={6} value={start} spellCheck={false} onChange={(e) => setStart(e.target.value)} />
          </label>
          <label className="ss-field">
            <span className="slicer-muted">End G-code</span>
            <textarea className="ss-input ss-code" rows={3} value={end} spellCheck={false} onChange={(e) => setEnd(e.target.value)} />
          </label>
          <div className="ss-row">
            <button
              type="button"
              className="ui-btn ui-btn--primary"
              disabled={busy}
              onClick={() => void save({ start: own(start, v.preset_start), end: own(end, v.preset_end) }, "Saved.")}
            >
              Save G-code
            </button>
            {(v.saved.start || v.saved.end) && (
              <button type="button" className="ui-btn ui-btn--secondary" disabled={busy} onClick={() => void save({ start: null, end: null }, "Back to the preset's own.")}>
                Use the preset's
              </button>
            )}
            {msg && <span role="status" className="slicer-muted">{msg}</span>}
          </div>
        </>
      )}
    </details>
  );
}

function NozzleEditor({
  printerId,
  nv,
  processes,
  onView,
  onError,
}: {
  printerId: number;
  nv: NozzleView;
  processes: string[];
  onView: (v: MappingView) => void;
  onError: (e: string) => void;
}) {
  const start: PrinterMapping | null = nv.mapping ?? nv.suggestion;
  const [m, setM] = useState<PrinterMapping>(
    start ?? { machine_preset: "", nozzle: nv.nozzle, default_process: null, allowed_processes: [], swatch_process: null },
  );
  useEffect(() => {
    const s = nv.mapping ?? nv.suggestion;
    if (s) setM(s);
  }, [nv.mapping, nv.suggestion]);
  const [busy, setBusy] = useState(false);
  const machines = useContext(Machines);
  const fit = nv.processes.length ? nv.processes : processes;
  const save = async () => {
    setBusy(true);
    try {
      onView(await slicing.putMapping(printerId, { ...m, nozzle: nv.nozzle }));
    } catch (e) {
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };
  const remove = async () => {
    setBusy(true);
    try {
      onView(await slicing.deleteMapping(printerId, nv.nozzle));
    } catch (e) {
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };
  const toggleAllowed = (p: string) =>
    setM((x) => ({ ...x, allowed_processes: x.allowed_processes.includes(p) ? x.allowed_processes.filter((a) => a !== p) : [...x.allowed_processes, p] }));
  return (
    <fieldset className={`ss-nozzle${nv.mapping ? "" : " ss-nozzle--off"}`}>
      <legend className="ss-nozzle__title">
        {nv.installed ? "● " : ""}
        {nv.nozzle} mm nozzle {nv.mapping ? "" : nv.suggestion ? "· suggested, not saved" : "· not set up"}
      </legend>
      <label className="ss-field">
        <span className="slicer-muted">Printer profile (Orca machine preset)</span>
        <SuggestInput className="ss-input" suggestions={machines} value={m.machine_preset} onChange={(machine_preset) => setM({ ...m, machine_preset })} />
      </label>
      <label className="ss-field">
        <span className="slicer-muted">Default quality</span>
        <Select
          aria-label="Default quality"
          block
          value={m.default_process ?? ""}
          onChange={(v: string) => setM({ ...m, default_process: v || null })}
          options={[{ value: "", label: "First that fits" }, ...fit.map((p) => ({ value: p, label: p }))]}
        />
      </label>
      <label className="ss-field">
        <span className="slicer-muted">Swatch quality (Make swatch)</span>
        <Select
          aria-label="Swatch quality"
          block
          value={m.swatch_process ?? ""}
          onChange={(v: string) => setM({ ...m, swatch_process: v || null })}
          options={[{ value: "", label: "Same as default" }, ...fit.map((p) => ({ value: p, label: p }))]}
        />
      </label>
      {nv.processes.length > 0 && (
        <details className="slicer-others">
          <summary>
            Qualities offered: {m.allowed_processes.length ? `${m.allowed_processes.length} picked` : `all ${nv.processes.length} that fit`}
          </summary>
          <ul className="ss-list ss-checks">
            {nv.processes.map((p) => (
              <li key={p}>
                <Checkbox compact checked={m.allowed_processes.includes(p)} onChange={() => toggleAllowed(p)}>
                  {p}
                </Checkbox>
              </li>
            ))}
          </ul>
        </details>
      )}
      <div className="ss-row">
        <button type="button" className="ui-btn ui-btn--primary" disabled={busy || !m.machine_preset} onClick={() => void save()}>
          {nv.mapping ? "Save" : "Set up"}
        </button>
        {nv.mapping && (
          <button type="button" className="ui-btn ui-btn--secondary" disabled={busy} onClick={() => void remove()}>
            Remove
          </button>
        )}
      </div>
    </fieldset>
  );
}
