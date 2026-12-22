/** Jobs → History and Stats tabs (docs/ui-ref/Jobs.dc.html lines 105–209, task 3.6). */
import { useFilament } from "../filament/policy";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { api, type PrinterWithStatus } from "../api/client";
import { FAIL_CATEGORIES, failLabel, jobs, type FailCategory, type Job, type JobOutcome, type JobStats } from "../api/jobs";
import FailureStats from "./FailureStats";
import { useEventStream } from "../hooks/useEventStream";
import { useSignedUrl } from "../hooks/useSignedUrl";
import { confirmDialog, EmptyState, FilterBar, StatusChip, relTime, type Tone } from "../ui";
import { OVERLAY_INSPECTOR_QUERY, usePhone } from "../hooks/useMediaQuery";
import EdgePanel from "../ui/EdgePanel";

const JOB_TOPICS = ["job"];

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function fmtDuration(secs: number | null | undefined): string {
  if (secs == null) return "—";
  const m = Math.round(secs / 60);
  if (m < 60) return `${m} m`;
  return `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")} m`;
}

export function fmtGrams(g: number | null | undefined): string {
  if (g == null) return "—";
  if (g >= 1000) return `${(g / 1000).toFixed(2)} kg`;
  return `${g < 10 ? g.toFixed(1) : Math.round(g)} g`;
}

function fmtWhen(iso: string | null): string {
  if (!iso) return "—";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const now = new Date();
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day(now) - day(d)) / 86_400_000);
  const hm = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  if (diff === 0) return `Today ${hm}`;
  if (diff === 1) return `Yesterday ${hm}`;
  if (diff < 7) return `${d.toLocaleDateString([], { weekday: "short" })} ${hm}`;
  return d.toLocaleDateString([], { year: "numeric", month: "short", day: "numeric" });
}

/** Outcome chip: tone, symbol, word. */
export function outcomeChip(j: Job): { tone: Tone; sym: string; word: string } {
  if (j.end === "running") return { tone: "info", sym: "▶", word: "Printing" };
  switch (j.outcome) {
    case "good":
      return { tone: "ok", sym: "✓", word: "Good" };
    case "failed": {
      const why = j.fail_category ? failLabel(j.fail_category) : j.fail_reason;
      return { tone: "bad", sym: "✖", word: why ? `Failed · ${why}` : "Failed" };
    }
    case "cancelled":
      return { tone: "off", sym: "○", word: "Cancelled" };
    default:
      return { tone: "warn", sym: "◌", word: "Not rated" };
  }
}

function spoolText(j: Job): string {
  const ids = j.tools.map((t) => t.spool_id).filter((x): x is number => x != null);
  return ids.length ? ids.map((i) => `#${i}`).join(" · ") : "";
}

function Thumb({ path }: { path: string | null }) {
  const url = useSignedUrl(path);
  const [broken, setBroken] = useState(false);
  if (!url || broken) return <span className="jh-thumb jh-thumb--blank" aria-hidden="true" />;
  return <img className="jh-thumb" src={url} alt="" width={48} height={36} onError={() => setBroken(true)} />;
}

/** Refetch (debounced) on job events. */
function useJobEvents(reload: () => void) {
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const onEvent = useCallback(
    (ev: { type: string }) => {
      if (ev.type !== "job") return;
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(reload, 200);
    },
    [reload],
  );
  useEventStream(onEvent, JOB_TOPICS);
  useEffect(() => () => void (timer.current && clearTimeout(timer.current)), []);
}

function usePrinters(): PrinterWithStatus[] {
  const [printers, setPrinters] = useState<PrinterWithStatus[]>([]);
  useEffect(() => {
    api.listPrinters().then(setPrinters).catch(() => {});
  }, []);
  return printers;
}

// ---------------------------------------------------------------------------
// History
// ---------------------------------------------------------------------------

const OUTCOMES: [string, string][] = [
  ["all", "All"],
  ["good", "Good"],
  ["failed", "Failed"],
  ["cancelled", "Cancelled"],
  ["unrated", "Not rated"],
];

