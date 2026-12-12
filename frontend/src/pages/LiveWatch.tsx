import type { PrinterStatus } from "../api/types/PrinterStatus";
import { ProgressBar, SectionLabel, Swatch } from "../ui";

function hms(secs: number): string {
  const h = Math.floor(secs / 3600);
  const m = Math.round((secs % 3600) / 60);
  return h > 0 ? `${h} h ${m} min` : `${m} min`;
}

/** Live tab panel for a watch-only printer: why it is watch-only, then what can be watched
 *  (state, progress, AMS). No controls. */
export default function LiveWatch({ status, reason, note }: { status: PrinterStatus | null; reason: string | null; /** Why there is no camera picture. */ note?: string }) {
  const trays = (status?.ams_trays ?? []).filter((t) => t.slot < 254);
  const pct = status?.progress != null ? Math.round(status.progress * 100) : null;
  const active = status?.state === "printing" || status?.state === "paused";
  return (
    <section className="live-panel live-panel--gap live-watch" aria-label="Watch only">
      <div className="live-watch__label">
        <span className="live-watch__tag">Watch only</span>
        <span className="live-watch__why">{reason ?? "Foreman can show this printer's status but not control it."}</span>
        {note && <span className="live-watch__why">{note}</span>}
      </div>
      <div className="live-watch__row">
        <span className="live-watch__k">State</span>
        <span>{status?.state ?? "connecting"}</span>
      </div>
      {active && (
        <>
          {status?.filename && (
            <div className="live-watch__row">
              <span className="live-watch__k">File</span>
              <span className="live-watch__file">{status.filename}</span>
            </div>
          )}
          {pct != null && (
            <div className="live-watch__row">
              <span className="live-watch__k">Progress</span>
              <span>
                {pct} %{status?.remaining_time != null ? ` · ${hms(status.remaining_time)} left` : ""}
                {status?.layer != null && status.total_layers ? ` · layer ${status.layer}/${status.total_layers}` : ""}
              </span>
            </div>
          )}
          {pct != null && <ProgressBar value={pct} label="Print progress" />}
        </>
      )}
      {trays.length > 0 && (
        <>
          <SectionLabel as="h2">AMS</SectionLabel>
          <ul className="live-watch__ams" role="list">
            {trays.map((t) => (
              <li key={t.slot}>
                <Swatch kind={t.color ? "solid" : "empty"} color={t.color ? `#${t.color.slice(0, 6)}` : undefined} />
                <span>{t.material ?? "empty"}</span>
                {t.remaining != null && t.remaining >= 0 && <span className="live-watch__k">{t.remaining} %</span>}
              </li>
            ))}
          </ul>
        </>
      )}
    </section>
  );
}
