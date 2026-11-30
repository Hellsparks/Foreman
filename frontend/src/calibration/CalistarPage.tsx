/**
 * Tools → Calibration → Calistar (docs/08): one page.
 * Star size · printer · filament → (optionally print the star) → measure → live skew,
 * shrinkage and error estimate → Apply skew → printer / Apply shrinkage → filament.
 * Maths: ./calistarMath.ts (Calistar worksheet port). Applies reuse the existing
 * calibration endpoints. Readings are kept in this browser per star size.
 */
import { useCallback, useEffect, useId, useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { calibrationApi, type CalModel, type ShrinkFilament, type SkewPreview, type SkewPrinter } from "../api/calibration";
import { filamentApi, type FilamentRow } from "../api/filaments";
import { send, type CompatResult, type LibraryEntry } from "../api/library";
import { isManualSwaps } from "../api/projects";
import { useFilament } from "../filament/policy";
import { pct, pickSliced } from "./calLogic";
import { FilamentPicker, type FilamentOption } from "../ui";
import MacroSection from "./MacroSection";
import StarMeasure from "./StarMeasure";
import { ApplyFlow, ExtrusionTile, flowEstimate, useStarSlices } from "./ExtrusionResult";
import {
  dimensionality,
  emptyReadings,
  extrusion,
  klipperSkew,
  type Readings,
  ROW_KINDS,
  rows,
  significance,
  skew,
  spans,
} from "./calistarMath";

type Toast = (text: string) => void;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

const STORE = "foreman.calistar";

function loadReadings(id: string, m: number): Readings {
  try {
    const raw = localStorage.getItem(`${STORE}.${id}`);
    if (raw) {
      const r = JSON.parse(raw) as Readings;
      const base = emptyReadings(m);
      for (const { kind } of ROW_KINDS) base[kind] = base[kind].map((row, i) => r[kind]?.[i]?.slice(0, 3) ?? row);
      return base;
    }
  } catch {
    /* ignore a bad saved value */
  }
  return emptyReadings(m);
}

function fmt(v: number, d = 3): string {
  return `${v >= 0 ? "+" : "−"}${Math.abs(v).toFixed(d)}`;
}

export default function CalistarPage({ printers, filaments, onChanged, toast, onError }: {
  printers: SkewPrinter[];
  filaments: ShrinkFilament[];
  onChanged: () => Promise<void>;
  toast: Toast;
  onError: (e: string | null) => void;
}) {
  const [models, setModels] = useState<CalModel[] | null>(null);
  const [modelId, setModelId] = useState(() => localStorage.getItem(`${STORE}.size`) ?? "calistar_120x3");
  const [printerId, setPrinterId] = useState<number | null>(null);
  const [filamentId, setFilamentId] = useState<number | null>(null);
  const [readings, setReadings] = useState<Readings | null>(null);
  const [caliperErr, setCaliperErr] = useState("0.01");
  const [oldOn, setOldOn] = useState(false);
  const [ack, setAck] = useState(false);
  const [preview, setPreview] = useState<SkewPreview | null>(null);
  const [busy, setBusy] = useState(false);
  const [filRows, setFilRows] = useState<FilamentRow[]>([]);
  const filLabel = useId();
  // Doc 07 §A: with tracking Off there are no filament records to pick or write to.
  const { filamentRecords } = useFilament();

  useEffect(() => {
    // Colour layout and grams left for the picker; the picker still works without them.
    if (!filamentRecords) return setFilRows([]);
    filamentApi.filaments().then(setFilRows, () => setFilRows([]));
  }, [filaments, filamentRecords]);
  const filOptions = useMemo<FilamentOption[]>(
    () =>
      filaments.map((f) => {
        const row = filRows.find((r) => r.id === f.id);
        return {
          id: f.id,
          name: f.name,
          vendor: f.vendor,
          material: f.material,
          colours: row?.colours ?? f.colours,
          colour_kind: row?.colour_kind ?? null,
          grams_left: row ? row.grams_left : null,
          spool_count: row ? row.spool_count : null,
        };
      }),
    [filaments, filRows],
  );

  useEffect(() => {
    calibrationApi.models().then(setModels, (e) => onError(errText(e)));
  }, [onError]);
  useEffect(() => {
    if (printerId == null && printers[0]) setPrinterId((printers.find((p) => p.supported) ?? printers[0]).id);
  }, [printers, printerId]);
  useEffect(() => {
    if (filamentId == null && filaments[0]) setFilamentId(filaments[0].id);
  }, [filaments, filamentId]);

  const model = models?.find((m) => m.id === modelId) ?? models?.[0] ?? null;
  const m = model?.points ?? 0;
  const width = model?.width_mm ?? 0;
  useEffect(() => {
    if (!model) return;
    localStorage.setItem(`${STORE}.size`, model.id);
    setReadings(loadReadings(model.id, model.points));
  }, [model]);
  useEffect(() => {
    if (model && readings) localStorage.setItem(`${STORE}.${model.id}`, JSON.stringify(readings));
  }, [model, readings]);

  const slices = useStarSlices(model?.id, onError);
  const printer = printers.find((p) => p.id === printerId) ?? null;
  const filament = filaments.find((f) => f.id === filamentId) ?? null;
  const oldXy = printer?.applied?.planes.find((p) => p.plane === "XY") ?? null;
  useEffect(() => {
    setAck(false);
    setOldOn(false);
  }, [printerId]);

  const ce = Math.max(0, Number(caliperErr.replace(",", ".")) || 0);
  const res = useMemo(() => {
    if (!readings || !m) return null;
    const x = dimensionality([...rows(readings, "xo", width, m), ...rows(readings, "xi", width, m)], ce);
    const y = dimensionality([...rows(readings, "yo", width, m), ...rows(readings, "yi", width, m)], ce);
    const sk = skew(readings, width, m, ce);
    const xy = [x, y].filter((a) => a != null).map((a) => a!.err);
    const shrinkXy = xy.length ? Math.round((100 / (1 + xy.reduce((a, b) => a + b, 0) / xy.length)) * 1000) / 1000 : null;
    const klipper = sk ? klipperSkew(sk.alpha, oldOn && oldXy ? oldXy.degrees : 0) : null;
    return { x, y, sk, shrinkXy, klipper, ex: extrusion(readings, width, m, ce) };
  }, [readings, width, m, ce, oldOn, oldXy]);

  // Exact commands Apply would send (existing preview endpoint).
  const k = res?.klipper;
  useEffect(() => {
    if (!k) {
      setPreview(null);
      return;
    }
    const t = setTimeout(() => {
      calibrationApi.skewPreview([{ plane: "XY", ac: k.ac, bd: k.bd, ad: k.ad }]).then(setPreview, () => setPreview(null));
    }, 200);
    return () => clearTimeout(t);
  }, [k]);

  if (!models || !model || !readings) return <p className="tl-muted">Loading star sizes…</p>;

  const set = (kind: keyof Readings, i: number, j: number, v: string) => {
    const next = { ...readings, [kind]: readings[kind].map((row, ri) => (ri === i ? row.map((c, ci) => (ci === j ? v : c)) : row)) };
    setReadings(next);
  };

  const skewBlock = !printer
    ? "Pick a printer."
    : !printer.supported
      ? `${printer.name}: ${printer.unsupported ?? "no software skew correction"} — value shown only.`
      : printer.state !== "idle"
        ? `${printer.name} is ${printer.state ?? "offline"} — Foreman only sends this to an idle printer.`
        : null;

  const applySkew = async () => {
    if (!printer || !k) return;
    setBusy(true);
    try {
      const rec = await calibrationApi.saveMeasurement(printer.id, [{ plane: "XY", ac: k.ac, bd: k.bd, ad: k.ad }]);
      const r = await calibrationApi.apply(printer.id, rec.id);
      toast(`Skew saved on ${printer.name} as profile “foreman” · ${r.restarting ? "Klipper is restarting (SAVE_CONFIG)" : "done"}`);
      setAck(false);
      onError(null);
      await onChanged();
    } catch (e) {
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const shrinkInput = { x: spans(readings, "x", width, m), y: spans(readings, "y", width, m), z: [], cal_err: ce };
  const applyShrink = async () => {
    if (!filament) return;
    setBusy(true);
    try {
      const r = await calibrationApi.saveShrinkage(filament.id, shrinkInput, printer?.id ?? null);
      toast(`Saved on ${filament.name}: shrinkage_xy ${pct(r.result.shrinkage_xy)} (orcaslicer_config, used on the next slice)`);
      onError(null);
      await onChanged();
    } catch (e) {
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const applyFlow = async (flow: number) => {
    if (!filament) return;
    setBusy(true);
    try {
      const r = await calibrationApi.saveFlow(filament.id, flow);
      toast(`Saved on ${filament.name}: flow ratio ${r.old ?? "not set"} → ${r.flow_ratio} (orcaslicer_config, used on the next slice)`);
      onError(null);
      await onChanged();
    } catch (e) {
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const estimate = flowEstimate(res?.ex ?? null, slices.slice, slices.list != null);
  const filled = ROW_KINDS.some(({ kind }) => readings[kind].some((row) => row.some((c) => c.trim() !== "")));

  return (
    <div className="cs-page">
      <div className="cs-main">
        <section className="tl-sec">
          <div className="cs-top">
            <label className="tl-field">
              <span className="tl-label">Star size</span>
              <select className="tl-input" value={model.id} onChange={(e) => setModelId(e.target.value)}>
                {models.map((x) => (
                  <option key={x.id} value={x.id}>
                    {x.label}
                  </option>
                ))}
              </select>
            </label>
            <label className="tl-field">
              <span className="tl-label">Printer</span>
              <select className="tl-input" value={printerId ?? ""} onChange={(e) => setPrinterId(Number(e.target.value))}>
                {printers.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name} · {p.supported ? (p.state ?? "offline") : "no skew apply"}
                  </option>
                ))}
              </select>
            </label>
            {filamentRecords && (
              <div className="tl-field">
                <span className="tl-label" id={filLabel}>
                  Filament
                </span>
                <FilamentPicker
                  options={filOptions}
                  value={filamentId}
                  onChange={setFilamentId}
                  labelledBy={filLabel}
                  triggerNote={(o) => {
                    const xy = filaments.find((f) => f.id === o.id)?.shrinkage_xy;
                    return xy != null ? `XY ${xy} %` : null;
                  }}
                />
              </div>
            )}
          </div>
          <p className="tl-small tl-muted">
            Footprint <span className="tl-mono">{model.size_mm[0]} × {model.size_mm[1]} mm</span>, 4 mm tall · {m} measure
            points per axis. Bigger star, better signal: pick the largest that fits the bed and your calipers.
          </p>
        </section>

        <StarPrint model={model} printer={printer} toast={toast} onError={onError} />

        <StarMeasure
          m={m}
          width={width}
          readings={readings}
          onCell={(kind, i, j, v) => set(kind, i, j, v)}
          caliperErr={caliperErr}
          onCaliperErr={setCaliperErr}
          onClear={() => setReadings(emptyReadings(m))}
        />
        {printer?.supported && <MacroSection printer={printer} toast={toast} onError={onError} />}
        <p className="tl-small tl-muted">Calistar models, diagrams and maths by paweller (github.com/paweller/calistar), GPL-3.0.</p>
      </div>

      <aside className="cs-rail" aria-label="Result and apply">
        <section className="tl-sec">
          <h2 className="tl-h2">Result</h2>
          {!filled && <p className="tl-small tl-muted">Enter readings; results update as you type.</p>}
          <div className="tl-tiles cs-tiles">
            {(["x", "y"] as const).map((a) => {
              const r = res?.[a];
              const sg = r ? significance(r.err, r.sigma) : null;
              return (
                <div key={a} className="tl-tile">
                  <div className="tl-mono tl-small tl-muted">{a.toUpperCase()} SIZE ERROR</div>
                  <div className="tl-mono tl-big">{r ? `${fmt(r.err * 100)} %` : "—"}</div>
                  <div className="tl-small tl-muted">
                    {r && sg ? (
                      <>
                        ± {(r.sigma * 100).toFixed(3)} % · {r.n} rows · <span className={`tl-fg--${sg.tone}`}>{sg.sigmas.toFixed(1)}σ, {sg.verdict}</span>
                      </>
                    ) : (
                      "needs X/Y rows"
                    )}
                  </div>
                </div>
              );
            })}
            <div className="tl-tile">
              <div className="tl-mono tl-small tl-muted">XY SKEW</div>
              <div className="tl-mono tl-big">{res?.sk ? `${fmt(res.sk.skew, 4)}°` : "—"}</div>
              <div className="tl-small tl-muted">
                {res?.sk ? (
                  (() => {
                    const sg = significance(res.sk.skew, res.sk.sigma);
                    return (
                      <>
                        ± {res.sk.sigma.toFixed(4)}° · angle {res.sk.alpha.toFixed(4)}° ·{" "}
                        <span className={`tl-fg--${sg.tone}`}>{sg.sigmas.toFixed(1)}σ, {sg.verdict}</span>
                      </>
                    );
                  })()
                ) : (
                  "needs X outer, Y outer, D and d"
                )}
              </div>
            </div>
            <ExtrusionTile ex={res?.ex ?? null} slices={slices.list} slice={slices.slice} onPick={slices.pick} />
          </div>
        </section>

        <section className="tl-sec cs-applies">
          <div className="cs-apply">
            <h2 className="tl-h2">Apply skew → {printer?.name ?? "printer"}</h2>
            {k ? (
              <>
                <p className="tl-small">
                  Correction <b className="tl-mono">{fmt(k.correctionDeg, 4)}°</b> · Klipper{" "}
                  <code className="tl-code-inline">SET_SKEW XY={k.ac},{k.bd},{k.ad}</code>
                </p>
                {oldXy && printer?.supported && (
                  <label className="tl-check">
                    <input type="checkbox" checked={oldOn} onChange={() => setOldOn(!oldOn)} /> The star printed with the current
                    correction on ({fmt(oldXy.degrees, 4)}°) — add to it
                  </label>
                )}
                {preview && <pre className="tl-code" aria-label="Commands">{preview.commands.join("\n")}</pre>}
                {!skewBlock && (
                  <label className="tl-check">
                    <input type="checkbox" checked={ack} onChange={() => setAck(!ack)} /> SAVE_CONFIG restarts Klipper (heaters off,
                    homing lost) — understood
                  </label>
                )}
                <div className="tl-row">
                  <button type="button" className="tl-btn tl-btn--primary" disabled={busy || !!skewBlock || !ack} onClick={() => void applySkew()}>
                    Apply skew to {printer?.name ?? "printer"}
                  </button>
                </div>
                {skewBlock && <span className="tl-small tl-fg--warn">{skewBlock}</span>}
              </>
            ) : (
              <p className="tl-small tl-muted">Needs a skew result.</p>
            )}
          </div>
          {filamentRecords && (
            <div className="cs-apply">
              <h2 className="tl-h2">Apply shrinkage → {filament?.name ?? "filament"}</h2>
              {res?.shrinkXy != null ? (
                <>
                  <p className="tl-small">
                    <span className="tl-mono">shrinkage_xy {res.shrinkXy} %</span> · now {pct(filament?.shrinkage_xy ?? null)}
                  </p>
                  <p className="tl-small tl-muted">
                    Stored in the filament's orcaslicer_config for the next slice; it doesn't change a file already sliced.
                    {filament?.shrinkage_xy != null && " Measure a star sliced without the old value, or the two stack."}
                  </p>
                  <div className="tl-row">
                    <button type="button" className="tl-btn tl-btn--primary" disabled={busy || !filament} onClick={() => void applyShrink()}>
                      Apply shrinkage to {filament?.name ?? "filament"}
                    </button>
                  </div>
                </>
              ) : (
                <p className="tl-small tl-muted">Needs X or Y rows.</p>
              )}
            </div>
          )}
          {filamentRecords && estimate && "flow" in estimate && filament && (
            <ApplyFlow flow={estimate.flow} filament={filament} busy={busy} onApply={applyFlow} />
          )}
        </section>
      </aside>
    </div>
  );
}

/** Optional: send a sliced copy of the star through the normal Send path. */
function StarPrint({ model, printer, toast, onError }: { model: CalModel; printer: SkewPrinter | null; toast: Toast; onError: (e: string | null) => void }) {
  const [open, setOpen] = useState(false);
  const [found, setFound] = useState<{ files: LibraryEntry[]; checks: (CompatResult | undefined)[] } | null>(null);
  const [stl, setStl] = useState<LibraryEntry | null>(null);
  const [plateOk, setPlateOk] = useState(false);
  const [swapAsk, setSwapAsk] = useState(false);
  const [busy, setBusy] = useState(false);
  const pid = printer?.id ?? null;

  const lookup = useCallback(async () => {
    if (pid == null) return;
    setFound(null);
    setPlateOk(false);
    setSwapAsk(false);
    try {
      const files = await calibrationApi.modelSliced(model.id);
      const checks = await Promise.all(
        files.map((f) => send.check(f.id).then((rs) => rs.find((r) => Number(r.printer_id) === pid), () => undefined)),
      );
      setFound({ files, checks });
    } catch (e) {
      onError(errText(e));
    }
  }, [model.id, pid, onError]);
  useEffect(() => {
    if (open) void lookup();
  }, [open, lookup]);

  const i = found ? pickSliced(found.checks) : -1;
  const file = found && i >= 0 ? found.files[i] : null;
  const check = found && i >= 0 ? found.checks[i] : undefined;

  const print = async (acceptSwaps = false) => {
    if (!file || !printer) return;
    setBusy(true);
    try {
      const r = await send.send({ file_id: file.id, printer_id: printer.id, mode: "print_now", plate_confirm: plateOk, accept_manual_swaps: acceptSwaps });
      toast(r.message);
      onError(null);
      await lookup();
    } catch (e) {
      if (isManualSwaps(e)) setSwapAsk(true);
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="tl-sec">
      <div className="tl-row">
        <h2 className="tl-h2">Print the star</h2>
        <span className="tl-small tl-muted">optional — skip if it's already printed</span>
        <button type="button" className="tl-btn tl-btn--small" aria-expanded={open} onClick={() => setOpen(!open)}>
          {open ? "Hide" : "Show"}
        </button>
      </div>
      {open &&
        (!found ? (
          <p className="tl-muted tl-small">Looking for a sliced {model.id}…</p>
        ) : file && check && printer ? (
          <>
            <p className="tl-small">
              <span className="tl-mono">{file.path}</span> · <span className="tl-muted">{check.reason}</span>
            </p>
            {check.verdict === "plate" && (
              <label className="tl-check">
                <input type="checkbox" checked={plateOk} onChange={() => setPlateOk(!plateOk)} /> Plate is clear — I removed the last print
              </label>
            )}
            <div className="tl-row">
              <button type="button" className="tl-btn tl-btn--primary" disabled={busy || (check.verdict === "plate" && !plateOk)} onClick={() => void print()}>
                Print this star on {printer.name}
              </button>
              {swapAsk && (
                <button type="button" className="tl-btn" disabled={busy} onClick={() => void print(true)}>
                  Swap filament by hand · print anyway
                </button>
              )}
            </div>
          </>
        ) : (
          <>
            <p className="tl-small">
              No sliced <span className="tl-mono">{model.id}</span> that {printer?.name ?? "this printer"} can print now.
            </p>
            {found.files.length > 0 && (
              <ul className="tl-notes">
                {found.files.map((f, j) => (
                  <li key={f.id}>
                    <span className="tl-mono">{f.path}</span> · {found.checks[j]?.reason ?? "not checked"}
                  </li>
                ))}
              </ul>
            )}
            <p className="tl-small tl-muted">
              Foreman doesn't slice. Put the STL in the Library, slice it for this printer, and upload the result to Foreman (from
              the slicer it lands in Slicer inbox). Keep the file name starting with <span className="tl-mono">{model.id}</span>.
            </p>
            <div className="tl-row">
              <button
                type="button"
                className="tl-btn"
                disabled={busy}
                onClick={() => void calibrationApi.modelToLibrary(model.id).then(setStl, (e) => onError(errText(e)))}
              >
                Put the STL in the Library
              </button>
              <button type="button" className="tl-btn" disabled={busy} onClick={() => void lookup()}>
                Check again
              </button>
            </div>
            {stl && (
              <p className="tl-small tl-fg--ok" role="status">
                ✓ In the <Link to="/library">Library</Link> as <span className="tl-mono">{stl.path}</span>
              </p>
            )}
          </>
        ))}
    </section>
  );
}
