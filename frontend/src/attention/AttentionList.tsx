/**
 * Open Attention items with their actions (§3, doc 06): the bell panel and the
 * Attention page render this. Moved out of the Fleet page, which is printers only.
 * Card per item after PhoneFleet.dc.html: chip, sentence, time, actions in one row.
 */
import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { amsAskOf } from "../api/ams";
import { api, type AttentionItem } from "../api/client";
import { FAIL_CATEGORIES, failLabel, jobs, type FailCategory, type JobOutcome } from "../api/jobs";
import { queue } from "../api/queue";
import { attributeJobOf, wideSpoolOf } from "../api/usage";
import { CATEGORY_LABELS, categoryOf, notifyApi } from "../api/notify";
import { Menu, StatusChip } from "../ui";
import AmsRow from "./AmsRow";
import AttributeRow from "./AttributeRow";
import { relTime } from "../ui/relTime";
import { attentionSymbol, attentionTone, attentionWord, isService, serviceTask } from "./attentionLogic";
import "./Attention.css";
import EmptyState from "../ui/EmptyState";
import PrinterDialogActions from "./PrinterDialogActions";

interface Props {
  items: AttentionItem[];
  /** Printer names by id, for the meta line. */
  printerNames?: Record<number, string>;
  /** An item was resolved here (drop it from the list). */
  onResolved: (id: number) => void;
  /** Called before navigating away (the bell closes its panel). */
  onNavigate?: () => void;
}

interface Action {
  label: string;
  run: () => void;
  primary?: boolean;
}

