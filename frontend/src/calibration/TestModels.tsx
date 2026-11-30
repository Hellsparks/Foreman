/**
 * Calibration → Test models: pick axis, size and scale; the scaled STL goes to the
 * Library (or a download). STL is sliced first, then sent like any other print.
 */
import { useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { calibrationApi, type CalAxis, type CalCatalogue } from "../api/calibration";
import { scaledMm, scalePercent } from "./calLogic";

const AXES: [CalAxis, string][] = [
  ["xy", "XY skew · Calistar"],
  ["z", "Z axis · Calitower Z"],
];

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export default function TestModels({ toast, onError }: { toast: (text: string) => void; onError: (e: string | null) => void }) {
  const [cat, setCat] = useState<CalCatalogue | null>(null);
  const [axis, setAxis] = useState<CalAxis>("xy");
  const [picked, setPicked] = useState<Record<CalAxis, string>>({ xy: "calistar_120x3", z: "calitower_z_stiff_120x3" });
  const [scale, setScale] = useState("100");
  const [saved, setSaved] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    calibrationApi.models().then(setCat, (e) => onError(errText(e)));
  }, [onError]);

  if (!cat) return <p className="tl-muted">Loading models…</p>;
  const models = cat.models.filter((m) => m.axis === axis);
  const model = models.find((m) => m.id === picked[axis]) ?? models[0];
  const percent = scalePercent(scale, cat.min_percent, cat.max_percent);
  const clamped = percent != null && percent !== Number(scale.trim().replace(",", "."));

  const run = async (action: (id: string, percent: number) => Promise<void>) => {
    if (!model || percent == null) return;
    setBusy(true);
    try {
      await action(model.id, percent);
      onError(null);
    } catch (e) {
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };
  const toLibrary = () =>
    run(async (id, pct) => {
      const entry = await calibrationApi.modelToLibrary(id, pct);
      setSaved(entry.path);
      toast(`Saved to the Library: ${entry.path}`);
    });

  return (
    <>
      <section className="tl-sec">
        <h2 className="tl-h2">1 · Model</h2>
        <label className="tl-field tl-field--narrow">
          <span className="tl-label">Axis type</span>
          <select className="tl-input" value={axis} onChange={(e) => { setAxis(e.target.value as CalAxis); setSaved(null); }}>
            {AXES.map(([id, label]) => (
              <option key={id} value={id}>
                {label}
              </option>
            ))}
          </select>
        </label>
        <label className="tl-field tl-field--narrow">
          <span className="tl-label">Size</span>
          <select className="tl-input" value={model?.id ?? ""} onChange={(e) => { setPicked({ ...picked, [axis]: e.target.value }); setSaved(null); }}>
            {models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.label}
              </option>
            ))}
          </select>
        </label>
        {axis === "z" && (
          <p className="tl-small tl-muted">
            Stiff for PLA, PETG, ABS, ASA, PC and nylon; flex (with supporting structure) for TPU and PEBA. Use 0.2 or 0.1 mm
            layers. Calitower Z measures Z size only, not skew.
          </p>
        )}
      </section>

      <section className="tl-sec">
        <h2 className="tl-h2">2 · Scale</h2>
        <label className="tl-field tl-field--narrow">
          <span className="tl-label">
            Scale % ({cat.min_percent}–{cat.max_percent})
          </span>
          <input className="tl-input tl-mono" inputMode="decimal" value={scale} onChange={(e) => { setScale(e.target.value); setSaved(null); }} />
        </label>
        {percent == null && <p className="tl-error">Enter a number.</p>}
        {clamped && <p className="tl-small tl-fg--warn">Limited to {percent}%.</p>}
        {model && percent != null && (
          <div className="tl-tiles">
            <div className="tl-tile">
              <div className="tl-mono tl-small tl-muted">NOMINAL {axis === "z" ? "HEIGHT" : "WIDTH"}</div>
              <div className="tl-mono tl-big">{scaledMm(model.width_mm, percent)} mm</div>
              <div className="tl-small tl-muted">What your calipers should read</div>
            </div>
            <div className="tl-tile">
              <div className="tl-mono tl-small tl-muted">SPACE NEEDED · X × Y × Z</div>
              <div className="tl-mono tl-big">{model.size_mm.map((v) => scaledMm(v, percent)).join(" × ")}</div>
              <div className="tl-small tl-muted">mm, check it fits the printer</div>
            </div>
          </div>
        )}
        <p className="tl-small tl-muted">
          Scaling also thickens the part, so print time and material grow quickly. Prefer the nearest bundled size at 100%.
        </p>
      </section>

      <section className="tl-sec">
        <h2 className="tl-h2">3 · Slice and print</h2>
        <p className="tl-small tl-muted">
          An STL has to be sliced first. Save it to the Library, slice it, and send the sliced file to a printer like any
          other print.
        </p>
        <div className="tl-row">
          <button type="button" className="tl-btn tl-btn--primary" disabled={busy || percent == null || !model} onClick={() => void toLibrary()}>
            Save to Library
          </button>
          <button type="button" className="tl-btn" disabled={busy || percent == null || !model} onClick={() => void run(calibrationApi.downloadModel)}>
            Download STL
          </button>
        </div>
        {saved && (
          <p className="tl-small tl-fg--ok" role="status">
            ✓ In the <Link to="/library">Library</Link> as <span className="tl-mono">{saved}</span>
          </p>
        )}
        <p className="tl-small tl-muted">
          Models: Calistar and Calitower Z by paweller (github.com/paweller/calistar), GPL-3.0.
        </p>
      </section>
    </>
  );
}
