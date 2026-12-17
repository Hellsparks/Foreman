/**
 * Tools → Swatches, "Make swatch": the direct path (no slicer popup). The server
 * builds the swatch, centres it on the printer's bed, slices it with the printer's
 * swatch quality and saves it to Library › Sliced › Swatches; then the normal Send
 * dialog opens on it (nothing prints unless Send is pressed). "Edit in Slicer" opens
 * the same swatch in the slicer instead.
 */
import { useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { api, postBlob, type PrinterWithStatus } from "../api/client";
import { lib } from "../api/library";
import { slicing } from "../api/slicing";
import { useSend } from "../send/SendProvider";
import { useSlicer } from "./SlicerProvider";

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export default function MakeSwatch({
  filamentId,
  line1,
  line2,
  blocked,
  onError,
}: {
  filamentId: number | null;
  line1: string;
  line2: string;
  blocked: boolean;
  onError: (e: string | null) => void;
}) {
  const { openSend } = useSend();
  const { openSlicer } = useSlicer();
  const [printers, setPrinters] = useState<PrinterWithStatus[]>([]);
  const [printerId, setPrinterId] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    Promise.all([api.listPrinters(), slicing.mappings()]).then(
      ([ps, ms]) => {
        const mapped = new Set(ms.map((m) => m.printer_id));
        const ok = ps.filter((p) => mapped.has(p.id));
        setPrinters(ok);
        setPrinterId((cur) => cur ?? ok[0]?.id ?? null);
      },
      () => setPrinters([]),
    );
  }, []);

  const none = printers.length === 0;

  const make = async () => {
    if (printerId == null) return;
    setBusy(true);
    try {
      const j = await slicing.swatch({
        printer_id: printerId,
        filament: { slot: null, spool_id: null, filament_id: filamentId, preset: null },
        line1,
        line2,
        nozzle: null,
        wait: true,
      });
      if (j.state !== "saved" || j.saved_entry_id == null) throw new Error(j.error ?? "The swatch could not be sliced.");
      onError(null);
      openSend(j.saved_entry_id, { printerId });
    } catch (e) {
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const edit = async () => {
    setBusy(true);
    try {
      const { blob, filename } = await postBlob("/api/swatch/stl", { line1, line2, filament_id: filamentId });
      const file = new File([blob], filename ?? "swatch.stl", { type: "model/stl" });
      const r = await lib.upload("Swatches/STL", [file]);
      const id = r.entries[0]?.id;
      if (id == null) throw new Error("The swatch could not be added to the Library.");
      onError(null);
      openSlicer({ libraryIds: [id], printerId });
    } catch (e) {
      onError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="tl-row">
      {none && (
        <span className="tl-note">
          No printer is set up for slicing yet: <Link to="/settings/slicing">set one up in Settings › Slicing</Link>, or edit the swatch in the Slicer.
        </span>
      )}
      {!none && (
      <select className="tl-input" aria-label="Printer for the swatch" value={printerId ?? ""} onChange={(e) => setPrinterId(Number(e.target.value))}>
        {printers.map((p) => (
          <option key={p.id} value={p.id}>
            {p.name}
          </option>
        ))}
      </select>
      )}
      <button type="button" className="tl-btn sw-grow" disabled={blocked || busy || printerId == null || none} onClick={() => void make()}>
        {busy ? "Slicing…" : "Make swatch"}
      </button>
      <button type="button" className="tl-btn tl-btn--small" disabled={blocked || busy} onClick={() => void edit()}>
        Edit in Slicer
      </button>
    </div>
  );
}
