/**
 * "Other spool from stock": a search popup straight away (no dropdown first). The search
 * field has focus; the list holds the spools the printer can print, the file's material
 * first and the closest colour next; one click picks. Phone: a bottom sheet that sits above
 * the on-screen keyboard (it follows the visual viewport).
 */
import { useEffect, useId, useMemo, useRef, useState } from "react";
import type { SpoolRow } from "../api/spools";
import { usePhone } from "../hooks/useMediaQuery";
import { FilamentSwatch } from "../ui";
import Checkbox from "../ui/Checkbox";
import { OverlayPortal } from "../ui/Popover";
import { searchSpools, type PrinterLimits, type SpoolWant } from "./spoolSearch";

interface Props {
  stock: SpoolRow[] | null;
  want: SpoolWant;
  limits: PrinterLimits;
  printerName: string;
  /** The spool picked now, marked in the list. */
  current: number | null;
  onPick: (spoolId: number) => void;
  onClose: () => void;
  /** Heading (default "Spool from stock"). */
  title?: string;
  /** The printer's loaded slots, offered first as big swatches (one tap picks). */
  slots?: { tool: number; label: string; name: string; colours: string[]; users?: string[] }[];
  currentSlot?: number | null;
  onPickSlot?: (tool: number) => void;
  /** Take a slot another filament prints from, giving that one this one's slot. */
  onSwapSlot?: (tool: number) => void;
  /** Load a spool into a slot instead (the remap and load panel). */
  onLoad?: () => void;
}

/** The part of the window the keyboard leaves free: its height and how far it is scrolled. */
function useVisibleViewport(on: boolean): { height: number; top: number } | null {
  const [vv, setVv] = useState<{ height: number; top: number } | null>(null);
  useEffect(() => {
    const v = window.visualViewport;
    if (!on || !v) return;
    const set = () => setVv({ height: v.height, top: v.offsetTop });
    set();
    v.addEventListener("resize", set);
    v.addEventListener("scroll", set);
    return () => {
      v.removeEventListener("resize", set);
      v.removeEventListener("scroll", set);
    };
  }, [on]);
  return vv;
}

