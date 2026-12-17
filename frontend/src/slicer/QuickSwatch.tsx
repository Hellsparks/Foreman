/**
 * "Make swatch" in a Filament list row: the same direct path as Tools → Swatches.
 * A printer that has a spool of this filament loaded (and is set up for slicing)
 * slices it at once with that spool, then Send opens on it; nothing prints unless
 * Send is pressed. With no such printer, Tools → Swatches opens on the filament to
 * pick one.
 */
import { useState } from "react";
import { useNavigate } from "react-router-dom";
import { slicing } from "../api/slicing";
import { spools } from "../api/spools";
import type { LoadedSlot } from "../api/types/LoadedSlot";
import { useSend } from "../send/SendProvider";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** The loaded slot to slice the swatch with: a printer set up for slicing that
 *  holds a spool of this filament. */
export function swatchSlot(filamentId: number, loaded: LoadedSlot[], mapped: Set<number>): LoadedSlot | null {
  return loaded.find((s) => s.spool?.filament_id === filamentId && mapped.has(s.printer_id)) ?? null;
}

export default function QuickSwatch({ filamentId, onError }: { filamentId: number; onError: (e: string | null) => void }) {
  const { openSend } = useSend();
  const navigate = useNavigate();
  const [busy, setBusy] = useState(false);

  const make = async () => {
    setBusy(true);
    try {
      const [loaded, maps] = await Promise.all([spools.loaded(), slicing.mappings()]);
      const slot = swatchSlot(filamentId, loaded, new Set(maps.map((m) => m.printer_id)));
      if (!slot) {
        navigate(`/tools?tab=swatch&filament=${filamentId}`);
        return;
      }
      const j = await slicing.swatch({
        printer_id: slot.printer_id,
        filament: { slot: slot.tool, spool_id: slot.spool_id, filament_id: filamentId, preset: null },
        line1: null,
        line2: null,
        nozzle: null,
        wait: true,
      });
      if (j.state !== "saved" || j.saved_entry_id == null) throw new Error(j.error ?? "The swatch could not be sliced.");
      onError(null);
      openSend(j.saved_entry_id, { printerId: slot.printer_id });
    } catch (e) {
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <button
      type="button"
      className="fil-btn fil-btn--small"
      disabled={busy}
      onClick={(e) => {
        e.stopPropagation();
        void make();
      }}
    >
      {busy ? "Slicing…" : "Make swatch"}
    </button>
  );
}
