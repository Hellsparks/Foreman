/**
 * Tools → Calibration → Resonance (doc 15): the Shake&Tune history. Run list on
 * the left, the run on the right; on a phone one after the other. It only reads
 * from printers.
 */
import { useCallback, useEffect, useMemo, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { shaketuneApi, type ShakeTuneOverview, type ShakeTuneRun, type ShakeTuneRunDetail } from "../api/shaketune";
import { useEventStream } from "../hooks/useEventStream";
import { usePhone } from "../hooks/useMediaQuery";
import { BackButton, EmptyState, FilterBar, relTime, StatusChip } from "../ui";
import ResonanceRun from "./ResonanceRun";
import ResonanceCompare from "./ResonanceCompare";
import ResonanceTrends from "./ResonanceTrends";
import { baselineOf, blockedReason, previousOf } from "./compareLogic";
import { excerpt, KIND_LABEL, keyMetric } from "./resonanceLogic";
import "./Resonance.css";

const TOPICS = ["shaketune"];
const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export default function Resonance() {
  const [params, setParams] = useSearchParams();
  const phone = usePhone();
  const [overview, setOverview] = useState<ShakeTuneOverview | null>(null);
  const [runs, setRuns] = useState<ShakeTuneRun[]>([]);
  const [detail, setDetail] = useState<ShakeTuneRunDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [scanning, setScanning] = useState(false);

  // Filters and the open run live in the address, so a run can be linked to.
  const printer = params.get("printer") ?? "";
  const kind = params.get("kind") ?? "";
  const tag = params.get("tag") ?? "";
  const open = Number(params.get("run")) || null;
  const compareParam = params.get("compare") ?? "";
  const compared = useMemo(() => compareParam.split(",").map(Number).filter(Boolean), [compareParam]);
  const [ticked, setTicked] = useState<number[]>(compared);
  const [compareVersion, setCompareVersion] = useState(0);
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
        { replace: !changes.run && !changes.compare },
      ),
    [setParams],
  );

  const load = useCallback(async () => {
    try {
      const [o, r] = await Promise.all([shaketuneApi.overview(), shaketuneApi.runs()]);
      setOverview(o);
      setRuns(r);
    } catch (e) {
      setError(errText(e));
    }
  }, []);
  useEffect(() => void load(), [load]);
  useEventStream(
    useCallback(() => {
      void load();
      setCompareVersion((v) => v + 1);
    }, [load]),
    TOPICS,
  );

  const shown = runs.filter(
    (r) => (!printer || String(r.printer_id) === printer) && (!kind || r.kind === kind) && (!tag || r.tags.includes(tag)),
  );
  // Desktop shows the newest run until one is picked.
  const comparing = compared.length >= 2;
  const selected = comparing ? null : (open ?? (phone ? null : (shown[0]?.id ?? null)));
  const tickedRuns = ticked.flatMap((id) => runs.filter((r) => r.id === id));
  const openRun = (id: number) => set({ run: String(id), compare: "" });
  const compare = (ids: number[]) => {
    setTicked(ids);
    set({ compare: ids.join(","), run: "" });
  };

  useEffect(() => {
    if (selected == null) return setDetail(null);
    let live = true;
    void shaketuneApi.run(selected).then(
      (d) => live && setDetail(d),
      (e) => live && setError(errText(e)),
    );
    return () => {
      live = false;
    };
  }, [selected]);

  const onChange = (next: ShakeTuneRunDetail) => {
    setDetail(next);
    void load();
  };

  const scan = async (id: number) => {
    setScanning(true);
    setMessage(null);
    try {
      const r = await shaketuneApi.scan(id);
      const found = `${r.added} new, ${r.on_printer} on the printer, ${r.with_raw} with raw data.`;
      const later = r.deferred ? " The printer is busy, so new results weren't copied; try again when it's idle." : "";
      setMessage(r.problems.length ? `${found} Problems: ${r.problems.join("; ")}` : found + later);
      setError(null);
      await load();
    } catch (e) {
      setError(errText(e));
    } finally {
      setScanning(false);
    }
  };

  const saveKeep = async (value: string) => {
    const keep = Number(value);
    if (!Number.isInteger(keep) || keep < 0 || keep === overview?.keep_raw_runs) return;
    try {
      await shaketuneApi.saveSettings({ keep_raw_runs: keep });
      setError(null);
      await load();
      if (selected != null) setDetail(await shaketuneApi.run(selected));
    } catch (e) {
      setError(errText(e));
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

  const nameOf = (id: number) => overview.printers.find((p) => p.id === id)?.name ?? `Printer ${id}`;
  const chosen = overview.printers.find((p) => String(p.id) === printer);
  const scannable = chosen ?? (overview.printers.length === 1 ? overview.printers[0] : undefined);
  const viewing = selected != null || comparing;
  const showList = !phone || !viewing;
  const showRun = !phone || viewing;
  // Trends belong to one printer: the filtered one, or the only one.
  const trendPrinter = chosen ?? (overview.printers.length === 1 ? overview.printers[0] : undefined);

  return (
    <div className="res">
      {error && (
        <p className="tl-error" role="alert">
          {error}
        </p>
      )}
      {overview.printers.length === 0 ? (
        <EmptyState>No Klipper printer with Shake&amp;Tune is connected yet. Results are copied here as they appear.</EmptyState>
      ) : (
        <>
          {showList && (
            <FilterBar
              label="Run filters"
              filters={[
                { kind: "select", key: "printer", label: "Printer", value: printer, onChange: (v) => set({ printer: v, run: "" }), options: [["", "All printers"], ...overview.printers.map((p): [string, string] => [String(p.id), p.name])] },
                { kind: "select", key: "kind", label: "Test", value: kind, onChange: (v) => set({ kind: v, run: "" }), options: [["", "All tests"], ...Object.entries(KIND_LABEL)] },
                ...(overview.tags.length
                  ? [{ kind: "select" as const, key: "tag", label: "Tag", value: tag, onChange: (v: string) => set({ tag: v, run: "" }), options: [["", "All tags"], ...overview.tags.map((t): [string, string] => [t, t])] as [string, string][] }]
                  : []),
              ]}
              onClear={() => set({ printer: "", kind: "", tag: "", run: "" })}
              count={`${shown.length} of ${runs.length} runs`}
              extra={
                <>
                  {scannable?.installed && (
                    <button type="button" className="res-btn" disabled={scanning} onClick={() => void scan(scannable.id)}>
                      {scanning ? "Copying…" : "Copy new results"}
                    </button>
                  )}
                  <label className="res-keep" title="Raw recordings are large. Graphs, curves and notes are always kept.">
                    Keep raw data for
                    <input
                      className="tl-input"
                      type="number"
                      min={0}
                      key={overview.keep_raw_runs}
                      defaultValue={overview.keep_raw_runs}
                      onBlur={(e) => void saveKeep(e.target.value)}
                      onKeyDown={(e) => e.key === "Enter" && void saveKeep(e.currentTarget.value)}
                    />
                    runs
                  </label>
                </>
              }
            />
          )}
          {message && (
            <p className="tl-note" role="status">
              {message}
            </p>
          )}
          {showList && trendPrinter && <ResonanceTrends printerId={trendPrinter.id} version={runs} onOpen={openRun} />}
          <div className="res-split">
            {showList &&
              (shown.length === 0 ? (
                <EmptyState>{runs.length ? "No run matches the filters." : "No results copied yet. Run a Shake&Tune test on the printer."}</EmptyState>
              ) : (
                <div className="res-block">
                <div className="res-pickbar">
                  <button type="button" className="res-btn" disabled={tickedRuns.length < 2} onClick={() => compare(tickedRuns.map((r) => r.id))}>
                    Compare{tickedRuns.length ? ` ${tickedRuns.length}` : ""} runs
                  </button>
                  {ticked.length > 0 ? (
                    <button type="button" className="res-btn" onClick={() => (setTicked([]), set({ compare: "" }))}>
                      Clear
                    </button>
                  ) : (
                    <span className="tl-muted res-small">Tick 2 to 8 runs of one test.</span>
                  )}
                </div>
                <ul className="res-list" aria-label="Runs">
                  {shown.map((r) => {
                    const blocked = blockedReason(r, tickedRuns);
                    return (
                    <li key={r.id} className="res-item">
                      <label className="res-tick-box" title={blocked ?? undefined}>
                        <input
                          type="checkbox"
                          aria-label={`Compare ${KIND_LABEL[r.kind]}, ${new Date(r.ran_at).toLocaleString()}`}
                          disabled={blocked != null}
                          checked={ticked.includes(r.id)}
                          onChange={(e) => {
                            const next = e.target.checked ? [...ticked, r.id] : ticked.filter((id) => id !== r.id);
                            setTicked(next);
                            if (comparing) set({ compare: next.length >= 2 ? next.join(",") : "" });
                          }}
                        />
                      </label>
                      <button type="button" className="res-row" aria-current={r.id === selected || undefined} onClick={() => openRun(r.id)}>
                        <span className="res-row__top">
                          <b>{KIND_LABEL[r.kind]}</b>
                          <span className="tl-muted">{relTime(r.ran_at)}</span>
                        </span>
                        <span className="res-row__mid">
                          {!printer && overview.printers.length > 1 && <span>{nameOf(r.printer_id)}</span>}
                          <span>{keyMetric(r)}</span>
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
                        {!r.has_curves && blocked && <span className="res-row__note">Can't compare: {blocked}</span>}
                      </button>
                    </li>
                    );
                  })}
                </ul>
                </div>
              ))}
            {showRun && (
              <div className="res-view">
                {phone && <BackButton label="Runs" onClick={() => set({ run: "", compare: "" })} />}
                {comparing && (
                  <ResonanceCompare
                    ids={compared}
                    nameOf={nameOf}
                    version={compareVersion}
                    onRemove={(id) => {
                      const next = compared.filter((o) => o !== id);
                      setTicked(next);
                      set({ compare: next.length >= 2 ? next.join(",") : "" });
                    }}
                    onOpen={openRun}
                  />
                )}
                {detail && detail.run.id === selected && (
                  <ResonanceRun
                    key={detail.run.id}
                    detail={detail}
                    printerName={nameOf(detail.run.printer_id)}
                    allTags={overview.tags}
                    baseline={baselineOf(detail.run, runs)}
                    previous={previousOf(detail.run, runs)}
                    onCompare={(other) => compare([detail.run.id, other])}
                    onChange={onChange}
                    onError={setError}
                  />
                )}
              </div>
            )}
          </div>
        </>
      )}
    </div>
  );
}
