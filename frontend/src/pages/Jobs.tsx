/** Jobs page (docs/ui-ref/Jobs.dc.html). Queue board (task 3.5); History and Stats
 *  (task 3.6, JobsHistory.tsx). */
import { useEffect, useMemo, useState } from "react";
import { useOutletContext, useSearchParams } from "react-router-dom";
import type { QueueLane } from "../api/queue";
import type { ShellContext } from "../shell/Shell";
import { EdgePanel, PageHeader, ToastStack, useToasts } from "../ui";
import { JobsHistory, JobsStats } from "./JobsHistory";
import { QueueBoard, useQueueBoard } from "./QueueBoard";
import "./Jobs.css";

type Tab = "queue" | "history" | "stats";

export default function Jobs() {
  const { statuses } = useOutletContext<ShellContext>();
  const [tab, setTab] = useState<Tab>("queue");
  const { board, loadErr, load } = useQueueBoard();
  const { toasts, addToast, removeToast } = useToasts();

  // Deep links (command palette): ?tab=history, ?job=12 (opens it in History).
  // Handled once, then cleared so the same link works again.
  const [params, setParams] = useSearchParams();
  const [openJob, setOpenJob] = useState<{ id: number } | null>(null);
  useEffect(() => {
    if (!params.size) return;
    const t = params.get("tab");
    const job = Number(params.get("job"));
    if (t === "queue" || t === "history" || t === "stats") setTab(t);
    if (job > 0) {
      setTab("history");
      setOpenJob({ id: job });
    }
    setParams({}, { replace: true });
  }, [params, setParams]);

  const lanes = board?.lanes ?? [];
  const allCards = lanes.flatMap((l) => l.items);
  const waitingCards = allCards.filter((c) => c.item.status === "waiting");

  const headline = useMemo(() => {
    const stOf = (l: QueueLane) => (l.printer_id != null ? (statuses[l.printer_id] ?? l.status) : null);
    const printing = lanes.filter((l) => stOf(l)?.state === "printing").length;
    const plate = lanes.filter(
      (l) => l.printer_id != null && !l.plate_clear && !l.control_unsupported && !["printing", "paused"].includes(stOf(l)?.state ?? ""),
    ).length;
    const grams = waitingCards.reduce((a, c) => a + (c.grams ?? 0), 0);
    return [
      `${waitingCards.length} queued`,
      `${printing} printing`,
      `${plate} waiting for plate clear`,
      `~${Math.round(grams)} g of filament queued`,
    ].join(" · ");
  }, [lanes, statuses, waitingCards]);

  const tabs: [Tab, string][] = [
    ["queue", "Queue"],
    ["history", "History"],
    ["stats", "Stats"],
  ];

  return (
    <div className="jobs-page">
      <PageHeader
        className="jobs-head"
        title="Jobs"
        section={tabs.find(([id]) => id === tab)?.[1]}
        stats={headline}
        primary={{ label: "Add job", to: "/library" }}
      >
        <EdgePanel side="left" label="Jobs sections" storageKey="jobs.sections">
        <div role="tablist" aria-label="Jobs sections" className="jobs-tabs">
          {tabs.map(([id, label]) => (
            <button
              key={id}
              type="button"
              role="tab"
              aria-selected={tab === id}
              className={`jobs-tab${tab === id ? " jobs-tab--on" : ""}`}
              onClick={() => setTab(id)}
            >
              {label}
            </button>
          ))}
        </div>
        </EdgePanel>
      </PageHeader>

      {tab === "history" && <JobsHistory notify={addToast} openJob={openJob} />}
      {tab === "stats" && <JobsStats />}

      {tab === "queue" && (
        <QueueBoard board={board} loadErr={loadErr} load={load} addToast={addToast} />
      )}
      <ToastStack toasts={toasts} onDismiss={removeToast} />
    </div>
  );
}
