/** Two to eight runs of one test, overlaid (doc 15). */
import { useEffect, useRef, useState } from "react";
import { shaketuneApi, type ShakeTuneCompared } from "../api/shaketune";
import CompareChart from "./CompareChart";
import { assignSlots, BOTH, legendLabel, linesFor, sharedRange, similarityOf } from "./compareLogic";
import { KIND_LABEL, keyMetric } from "./resonanceLogic";

interface Props {
  ids: number[];
  /** Null when every run is from the same printer. */
  nameOf: (printerId: number) => string;
  /** Changes when a run's tags or note do. */
  version: unknown;
  onRemove: (id: number) => void;
  onOpen: (id: number) => void;
}

export default function ResonanceCompare({ ids, nameOf, version, onRemove, onOpen }: Props) {
  const [loaded, setLoaded] = useState<ShakeTuneCompared[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [log, setLog] = useState(false);
  const [normalise, setNormalise] = useState(false);
  const [series, setSeries] = useState<string | null>(null);
  const [tab, setTab] = useState<number | null>(null);
  const [graph, setGraph] = useState<string | null>(null);
  const slotRef = useRef(new Map<number, number>());
  const key = ids.join(",");

  useEffect(() => {
    let live = true;
    void shaketuneApi.compare(key.split(",").map(Number)).then(
      (r) => live && (setLoaded(r), setError(null)),
      (e) => live && setError(e instanceof Error ? e.message : String(e)),
    );
    return () => {
      live = false;
    };
  }, [key, version]);

  useEffect(() => {
    setGraph(null);
    if (tab == null) return;
    let live = true;
    void shaketuneApi.graphUrl(tab).then((u) => live && setGraph(u), () => {});
    return () => {
      live = false;
    };
  }, [tab]);

  if (error) {
    return (
      <p className="tl-error" role="alert">
        {error}
      </p>
    );
  }
  const shown = loaded?.filter((c) => ids.includes(c.run.id)) ?? [];
  if (shown.length < 2) return <p className="tl-muted">Loading runs…</p>;

  const slots = (slotRef.current = assignSlots(slotRef.current, ids));
  const kind = shown[0].run.kind;
  const belts = kind === "belts";
  const labels = shown[0].curves.series.map((s) => s.label);
  const choice = series ?? (belts ? BOTH : labels[0]);
  const { max, clipped } = sharedRange(shown);
  const crossPrinter = new Set(shown.map((c) => c.run.printer_id)).size > 1;
  const number = (id: number) => ids.indexOf(id) + 1;
  const options: [string, string][] = [...(belts ? [[BOTH, "A vs B per run"] as [string, string]] : []), ...labels.map((l): [string, string] => [l, belts ? `All ${l.replace("Belt ", "")}` : l])];
  const graphTab = tab != null && ids.includes(tab) ? tab : null;

  return (
    <article className="res-run" aria-label={`Comparison of ${shown.length} ${KIND_LABEL[kind]} runs`}>
      <header className="res-run__head">
        <h2 className="tl-h2">
          {KIND_LABEL[kind]}: {shown.length} runs
        </h2>
      </header>

      <ol className="res-keys">
        {ids.map((id) => {
          const c = shown.find((s) => s.run.id === id);
          if (!c) return null;
          return (
            <li key={id} className={`res-key res-s${slots.get(id)}`}>
              <span className="res-swatch" aria-hidden="true" />
              <button type="button" className="res-key__name" onClick={() => onOpen(id)}>
                {number(id)}. {legendLabel(c.run, crossPrinter ? nameOf(c.run.printer_id) : null)}
              </button>
              <span className="tl-muted res-small">{keyMetric(c.run)}</span>
              <button type="button" className="res-key__drop" aria-label={`Remove run ${number(id)}`} onClick={() => onRemove(id)}>
                ×
              </button>
            </li>
          );
        })}
      </ol>

      <div className="tl-views" role="tablist" aria-label="Chart or graphs">
        <button type="button" role="tab" className="res-btn" aria-selected={graphTab == null} aria-pressed={graphTab == null} onClick={() => setTab(null)}>
          Overlay
        </button>
        {shown
          .filter((c) => c.run.has_graph)
          .map((c) => (
            <button key={c.run.id} type="button" role="tab" className="res-btn" aria-selected={graphTab === c.run.id} aria-pressed={graphTab === c.run.id} onClick={() => setTab(c.run.id)}>
              PNG {number(c.run.id)}
            </button>
          ))}
      </div>

      {graphTab == null ? (
        <>
          <div className="res-opts">
            <label>
              Curve
              <select className="tl-input" value={choice} onChange={(e) => setSeries(e.target.value)}>
                {options.map(([v, l]) => (
                  <option key={v} value={v}>
                    {l}
                  </option>
                ))}
              </select>
            </label>
            <button type="button" className="res-btn" aria-pressed={log} onClick={() => setLog((v) => !v)}>
              Log scale
            </button>
            <button type="button" className="res-btn" aria-pressed={normalise} onClick={() => setNormalise((v) => !v)}>
              Normalise
            </button>
          </div>
          {choice === BOTH && <p className="tl-muted res-small">Belt A solid, belt B faded.</p>}
          {clipped && <p className="tl-note">The runs measured to different frequencies; shown to {max.toFixed(0)} Hz, which all of them cover.</p>}
          <CompareChart lines={linesFor(shown, choice, slots, normalise)} maxFreq={max} log={log} normalised={normalise} number={number} />
        </>
      ) : (
        <figure className="res-graph">{graph && <img src={graph} alt={`Shake&Tune graph of run ${number(graphTab)}`} />}</figure>
      )}

      <div className="res-tablewrap">
        <table className="res-table">
          <thead>
            <tr>
              <th>Run</th>
              {belts ? (
                <>
                  <th>Similarity</th>
                  <th>Health</th>
                </>
              ) : (
                <>
                  <th>Main peak</th>
                  <th>Damping</th>
                  <th>Recommended</th>
                </>
              )}
            </tr>
          </thead>
          <tbody>
            {ids.map((id) => {
              const r = shown.find((s) => s.run.id === id)?.run;
              if (!r) return null;
              const similarity = similarityOf(r);
              const best = r.console.recommendations[0];
              return (
                <tr key={id}>
                  <td>{number(id)}</td>
                  {belts ? (
                    <>
                      <td>{similarity != null ? `${similarity.toFixed(1)} %` : "–"}</td>
                      <td>{r.console.mechanical_health ?? r.metrics.mechanical_health ?? "–"}</td>
                    </>
                  ) : (
                    <>
                      <td>{r.metrics.peak_hz != null ? `${r.metrics.peak_hz.toFixed(1)} Hz` : "–"}</td>
                      <td>{r.metrics.damping != null ? r.metrics.damping.toFixed(3) : "–"}</td>
                      <td>{best ? `${best.shaper} @ ${best.freq_hz.toFixed(1)} Hz` : "–"}</td>
                    </>
                  )}
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </article>
  );
}