export default function SpoolSearch({ stock, want, limits, printerName, current, onPick, onClose, title, slots, currentSlot, onPickSlot, onSwapSlot, onLoad }: Props) {
  const phone = usePhone();
  const [q, setQ] = useState("");
  const [all, setAll] = useState(false);
  const field = useRef<HTMLInputElement>(null);
  const titleId = useId();
  const vv = useVisibleViewport(phone);
  useEffect(() => {
    // With slots to tap first, the keyboard stays down until the search is wanted.
    if (!slots?.length) field.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [onClose]);
  const hits = useMemo(() => (stock ? searchSpools(stock, q, want, limits, all) : []), [stock, q, want, limits, all]);
  const hidden = useMemo(() => (stock && !all ? searchSpools(stock, q, want, limits, true).length - hits.length : 0), [stock, q, want, limits, all, hits]);
  // Phone: the sheet ends where the keyboard starts.
  const sheetStyle =
    phone && vv ? { top: "auto", bottom: `${Math.max(0, window.innerHeight - vv.height - vv.top)}px`, maxHeight: `${Math.round(vv.height * 0.9)}px` } : undefined;
  return (
    <OverlayPortal>
      <div className={`slx-ss__scrim${phone ? " slx-ss__scrim--phone" : ""}`} role="presentation" onClick={onClose}>
        <div
          role="dialog"
          aria-modal="true"
          aria-labelledby={titleId}
          className={`slx-ss${phone ? " slx-ss--phone" : ""}`}
          style={sheetStyle}
          onClick={(e) => e.stopPropagation()}
        >
          <div className="slx-ss__head">
            <h3 id={titleId} className="slx-ss__title">
              {title ?? "Spool from stock"}
            </h3>
            <button type="button" className="slx-x" aria-label="Close" onClick={onClose}>
              ✕
            </button>
          </div>
          {slots && slots.length > 0 && onPickSlot && (
            <>
              <span className="slx-label">Loaded on {printerName}</span>
              <ul className="slx-ss__slots" aria-label="Loaded slots">
                {slots.map((s) => (
                  <li key={s.tool} className="slx-ss__slotcell">
                    <button
                      type="button"
                      className="slx-ss__slot"
                      aria-current={s.tool === currentSlot ? "true" : undefined}
                      title={`${s.name} · ${s.label}${s.users?.length ? " · shared with another filament" : ""}`}
                      onClick={() => onPickSlot(s.tool)}
                    >
                      <FilamentSwatch colours={s.colours} size={32} />
                      <span className="slx-ss__slotname">{s.name}</span>
                      <span className="slx-note-sm">{s.label.replace(/^AMS \d+ · /, "")}</span>
                      {s.users && s.users.length > 0 && (
                        <span className="slx-ss__users" aria-label="Also prints">
                          {s.users.map((u, k) => (
                            <FilamentSwatch key={k} colours={u ? [u] : []} size={10} />
                          ))}
                        </span>
                      )}
                    </button>
                    {onSwapSlot && s.tool !== currentSlot && s.users && s.users.length > 0 && (
                      <button type="button" className="ui-btn ui-btn--small" onClick={() => onSwapSlot(s.tool)}>
                        Swap
                      </button>
                    )}
                  </li>
                ))}
              </ul>
              {onLoad && (
                <button type="button" className="slx-reset" onClick={onLoad}>
                  Load a spool into a slot…
                </button>
              )}
              <span className="slx-label">Or print with a spool from stock</span>
            </>
          )}
          <input
            ref={field}
            className="ui-input"
            type="search"
            enterKeyHint="search"
            aria-label="Search spools"
            placeholder="Id, name, colour, vendor or material"
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && hits[0] && !hits[0].blocked) onPick(hits[0].row.spool.id);
            }}
          />
          <div className="slx-ss__bar">
            <span className="slx-note-sm">
              {stock == null
                ? "Loading spools…"
                : all
                  ? `${hits.length} spool${hits.length === 1 ? "" : "s"}`
                  : `${hits.length} ${printerName} can print${hidden ? ` · ${hidden} hidden` : ""}`}
              {want.colour || want.material ? ` · closest to the file's ${[want.material, want.colour ? "colour" : ""].filter(Boolean).join(" ")} first` : ""}
            </span>
            <Checkbox compact checked={all} onChange={setAll}>
              Show all
            </Checkbox>
          </div>
          <ul className="slx-ss__list" aria-label="Spools">
            {hits.map(({ row, blocked }) => {
              const s = row.spool;
              const colours = s.multi_color_hexes.length ? s.multi_color_hexes : s.color_hex ? [s.color_hex] : [];
              return (
                <li key={s.id}>
                  <button
                    type="button"
                    className="slx-ss__opt"
                    aria-current={s.id === current ? "true" : undefined}
                    data-blocked={blocked ? "true" : undefined}
                    title={blocked ?? undefined}
                    onClick={() => onPick(s.id)}
                  >
                    <FilamentSwatch colours={colours} size={18} />
                    <span className="slx-ss__name">
                      <span>
                        #{s.id} {s.name}
                      </span>
                      <span className="slx-note-sm">
                        {[s.vendor, s.material, row.loaded.length ? `in ${row.loaded.map((l) => `${l.printer_name} ${l.label}`).join(", ")}` : null, blocked].filter(Boolean).join(" · ")}
                      </span>
                    </span>
                    <span className="slx-note-sm slx-ss__grams">{s.remaining_weight != null ? `${Math.round(s.remaining_weight)} g` : ""}</span>
                  </button>
                </li>
              );
            })}
            {stock != null && hits.length === 0 && (
              <li className="slx-note-sm slx-ss__none">{q ? `No spool matches “${q}”.` : "No spool in stock."}</li>
            )}
          </ul>
        </div>
      </div>
    </OverlayPortal>
  );
}
