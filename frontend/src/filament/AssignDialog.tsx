/** The one question before a spool that doesn't match, or comes from another slot, is assigned. */
import { useState } from "react";
import { materialLabel, type LoadCandidate, type LoadedSlot } from "../api/spools";
import SpoolSwatch from "./SpoolSwatch";
import { colourName } from "./spoolFinder";

export default function AssignDialog({
  slot,
  offer,
  busy,
  onAssign,
  onCancel,
}: {
  slot: LoadedSlot;
  offer: LoadCandidate;
  busy: boolean;
  /** `reason` only when the guard blocks the spool. */
  onAssign: (reason?: string) => void;
  onCancel: () => void;
}) {
  const [reason, setReason] = useState("");
  const s = offer.spool;
  const title = `Assign #${s.id} ${s.name} to ${slot.label}?`;
  const write = slot.printer_write;
  return (
    <div className="assign-dialog" onKeyDown={(e) => e.key === "Escape" && onCancel()}>
      <div role="dialog" aria-modal="true" aria-label={title} className="assign-dialog__box">
        <h2 className="load-panel__title">{title}</h2>
        {slot.tray && (
          <dl className="assign-dialog__compare">
            <dt>Printer says now</dt>
            <dd>
              <SpoolSwatch hex={slot.tray.color} size={18} />
              {[slot.tray.material ?? "Unknown", colourName(slot.tray.color ?? "")].join(" ")}
            </dd>
            <dt>After assigning</dt>
            <dd>
              {write === "now" || write === "queued" || write === "after_print" ? (
                <>
                  <SpoolSwatch spool={s} size={18} />
                  {[materialLabel(s), colourName(s.color_hex ?? "")].join(" ")}
                  {write !== "now" && " · set when the print ends"}
                </>
              ) : (
                <>Printer unchanged{write === "rfid" ? " (RFID)" : ""}</>
              )}
            </dd>
          </dl>
        )}
        {offer.loaded.map((l) => (
          <p key={`${l.printer_id}:${l.tool}`} className="assign-dialog__line">
            Moves #{s.id} out of {l.printer_id === slot.printer_id ? l.label : `${l.printer_name} ${l.label}`}.
          </p>
        ))}
        {offer.warnings.map((w, i) => (
          <p key={i} className={`load-cand__why load-cand__why--${w.severity}`}>
            {w.reason}
          </p>
        ))}
        {offer.blocked && (
          <label className="fil-field">
            <span className="fil-field__label">Reason to assign it anyway (saved in the audit log)</span>
            <input className="fil-input" value={reason} onChange={(e) => setReason(e.target.value)} />
          </label>
        )}
        <div className="assign-dialog__foot">
          <button type="button" className="fil-btn" onClick={onCancel} autoFocus>
            Cancel
          </button>
          <button
            type="button"
            className="fil-btn fil-btn--primary"
            disabled={busy || (offer.blocked && !reason.trim())}
            onClick={() => onAssign(offer.blocked ? reason.trim() : undefined)}
          >
            Assign
          </button>
        </div>
      </div>
    </div>
  );
}