export default function AttentionList({ items, printerNames = {}, onResolved, onNavigate }: Props) {
  const navigate = useNavigate();
  const [rated, setRated] = useState<Record<number, { outcome: JobOutcome; category?: FailCategory }>>({});
  const [reasonFor, setReasonFor] = useState<number | null>(null);
  const [error, setError] = useState("");
  const [note, setNote] = useState("");

  const go = (to: string) => {
    onNavigate?.();
    navigate(to);
  };

  const attempt = async (f: () => Promise<unknown>, id: number) => {
    setError("");
    try {
      await f();
      onResolved(id);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  const rate = async (item: AttentionItem, outcome: JobOutcome, category?: FailCategory) => {
    if (item.job_id == null) return;
    try {
      await jobs.rate(item.job_id, outcome, null, category);
      setRated((prev) => ({ ...prev, [item.id]: { outcome, category } }));
      setReasonFor(outcome === "failed" && !category ? item.id : null);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  const actionsFor = (item: AttentionItem): Action[] => {
    const acts: Action[] = [];
    if (item.kind === "print_finished" && item.printer_id != null) {
      const pid = item.printer_id;
      acts.push({ label: "Plate cleared", primary: true, run: () => void attempt(() => queue.plateCleared(pid), item.id) });
    }
    if (isService(item.kind)) {
      acts.push({ label: "Open in Service", primary: true, run: () => go(`/service?task=${serviceTask(item.kind)}`) });
    }
    const wide = wideSpoolOf(item.kind);
    if (wide != null) {
      acts.push({ label: "Reweigh…", primary: true, run: () => go(`/filament?spool=${wide}`) });
    }
    if (item.printer_id != null) {
      const pid = item.printer_id;
      acts.push({ label: "Open printer", run: () => go(`/printer/${pid}`) });
    }
    // A service item clears when the task is marked done.
    if (!isService(item.kind)) {
      acts.push({ label: "Dismiss", run: () => void attempt(() => api.dismissAttention(item.id), item.id) });
    }
    return acts;
  };

  /** Change this printer's rule for the item's kind, from the item itself. */
  const mute = async (item: AttentionItem, how: "inbox" | "off" | "watch") => {
    const cat = categoryOf(item.kind);
    if (item.printer_id == null || cat == null) return;
    const name = printerNames[item.printer_id] ?? "this printer";
    setError("");
    try {
      if (how === "watch") await notifyApi.setPreset(item.printer_id, "watch_only");
      else await notifyApi.setLevel(item.printer_id, cat, how);
      const label = CATEGORY_LABELS[cat];
      setNote(
        how === "inbox"
          ? `${name} · ${label}: inbox only, no more pushes.`
          : how === "off"
            ? `${name} · ${label}: off. Change it back in Settings → Notifications.`
            : `${name} set to Watch only.`,
      );
      if (how !== "inbox") onResolved(item.id);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  };

  if (items.length === 0) {
    return <EmptyState tone="ok" className="attn-empty">✓ Nothing needs you right now.</EmptyState>;
  }

  return (
    <>
      {error && (
        <p className="attn-error" role="alert">
          {error}
        </p>
      )}
      {note && (
        <p className="attn-note" role="status">
          {note}
        </p>
      )}
      <ul className="attn-list" role="list">
        {items.map((item) => {
          const r = rated[item.id];
          const printer = item.printer_id != null ? printerNames[item.printer_id] : undefined;
          const meta = [relTime(item.created_at), printer].filter(Boolean).join(" · ");
          const ams = item.printer_id != null ? amsAskOf(item.kind) : null;
          const pid = item.printer_id ?? 0;
          return (
            <li key={item.id} className={`attn-card${ams ? " attn-card--wrap" : ""}`}>
              <div className="attn-card__head">
                <StatusChip tone={attentionTone(item.kind)} symbol={attentionSymbol(item.kind)} word={attentionWord(item.kind)} />
                <div className="attn-card__text">
                  <div className="attn-card__title">{item.title}</div>
                  {item.body && <div className="attn-card__body">{item.body}</div>}
                  {meta && <div className="attn-card__meta">{meta}</div>}
                </div>
              </div>
              {item.kind === "waiting" && item.printer_id != null && <PrinterDialogActions printerId={item.printer_id} />}
              {item.kind === "print_finished" && item.job_id != null && (
                <div className="attn-rate" role="group" aria-label="How did it go?">
                  <span className="attn-rate__label">
                    {r ? (r.outcome === "good" ? "Rated ✓ Good" : `Rated ✖ Failed${r.category ? ` · ${failLabel(r.category)}` : ""}`) : "How did it go?"}
                  </span>
                  <button type="button" className="attn-chip" aria-pressed={r?.outcome === "good"} onClick={() => void rate(item, "good")}>
                    ✓ Good
                  </button>
                  <button type="button" className="attn-chip" aria-pressed={r?.outcome === "failed"} onClick={() => void rate(item, "failed")}>
                    ✖ Failed
                  </button>
                  {reasonFor === item.id &&
                    FAIL_CATEGORIES.map(([category, label]) => (
                      <button key={category} type="button" className="attn-chip attn-chip--reason" onClick={() => void rate(item, "failed", category)}>
                        {label}
                      </button>
                    ))}
                </div>
              )}
              {attributeJobOf(item.kind) != null && (
                <AttributeRow jobId={attributeJobOf(item.kind) ?? 0} onDone={() => onResolved(item.id)} />
              )}
              {ams && (
                <AmsRow
                  printerId={pid}
                  slot={ams.slot}
                  ask={ams.ask}
                  onDone={() => onResolved(item.id)}
                  onCreate={() => go(`/filament?new=spool&ams=${pid}:${ams.slot}`)}
                />
              )}
              <div className="attn-card__actions">
                {actionsFor(item).map((a) => (
                  <button key={a.label} type="button" className={`attn-btn${a.primary ? " attn-btn--primary" : ""}`} onClick={a.run}>
                    {a.label}
                  </button>
                ))}
                {item.printer_id != null && categoryOf(item.kind) != null && (
                  <Menu
                    label={`Notifications for ${item.title}`}
                    items={[
                      { label: "Inbox only · no more pushes", onSelect: () => void mute(item, "inbox") },
                      {
                        label: `Stop ${CATEGORY_LABELS[categoryOf(item.kind) ?? "error"].toLowerCase()} for ${printer ?? "this printer"}`,
                        onSelect: () => void mute(item, "off"),
                      },
                      { label: `Set ${printer ?? "this printer"} to Watch only`, onSelect: () => void mute(item, "watch") },
                    ]}
                    trigger={(t) => (
                      <button {...t} type="button" className="attn-btn attn-more" aria-label={`Notification options for ${item.title}`}>
                        ⋯
                      </button>
                    )}
                  />
                )}
              </div>
            </li>
          );
        })}
      </ul>
    </>
  );
}
