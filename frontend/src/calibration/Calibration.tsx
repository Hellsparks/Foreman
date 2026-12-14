/**
 * Tools → Calibration: the Calistar page (docs/08). Skew goes to the printer,
 * shrinkage to the filament. Nothing talks to a printer unless the owner presses a
 * button that says so.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { useSearchParams } from "react-router-dom";
import Resonance from "./Resonance";
import "./Resonance.css";
import { calibrationApi, type ShrinkFilament, type SkewPrinter } from "../api/calibration";
import { useFilament } from "../filament/policy";
import { useEventStream } from "../hooks/useEventStream";
import { ToastStack, useToasts } from "../ui";
import CalistarPage from "./CalistarPage";

const TOPICS = ["printer.status", "printer.connection"];

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

const VIEWS = [
  ["calistar", "Calistar"],
  ["resonance", "Resonance"],
] as const;

/** `?view=resonance`: the Shake&Tune history (doc 15), else the Calistar page. */
export default function Calibration() {
  const [params, setParams] = useSearchParams();
  const view = params.get("view") === "resonance" ? "resonance" : "calistar";
  return (
    <>
      <div role="tablist" aria-label="Calibration" className="tl-views">
        {VIEWS.map(([id, label]) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={view === id}
            className="ui-fbar__chip ui-fbar__toggle"
            aria-pressed={view === id}
            onClick={() => setParams(id === "resonance" ? { view: id } : {}, { replace: true })}
          >
            {label}
          </button>
        ))}
      </div>
      {view === "resonance" ? <Resonance /> : <Calistar />}
    </>
  );
}

function Calistar() {
  const [printers, setPrinters] = useState<SkewPrinter[]>([]);
  const [filaments, setFilaments] = useState<ShrinkFilament[]>([]);
  const [error, setError] = useState<string | null>(null);
  const { toasts, addToast, removeToast } = useToasts();
  // Shrinkage is stored on filament records; without tracking only skew remains.
  const { filamentRecords } = useFilament();

  const load = useCallback(async () => {
    try {
      setPrinters(await calibrationApi.skewPrinters());
      setError(null);
    } catch (e) {
      setError(errText(e));
    }
    if (!filamentRecords) return setFilaments([]);
    try {
      setFilaments(await calibrationApi.shrinkFilaments());
    } catch (e) {
      setError(errText(e));
    }
  }, [filamentRecords]);
  useEffect(() => void load(), [load]);
  // Printer state changes (idle ↔ printing) decide whether Apply is allowed.
  const lastRefresh = useRef(0);
  const onEvent = useCallback(() => {
    const now = Date.now();
    if (now - lastRefresh.current < 5000) return;
    lastRefresh.current = now;
    void calibrationApi.skewPrinters().then(setPrinters, () => {});
  }, []);
  useEventStream(onEvent, TOPICS);

  return (
    <div className="tl-cal">
      {error && (
        <p className="tl-error" role="alert">
          {error}
        </p>
      )}
      <CalistarPage printers={printers} filaments={filaments} onChanged={load} toast={addToast} onError={setError} />
      <ToastStack toasts={toasts} onDismiss={removeToast} />
    </div>
  );
}
