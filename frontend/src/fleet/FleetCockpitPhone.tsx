/**
 * Fleet cockpit, phone (< 760 px; plan 09 phase C part 2, doc 06).
 *
 * The same data and actions as the desktop cockpit (useCockpit → cockpitLogic),
 * laid out for one column: the 48 px header carries "Fleet" + the stats line
 * and Add printer in its "⋯"; one scrolling row of filter chips; the Needs you
 * strip; one card per row with its primary action as a full-width button; Up
 * next and Just finished as collapsed sections under the cards.
 */
import { useState, type ReactNode } from "react";
import { Link } from "react-router-dom";
import { api, viaPath, type PrinterWithStatus } from "../api/client";
import type { LoadedSlot } from "../api/spools";
import type { PrinterStatus } from "../api/types/PrinterStatus";
import { attentionSymbol, attentionTone, attentionWord } from "../attention/attentionLogic";
import { useSignedUrl } from "../hooks/useSignedUrl";
import { EmptyState, Menu, PageHeader, ProgressBar, StatusChip, Swatch, ToastStack, relTime } from "../ui";
import { amsChips, chipState, MenuDots, printerMenuItems, statusSymbol, statusTone, statusWord, streamedNote } from "./cardParts";
import { useOpenNativeUi } from "../nativeUi/NativeUiHost";
import { progressLine, type CardActionKind, type CardVerdict, type FleetFilter } from "./cockpitLogic";
import { Camera, JustFinished, UpNext } from "./cockpitParts";
import type { CockpitProps } from "./FleetCockpit";
import { useCockpit } from "./useCockpit";
import { usePerms } from "../auth/permissions";
import "./FleetCockpit.css";
import "./FleetCockpitPhone.css";

interface Props extends CockpitProps {
  /** Shown under the empty state when there are no printers (setup checklist, found printers). */
  gettingStarted?: ReactNode;
}

const FILTERS: [FleetFilter, string][] = [
  ["all", "All"],
  ["printing", "Printing"],
  ["needs", "Needs you"],
  ["idle", "Idle"],
];

