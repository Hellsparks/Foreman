/**
 * Fleet cockpit, desktop (plan 09 phase C, "Fleet cockpit - phase C proposal").
 *
 * Header + filter chips, a "Needs you" strip (Attention items with one concrete
 * action), the printer grid and a right rail (Up next, Just finished). Every
 * action comes from cockpitLogic via useCockpit (shared with the phone layout);
 * data comes from the existing sources (printers, Attention, the queue board,
 * job history), kept live by the websocket.
 */
import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import { api, viaPath, type PrinterWithStatus } from "../api/client";
import type { LoadedSlot } from "../api/spools";
import type { PrinterStatus } from "../api/types/PrinterStatus";
import { attentionSymbol, attentionTone, attentionWord } from "../attention/attentionLogic";
import { useSignedUrl } from "../hooks/useSignedUrl";
import {
  EmptyState,
  FilterBar,
  Menu,
  PageHeader,
  ProgressBar,
  StatusChip,
  Swatch,
  ToastStack,
  relTime,
  type PageAction,
} from "../ui";
import { amsChips, chipState, fwLabel, MenuDots, printerMenuItems, statusSymbol, statusTone, statusWord, streamedNote, tempsLine } from "./cardParts";
import { useOpenNativeUi } from "../nativeUi/NativeUiHost";
import { progressLine, type CardActionKind, type CardVerdict, type FleetFilter } from "./cockpitLogic";
import { Camera, JustFinished, UpNext } from "./cockpitParts";
import { useCockpit } from "./useCockpit";
import { usePerms } from "../auth/permissions";
import "./FleetCockpit.css";

export interface CockpitProps {
  printers: PrinterWithStatus[];
  statusOf: (p: PrinterWithStatus) => PrinterStatus | null;
  slots: LoadedSlot[];
  snapTs: Record<number, number>;
  selectedId: number | null;
  menuFor: number | null;
  addAction: PageAction;
  addPanel: ReactNode;
  onSelect: (id: number) => void;
  onMenuToggle: (id: number) => void;
  onOpenPage: (id: number) => void;
  onLoadSpool: (id: number) => void;
}

export default function FleetCockpit({
  printers,
  statusOf,
  slots,
  snapTs,
  selectedId,
  menuFor,
  addAction,
  addPanel,
  onSelect,
  onMenuToggle,
  onOpenPage,
  onLoadSpool,
}: CockpitProps) {
  const c = useCockpit(printers, statusOf, slots, onLoadSpool);
  const { counts, filter, setFilter, busy } = c;

  const chip = (label: string, n: number) => (
    <>
      {label} <span className="cockpit__count">{n}</span>
    </>
  );

  return (
    <div className="cockpit">
      <PageHeader title="Fleet" stats={c.stats} primary={addAction} />
      <FilterBar
        label="Printer filters"
        filters={[
          {
            kind: "chips",
            key: "show",
            label: "Show",
            value: filter,
            onChange: (v) => setFilter(v as FleetFilter),
            options: [
              ["all", chip("All", counts.all)],
              ["printing", chip("Printing", counts.printing)],
              ["needs", chip("Needs you", counts.needs)],
              ["idle", chip("Idle", counts.idle)],
            ],
          },
        ]}
      />
      {addPanel}

      {c.needs.length > 0 && (
        <section className="cockpit-needs" aria-label="Needs you">
          <h2 className="cockpit__label">Needs you</h2>
          <ul className="cockpit-needs__list" role="list">
            {c.needs.map((n) => {
              const printer = n.item.printer_id != null ? c.byId.get(n.item.printer_id)?.name : undefined;
              return (
                <li key={n.item.id} className="cockpit-needs__row">
                  <StatusChip tone={attentionTone(n.item.kind)} symbol={attentionSymbol(n.item.kind)} word={attentionWord(n.item.kind)} />
                  <span className="cockpit-needs__title">{n.item.title}</span>
                  <span className="cockpit-needs__meta">{[printer, relTime(n.item.created_at)].filter(Boolean).join(" · ")}</span>
                  <button
                    type="button"
                    className="ui-btn ui-btn--primary ui-btn--small"
                    disabled={busy}
                    onClick={() => c.runNeed(n)}
                  >
                    {n.action.label}
                  </button>
                </li>
              );
            })}
          </ul>
        </section>
      )}

      <div className="cockpit__main">
        <section className="cockpit__grid" aria-label="Printers">
          {c.shown.length === 0 ? (
            <EmptyState action={{ label: "Show all", onClick: () => setFilter("all") }}>No printers match this filter.</EmptyState>
          ) : (
            c.shown.map((r) => (
              <CockpitCard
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

        <aside className="cockpit__rail" aria-label="Queue and recent jobs">
          <section className="cockpit-panel" aria-label="Up next">
            <div className="cockpit-panel__head">
              <h2 className="cockpit__label">Up next</h2>
              <Link className="cockpit-panel__link" to="/jobs">
                Open Jobs
              </Link>
            </div>
            <UpNext rows={c.upNext} loaded={c.upNextLoaded} />
          </section>
          <section className="cockpit-panel" aria-label="Just finished">
            <div className="cockpit-panel__head">
              <h2 className="cockpit__label">Just finished</h2>
              <Link className="cockpit-panel__link" to="/jobs">
                History
              </Link>
            </div>
            <JustFinished jobs={c.finished} loaded={c.finishedLoaded} busy={busy} onRate={c.rate} />
          </section>
        </aside>
      </div>
      <ToastStack toasts={c.toasts} onDismiss={c.removeToast} />
    </div>
  );
}

// ── Card ─────────────────────────────────────────────────────────────────────

function CockpitCard({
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
      className={`cockpit-card${selected ? " cockpit-card--selected" : ""}${offline ? " cockpit-card--offline" : ""}`}
      aria-label={printer.name}
    >
      <div className="cockpit-card__cam">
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

      <div className="cockpit-card__body">
        <div className="cockpit-card__top">
          <button type="button" className="cockpit-card__name" onClick={onSelect}>
            {printer.name}
          </button>
          <span className="cockpit-card__fw">{fwLabel(printer.firmware)}</span>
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
        <div className="cockpit-card__temps">{tempsLine(status)}</div>
        {chips.length > 0 && (
          <div className="cockpit-card__chips">
            {chips.map((c, i) => (
              <span key={i} className="cockpit-card__chip" title={c.source}>
                <Swatch kind={c.empty ? "empty" : "solid"} color={c.hex} size={14} />
                {c.label}
              </span>
            ))}
          </div>
        )}
      </div>

      <div className="cockpit-card__foot">
        {verdict.action ? (
          <button
            type="button"
            className="ui-btn ui-btn--primary cockpit-card__primary"
            disabled={busy}
            title={verdict.note}
            onClick={() => verdict.action && onAction(verdict.action.kind)}
          >
            {verdict.action.label}
          </button>
        ) : (
          <span className={`cockpit-card__note${f.watch_only ? " cockpit-card__note--warn" : ""}`}>{verdict.note}</span>
        )}
        <Menu
          label={`Actions for ${printer.name}`}
          open={menuOpen}
          onOpenChange={(o) => o !== menuOpen && onMenuToggle()}
          items={menuItems}
          trigger={(t) => (
            <button {...t} type="button" className="fleet-card__menu-btn" aria-label={`Actions for ${printer.name}`}>
              <MenuDots />
            </button>
          )}
        />
      </div>
    </article>
  );
}