export function JobsHistory({
  notify,
  fixedPrinterId,
  openJob,
}: {
  notify: (text: string) => void;
  /** Printer page → History: one printer's jobs, no printer filter or column. */
  fixedPrinterId?: number;
  /** Open this job's inspector (deep link); a new object each time it should open. */
  openJob?: { id: number } | null;
}) {
  const phone = usePhone();
  const printers = usePrinters();
  const [q, setQ] = useState("");
  const [outcome, setOutcome] = useState("all");
  const [printerId, setPrinterId] = useState<number | null>(fixedPrinterId ?? null);
  const scoped = fixedPrinterId != null;
  const [material, setMaterial] = useState("");
  const [spool, setSpool] = useState("");
  const { spools } = useFilament();
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [list, setList] = useState<Job[]>([]);
  const [total, setTotal] = useState(0);
  const [err, setErr] = useState<string | null>(null);
  const [sel, setSel] = useState<number | null>(null);

  const spoolId = /^\d+$/.test(spool.trim().replace(/^#/, "")) ? Number(spool.trim().replace(/^#/, "")) : null;

  const load = useCallback(async () => {
    try {
      const r = await jobs.list({
        q: q.trim() || undefined,
        outcome,
        printer_id: printerId,
        material: material.trim() || undefined,
        spool_id: spoolId,
        from: from || undefined,
        to: to || undefined,
        limit: 500,
      });
      setList(r.jobs);
      setTotal(r.total);
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  }, [q, outcome, printerId, material, spoolId, from, to]);

  useEffect(() => {
    const t = setTimeout(() => void load(), 150);
    return () => clearTimeout(t);
  }, [load]);
  useJobEvents(load);

  const materials = useMemo(() => {
    const s = new Set<string>();
    for (const j of list) for (const t of j.tools) if (t.material) s.add(t.material.toUpperCase());
    return [...s].sort();
  }, [list]);

  // A deep-linked job may be older than the loaded list: fetch it on its own.
  const [linked, setLinked] = useState<Job | null>(null);
  useEffect(() => {
    if (!openJob) return;
    setSel(openJob.id);
    let live = true;
    jobs.get(openJob.id).then(
      (j) => live && setLinked(j),
      (e) => live && notify(`Could not open job #${openJob.id}: ${errText(e)}`),
    );
    return () => {
      live = false;
    };
  }, [openJob, notify]);

  const selected = list.find((j) => j.id === sel) ?? (linked?.id === sel ? linked : null);

  const rate = async (j: Job, o: JobOutcome, category?: FailCategory) => {
    try {
      // Failed keeps the job's note and, unless another is picked, its category.
      const upd =
        o === "failed"
          ? await jobs.rate(j.id, o, j.fail_reason, category ?? j.fail_category ?? undefined)
          : await jobs.rate(j.id, o);
      setList((prev) => prev.map((x) => (x.id === upd.id ? upd : x)));
      notify(`${j.file_name} marked ${outcomeChip(upd).word}`);
    } catch (e) {
      notify(`Could not rate: ${errText(e)}`);
    }
  };

  const remove = async (j: Job) => {
    if (!(await confirmDialog({ title: `Delete the history record for ${j.file_name}?`, body: spools ? "Spool weights are not changed." : undefined, action: "Delete", danger: true }))) return;
    try {
      await jobs.remove(j.id);
      setSel(null);
      notify(`Deleted record ${j.file_name}`);
      void load();
    } catch (e) {
      notify(`Could not delete: ${errText(e)}`);
    }
  };

  const printerFiltered = !scoped && printerId != null;
  const filtered = q || outcome !== "all" || printerFiltered || material || spoolId != null || from || to;

  return (
    <div className="jh-layout page-fill">
      <main className="jobs-main jh-main">
        <FilterBar
          label="History filters"
          search={{ value: q, onChange: setQ, label: "Search history", placeholder: "Search file…" }}
          filters={[
            { kind: "chips", key: "outcome", label: "Outcome", options: OUTCOMES, value: outcome, onChange: setOutcome },
            ...(scoped
              ? []
              : [
                  {
                    kind: "select" as const,
                    key: "printer",
                    label: "Printer",
                    value: printerId == null ? "" : String(printerId),
                    onChange: (v: string) => setPrinterId(v ? Number(v) : null),
                    options: [["", "All printers"], ...printers.map((p): [string, string] => [String(p.id), p.name])] as [string, string][],
                  },
                ]),
            { kind: "field", key: "material", label: "Material", value: material, onChange: setMaterial, placeholder: "Any", size: 8, suggestions: materials },
            ...(spools ? [{ kind: "field" as const, key: "spool", label: "Spool", value: spool, onChange: setSpool, placeholder: "#id", size: 5 }] : []),
            { kind: "field", key: "from", label: "From", value: from, onChange: setFrom, type: "date" },
            { kind: "field", key: "to", label: "To", value: to, onChange: setTo, type: "date" },
          ]}
          onClear={() => {
            setQ("");
            setOutcome("all");
            setPrinterId(fixedPrinterId ?? null);
            setMaterial("");
            setSpool("");
            setFrom("");
            setTo("");
          }}
          count={`${total} ${total === 1 ? "job" : "jobs"}`}
        />
        {err && <p className="jobs-err">{err}</p>}
        <div className="jh-table-wrap">
          <table className="jh-table ph-table ph-hist">
            <thead>
              <tr>
                <th>File</th>
                <th className={scoped ? "jh-col--off" : undefined}>Printer</th>
                <th>Finished</th>
                <th className="jh-num ph-hide">Time</th>
                <th className="jh-num ph-hide">Filament</th>
                <th>Outcome</th>
              </tr>
            </thead>
            <tbody>
              {list.length === 0 && (
                <tr>
                  <td colSpan={6}>
                    <EmptyState>
                      {filtered ? "No jobs match these filters." : scoped ? "No jobs on this printer yet. Prints show up here when they start." : "No jobs yet. Prints show up here when they start."}
                    </EmptyState>
                  </td>
                </tr>
              )}
              {list.map((j) => {
                const c = outcomeChip(j);
                const sp = spools ? spoolText(j) : "";
                return (
                  <tr key={j.id} className={sel === j.id ? "jh-row--sel" : undefined}>
                    <td>
                      <span className="jh-file">
                        <Thumb path={j.thumb_url} />
                        {/* Some printers report a full path: the file's name is what tells jobs apart. */}
                        <button type="button" className="jh-file__btn" title={j.file_name} onClick={() => setSel(j.id)}>
                          {j.file_name.slice(j.file_name.lastIndexOf("/") + 1)}
                        </button>
                      </span>
                    </td>
                    <td className={scoped ? "jh-col--off" : undefined}>{j.printer_name}</td>
                    <td className="jh-muted jh-nowrap">{j.end === "running" ? "printing…" : phone ? relTime(j.ended_at) : fmtWhen(j.ended_at)}</td>
                    <td className="jh-num jh-mono ph-hide">{fmtDuration(j.duration_secs)}</td>
                    <td className="jh-num jh-mono ph-hide">
                      {fmtGrams(j.grams_used ?? j.grams_planned)}
                      {sp && <span className="jh-sub">{sp}</span>}
                    </td>
                    <td className="jh-nowrap">
                      <StatusChip tone={c.tone} symbol={c.sym} word={c.word} short={phone ? "" : undefined} />
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      </main>
      {selected && (
        <EdgePanel side="right" label="Job details" open onOpenChange={(o) => !o && setSel(null)} overlayQuery={OVERLAY_INSPECTOR_QUERY}>
        <JobInspector
          job={selected}
          onClose={() => setSel(null)}
          onRate={(o, c) => void rate(selected, o, c)}
          onDelete={() => void remove(selected)}
        />
        </EdgePanel>
      )}
    </div>
  );
}

function JobInspector({
  job: j,
  onClose,
  onRate,
  onDelete,
}: {
  job: Job;
  onClose: () => void;
  onRate: (o: JobOutcome, category?: FailCategory) => void;
  onDelete: () => void;
}) {
  const { spools } = useFilament();
  const facts: [string, string][] = [
    ["Printer", j.printer_name],
    ["Started", fmtWhen(j.started_at)],
    ["Finished", j.end === "running" ? "printing…" : fmtWhen(j.ended_at)],
    ["Duration", fmtDuration(j.duration_secs)],
    ["Ended as", j.end],
  ];
  for (const t of j.tools) {
    const label = j.tools.length > 1 ? `Tool ${t.index}` : "Filament";
    const used = fmtGrams(t.grams_used ?? t.grams_planned);
    facts.push([
      label,
      [t.material, used, spools ? (t.spool_id != null ? `spool #${t.spool_id}` : "no spool") : null].filter(Boolean).join(" · "),
    ]);
  }
  if (spools) facts.push([
    "Spool deduction",
    j.usage_reporter === "moonraker"
      ? "reported by Moonraker"
      : j.usage_reporter === "octoprint"
        ? "reported by OctoPrint-Spoolman"
        : j.usage_reporter === "none" && j.file_id != null
        ? "untracked filament (printed without a spool)"
        : j.grams_deducted > 0
        ? `${fmtGrams(j.grams_deducted)} by Foreman`
        : j.end === "running"
          ? "when it ends"
          : "none (no spool linked)",
  ]);
  if (j.fail_reason) facts.push(["Note", j.fail_reason]);
  if (j.error) facts.push(["Error", j.error]);

  const cur = j.outcome;
  const outs: [JobOutcome, string][] = [
    ["good", "✓ Good"],
    ["failed", "✖ Failed"],
    ["cancelled", "○ Cancelled"],
  ];
  return (
    <aside aria-label="Job details" className="jh-insp">
      <div className="jh-insp__head">
        <div className="jh-insp__title">
          <div className="jh-cap">{j.end === "running" ? "Running job" : "Finished job"}</div>
          <h2>{j.file_name}</h2>
        </div>
        <button type="button" className="jh-insp__close" aria-label="Close details" onClick={onClose}>
          ✕
        </button>
      </div>
      <div className="jh-facts">
        {facts.map(([k, v]) => (
          <div key={k} className="jh-fact">
            <span className="jh-muted">{k}</span>
            <span className="jh-fact__v">{v}</span>
          </div>
        ))}
      </div>
      {j.end !== "running" && (
        <>
          <div className="jh-cap">Outcome</div>
          <div role="group" aria-label="Outcome" className="jh-outs">
            {outs.map(([o, label]) => (
              <button
                key={o}
                type="button"
                aria-pressed={cur === o}
                className={`jh-seg__btn jh-outs__btn${cur === o ? " jh-seg__btn--on" : ""}`}
                onClick={() => onRate(o)}
              >
                {label}
              </button>
            ))}
          </div>
          {cur === "failed" && (
            <div role="group" aria-label="Failure reason" className="jh-reasons">
              {FAIL_CATEGORIES.map(([c, label]) => (
                <button
                  key={c}
                  type="button"
                  aria-pressed={j.fail_category === c}
                  className={`jh-seg__btn jh-reason${j.fail_category === c ? " jh-seg__btn--on" : ""}`}
                  onClick={() => onRate("failed", c)}
                >
                  {label}
                </button>
              ))}
            </div>
          )}
        </>
      )}
      <div className="jh-insp__spacer" />
      <div className="jh-insp__foot">
        {j.file_id != null && (
          <Link className="jobs-add jh-primary" to="/library">
            Reprint → Library
          </Link>
        )}
        {j.end !== "running" && (
          <button type="button" className="jh-danger" onClick={onDelete}>
            Delete record
          </button>
        )}
      </div>
    </aside>
  );
}

// ---------------------------------------------------------------------------
// Stats
// ---------------------------------------------------------------------------

const PERIODS: [number, string][] = [
  [7, "7 days"],
  [30, "30 days"],
  [90, "90 days"],
  [365, "1 year"],
];

function pct(v: number | null | undefined): string {
  return v == null ? "—" : `${Math.round(v * 100)}%`;
}

export function JobsStats({ fixedPrinterId }: { fixedPrinterId?: number } = {}) {
  const [days, setDays] = useState(30);
  const [stats, setStats] = useState<JobStats | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const printers = usePrinters();

  const load = useCallback(async () => {
    try {
      const from = new Date(Date.now() - days * 86_400_000).toISOString();
      setStats(await jobs.stats(from, new Date().toISOString(), fixedPrinterId));
      setErr(null);
    } catch (e) {
      setErr(errText(e));
    }
  }, [days, fixedPrinterId]);
  useEffect(() => void load(), [load]);
  useJobEvents(load);

  const s = stats;
  const matSub = s && s.grams > 0
    ? s.by_material
        .slice(0, 2)
        .map((m) => `${m.key} ${Math.round((m.grams / s.grams) * 100)}%`)
        .join(" · ")
    : "no filament recorded";
  const { spools } = useFilament();
  const spoolsUsed = s ? s.by_spool.filter((x) => x.spool_id != null) : [];
  const kpis = s
    ? [
        { label: `Printed · ${days} d`, value: `${s.hours < 10 ? s.hours.toFixed(1) : Math.round(s.hours)} h`, sub: `${s.jobs} ${s.jobs === 1 ? "job" : "jobs"}` },
        { label: "Success rate", value: pct(s.success_rate), sub: `${s.failed} failed · ${s.cancelled} cancelled · ${s.unrated} not rated` },
        { label: "Filament used", value: fmtGrams(s.grams), sub: matSub },
        ...(spools
          ? [{ label: "Spools used", value: String(spoolsUsed.length), sub: spoolsUsed[0] ? `most: #${spoolsUsed[0].spool_id} ${fmtGrams(spoolsUsed[0].grams)}` : "none linked" }]
          : []),
      ]
    : [];

  // Every printer gets a utilization row, even with no jobs in the period.
  const rows = useMemo(() => {
    if (!s) return [];
    const seen = new Set<number>();
    const out = s.printers.map((p) => {
      if (p.printer_id != null) seen.add(p.printer_id);
      return p;
    });
    for (const p of printers) {
      if (!seen.has(p.id) && (fixedPrinterId == null || p.id === fixedPrinterId)) {
        out.push({ printer_id: p.id, name: p.name, hours: 0, jobs: 0, good: 0, failed: 0, cancelled: 0, failure_rate: 0, utilization_pct: 0 });
      }
    }
    return out;
  }, [s, printers, fixedPrinterId]);

  const maxMat = s ? Math.max(1, ...s.by_material.map((m) => m.grams)) : 1;

  return (
    <main className="jobs-main">
      <div className="jh-toolbar">
        <div role="group" aria-label="Period" className="jh-seg">
          {PERIODS.map(([d, label]) => (
            <button
              key={d}
              type="button"
              aria-pressed={days === d}
              className={`jh-seg__btn${days === d ? " jh-seg__btn--on" : ""}`}
              onClick={() => setDays(d)}
            >
              {label}
            </button>
          ))}
        </div>
      </div>
      {err && <p className="jobs-err">{err}</p>}
      <div className="jh-kpis">
        {kpis.map((k) => (
          <div key={k.label} className="jh-kpi">
            <div className="jh-cap">{k.label}</div>
            <div className="jh-kpi__v">{k.value}</div>
            <div className="jh-kpi__sub">{k.sub}</div>
          </div>
        ))}
      </div>
      <section className="jh-panel" aria-labelledby="jh-util">
        <h2 id="jh-util" className="jh-cap">
          Utilization · last {days} days
        </h2>
        {rows.length === 0 && <p className="jh-muted">No printers.</p>}
        {rows.map((p) => (
          <div key={p.printer_id ?? p.name} className="jh-bar">
            <span className="jh-bar__name">{p.name}</span>
            <div className="jh-bar__track" aria-hidden="true">
              <div className="jh-bar__fill" style={{ width: `${Math.min(100, p.utilization_pct)}%` }} />
            </div>
            <span className="jh-bar__val">
              {Math.round(p.utilization_pct)}% · {p.hours.toFixed(1)} h · {p.jobs} {p.jobs === 1 ? "job" : "jobs"} ·{" "}
              {p.failed} {p.failed === 1 ? "fail" : "fails"}
              {p.jobs - p.cancelled > 0 && ` (${pct(p.failure_rate)})`}
            </span>
          </div>
        ))}
      </section>
      {s && <FailureStats stats={s} days={days} spools={spools} />}
      <div className="jh-two">
        <section className="jh-panel" aria-labelledby="jh-mat">
          <h2 id="jh-mat" className="jh-cap">
            Filament by material
          </h2>
          {s && s.by_material.length === 0 && <p className="jh-muted">Nothing printed in this period.</p>}
          {s?.by_material.map((m) => (
            <div key={m.key} className="jh-bar">
              <span className="jh-bar__name">{m.key}</span>
              <div className="jh-bar__track" aria-hidden="true">
                <div className="jh-bar__fill" style={{ width: `${(m.grams / maxMat) * 100}%` }} />
              </div>
              <span className="jh-bar__val">
                {fmtGrams(m.grams)} · {m.jobs} {m.jobs === 1 ? "job" : "jobs"}
              </span>
            </div>
          ))}
        </section>
        {spools && (
        <section className="jh-panel" aria-labelledby="jh-spool">
          <h2 id="jh-spool" className="jh-cap">
            Filament by spool
          </h2>
          {s && s.by_spool.length === 0 && <p className="jh-muted">Nothing printed in this period.</p>}
          {s?.by_spool.map((u) => (
            <div key={`${u.spool_id ?? "none"}-${u.key}`} className="jh-fact">
              <span>{u.spool_id != null ? `#${u.spool_id} · ${u.key}` : `No spool · ${u.key}`}</span>
              <span className="jh-mono">
                {fmtGrams(u.grams)} · {u.jobs} {u.jobs === 1 ? "job" : "jobs"}
              </span>
            </div>
          ))}
        </section>
        )}
      </div>
    </main>
  );
}
