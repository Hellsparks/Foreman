/**
 * Calibration → Calistar (docs/08, build-order item 1): pick a star size and a printer,
 * print it. Foreman doesn't slice: the star's STL goes to the Library for slicing, and a
 * sliced copy (name starting with the star's id) is sent through the normal Send path.
 */
import { useCallback, useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { calibrationApi, type CalModel, type SkewPrinter } from "../api/calibration";
import { send, type CompatResult, type LibraryEntry } from "../api/library";
import { isManualSwaps } from "../api/projects";
import { pickSliced } from "./calLogic";

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

type Found = { files: LibraryEntry[]; checks: (CompatResult | undefined)[] };

export default function CalistarPrint({ printers, toast, onError }: {
  printers: SkewPrinter[];
  toast: (text: string) => void;
  onError: (e: string | null) => void;
}) {
  const [models, setModels] = useState<CalModel[] | null>(null);
  const [modelId, setModelId] = useState("calistar_120x3");
  const [printerId, setPrinterId] = useState<number | null>(null);
  const [found, setFound] = useState<Found | null>(null);
  const [stl, setStl] = useState<LibraryEntry | null>(null);
  const [plateOk, setPlateOk] = useState(false);
  const [swapAsk, setSwapAsk] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    calibrationApi.models().then(setModels, (e) => onError(errText(e)));
  }, [onError]);
  useEffect(() => {
    if (printerId == null && printers[0]) setPrinterId(printers[0].id);
  }, [printers, printerId]);

  const lookup = useCallback(async () => {
    if (printerId == null) return;
    setFound(null);
    setPlateOk(false);
    setSwapAsk(false);
    try {
      const files = await calibrationApi.modelSliced(modelId);
      const checks = await Promise.all(
        files.map((f) =>
          send.check(f.id).then(
            (rs) => rs.find((r) => Number(r.printer_id) === printerId),
            () => undefined,
          ),
        ),
      );
      setFound({ files, checks });
      onError(null);
    } catch (e) {
      onError(errText(e));
    }
  }, [modelId, printerId, onError]);
  useEffect(() => void lookup(), [lookup]);

  if (!models) return <p className="tl-muted">Loading star sizes…</p>;
  if (printers.length === 0) return <p className="tl-muted">No printers yet.</p>;
  const model = models.find((m) => m.id === modelId) ?? models[0];
  const printer = printers.find((p) => p.id === printerId) ?? null;
  const i = found ? pickSliced(found.checks) : -1;
  const file = found && i >= 0 ? found.files[i] : null;
  const check = found && i >= 0 ? found.checks[i] : undefined;

  const print = async (acceptSwaps = false) => {
    if (!file || !printer) return;
    setBusy(true);
    try {
      const r = await send.send({
        file_id: file.id,
        printer_id: printer.id,
        mode: "print_now",
        plate_confirm: plateOk,
        accept_manual_swaps: acceptSwaps,
      });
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

  const toLibrary = async () => {
    setBusy(true);
    try {
      setStl(await calibrationApi.modelToLibrary(model.id));
      onError(null);
    } catch (e) {
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <section className="tl-sec tl-grid2">
        <h2 className="tl-h2 tl-span">1 · Star and printer</h2>
        <label className="tl-field">
          <span className="tl-label">Star size</span>
          <select className="tl-input" value={model.id} onChange={(e) => { setModelId(e.target.value); setStl(null); }}>
            {models.map((m) => (
              <option key={m.id} value={m.id}>
                {m.label}
              </option>
            ))}
          </select>
        </label>
        <label className="tl-field">
          <span className="tl-label">Printer</span>
          <select className="tl-input" value={printerId ?? ""} onChange={(e) => setPrinterId(Number(e.target.value))}>
            {printers.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name} · {p.state ?? "offline"}
              </option>
            ))}
          </select>
        </label>
        <p className="tl-small tl-muted tl-span">
          Footprint <span className="tl-mono">{model.size_mm[0]} × {model.size_mm[1]} mm</span>, 4 mm tall · {model.points}{" "}
          measure points per axis. Bigger star, better signal: pick the largest that fits the bed and your calipers.
        </p>
      </section>

      <section className="tl-sec">
        <h2 className="tl-h2">2 · Print this star</h2>
        {!found ? (
          <p className="tl-muted tl-small">Looking for a sliced {model.id}…</p>
        ) : file && check && printer ? (
          <>
            <p className="tl-small">
              <span className="tl-mono">{file.path}</span> · <span className="tl-muted">{check.reason}</span>
            </p>
            {check.verdict === "plate" && (
              <label className="tl-check">
                <input type="checkbox" checked={plateOk} onChange={() => setPlateOk(!plateOk)} /> Plate is clear — I removed the
                last print
              </label>
            )}
            <div className="tl-row">
              <button
                type="button"
                className="tl-btn tl-btn--primary"
                disabled={busy || (check.verdict === "plate" && !plateOk)}
                onClick={() => void print()}
              >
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
              Foreman doesn't slice. Put the STL in the Library, slice it for this printer, and upload the result to Foreman
              (from the slicer it lands in Slicer inbox). Keep the file name starting with{" "}
              <span className="tl-mono">{model.id}</span>.
            </p>
            <div className="tl-row">
              <button type="button" className="tl-btn" disabled={busy} onClick={() => void toLibrary()}>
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
        )}
        <p className="tl-small tl-muted">Calistar by paweller (github.com/paweller/calistar), GPL-3.0.</p>
      </section>
    </>
  );
}
