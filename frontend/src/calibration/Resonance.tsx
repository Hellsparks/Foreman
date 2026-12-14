/**
 * Tools → Resonance (doc 15): the Shake&Tune history of one printer. Runs are
 * checked on the left and laid over each other in the chart; under it, how the
 * figures moved over time and what each checked run recommends. On a phone the
 * three follow each other. It only reads from printers.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { shaketuneApi, type ShakeTuneOverview, type ShakeTuneRun, type ShakeTuneRunDetail } from "../api/shaketune";
import { useEventStream } from "../hooks/useEventStream";
import { EmptyState, StatusChip } from "../ui";
import CompareChart from "./CompareChart";
import ResonanceTrends from "./ResonanceTrends";
import RunResults from "./RunResults";
import { assignSlots, blockedReason, defaultRuns, familyOf, legendLabel, linesFor, recommendations, TOTAL, toggleRun } from "./compareLogic";
import { excerpt, KIND_LABEL, keyMetric } from "./resonanceLogic";
import "./Resonance.css";

const TOPICS = ["shaketune"];
const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));
/** The curves a shaper chart can draw, and what the buttons call them. */
const SHAPER_SERIES: [string, string][] = [
  [TOTAL, "Total"],
  ["X", "X"],
  ["Y", "Y"],
  ["Z", "Z"],
];