export default function FleetCockpitPhone({
  printers,
  statusOf,
  slots,
  snapTs,
  selectedId,
  menuFor,
  addAction,
  addPanel,
  gettingStarted,
  onSelect,
  onMenuToggle,
  onOpenPage,
  onLoadSpool,
}: Props) {
  const c = useCockpit(printers, statusOf, slots, onLoadSpool);
  const { counts, filter, setFilter, busy } = c;
  // "Add printer" is rare: it sits after the printers, not above them.
  const header = <PageHeader title="Fleet" stats={c.stats} phoneStats />;

  if (printers.length === 0) {
    return (
      <div className="cockpit cockpit--phone">
        {header}
        <EmptyState className="cockpit-pempty" action={addAction.locked ? null : { label: addAction.label, onClick: addAction.onClick }}>
          {addAction.locked ? "No printers yet. Ask an admin to add one." : "No printers yet."}
        </EmptyState>
        {addPanel}
        {!addAction.locked && gettingStarted}
      </div>
    );
  }

  return (
    <div className="cockpit cockpit--phone">
      {header}
      <div className="cockpit-pchips" role="group" aria-label="Printer filters">
        {FILTERS.map(([v, label]) => (
          <button key={v} type="button" className="cockpit-pchips__chip" aria-pressed={filter === v} onClick={() => setFilter(v)}>
            {label} <span className="cockpit__count">{counts[v]}</span>
          </button>
        ))}
      </div>

      {c.needs.length > 0 && (
        <section className="cockpit-needs cockpit-pneeds" aria-label="Needs you">
          <h2 className="cockpit__label">Needs you</h2>
          <ul className="cockpit-pneeds__list" role="list">
            {c.needs.map((n) => {
              const printer = n.item.printer_id != null ? c.byId.get(n.item.printer_id)?.name : undefined;
              return (
                <li key={n.item.id} className="cockpit-pneeds__row">
                  <div className="cockpit-pneeds__head">
                    <StatusChip tone={attentionTone(n.item.kind)} symbol={attentionSymbol(n.item.kind)} word={attentionWord(n.item.kind)} />
                    <span className="cockpit-pneeds__meta">{[printer, relTime(n.item.created_at)].filter(Boolean).join(" · ")}</span>
                  </div>
                  <span className="cockpit-pneeds__title">{n.item.title}</span>
                  <button type="button" className="ui-btn ui-btn--primary cockpit-pbtn" disabled={busy} onClick={() => c.runNeed(n)}>
                    {n.action.label}
                  </button>
                </li>
              );
            })}
          </ul>
        </section>
      )}

      <section className="cockpit-plist" aria-label="Printers">
        {c.shown.length === 0 ? (
          <EmptyState action={{ label: "Show all", onClick: () => setFilter("all") }}>No printers match this filter.</EmptyState>
        ) : (
          c.shown.map((r) => (
            <PhoneCard
              key={Number(r.p.id)}
              printer={r.p}
              status={r.status}
              state={r.state}
              slots={r.slots}
              verdict={r.verdict}
              busy={busy}
              selected={selectedId === Number(r.p.id)}
              menuOpen={menuFor === Number(r.p.id)}
              snapshotTs={snapTs[Number(r.p.id)] ?? 0}
              onAction={(k) => c.runCard(r.p, k)}
              onSelect={() => onSelect(Number(r.p.id))}
              onMenuToggle={() => onMenuToggle(Number(r.p.id))}
              onOpenPage={() => onOpenPage(Number(r.p.id))}
              onLoadSpool={() => onLoadSpool(Number(r.p.id))}
            />
          ))
        )}
      </section>
      <button
        type="button"
        className="ui-page-head__secondary cockpit-padd"
        onClick={addAction.onClick}
        aria-disabled={addAction.locked ? true : undefined}
        data-locked={addAction.locked ? "" : undefined}
        title={addAction.locked}
      >
        {addAction.label}
      </button>
      {addPanel}

      <Fold label="Up next" count={c.upNextLoaded ? c.upNext.length : null} link={<Link to="/jobs">Open Jobs</Link>}>
        <UpNext rows={c.upNext} loaded={c.upNextLoaded} />
      </Fold>
      <Fold label="Just finished" count={c.finishedLoaded ? c.finished.length : null} link={<Link to="/jobs">History</Link>}>
        <JustFinished jobs={c.finished} loaded={c.finishedLoaded} busy={busy} onRate={c.rate} />
      </Fold>
      <ToastStack toasts={c.toasts} onDismiss={c.removeToast} />
    </div>
  );
}

/** A collapsible section, collapsed by default, with its count in the header. */
function Fold({ label, count, link, children }: { label: string; count: number | null; link: ReactNode; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <section className="cockpit-panel cockpit-pfold" aria-label={label}>
      <div className="cockpit-pfold__head">
        <button type="button" className="cockpit-pfold__toggle" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
          <svg className="cockpit-pfold__chev" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" aria-hidden="true">
            <path d="M9 5l7 7-7 7" />
          </svg>
          <span className="cockpit__label">{label}</span>
          {count != null && <span className="cockpit__count">{count}</span>}
        </button>
        {open && <span className="cockpit-panel__link cockpit-pfold__link">{link}</span>}
      </div>
      {open && children}
    </section>
  );
}

// ── Card ─────────────────────────────────────────────────────────────────────

