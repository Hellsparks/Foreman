import type { CompatResult } from "../api/types/CompatResult";

/** Dot colour for a verdict. */
function verdictColor(v: CompatResult["verdict"]): string {
  if (v === "ready") return "var(--fw-success)";
  if (v === "plate") return "var(--fw-warning)";
  if (v === "busy" || v === "offline" || v === "cloud_only") return "var(--fw-muted)";
  return "var(--fw-danger)";
}

interface Props {
  result: CompatResult;
  busy: boolean;
  plateConfirmed: boolean;
  onPrintNow: () => void;
  onQueue: () => void;
}

/** One printer in the Send panel: name, the full reason (wraps, never cut) and
 *  only the actions the server's verdict → actions rule allows (`result.actions`). */
export default function SendRow({ result: c, busy, plateConfirmed, onPrintNow, onQueue }: Props) {
  const a = c.actions;
  return (
    <div className="fw-send-row" data-verdict={c.verdict}>
      <span className="fw-send-dot" style={{ color: verdictColor(c.verdict) }} aria-hidden="true">
        ●
      </span>
      <span className="fw-send-name">{c.printer_name}</span>
      <span className="fw-send-reason">
        {c.reason}
        {c.quick_fix && c.verdict !== "plate" && <span className="fw-send-fix"> · {c.quick_fix}</span>}
      </span>
      {(a.print_now || a.queue) && (
        <span className="fw-send-actions">
          {a.print_now && (
            <button
              type="button"
              className="fb-button fb-primary fb-small"
              disabled={busy || (a.needs_plate_confirm && !plateConfirmed)}
              onClick={onPrintNow}
            >
              Print now
            </button>
          )}
          {a.queue && (
            <button
              type="button"
              className="fb-button fb-small"
              disabled={busy}
              title={`Add to ${c.printer_name}'s queue`}
              onClick={onQueue}
            >
              Queue
            </button>
          )}
        </span>
      )}
    </div>
  );
}