export default function Resonance() {
  const [params, setParams] = useSearchParams();
  const [overview, setOverview] = useState<ShakeTuneOverview | null>(null);
  const [allRuns, setRuns] = useState<ShakeTuneRun[]>([]);
  const [details, setDetails] = useState<Map<number, ShakeTuneRunDetail>>(new Map());
  const [version, setVersion] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [scanning, setScanning] = useState(false);
  const [curveSet, setCurveSet] = useState<Set<string>>(new Set([TOTAL, "Belt A", "Belt B"]));
  const [log, setLog] = useState(false);
  const [normalise, setNormalise] = useState(false);
  const [responses, setResponses] = useState(true);
  const [peaks, setPeaks] = useState(true);
  const slotRef = useRef(new Map<number, number>());

  // The printer and the checked runs live in the address, so a view can be linked to.
  const set = useCallback(
    (changes: Record<string, string>) =>
      setParams(
        (p) => {
          const next = new URLSearchParams(p);
          for (const [k, v] of Object.entries(changes)) {
            if (v) next.set(k, v);
            else next.delete(k);
          }
          return next;
        },
        { replace: true },
      ),
    [setParams],
  );

  const load = useCallback(async () => {
    try {
      const [o, r] = await Promise.all([shaketuneApi.overview(), shaketuneApi.runs()]);
      setOverview(o);
      setRuns(r);
      setVersion((v) => v + 1);
    } catch (e) {
      setError(errText(e));
    }
  }, []);
  useEffect(() => void load(), [load]);
  useEventStream(
    useCallback(() => void load(), [load]),
    TOPICS,
  );

  const printer = overview?.printers.find((p) => String(p.id) === params.get("printer")) ?? overview?.printers[0];
  const runs = useMemo(() => allRuns.filter((r) => r.printer_id === printer?.id), [allRuns, printer?.id]);
  const picked = params.get("runs") ?? params.get("run");
  const checked = useMemo(() => {
    const ids = picked == null ? defaultRuns(runs) : picked.split(",").map(Number);
    return ids.filter((id) => runs.some((r) => r.id === id));
  }, [picked, runs]);
  const show = (ids: number[]) => set({ runs: ids.length ? ids.join(",") : "none", run: "" });

  // The checked runs' curves, again after anything changed.
  const key = checked.join(",");
  useEffect(() => {
    let live = true;
    const ids = key ? key.split(",").map(Number) : [];
    void Promise.all(ids.map((id) => shaketuneApi.run(id))).then(
      (list) => live && setDetails(new Map(list.map((d) => [d.run.id, d]))),
      (e) => live && setError(errText(e)),
    );
    return () => {
      live = false;
    };
  }, [key, version]);

  const onChange = (next: ShakeTuneRunDetail) => {
    setDetails((m) => new Map(m).set(next.run.id, next));
    void load();
  };

  const scan = async (id: number) => {
    setScanning(true);
    setMessage(null);
    try {
      const r = await shaketuneApi.scan(id);
      const found = r.added ? `${r.added} new result${r.added === 1 ? "" : "s"} copied.` : "Nothing new on the printer.";
      const later = r.deferred ? " The printer is busy, so new results weren't copied; try again when it's idle." : "";
      setMessage(r.problems.length ? `${found} Problems: ${r.problems.join("; ")}` : later ? later.trim() : found);
      setError(null);
      await load();
    } catch (e) {
      setError(errText(e));
    } finally {
      setScanning(false);
    }
  };

  if (!overview) {
    return error ? (
      <p className="tl-error" role="alert">
        {error}
      </p>
    ) : (
      <p className="tl-muted">Loading runs…</p>
    );
  }
  if (!printer) {
    return <EmptyState>No Klipper printer with Shake&amp;Tune is connected yet. Results are copied here as they appear.</EmptyState>;
  }

  const shown = checked.flatMap((id) => details.get(id) ?? []);
  const drawn = shown.filter((d) => d.curves && familyOf(d.run.kind));
  const belts = drawn[0]?.run.kind === "belts";
  const slots = (slotRef.current = assignSlots(slotRef.current, checked));
  const number = (id: number) => checked.indexOf(id) + 1;
  const toggles: [string, string][] = belts ? drawn[0].curves!.series.map((s) => [s.label, s.label]) : SHAPER_SERIES;
  const lines = linesFor(drawn, { series: curveSet, responses, normalise }, slots);
  // Only as far as every drawn run measured.
  const maxFreq = drawn.length ? Math.min(...drawn.map((d) => d.curves!.freqs[d.curves!.freqs.length - 1] ?? 0)) : 0;
  const groups = Object.entries(KIND_LABEL)
    .map(([kind, label]) => ({ label, runs: runs.filter((r) => r.kind === kind) }))
    .filter((g) => g.runs.length);

  return (
    <div className="res">
      <div className="res-top">
        <select
          className="tl-input res-printer"
          aria-label="Printer"
          value={printer.id}
          onChange={(e) => {
            setMessage(null);
            set({ printer: e.target.value, runs: "", run: "" });
          }}
        >
          {overview.printers.map((p) => (
            <option key={p.id} value={p.id}>
              {p.name}
            </option>
          ))}
        </select>
        {printer.installed && (
          <button type="button" className="res-btn" disabled={scanning} onClick={() => void scan(printer.id)}>
            {scanning ? "Copying…" : "Copy new results"}
          </button>
        )}
        {message && (
          <span className="tl-muted res-small" role="status">
            {message}
          </span>
        )}
      </div>
      {error && (
        <p className="tl-error" role="alert">
          {error}
        </p>
      )}

      {runs.length === 0 ? (
        <EmptyState>No results copied yet. Run a Shake&amp;Tune test on the printer.</EmptyState>
      ) : (
        <div className="res-split">
          <div className="res-runs">
            {groups.map((g) => (
              <section key={g.label} aria-label={g.label}>
                <h3 className="tl-kicker res-runs__group">{g.label}</h3>
                <ul className="res-list">
                  {g.runs.map((r) => {
                    const blocked = blockedReason(r);
                    const pick = recommendations(r)[0];
                    const on = checked.includes(r.id);
                    return (
                      <li key={r.id} className={`res-item res-s${on ? slots.get(r.id) : "-off"}`} data-on={on || undefined} data-blocked={blocked != null || undefined}>
                        <label className="res-tick-box">
                          <input
                            type="checkbox"
                            aria-label={`Show ${KIND_LABEL[r.kind]}, ${new Date(r.ran_at).toLocaleString()}`}
                            checked={on}
                            onChange={(e) => show(toggleRun(checked, r.id, e.target.checked, runs))}
                          />
                        </label>
                        <button type="button" className="res-row" onClick={() => show([r.id])}>
                          <span className="res-row__top">
                            <b>{new Date(r.ran_at).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })}</b>
                          </span>
                          <span className="res-row__mid">
                            {r.metrics.peak_hz != null ? (
                              <>
                                <span>peak {r.metrics.peak_hz.toFixed(1)} Hz</span>
                                {pick && (
                                  <span>
                                    {pick.shaper} @ {pick.freq_hz.toFixed(1)}
                                  </span>
                                )}
                              </>
                            ) : (
                              <span>{keyMetric(r)}</span>
                            )}
                          </span>
                          {(r.is_baseline || r.tags.length > 0) && (
                            <span className="res-row__tags">
                              {r.is_baseline && <StatusChip tone="info" symbol="●" word="Baseline" />}
                              {r.tags.map((t) => (
                                <span key={t} className="res-tag">
                                  {t}
                                </span>
                              ))}
                            </span>
                          )}
                          {r.note && <span className="res-row__note">{excerpt(r.note)}</span>}
                          {blocked && <span className="res-row__note">Not in the chart: {blocked}</span>}
                        </button>
                      </li>
                    );
                  })}
                </ul>
              </section>
            ))}
          </div>

          <div className="res-view">
            {drawn.length > 0 ? (
              <section className="res-block" aria-label="Chart">
                <div className="res-opts">
                  {toggles.map(([label, text]) => (
                    <button
                      key={label}
                      type="button"
                      className="res-btn"
                      aria-pressed={curveSet.has(label)}
                      onClick={() =>
                        setCurveSet((s) => {
                          const next = new Set(s);
                          if (!next.delete(label)) next.add(label);
                          return next;
                        })
                      }
                    >
                      {text}
                    </button>
                  ))}
                  <span className="res-opts__gap" />
                  {!belts && (
                    <button type="button" className="res-btn" aria-pressed={responses} onClick={() => setResponses((v) => !v)}>
                      With shaper
                    </button>
                  )}
                  <button type="button" className="res-btn" aria-pressed={peaks} onClick={() => setPeaks((v) => !v)}>
                    Peaks
                  </button>
                  <button type="button" className="res-btn" aria-pressed={log} onClick={() => setLog((v) => !v)}>
                    Log
                  </button>
                  <button type="button" className="res-btn" aria-pressed={normalise} onClick={() => setNormalise((v) => !v)}>
                    Normalise
                  </button>
                </div>
                <ol className="res-keys">
                  {drawn.map(({ run }) => (
                    <li key={run.id} className={`res-key res-s${slots.get(run.id)}`}>
                      <span className="res-swatch" aria-hidden="true" />
                      <span className="res-key__name">
                        {number(run.id)}. {legendLabel(run)}
                      </span>
                      <button type="button" className="res-key__drop" aria-label={`Remove run ${number(run.id)}`} onClick={() => show(checked.filter((id) => id !== run.id))}>
                        ×
                      </button>
                    </li>
                  ))}
                </ol>
                <CompareChart lines={lines} maxFreq={maxFreq} log={log} normalised={normalise} peaks={peaks} number={number} />
                {responses && !belts && lines.some((l) => l.style === "response") && (
                  <p className="tl-muted res-small">Dotted: the vibrations left with the recommended shaper.</p>
                )}
              </section>
            ) : (
              shown.length === 0 && <p className="tl-muted">{checked.length ? "Loading…" : "Check a run to draw it."}</p>
            )}

            <ResonanceTrends printerId={printer.id} version={version} onOpen={(id) => show([id])} />

            {shown.length > 0 && (
              <div className="res-results">
                {shown.map((d) => (
                  <RunResults
                    key={d.run.id}
                    detail={d}
                    number={number(d.run.id)}
                    slot={slots.get(d.run.id) ?? 0}
                    allTags={overview.tags}
                    onChange={onChange}
                    onError={setError}
                  />
                ))}
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
