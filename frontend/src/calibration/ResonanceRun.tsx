/** One Shake&Tune run: figures, curves, the printer's graph, and the owner's notes. */
import { useEffect, useState } from "react";
import { shaketuneApi, type ShakeTunePatch, type ShakeTuneRunDetail } from "../api/shaketune";
import { relTime, StatusChip } from "../ui";
import ResonanceChart from "./ResonanceChart";
import { KIND_LABEL, roleLabel } from "./resonanceLogic";

interface Props {
  detail: ShakeTuneRunDetail;
  printerName: string;
  /** Tags used on any run, offered when typing a new one. */
  allTags: string[];
  /** Runs this one can be laid over, if any. */
  baseline: { id: number } | null;
  previous: { id: number } | null;
  onCompare: (other: number) => void;
  onChange: (next: ShakeTuneRunDetail) => void;
  onError: (message: string | null) => void;
}

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export default function ResonanceRun({ detail, printerName, allTags, baseline, previous, onCompare, onChange, onError }: Props) {
  const { run, curves } = detail;
  const [note, setNote] = useState(run.note ?? "");
  const [tag, setTag] = useState("");
  const [busy, setBusy] = useState(false);
  const [graph, setGraph] = useState<string | null>(null);
  const [raw, setRaw] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    setGraph(null);
    setRaw(null);
    if (run.has_graph) void shaketuneApi.graphUrl(run.id).then((u) => live && setGraph(u), () => {});
    if (run.has_raw) void shaketuneApi.rawUrl(run.id).then((u) => live && setRaw(u), () => {});
    return () => {
      live = false;
    };
  }, [run.id, run.has_graph, run.has_raw]);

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

  const { console: printed, metrics, params } = run;
  const similarity = printed.similarity ?? metrics.similarity;
  const health = printed.mechanical_health ?? metrics.mechanical_health;
  const tiles: [string, string][] = [];
  for (const r of printed.recommendations) tiles.push([roleLabel(r.role), `${r.shaper} @ ${r.freq_hz.toFixed(1)} Hz`]);
  if ((run.kind === "shaper_x" || run.kind === "shaper_y") && printed.recommendations.length === 0) {
    tiles.push(["Recommended shaper", "not captured"]);
  }
  if (metrics.peak_hz != null) tiles.push(["Main peak", `${metrics.peak_hz.toFixed(1)} Hz`]);
  if (metrics.damping != null) tiles.push(["Damping ratio", metrics.damping.toFixed(3)]);
  if (similarity != null) tiles.push(["Belt similarity", `${similarity.toFixed(1)} %`]);
  if (health) tiles.push(["Mechanical health", health]);
  if (printed.vibration_symmetry != null) tiles.push(["Vibration symmetry", `${printed.vibration_symmetry.toFixed(1)} %`]);

  return (
    <article className="res-run" aria-label={`${KIND_LABEL[run.kind]} run`}>
      <header className="res-run__head">
        <div>
          <h2 className="tl-h2">{KIND_LABEL[run.kind]}</h2>
          <p className="tl-muted res-run__sub">
            {printerName} · {new Date(run.ran_at).toLocaleString()}
            {run.source === "imported" ? " · imported" : ""}
          </p>
        </div>
        <button
          type="button"
          className="res-btn"
          aria-pressed={run.is_baseline}
          disabled={busy}
          onClick={() => void update({ baseline: !run.is_baseline })}
        >
          {run.is_baseline ? "Baseline ✓" : "Set as baseline"}
        </button>
      </header>

      {run.has_curves && (baseline || previous) && (
        <div className="tl-row">
          {baseline && (
            <button type="button" className="res-btn" onClick={() => onCompare(baseline.id)}>
              Compare with baseline
            </button>
          )}
          {previous && (
            <button type="button" className="res-btn" onClick={() => onCompare(previous.id)}>
              Compare with previous
            </button>
          )}
        </div>
      )}

      {tiles.length > 0 && (
        <div className="tl-tiles">
          {tiles.map(([k, v]) => (
            <div key={k} className="tl-tile">
              <span className="tl-kicker">{k}</span>
              <div className="res-tile__v">{v}</div>
            </div>
          ))}
        </div>
      )}

      <section className="res-block" aria-label="Notes and tags">
        <label className="tl-field">
          <span className="tl-label">Note</span>
          <textarea
            className="tl-input res-note"
            rows={3}
            value={note}
            placeholder="What changed before this run?"
            onChange={(e) => setNote(e.target.value)}
          />
        </label>
        <div className="tl-row">
          <button type="button" className="res-btn" disabled={busy || note.trim() === (run.note ?? "")} onClick={() => void update({ note })}>
            Save note
          </button>
          {run.note_at && (
            <span className="tl-muted res-small">
              {run.note_by} · {relTime(run.note_at)}
            </span>
          )}
        </div>
        <div className="tl-row">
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
            <input className="tl-input" aria-label="New tag" placeholder="Add tag" list="res-tags" value={tag} onChange={(e) => setTag(e.target.value)} />
            <datalist id="res-tags">
              {allTags.map((t) => (
                <option key={t} value={t} />
              ))}
            </datalist>
            <button type="submit" className="res-btn" disabled={busy || !tag.trim()}>
              Add
            </button>
          </form>
        </div>
      </section>

      {curves ? (
        <ResonanceChart key={run.id} curves={curves} />
      ) : (
        <p className="tl-note">
          {run.kind === "belts" || run.kind === "shaper_x" || run.kind === "shaper_y"
            ? run.has_raw
              ? "No curves yet for this run."
              : "No raw data for this run, so only the printer's graph is available."
            : "This test is kept as the printer's graph."}
        </p>
      )}

      {graph && (
        <figure className="res-graph">
          <figcaption className="tl-kicker">Graph from the printer</figcaption>
          <a href={graph} target="_blank" rel="noreferrer">
            <img src={graph} alt={`Shake&Tune graph, ${KIND_LABEL[run.kind]}`} />
          </a>
        </figure>
      )}

      <section className="res-block" aria-label="Context">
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
          <dd className="res-break">{run.stem}</dd>
        </dl>
        {printed.lines.length > 0 && <pre className="tl-code">{printed.lines.join("\n")}</pre>}
        {run.has_raw && (
          <div className="tl-row">
            <button type="button" className="res-btn" disabled={busy} onClick={() => void apply(shaketuneApi.recompute(run.id))}>
              Recompute curves
            </button>
            {raw && (
              <a className="res-link" href={raw} download>
                Download raw data
              </a>
            )}
          </div>
        )}
        {!run.has_raw && (
          <p>
            <StatusChip tone="off" symbol="○" word="No raw data" />
          </p>
        )}
      </section>
    </article>
  );
}
