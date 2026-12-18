/**
 * A file's filament that isn't loaded on the printer: print it from a loaded slot
 * instead, or load a spool of it. Loading asks "Is it loaded?" and then assigns the spool
 * to the slot (which also sets the AMS slot on the printer, under the usual rules: never
 * an RFID slot, during a print only once it ends).
 */
import { useEffect, useMemo, useState } from "react";
import { confirmWriteOf } from "../api/ams";
import { spools as spoolsApi, materialLabel, type LoadCandidate, type LoadedSlot } from "../api/spools";
import { FilamentSwatch } from "../ui";
import Select from "../ui/Select";
import { byColour, materialBase, type FilWant } from "./slicerLogic";

const hex = (c: string | null | undefined) => (c ? c.replace(/^#/, "").slice(0, 6) : null);
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function slotMaterial(s: LoadedSlot): string | null {
  return s.spool?.material ?? s.tray?.material ?? null;
}
export function slotHex(s: LoadedSlot): string | null {
  return hex(s.spool?.color_hex ?? s.tray?.color ?? null);
}
function slotTitle(s: LoadedSlot): string {
  return s.spool ? `#${s.spool.id} ${s.spool.name}` : (s.tray?.material ?? "Empty");
}

export default function RemapPanel({
  index,
  want,
  printerId,
  printerName,
  slots,
  usedBy,
  onUse,
  onLoaded,
  onClose,
}: {
  /** 0-based filament of the file. */
  index: number;
  want: FilWant;
  printerId: number;
  printerName: string;
  slots: LoadedSlot[];
  /** Per slot (tool), the file's other filaments printing from it (1-based). */
  usedBy: Record<number, number[]>;
  /** Print this filament from that slot. */
  onUse: (tool: number) => void;
  /** A spool was assigned to that slot: refresh the slots, then use it. */
  onLoaded: (tool: number, note: string) => void;
  onClose: () => void;
}) {
  const wantBase = materialBase(want.material);
  const name = `Filament ${index + 1} (${want.material ?? "unknown material"})`;
  const ranked = useMemo(() => {
    const withColour = slots.map((s) => ({ s, colour: slotHex(s) }));
    const same = withColour.filter((x) => materialBase(slotMaterial(x.s)) === wantBase);
    const other = withColour.filter((x) => materialBase(slotMaterial(x.s)) !== wantBase);
    return [...byColour(same, hex(want.colour)), ...byColour(other, hex(want.colour))].map((x) => x.s);
  }, [slots, wantBase, want.colour]);

  // ── load a spool ──
  const writable = slots.filter((s) => s.writable);
  const [tool, setTool] = useState<number | null>(null);
  const [cands, setCands] = useState<LoadCandidate[] | null>(null);
  const [spoolId, setSpoolId] = useState<number | null>(null);
  const [reason, setReason] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    if (tool == null) return;
    let live = true;
    setCands(null);
    setSpoolId(null);
    spoolsApi.candidates(printerId, tool).then(
      (c) => live && setCands(c),
      (e) => live && setError(message(e)),
    );
    return () => {
      live = false;
    };
  }, [printerId, tool]);
  const fitting = useMemo(() => {
    const list = (cands ?? []).filter((c) => !c.spool.archived && materialBase(c.spool.material) === wantBase);
    return byColour(
      list.map((c) => ({ c, colour: hex(c.spool.color_hex) })),
      hex(want.colour),
    ).map((x) => x.c);
  }, [cands, wantBase, want.colour]);
  const slot = writable.find((s) => s.tool === tool) ?? null;
  const offer = fitting.find((c) => c.spool.id === spoolId) ?? null;

  const load = async () => {
    if (!slot || !offer) return;
    setBusy(true);
    setError("");
    try {
      // The person just confirmed the exact change shown below, so the write is confirmed.
      const r = await spoolsApi.load(printerId, slot.tool, offer.spool.id, offer.blocked ? reason.trim() : undefined, true);
      const note =
        r.printer_write === "written"
          ? " Set on the printer."
          : r.printer_write === "queued"
            ? " The printer slot is set when the print ends."
            : r.printer_write === "failed"
              ? " Not set on the printer: see Attention."
              : "";
      onLoaded(slot.tool, `Assigned #${offer.spool.id} ${offer.spool.name} to ${slot.label}.${note}`);
    } catch (e) {
      setError(confirmWriteOf(e) ?? message(e));
    } finally {
      setBusy(false);
    }
  };

  const write = slot?.printer_write;
  return (
    <div className="slx-all slx-remap" role="dialog" aria-label={`Remap ${name}`}>
      <div className="slx-all__head">
        <p className="slx-all__title">
          {name} isn&apos;t loaded <span className="slx-note-sm">on {printerName}</span>
        </p>
        <button type="button" className="slx-close" aria-label="Close remap" onClick={onClose}>
          ✕
        </button>
      </div>
      <div className="slx-remap__body">
        <p className="slx-note-sm">
          The file asks for <FilamentSwatch colours={hex(want.colour) ? [hex(want.colour) as string] : []} size={12} /> {want.material ?? "?"}. Print it from
          a loaded slot, or load a spool of it.
        </p>

        <h3 className="slx-label">Use a loaded slot</h3>
        <ul className="slx-fil__list" aria-label="Loaded slots">
          {ranked.map((s, i) => {
            const mat = slotMaterial(s);
            const differs = materialBase(mat) !== wantBase;
            return (
              <li key={s.tool}>
                <button type="button" className="slx-fil__opt" onClick={() => onUse(s.tool)}>
                  <FilamentSwatch colours={slotHex(s) ? [slotHex(s) as string] : []} size={14} />
                  <span>{slotTitle(s)}</span>
                  <span className="slx-note-sm">{s.label}</span>
                  {i === 0 && !differs && <span className="slx-badge slx-badge--ok">suggested</span>}
                  {differs && (
                    <span className="slx-badge slx-badge--warn">
                      {want.material ?? "?"} → {mat ?? "?"}
                    </span>
                  )}
                </button>
              </li>
            );
          })}
        </ul>

        <h3 className="slx-label">Load a spool of it</h3>
        {writable.length === 0 ? (
          <p className="slx-note-sm">Foreman can&apos;t load spools on {printerName}.</p>
        ) : (
          <>
            <label className="slx-remap__field">
              <span className="slx-note-sm">Slot</span>
              <Select
                aria-label="Slot to load"
                value={tool ?? -1}
                onChange={(v: number) => setTool(v < 0 ? null : v)}
                options={[
                  { value: -1, label: "Pick a slot" },
                  ...writable.map((s) => {
                    const used = usedBy[s.tool] ?? [];
                    const note = used.length ? ` · filament ${used.join(", ")} prints from it` : !s.spool && !s.tray ? " · empty" : "";
                    return { value: s.tool, label: `${s.label} · now ${slotTitle(s)}${note}` };
                  }),
                ]}
              />
            </label>
            {tool != null && (
              <label className="slx-remap__field">
                <span className="slx-note-sm">Spool</span>
                {cands == null ? (
                  <span className="slx-note-sm">Loading spools…</span>
                ) : fitting.length === 0 ? (
                  <span className="slx-note-sm">No {wantBase ?? ""} spool in stock.</span>
                ) : (
                  <Select
                    aria-label="Spool to load"
                    value={spoolId ?? -1}
                    onChange={(v: number) => setSpoolId(v < 0 ? null : v)}
                    options={[
                      { value: -1, label: "Pick a spool" },
                      ...fitting.map((c) => ({
                        value: c.spool.id,
                        label: `#${c.spool.id} ${c.spool.name} · ${materialLabel(c.spool)}${c.spool.remaining_weight != null ? ` · ${Math.round(c.spool.remaining_weight)} g` : ""}`,
                      })),
                    ]}
                  />
                )}
              </label>
            )}
            {slot && offer && (
              <div className="slx-ask__box" role="group" aria-label="Confirm it is loaded">
                <p className="slx-ask__title">
                  Is #{offer.spool.id} {offer.spool.name} loaded in {slot.label}?
                </p>
                <p className="slx-note-sm">
                  {write === "now"
                    ? `Foreman sets ${slot.label} on ${printerName} to ${materialLabel(offer.spool)} in its colour.`
                    : write === "after_print" || write === "queued"
                      ? `${printerName} is printing: ${slot.label} is set to ${materialLabel(offer.spool)} when the print ends.`
                      : write === "rfid"
                        ? `${slot.label} holds a Bambu RFID spool: the printer slot is left as it is.`
                        : `The printer isn't told; Foreman notes the spool in ${slot.label}.`}
                  {offer.loaded.length > 0 && ` Moves #${offer.spool.id} out of ${offer.loaded.map((l) => l.label).join(", ")}.`}
                  {(usedBy[slot.tool] ?? []).length > 0 &&
                    ` Filament ${(usedBy[slot.tool] ?? []).join(", ")} also uses ${slot.label}: check its pick after loading.`}
                </p>
                {offer.warnings.map((w, i) => (
                  <p key={i} className={`slx-note-sm slx-remap__why--${w.severity}`}>
                    {w.reason}
                  </p>
                ))}
                {offer.blocked && (
                  <label className="slx-remap__field">
                    <span className="slx-note-sm">Reason to load it anyway (saved in the audit log)</span>
                    <input className="ui-input" value={reason} onChange={(e) => setReason(e.target.value)} />
                  </label>
                )}
                <div className="slx-ask__row">
                  <button
                    type="button"
                    className="ui-btn ui-btn--primary"
                    disabled={busy || (offer.blocked && !reason.trim())}
                    onClick={() => void load()}
                  >
                    {busy ? "Loading…" : "Yes, it's loaded"}
                  </button>
                </div>
              </div>
            )}
          </>
        )}
        {error && (
          <p className="slx-note-sm slx-remap__why--block" role="alert">
            {error}
          </p>
        )}
      </div>
    </div>
  );
}
