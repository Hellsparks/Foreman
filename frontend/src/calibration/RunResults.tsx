/** One checked run under the chart: what it recommends, then notes and context. */
import { useRef, useState } from "react";
import { shaketuneApi, type ShakeTunePatch, type ShakeTuneRunDetail } from "../api/shaketune";
import { relTime, StatusChip } from "../ui";
import { recommendations } from "./compareLogic";
import { KIND_LABEL, roleLabel } from "./resonanceLogic";

interface Props {
  detail: ShakeTuneRunDetail;
  /** The run's number and line style in the chart, when it is drawn there. */
  number: number;
  slot: number;
  /** Tags used on any run, offered when typing a new one. */
  allTags: string[];
  onChange: (next: ShakeTuneRunDetail) => void;
  onError: (message: string | null) => void;
}

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export default function RunResults({ detail, number, slot, allTags, onChange, onError }: Props) {
  const { run, curves } = detail;
  const [note, setNote] = useState(run.note ?? "");
  const [tag, setTag] = useState("");
  const [busy, setBusy] = useState(false);
  const [graph, setGraph] = useState<string | null>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  const graphOnly = !curves;

  const apply = async (call: Promise<ShakeTuneRunDetail>) => {
    setBusy(true);
    try {
      onChange(await call);
      onError(null);
      return true;
    } catch (e) {
      onError(errText(e));
      return false;
    } finally {
      setBusy(false);
    }
  };
  const update = (patch: ShakeTunePatch) => apply(shaketuneApi.update(run.id, patch));

  const addTag = async () => {
    const name = tag.trim();
    if (name && (await update({ tags: [...run.tags, name] }))) setTag("");
  };

  // The link is signed and short lived, so it is made when asked for.
  const openGraph = async () => {
    try {
      setGraph(await shaketuneApi.graphUrl(run.id));
      dialog.current?.showModal?.();
    } catch (e) {
      onError(errText(e));
    }
  };
  const download = async () => {
    try {
      window.location.assign(await shaketuneApi.rawUrl(run.id));
    } catch (e) {
      onError(errText(e));
    }
  };

  const { console: printed, metrics, params } = run;
  const picks = recommendations(run);
  const similarity = printed.similarity ?? metrics.similarity;
  const health = printed.mechanical_health ?? metrics.mechanical_health;
  const facts: [string, string][] = [];
  if (metrics.peak_hz != null) facts.push(["Main peak", `${metrics.peak_hz.toFixed(1)} Hz`]);
  const peaks = curves?.series[0]?.peaks ?? [];
  if (run.kind !== "belts" && peaks.length > 1) facts.push(["All peaks", `${peaks.map((p) => p.toFixed(1)).join(", ")} Hz`]);
  if (metrics.damping != null) facts.push(["Damping ratio", metrics.damping.toFixed(3)]);
  if (similarity != null) facts.push(["Belt similarity", `${similarity.toFixed(1)} %`]);
  if (health) facts.push(["Mechanical health", health]);
  if (run.kind === "belts") {
    for (const s of curves?.series ?? []) facts.push([`${s.label} peaks`, s.peaks.length ? `${s.peaks.map((p) => p.toFixed(1)).join(", ")} Hz` : "none"]);
  }
  if (printed.vibration_symmetry != null) facts.push(["Vibration symmetry", `${printed.vibration_symmetry.toFixed(1)} %`]);
  const roleOf = (name: string) => picks.find((p) => p.shaper === name.toUpperCase())?.role;

  return (
    <article className="res-result" aria-label={`${KIND_LABEL[run.kind]} results`}>
      <header className={`res-result__head res-s${slot}`}>
        {!graphOnly && <span className="res-swatch" aria-hidden="true" />}
        <h3 className="res-result__title">
          {graphOnly ? "" : `${number}. `}
          {KIND_LABEL[run.kind]}
        </h3>
        <span className="tl-muted res-small">
          {new Date(run.ran_at).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })}
        </span>
        {run.has_graph && (
          <button type="button" className="res-linkbtn" onClick={() => void openGraph()}>
            Original graph
          </button>
        )}
      </header>

      {picks.length > 0 && (
        <div className="res-picks">
          {picks.map((p) => (
            <div key={p.role} className="res-pick">
              <span className="tl-kicker">{roleLabel(p.role)}</span>
              <b>
                {p.shaper} @ {p.freq_hz.toFixed(1)} Hz
              </b>
            </div>
          ))}
        </div>
      )}

      {metrics.shapers.length > 0 && (
        <div className="res-tablewrap">
          <table className="res-table" aria-label="Shapers">
            <thead>
              <tr>
                <th>Shaper</th>
                <th>Frequency</th>
                <th>Vibrations</th>
                <th>Smoothing</th>
                <th>Max accel</th>
              </tr>
            </thead>
            <tbody>
              {metrics.shapers.map((s) => (
                <tr key={s.name} data-pick={roleOf(s.name) ? "" : undefined}>
                  <td>{s.name.toUpperCase()}</td>
                  <td>{s.freq_hz.toFixed(1)} Hz</td>
                  <td>{(s.vibrations * 100).toFixed(1)} %</td>
                  <td>{s.smoothing.toFixed(3)}</td>
                  <td>{Math.round(s.max_accel / 10) * 10}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {metrics.shapers.length > 0 && metrics.scv_assumed && (
        <p className="tl-note">
          Assumes square_corner_velocity {metrics.scv}: the printer's own setting wasn't known. It is recomputed when the printer connects.
        </p>
      )}

      {facts.length > 0 && (
        <dl className="res-facts">
          {facts.map(([k, v]) => (
            <div key={k} className="res-facts__row">
              <dt>{k}</dt>
              <dd>{v}</dd>
            </div>
          ))}
        </dl>
      )}

      {graphOnly && (
        <p className="tl-note">
          {run.kind === "belts" || run.kind === "shaper_x" || run.kind === "shaper_y"
            ? "No raw data for this run, so only the printer's graph is available."
            : "This test is kept as the printer's graph."}
        </p>
      )}

      <section className="res-block" aria-label="Notes and tags">
        <textarea
          className="tl-input res-note"
          rows={2}
          aria-label="Note"
          value={note}
          placeholder="Note: what changed before this run?"
          onChange={(e) => setNote(e.target.value)}
        />
        <div className="tl-row">
          {note.trim() !== (run.note ?? "") ? (
            <button type="button" className="res-btn" disabled={busy} onClick={() => void update({ note })}>
              Save note
            </button>
          ) : (
            run.note_at && (
              <span className="tl-muted res-small">
                {run.note_by} · {relTime(run.note_at)}
              </span>
            )
          )}
          {run.tags.map((t) => (
            <span key={t} className="res-tag">
              {t}
              <button type="button" aria-label={`Remove tag ${t}`} disabled={busy} onClick={() => void update({ tags: run.tags.filter((o) => o !== t) })}>
                ×
              </button>
            </span>
          ))}
          <form
            className="res-tagform"
            onSubmit={(e) => {
              e.preventDefault();
              void addTag();
            }}
          >
            <input className="tl-input" aria-label="New tag" placeholder="Add tag" list={`res-tags-${run.id}`} value={tag} onChange={(e) => setTag(e.target.value)} />
            <datalist id={`res-tags-${run.id}`}>
              {allTags.map((t) => (
                <option key={t} value={t} />
              ))}
            </datalist>
            {tag.trim() && (
              <button type="submit" className="res-btn" disabled={busy}>
                Add
              </button>
            )}
          </form>
          <button type="button" className="res-btn" aria-pressed={run.is_baseline} disabled={busy} onClick={() => void update({ baseline: !run.is_baseline })}>
            {run.is_baseline ? "Baseline ✓" : "Set as baseline"}
          </button>
        </div>
      </section>

      <details className="res-context">
        <summary>Details</summary>
        <dl className="res-facts">
          {params.command && (
            <>
              <dt>Command</dt>
              <dd className="tl-code-inline">{params.command}</dd>
            </>
          )}
          <dt>Shake&amp;Tune</dt>
          <dd>{run.st_version ?? "version unknown"}</dd>
          {params.klipper_version && (
            <>
              <dt>Klipper</dt>
              <dd>{params.klipper_version}</dd>
            </>
          )}
          <dt>Serviced since the run before</dt>
          <dd>{detail.maintenance_since_previous.join(", ") || "nothing logged"}</dd>
          <dt>File</dt>
          <dd className="res-break">
            {run.stem}
            {run.source === "imported" ? " (imported)" : ""}
          </dd>
        </dl>
        {printed.lines.length > 0 && <pre className="tl-code">{printed.lines.join("\n")}</pre>}
        {run.has_raw ? (
          <div className="tl-row">
            <button type="button" className="res-btn" disabled={busy} onClick={() => void apply(shaketuneApi.recompute(run.id))}>
              Recompute
            </button>
            <button type="button" className="res-btn" onClick={() => void download()}>
              Download raw data
            </button>
          </div>
        ) : (
          <p>
            <StatusChip tone="off" symbol="○" word="No raw data" />
          </p>
        )}
      </details>

      <dialog ref={dialog} className="res-dialog" aria-label="Original graph" onClose={() => setGraph(null)}>
        <form method="dialog" className="res-dialog__bar">
          <span className="tl-kicker">Graph from the printer</span>
          <button type="submit" className="res-btn">
            Close
          </button>
        </form>
        {graph && <img src={graph} alt={`Shake&Tune graph, ${KIND_LABEL[run.kind]}`} />}
      </dialog>
    </article>
  );
}
