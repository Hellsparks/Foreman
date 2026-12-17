/**
 * Settings → Slicing: the OrcaSlicer Foreman slices with (found, version, how;
 * re-scan; a manual path), presets (copy from this computer's Orca, upload a file),
 * and each printer's profile per nozzle size (machine preset, default and allowed
 * qualities, the swatch quality). The owner's Orca folders are only ever read.
 */
import { useCallback, useEffect, useMemo, useState } from "react";
import { api, type PrinterWithStatus } from "../api/client";
import { slicing, type MappingView, type PresetEntry, type PrinterMapping } from "../api/slicing";
import type { NozzleView } from "../api/types/NozzleView";
import type { SlicingStatus } from "../api/types/SlicingStatus";
import "./slicer.css";
import "./SlicingSettings.css";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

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
      <datalist id="ss-machines">
        {machines.map((m) => (
          <option key={m} value={m} />
        ))}
      </datalist>
      {printers.map((p) => (
        <PrinterMappings key={p.id} printer={p} processes={processes} />
      ))}
      {printers.length === 0 && <p className="slicer-muted">Add a printer first.</p>}
    </section>
  );
}

function PrinterMappings({ printer, processes }: { printer: PrinterWithStatus; processes: string[] }) {
  const [view, setView] = useState<MappingView | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    slicing.mapping(printer.id).then(setView, (e) => setError(errText(e)));
  }, [printer.id]);
  const anyMapped = view?.nozzles.some((n) => n.mapping) ?? false;
  return (
    <div className="slicer-box" role="group" aria-label={printer.name}>
      <h3 className="slicer-h3">
        {printer.name}
        <span className="slicer-muted">
          {" "}
          · {view?.installed != null ? `${view.installed} mm nozzle fitted` : "reports no nozzle"}
          {anyMapped ? "" : " · not set up"}
        </span>
      </h3>
      {error && <p className="slicer-error">{error}</p>}
      {!view && !error && <p className="slicer-muted">Loading…</p>}
      {view?.nozzles.map((n) => (
        <NozzleEditor
          key={n.nozzle}
          printerId={printer.id}
          nv={n}
          processes={processes}
          onView={(v) => {
            setView(v);
            setError("");
          }}
          onError={setError}
        />
      ))}
    </div>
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
        <input className="ss-input" list="ss-machines" value={m.machine_preset} onChange={(e) => setM({ ...m, machine_preset: e.target.value })} />
      </label>
      <label className="ss-field">
        <span className="slicer-muted">Default quality</span>
        <select className="ss-input" value={m.default_process ?? ""} onChange={(e) => setM({ ...m, default_process: e.target.value || null })}>
          <option value="">First that fits</option>
          {fit.map((p) => (
            <option key={p} value={p}>
              {p}
            </option>
          ))}
        </select>
      </label>
      <label className="ss-field">
        <span className="slicer-muted">Swatch quality (Make swatch)</span>
        <select className="ss-input" value={m.swatch_process ?? ""} onChange={(e) => setM({ ...m, swatch_process: e.target.value || null })}>
          <option value="">Same as default</option>
          {fit.map((p) => (
            <option key={p} value={p}>
              {p}
            </option>
          ))}
        </select>
      </label>
      {nv.processes.length > 0 && (
        <details className="slicer-others">
          <summary>
            Qualities offered: {m.allowed_processes.length ? `${m.allowed_processes.length} picked` : `all ${nv.processes.length} that fit`}
          </summary>
          <ul className="ss-list ss-checks">
            {nv.processes.map((p) => (
              <li key={p}>
                <label>
                  <input type="checkbox" checked={m.allowed_processes.includes(p)} onChange={() => toggleAllowed(p)} /> {p}
                </label>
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