function PhoneCard({
  printer,
  status,
  state,
  slots,
  verdict,
  busy,
  selected,
  menuOpen,
  snapshotTs,
  onAction,
  onSelect,
  onMenuToggle,
  onOpenPage,
  onLoadSpool,
}: {
  printer: PrinterWithStatus;
  status: PrinterStatus | null;
  state: string;
  slots: LoadedSlot[];
  verdict: CardVerdict;
  busy: boolean;
  selected: boolean;
  menuOpen: boolean;
  snapshotTs: number;
  onAction: (k: CardActionKind) => void;
  onSelect: () => void;
  onMenuToggle: () => void;
  onOpenPage: () => void;
  onLoadSpool: () => void;
}) {
  const f = printer.capabilities;
  const offline = state === "offline";
  const pct = status?.progress != null ? Math.round(status.progress * 100) : 0;
  const active = state === "printing" || state === "paused";
  const chips = amsChips(status, printer.firmware, slots);
  const openNativeUi = useOpenNativeUi();
  const mayControl = usePerms().can("print.control_own");
  const menuItems = printerMenuItems(printer, state, slots, onOpenPage, onLoadSpool, openNativeUi, mayControl);
  const snapshotUrl = useSignedUrl(offline || !f.webcam ? null : api.snapshotPath(Number(printer.id), snapshotTs));
  const noCamera = printer.reach === "cloud" ? "No camera over Bambu Cloud" : "No camera";
  const via = viaPath(printer);
  const path = via ? `via ${via}` : (printer.active_path_name ?? "Direct");
  const job = status?.filename ?? (!status ? "No report yet" : offline ? "Not reachable" : "No job");
  const progress = active ? progressLine(status) : "";

  return (
    <article
      className={`cockpit-card cockpit-pcard${selected ? " cockpit-card--selected" : ""}${offline ? " cockpit-card--offline" : ""}`}
      aria-label={printer.name}
    >
      <div className="cockpit-card__cam cockpit-pcard__cam">
        <Camera url={snapshotUrl} none={noCamera} />
        <span className="cockpit-card__pill">
          <StatusChip tone={statusTone(chipState(state, status))} symbol={statusSymbol(chipState(state, status))} word={statusWord(chipState(state, status))} />
        </span>
        {active && (
          <span className="cockpit-card__bar">
            <ProgressBar value={pct} height={4} label={`${printer.name} progress`} />
          </span>
        )}
      </div>

      <div className="cockpit-card__body cockpit-pcard__body">
        <div className="cockpit-card__top">
          <button type="button" className="cockpit-card__name cockpit-pcard__name" onClick={onSelect}>
            {printer.name}
          </button>
          <Menu
            label={`Actions for ${printer.name}`}
            open={menuOpen}
            onOpenChange={(o) => o !== menuOpen && onMenuToggle()}
            items={menuItems}
            trigger={(t) => (
              <button {...t} type="button" className="cockpit-pcard__menu" aria-label={`Actions for ${printer.name}`}>
                <MenuDots />
              </button>
            )}
          />
        </div>
        <div
          className={`cockpit-card__path${f.watch_only ? " cockpit-card__path--warn" : ""}`}
          title={printer.control_unsupported ?? undefined}
        >
          {f.watch_only ? `${path} · watch-only` : path}
        </div>
        <div className="cockpit-card__job" title={job}>
          {job}
        </div>
        {progress && <div className="cockpit-card__progress">{progress}</div>}
        {streamedNote(status) && <div className="cockpit-card__streamed">{streamedNote(status)}</div>}
        {chips.length > 0 && (
          <div className="cockpit-card__chips">
            {chips.map((ch, i) => (
              <span key={i} className="cockpit-card__chip" title={ch.source}>
                <Swatch kind={ch.empty ? "empty" : "solid"} color={ch.hex} size={14} />
                {ch.label}
              </span>
            ))}
          </div>
        )}
        {!verdict.action && (
          <span className={`cockpit-card__note cockpit-pcard__note${f.watch_only ? " cockpit-card__note--warn" : ""}`}>
            {verdict.note}
          </span>
        )}
      </div>

      {verdict.action && (
        <div className="cockpit-pcard__foot">
          <button
            type="button"
            className="ui-btn ui-btn--primary cockpit-pbtn cockpit-pcard__primary"
            disabled={busy}
            onClick={() => verdict.action && onAction(verdict.action.kind)}
          >
            {verdict.action.label}
          </button>
        </div>
      )}
    </article>
  );
}
