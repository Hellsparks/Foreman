/** Jobs → Stats and Printer → History: how often prints fail, when, why and on what. */
import { failLabel, type JobStats } from "../api/jobs";
import type { FailUsageStat } from "../api/types/FailUsageStat";
import { buckets, type Bucket } from "./failureBuckets";

const pct = (failed: number, jobs: number) => `${Math.round((failed / Math.max(1, jobs)) * 100)}%`;

const shortDate = (day: string) =>
  new Date(`${day}T12:00:00Z`).toLocaleDateString([], { month: "short", day: "numeric" });

function span(b: Bucket): string {
  return b.from === b.to ? shortDate(b.from) : `${shortDate(b.from)} – ${shortDate(b.to)}`;
}

/** One column per bucket; its height is the failure rate. No jobs: no column. */
function Trend({ name, columns }: { name: string; columns: Bucket[] }) {
  const used = columns.filter((b) => b.jobs > 0);
  return (
    <div className="jh-trend">
      <div
        className="jh-trend__cols"
        role="img"
        aria-label={`Failure rate over time, ${name}: ${used.map((b) => `${span(b)} ${b.failed} of ${b.jobs}`).join(", ")}`}
      >
        {columns.map((b) => (
          <span key={b.to} className="jh-trend__col" title={`${span(b)}: ${b.jobs ? `${b.failed} of ${b.jobs} failed` : "nothing printed"}`}>
            {b.jobs > 0 && (
              <span
                className={b.failed ? "jh-trend__fill" : "jh-trend__fill jh-trend__fill--none"}
                style={b.failed ? { height: `${(b.failed / b.jobs) * 100}%` } : undefined}
              />
            )}
          </span>
        ))}
      </div>
      <div className="jh-trend__axis" aria-hidden="true">
        <span>{shortDate(columns[0].from)}</span>
        <span>{shortDate(columns[columns.length - 1].to)}</span>
      </div>
    </div>
  );
}

function RateBars({ rows, label }: { rows: FailUsageStat[]; label: (u: FailUsageStat) => string }) {
  return rows.map((u) => (
    <div key={`${u.spool_id ?? ""}-${u.key}`} className="jh-bar">
      <span className="jh-bar__name">{label(u)}</span>
      <div className="jh-bar__track" aria-hidden="true">
        <div className="jh-bar__fill jh-bar__fill--fail" style={{ width: pct(u.failed, u.jobs) }} />
      </div>
      <span className="jh-bar__val">
        {u.failed} of {u.jobs} · {pct(u.failed, u.jobs)}
      </span>
    </div>
  ));
}

export default function FailureStats({ stats: s, days, spools }: { stats: JobStats; days: number; spools: boolean }) {
  const printers = s.printers
    .map((p) => {
      const rows = s.fail_days.filter((d) => d.printer_id === p.printer_id);
      return {
        ...p,
        columns: buckets(rows, days),
        rated: rows.reduce((n, d) => n + d.jobs, 0),
        reasons: s.fail_reasons.filter((r) => r.printer_id === p.printer_id).slice(0, 3),
      };
    })
    .filter((p) => p.rated > 0);

  return (
    <>
      <section className="jh-panel" aria-labelledby="jh-fail">
        <h2 id="jh-fail" className="jh-cap">
          Failure rate · last {days} days
        </h2>
        {printers.length === 0 && <p className="jh-muted">No finished prints in this period.</p>}
        {printers.map((p) => (
          <div key={p.printer_id ?? p.name} className="jh-fail">
            <div className="jh-fail__head">
              <span className="jh-fail__name">{p.name}</span>
              <span className="jh-mono">
                {p.failed} of {p.rated} failed · {pct(p.failed, p.rated)}
              </span>
            </div>
            <Trend name={p.name} columns={p.columns} />
            <div className="jh-fail__why">
              {p.reasons.length === 0
                ? "No failures."
                : `Top reasons: ${p.reasons.map((r) => `${failLabel(r.category)} ${r.count}`).join(" · ")}`}
            </div>
          </div>
        ))}
      </section>
      <div className="jh-two">
        <section className="jh-panel" aria-labelledby="jh-fail-mat">
          <h2 id="jh-fail-mat" className="jh-cap">
            Failures by material
          </h2>
          {s.fails_by_material.length === 0 && <p className="jh-muted">No failures in this period.</p>}
          <RateBars rows={s.fails_by_material} label={(u) => u.key} />
        </section>
        {spools && (
          <section className="jh-panel" aria-labelledby="jh-fail-spool">
            <h2 id="jh-fail-spool" className="jh-cap">
              Failures by spool
            </h2>
            {s.fails_by_spool.length === 0 && <p className="jh-muted">No failures on a linked spool.</p>}
            <RateBars rows={s.fails_by_spool} label={(u) => `#${u.spool_id} · ${u.key}`} />
          </section>
        )}
      </div>
    </>
  );
}
