/** Cockpit pieces shared by the desktop and phone layouts: camera, Up next, Just finished. */
import { useEffect, useState } from "react";
import type { Job, JobOutcome } from "../api/jobs";
import { EmptyState, Swatch, relTime } from "../ui";
import type { UpNextRow } from "./cockpitLogic";

export function Camera({ url, none }: { url: string | null; none: string }) {
  const [err, setErr] = useState(false);
  useEffect(() => setErr(false), [url]);
  if (url && !err) return <img src={url} alt="" className="cockpit-card__img" onError={() => setErr(true)} />;
  return <span className="cockpit-card__cam-label">{url ? "No signal" : none}</span>;
}

function fmtTime(secs: number | null): string | null {
  if (secs == null) return null;
  const m = Math.round(secs / 60);
  return m < 60 ? `${m} m` : `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")} m`;
}

export function UpNext({ rows, loaded }: { rows: UpNextRow[]; loaded: boolean }) {
  if (!loaded) return <p className="cockpit-panel__muted">Loading…</p>;
  if (rows.length === 0) return <EmptyState action={{ label: "Add job", to: "/library" }}>Nothing queued.</EmptyState>;
  return (
    <ul className="cockpit-list" role="list">
      {rows.map((r) => (
        <li key={r.id} className="cockpit-list__row">
          <Swatch kind={r.card.colour ? "solid" : "empty"} color={r.card.colour ?? undefined} size={14} />
          <span className="cockpit-list__text">
            <span className="cockpit-list__title" title={r.file}>
              {r.file}
            </span>
            <span className="cockpit-list__meta">
              {[r.where, r.card.material, fmtTime(r.card.print_time_secs)].filter(Boolean).join(" · ")}
            </span>
          </span>
        </li>
      ))}
    </ul>
  );
}

function outcomeText(j: Job): string {
  if (j.outcome === "good") return "✓ Good";
  if (j.outcome === "failed") return "✖ Failed";
  if (j.outcome === "cancelled") return "Cancelled";
  return "Unrated";
}

export function JustFinished({
  jobs: list,
  loaded,
  busy,
  onRate,
}: {
  jobs: Job[];
  loaded: boolean;
  busy: boolean;
  onRate: (j: Job, o: JobOutcome) => void;
}) {
  if (!loaded) return <p className="cockpit-panel__muted">Loading…</p>;
  if (list.length === 0) return <EmptyState>No finished jobs yet.</EmptyState>;
  return (
    <ul className="cockpit-list" role="list">
      {list.map((j) => (
        <li key={j.id} className="cockpit-list__row cockpit-list__row--job">
          <span className="cockpit-list__text">
            <span className="cockpit-list__title" title={j.file_name}>
              {j.file_name}
            </span>
            <span className="cockpit-list__meta">
              {[j.printer_name, j.ended_at ? relTime(j.ended_at) : null, outcomeText(j)].filter(Boolean).join(" · ")}
            </span>
          </span>
          {j.outcome !== "cancelled" && (
            <span className="cockpit-rate" role="group" aria-label={`Rate ${j.file_name}`}>
              <button
                type="button"
                className="cockpit-rate__btn"
                aria-pressed={j.outcome === "good"}
                disabled={busy}
                onClick={() => onRate(j, "good")}
              >
                Good
              </button>
              <button
                type="button"
                className="cockpit-rate__btn"
                aria-pressed={j.outcome === "failed"}
                disabled={busy}
                onClick={() => onRate(j, "failed")}
              >
                Failed
              </button>
            </span>
          )}
        </li>
      ))}
    </ul>
  );
}
