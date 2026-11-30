/**
 * The extrusion readout (docs/08 "Result rail"): per-face error δ from the outer/inner
 * pairs, and a suggested flow ratio from the settings embedded in a sliced copy of the
 * star. The estimate is optional to apply, behind a confirm showing old → new.
 */
import { useEffect, useState } from "react";
import { calibrationApi, type ShrinkFilament, type StarSlice } from "../api/calibration";
import { suggestedFlow, type Extrusion } from "./calistarMath";

/** The sliced copy the estimate reads: the picked one, else the newest that has both values. */
export function useStarSlices(modelId: string | undefined, onError: (e: string) => void) {
  const [slices, setSlices] = useState<{ model: string; list: StarSlice[] } | null>(null);
  const [picked, setPicked] = useState<number | null>(null);
  const [tick, setTick] = useState(0);
  useEffect(() => {
    if (!modelId) return;
    let live = true;
    calibrationApi.sliceSettings(modelId).then(
      (list) => live && setSlices({ model: modelId, list }),
      (e) => live && onError(e instanceof Error ? e.message : String(e)),
    );
    return () => {
      live = false;
    };
  }, [modelId, tick, onError]);
  // A star sliced while the page was open shows up when the window gets focus again.
  useEffect(() => {
    const again = () => setTick((t) => t + 1);
    window.addEventListener("focus", again);
    return () => window.removeEventListener("focus", again);
  }, []);
  const list = slices && slices.model === modelId ? slices.list : null;
  const slice =
    list?.find((s) => s.file_id === picked) ?? list?.find((s) => s.outer_wall_line_width != null && s.flow_ratio != null) ?? list?.[0] ?? null;
  return { list, slice, pick: setPicked };
}

const signed = (v: number, d: number) => `${v >= 0 ? "+" : "−"}${Math.abs(v).toFixed(d)}`;

/** Why there is no suggestion, or the suggestion. */
export function flowEstimate(ex: Extrusion | null, slice: StarSlice | null, loaded: boolean): { flow: number } | { why: string } | null {
  if (!ex) return null;
  if (!loaded) return { why: "Reading the star's slicer settings…" };
  if (!slice) return { why: "No flow suggestion: no sliced copy of this star in the Library to read line width and flow from." };
  const missing = [
    slice.outer_wall_line_width == null && "outer wall line width",
    slice.flow_ratio == null && "filament flow ratio",
  ].filter(Boolean);
  if (missing.length) return { why: `No flow suggestion: ${slice.path} has no ${missing.join(" or ")} in its slicer settings.` };
  if (ex.verdict === "noise") return { why: "No flow change suggested: δ is within noise." };
  const flow = suggestedFlow(slice.flow_ratio!, slice.outer_wall_line_width!, ex.delta);
  return flow == null ? { why: "No flow suggestion: δ is too large for the line width — check the readings." } : { flow };
}

const WORD = { over: "over", under: "under", noise: "within noise" } as const;

export function ExtrusionTile({ ex, slices, slice, onPick }: {
  ex: Extrusion | null;
  slices: StarSlice[] | null;
  slice: StarSlice | null;
  onPick: (fileId: number) => void;
}) {
  const est = flowEstimate(ex, slice, slices != null);
  return (
    <div className="tl-tile">
      <div className="tl-mono tl-small tl-muted">EXTRUSION</div>
      <div className={`tl-mono tl-big${ex && ex.verdict !== "noise" ? " tl-fg--warn" : ""}`}>{ex ? WORD[ex.verdict] : "—"}</div>
      <div className="tl-small tl-muted">
        {ex ? (
          <>
            δ <span className="tl-mono">{signed(ex.delta, 3)} mm</span> per face · ± {ex.sigma.toFixed(3)} mm · {ex.pairs} pair
            {ex.pairs === 1 ? "" : "s"}
          </>
        ) : (
          "needs an outer + inner pair"
        )}
      </div>
      {est && "flow" in est && slice && (
        <div className="tl-small">
          Suggested flow ratio <b className="tl-mono">{est.flow}</b> <span className="tl-muted">(estimate · sliced at{" "}
          {slice.flow_ratio}, outer wall {slice.outer_wall_line_width} mm)</span>
        </div>
      )}
      {est && "why" in est && <div className="tl-small tl-muted">{est.why}</div>}
      {ex && slice && (slices?.length ?? 0) > 1 ? (
        <label className="tl-small tl-muted cs-slice">
          Settings from
          <select className="tl-input cs-slice__sel" value={slice.file_id} onChange={(e) => onPick(Number(e.target.value))}>
            {slices!.map((s) => (
              <option key={s.file_id} value={s.file_id}>
                {s.path}
              </option>
            ))}
          </select>
        </label>
      ) : (
        est && "flow" in est && slice && <div className="tl-small tl-muted">from {slice.path}</div>
      )}
    </div>
  );
}

export function ApplyFlow({ flow, filament, busy, onApply }: {
  flow: number;
  filament: ShrinkFilament;
  busy: boolean;
  onApply: (flow: number) => Promise<void>;
}) {
  const [asking, setAsking] = useState(false);
  // A different number or filament needs a fresh confirm.
  useEffect(() => setAsking(false), [flow, filament.id]);
  return (
    <div className="cs-apply">
      <h2 className="tl-h2">Apply flow → {filament.name}</h2>
      {asking ? (
        <div className="cs-confirm" role="group" aria-label="Confirm flow change">
          <p className="tl-small">
            Flow ratio on {filament.name}: <b className="tl-mono">{filament.flow_ratio ?? "not set"} → {flow}</b>
          </p>
          <div className="tl-row">
            <button type="button" className="tl-btn tl-btn--primary" disabled={busy} onClick={() => void onApply(flow).then(() => setAsking(false))}>
              Write {flow}
            </button>
            <button type="button" className="tl-btn" disabled={busy} onClick={() => setAsking(false)}>
              Cancel
            </button>
          </div>
        </div>
      ) : (
        <div className="tl-row">
          <button type="button" className="tl-btn" disabled={busy} onClick={() => setAsking(true)}>
            Apply flow → {filament.name}
          </button>
        </div>
      )}
    </div>
  );
}
