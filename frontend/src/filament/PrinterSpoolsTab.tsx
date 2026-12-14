/**
 * Printer page → Spools tab: the spool finder, with the printer's slots beside it
 * (above it on a phone). Pick a slot, then click or tap a spool; or drag a spool onto a
 * slot. Assigning is immediate, with Undo; only a mismatch or a move asks first.
 */
import { useCallback, useEffect, useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { useEventStream } from "../hooks/useEventStream";
import { confirmWriteOf } from "../api/ams";
import {
  grams,
  leftFraction,
  leftLabel,
  materialLabel,
  SPOOL_TOPICS,
  spools,
  whereLabel,
  type LoadCandidate,
  type LoadedSlot,
  type LoadResult,
} from "../api/spools";
import EmptyState from "../ui/EmptyState";
import { ToastStack, useToasts } from "../ui/Toast";
import AssignDialog from "./AssignDialog";
import SpoolSwatch from "./SpoolSwatch";
import { amsDrift, colourName, finderList, matchOf, needsConfirm, targetOf, type Match } from "./spoolFinder";
import "./filament.css";

const DRAG = "application/x-foreman-spool";

const BADGE: Record<Match, { tone: string; text: string }> = {
  match: { tone: "ok", text: "Matches tray" },
  colour: { tone: "warn", text: "Colour differs" },
  material: { tone: "bad", text: "Material differs" },
};

const printerNote = (r: LoadResult["printer_write"]) =>
  r === "written"
    ? " Set on the printer."
    : r === "queued"
      ? " The printer slot is set when the print ends."
      : r === "failed"
        ? " Not set on the printer: see Attention."
        : "";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export default function PrinterSpoolsTab({ printerId }: { printerId: number }) {
  const [slots, setSlots] = useState<LoadedSlot[] | null>(null);
  const [offers, setOffers] = useState<LoadCandidate[] | null>(null);
  const [rev, setRev] = useState(0);
  const [picked, setPicked] = useState<number | null>(null);
  const [q, setQ] = useState("");
  const [notLoaded, setNotLoaded] = useState(false);
  const [low, setLow] = useState(false);
  const [showAll, setShowAll] = useState(false);
  const [dragging, setDragging] = useState<LoadCandidate | null>(null);
  const [ask, setAsk] = useState<{ slot: LoadedSlot; offer: LoadCandidate } | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { toasts, addToast, removeToast } = useToasts();

  const load = useCallback(async () => {
    try {
      setSlots(await spools.slots(printerId));
      setError(null);
    } catch (e) {
      setError(message(e));
    }
  }, [printerId]);
  useEffect(() => void load(), [load]);
  const onEvent = useCallback(
    (ev: { type: string; [k: string]: unknown }) => {
      if (ev.printer_id === printerId) {
        void load();
        setRev((r) => r + 1);
      }
    },
    [load, printerId],
  );
  useEventStream(onEvent, SPOOL_TOPICS);

  const writable = (slots ?? []).filter((s) => s.writable);
  // A single tool needs no picking; with several, nothing is chosen for the user.
  const tool = picked ?? (writable.length === 1 ? writable[0].tool : null);
  const slot = writable.find((s) => s.tool === tool) ?? null;

  // With a slot: that slot's guarded candidates. Without: every spool, to look through.
  useEffect(() => {
    let live = true;
    const list =
      tool == null
        ? spools.list().then((rows) => rows.map((r) => ({ ...r, warnings: [], blocked: false })))
        : spools.candidates(printerId, tool);
    list.then((o) => live && setOffers(o)).catch((e) => live && setError(message(e)));
    return () => {
      live = false;
    };
  }, [printerId, tool, rev]);

  const target = targetOf(slot);
  const { shown, hidden } = useMemo(
    () => finderList(offers ?? [], target, { q, notLoaded, low, showAll }),
    [offers, target.material, target.colour, q, notLoaded, low, showAll], // eslint-disable-line react-hooks/exhaustive-deps
  );

  const refresh = async () => {
    await load();
    setRev((r) => r + 1);
  };

  const undo = async (to: LoadedSlot) => {
    try {
      const r = await spools.undo(printerId, to.tool);
      addToast(`Undone on ${to.label}.${printerNote(r.printer_write)}`);
    } catch (e) {
      addToast(message(e));
    }
    await refresh();
  };

  const assign = async (to: LoadedSlot, offer: LoadCandidate, confirmed: boolean, reason?: string) => {
    setBusy(true);
    setError(null);
    try {
      const r = await spools.load(printerId, to.tool, offer.spool.id, reason, confirmed);
      setAsk(null);
      addToast(`Assigned #${offer.spool.id} ${offer.spool.name} to ${to.label}.${printerNote(r.printer_write)}`, () =>
        void undo(to),
      );
      await refresh();
    } catch (e) {
      // The server can see a mismatch this page didn't: ask then.
      if (confirmWriteOf(e)) setAsk({ slot: to, offer });
      else {
        setAsk(null);
        setError(message(e));
      }
    } finally {
      setBusy(false);
    }
  };

  const request = (to: LoadedSlot, offer: LoadCandidate) => {
    if (busy) return;
    if (offer.blocked || needsConfirm(to, offer)) setAsk({ slot: to, offer });
    else void assign(to, offer, false);
  };

  /** A drop can land on a slot other than the chosen one: guard it for that slot. */
  const drop = async (to: LoadedSlot, spoolId: number) => {
    setDragging(null);
    setPicked(to.tool);
    if (to.spool_id === spoolId) return;
    try {
      const offer = (await spools.candidates(printerId, to.tool)).find((c) => c.spool.id === spoolId);
      if (offer) request(to, offer);
    } catch (e) {
      setError(message(e));
    }
  };

  /** Loading the same spool again is the owner's word for it. */
  const confirmAssumed = async (s: LoadedSlot) => {
    try {
      await spools.load(printerId, s.tool, s.spool_id!);
      await refresh();
    } catch (e) {
      setError(message(e));
    }
  };

  const unload = async (s: LoadedSlot) => {
    try {
      await spools.unload(printerId, s.tool);
      await refresh();
    } catch (e) {
      setError(message(e));
    }
  };

  const sync = async (s: LoadedSlot, g: number) => {
    try {
      await spools.reweigh(s.spool!.id, g);
      await refresh();
    } catch (e) {
      setError(message(e));
    }
  };

  if (slots == null) {
    return (
      <div className="pspools" role="tabpanel" aria-label="Spools">
        {error ? <p className="fil-note fil-note--bad" role="alert">{error}</p> : <EmptyState>Loading slots…</EmptyState>}
      </div>
    );
  }
  if (slots.length === 0) {
    return (
      <div className="pspools" role="tabpanel" aria-label="Spools">
        <EmptyState>This printer reports no filament slots.</EmptyState>
      </div>
    );
  }

  const createName = slot?.tray
    ? [slot.tray.material, slot.tray.color ? colourName(slot.tray.color) : null].filter(Boolean).join(" ")
    : null;

  return (
    <div className="pspools" role="tabpanel" aria-label="Spools">
      <div className="pspools__slots">
        <div className="pspools__strip">
          {slots.map((s) => {
            const on = s.tool === tool;
            const over = dragging && s.writable ? matchOf(dragging.spool, targetOf(s)) ?? "match" : null;
            const rfid = s.printer_write === "rfid" || s.tray?.remaining != null;
            const drift = amsDrift(s);
            return (
              <div
                key={s.tool}
                data-tool={s.tool}
                className={`pslot${on ? " pslot--on" : ""}${over ? ` pslot--drop-${over === "match" ? "ok" : "warn"}` : ""}`}
                onDragOver={(e) => s.writable && e.preventDefault()}
                onDrop={(e) => {
                  e.preventDefault();
                  const id = Number(e.dataTransfer.getData(DRAG));
                  if (s.writable && id) void drop(s, id);
                }}
              >
                <button
                  type="button"
                  className="pslot__pick"
                  aria-pressed={on}
                  disabled={!s.writable}
                  onClick={() => setPicked(s.tool)}
                >
                  <span className="pslot__head">
                    <span className="pslot__slot">{s.label}</span>
                    {rfid && <span className="fil-tag fil-tag--ok">RFID</span>}
                    {s.assumed && <span className="fil-tag fil-tag--warn">Assumed</span>}
                  </span>
                  {s.tray && (
                    <span className="pslot__sub pslot__row">
                      <SpoolSwatch hex={s.tray.color} size={14} />
                      Printer: {s.tray.material ?? "unknown"} {s.tray.color ? colourName(s.tray.color) : ""}
                    </span>
                  )}
                  <span className="pslot__row">
                    <SpoolSwatch spool={s.spool} hex={s.tray?.color} size={24} />
                    {s.spool ? (
                      <b>
                        #{s.spool.id} {s.spool.name}
                      </b>
                    ) : s.spool_id != null ? (
                      <b>Spool #{s.spool_id}</b>
                    ) : s.tray ? (
                      <b className="pslot__unconfirmed">Unconfirmed · as set on the printer</b>
                    ) : (
                      <span className="fil-muted">Empty</span>
                    )}
                  </span>
                  {s.spool && (
                    <span className="pslot__sub">
                      {leftLabel(s.spool)} of {grams(s.spool.initial_weight)} · {materialLabel(s.spool)}
                      {s.usage_label ? ` · ${s.usage_label}` : ""}
                    </span>
                  )}
                  {s.tray?.remaining != null && <span className="pslot__sub">AMS says {s.tray.remaining}%</span>}
                  {s.printer_write === "queued" && (
                    <span className="pslot__sub pslot__unconfirmed">Printer slot is set when the print ends</span>
                  )}
                  {s.read_only_reason && <span className="pslot__sub">{s.read_only_reason}</span>}
                </button>
                {s.assumed && s.spool_id != null && (
                  <>
                    <span className="pslot__sub">The only spool that fits. Wrong one? Click the right spool.</span>
                    <button type="button" className="fil-btn fil-btn--small" onClick={() => void confirmAssumed(s)}>
                      That's it
                    </button>
                  </>
                )}
                {drift && s.spool && (
                  <button type="button" className="fil-btn fil-btn--small" onClick={() => void sync(s, drift.grams)}>
                    Sync to AMS ({grams(drift.grams)})
                  </button>
                )}
                {on && s.writable && s.spool_id != null && (
                  <button type="button" className="fil-btn fil-btn--small" onClick={() => void unload(s)}>
                    Unload
                  </button>
                )}
              </div>
            );
          })}
        </div>
        {slots.some((s) => s.printer_write) && (
          <p className="fil-muted" role="note">
            Picking a spool also sets the slot on the printer. RFID slots are never written; during a print it waits
            until the print ends.
          </p>
        )}
        {slots[0]?.usage_hint && (
          <p className="fil-muted" role="note">
            {slots[0].usage_hint}
          </p>
        )}
      </div>

      <div className="pspools__finder">
        <div className="pspools__filters">
          <input
            type="search"
            className="fil-input"
            aria-label="Find spool"
            placeholder="#id, name, material, colour or vendor"
            value={q}
            onChange={(e) => setQ(e.target.value)}
          />
          <button type="button" className="pspools__chip" aria-pressed={notLoaded} onClick={() => setNotLoaded(!notLoaded)}>
            Not loaded
          </button>
          <button type="button" className="pspools__chip" aria-pressed={low} onClick={() => setLow(!low)}>
            Low &lt; 100 g
          </button>
        </div>
        <p className="fil-muted psp-hint">
          {slot
            ? `Click a spool to assign it to ${slot.label}, or drag it onto a slot.`
            : writable.length
              ? "Pick a slot, or drag a spool onto one."
              : slots[0]?.read_only_reason ?? "These slots are read-only."}
        </p>
        {error && <p className="fil-note fil-note--bad" role="alert">{error}</p>}

        {offers == null ? (
          <EmptyState>Loading spools…</EmptyState>
        ) : shown.length === 0 ? (
          <div className="pspools__none">
            <p className="fil-muted">No spool matches.</p>
            {slot && (
              <Link className="fil-btn" to={`/filament?new=spool${slot.tray ? `&ams=${printerId}:${slot.tool}` : ""}`}>
                {createName ? `Create one prefilled from the tray: ${createName}` : "Create spool"}
              </Link>
            )}
          </div>
        ) : (
          <ul className="pspools__list" aria-label="Spools">
            {shown.map((o) => {
              const s = o.spool;
              const m = slot?.tray ? matchOf(s, targetOf(slot)) : null;
              return (
                <li key={s.id}>
                  <button
                    type="button"
                    className="pspool"
                    draggable
                    disabled={busy}
                    onDragStart={(e) => {
                      e.dataTransfer.setData(DRAG, String(s.id));
                      setDragging(o);
                    }}
                    onDragEnd={() => setDragging(null)}
                    onClick={() => (slot ? request(slot, o) : setError("Pick a slot first."))}
                  >
                    <SpoolSwatch spool={s} size={24} />
                    <span className="pspool__text">
                      <b>
                        #{s.id} {s.name}
                      </b>
                      <span className="pslot__sub">
                        {materialLabel(s)}
                        {s.vendor ? ` · ${s.vendor}` : ""} · {whereLabel(s, o.loaded)}
                      </span>
                    </span>
                    {m && <span className={`fil-tag fil-tag--${BADGE[m].tone}`}>{BADGE[m].text}</span>}
                    <span className="pspool__left">
                      {leftLabel(s)}
                      <span className="fil-bar" aria-hidden="true">
                        <span className="fil-bar__fill" style={{ display: "block", width: `${leftFraction(s) * 100}%` }} />
                      </span>
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
        )}

        {slot && (hidden > 0 || showAll) && (
          <label className="pspools__all">
            <input type="checkbox" checked={showAll} onChange={(e) => setShowAll(e.target.checked)} />
            Assign any spool ({hidden} hidden: {target.material ? `not ${target.material} or ` : ""}won’t print here)
          </label>
        )}
      </div>

      {ask && (
        <AssignDialog
          slot={ask.slot}
          offer={ask.offer}
          busy={busy}
          onAssign={(reason) => void assign(ask.slot, ask.offer, true, reason)}
          onCancel={() => setAsk(null)}
        />
      )}
      <ToastStack toasts={toasts} onDismiss={removeToast} />
    </div>
  );
}
