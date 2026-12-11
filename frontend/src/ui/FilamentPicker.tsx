/**
 * Shared filament picker (docs/08 "Filament picker"): a searchable combobox that shows
 * colour, which a native <select> can't.
 *
 * - Closed: a real button showing swatch box + name + material (e.g. "■ Dark Grey · PETG").
 * - Open: a search field (role="combobox", aria-activedescendant) over a listbox of
 *   swatch · name · material · grams left (or "no spool"). Filters by name / material / vendor.
 * - Keys: on the button ↓/↑/Enter/Space or typing opens; in the list ↑/↓/Home/End move,
 *   Enter picks, Escape closes (focus back on the button), Tab closes and moves on.
 * - Colour is never the only signal: every swatch sits next to the name.
 *
 * The list portals through ui/Popover, so no parent overflow clips it. Built for reuse
 * (New Project, load spool); the Calibration page is the first user.
 */
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import Popover from "./Popover";
import { gramsText, matchesFilament, NO_SPOOL, swatchBackground, type FilamentOption } from "./filamentPickerLogic";

export type { FilamentOption } from "./filamentPickerLogic";
export { matchesFilament } from "./filamentPickerLogic";

/** A swatch box (not a dot): solid, segments or a gradient. Decorative; the name carries the meaning. */
export function FilamentSwatch({ colours, kind, size = 18 }: Pick<FilamentOption, "colours"> & { kind?: FilamentOption["colour_kind"]; size?: number }) {
  const bg = swatchBackground(colours, kind);
  return (
    <span
      className={`fp-swatch${bg ? "" : " fp-swatch--empty"}`}
      style={{ width: colours.length > 1 ? Math.round(size * 1.5) : size, height: size, background: bg ?? undefined }}
      aria-hidden="true"
    />
  );
}

interface Props {
  options: FilamentOption[];
  value: number | null;
  onChange: (id: number) => void;
  /** Id of the visible label element (preferred), or `label` for an aria-label. */
  labelledBy?: string;
  label?: string;
  placeholder?: string;
  disabled?: boolean;
  /** Extra text on the trigger after the material (e.g. "XY 99.6 %"). */
  triggerNote?: (o: FilamentOption) => string | null;
}

export default function FilamentPicker({ options, value, onChange, labelledBy, label, placeholder = "Pick a filament", disabled, triggerNote }: Props) {
  const uid = useId();
  const listId = `${uid}-list`;
  const optId = (id: number) => `${uid}-opt-${id}`;
  const trigger = useRef<HTMLButtonElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const [open, setOpen] = useState(false);
  const [q, setQ] = useState("");
  const [active, setActive] = useState<number | null>(null);

  const selected = options.find((o) => o.id === value) ?? null;
  const shown = useMemo(() => options.filter((o) => matchesFilament(o, q)), [options, q]);

  // Keep the active row on something visible.
  useEffect(() => {
    if (!open) return;
    if (active == null || !shown.some((o) => o.id === active)) setActive(shown[0]?.id ?? null);
  }, [open, shown, active]);

  useEffect(() => {
    if (!open) return;
    // The popover is placed (and made visible) in a layout effect; focus after that.
    const f = requestAnimationFrame(() => input.current?.focus({ preventScroll: true }));
    return () => cancelAnimationFrame(f);
  }, [open]);

  useEffect(() => {
    if (!open || active == null) return;
    document.getElementById(optId(active))?.scrollIntoView({ block: "nearest" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, active]);

  const openWith = (text: string) => {
    if (disabled) return;
    setQ(text);
    setActive(value);
    setOpen(true);
  };
  const close = (refocus = true) => {
    setOpen(false);
    setQ("");
    if (refocus) trigger.current?.focus();
  };
  const pick = (id: number) => {
    onChange(id);
    close();
  };

  const onTriggerKey = (e: KeyboardEvent<HTMLButtonElement>) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      openWith("");
    } else if (e.key.length === 1 && e.key !== " " && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      openWith(e.key);
    }
  };

  const onInputKey = (e: KeyboardEvent<HTMLInputElement>) => {
    const i = shown.findIndex((o) => o.id === active);
    const go = (n: number) => {
      e.preventDefault();
      if (shown.length) setActive(shown[Math.max(0, Math.min(shown.length - 1, n))].id);
    };
    if (e.key === "ArrowDown") go(i + 1);
    else if (e.key === "ArrowUp") go(i - 1);
    else if (e.key === "Home" && !q) go(0);
    else if (e.key === "End" && !q) go(shown.length - 1);
    else if (e.key === "PageDown") go(i + 8);
    else if (e.key === "PageUp") go(i - 8);
    else if (e.key === "Enter") {
      e.preventDefault();
      if (active != null) pick(active);
    } else if (e.key === "Tab") {
      // Back on the trigger, then the browser's Tab moves on from there.
      close();
    }
    // Escape: Popover closes and returns focus to the trigger.
  };

  const note = selected && triggerNote ? triggerNote(selected) : null;

  return (
    <>
      <button
        ref={trigger}
        type="button"
        className="fp-trigger"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-labelledby={labelledBy ? `${labelledBy} ${uid}-value` : undefined}
        aria-label={labelledBy ? undefined : label}
        title={selected ? [selected.vendor, selected.name, selected.material].filter(Boolean).join(" · ") : undefined}
        disabled={disabled}
        onClick={() => (open ? close() : openWith(""))}
        onKeyDown={onTriggerKey}
      >
        <span id={`${uid}-value`} className="fp-trigger__value">
          {selected ? (
            <>
              <FilamentSwatch colours={selected.colours} kind={selected.colour_kind} />
              <span className="fp-name">{selected.name}</span>
              {selected.material && <span className="fp-tag">· {selected.material}</span>}
              {note && <span className="fp-note">{note}</span>}
            </>
          ) : (
            <span className="fp-placeholder">{placeholder}</span>
          )}
        </span>
        <span className="fp-caret" aria-hidden="true">
          ▾
        </span>
      </button>
      <Popover
        anchorRef={trigger}
        open={open}
        onClose={() => close(false)}
        role="presentation"
        align="start"
        sheetOnPhone
        autoFocus={false}
        className="fp-pop"
      >
        <div className="fp-search">
          <input
            ref={input}
            className="fp-input"
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls={listId}
            aria-autocomplete="list"
            aria-activedescendant={active != null ? optId(active) : undefined}
            aria-label="Search filaments by name, material or vendor"
            placeholder="Search name, material, vendor…"
            autoComplete="off"
            spellCheck={false}
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={onInputKey}
          />
          <button type="button" className="fp-close" aria-label="Close filament list" onClick={() => close()}>
            ✕
          </button>
        </div>
        <ul ref={list} id={listId} role="listbox" aria-label="Filaments" className="fp-list">
          {shown.map((o) => {
            const g = gramsText(o.grams_left, o.spool_count, o.grams_min, o.grams_max);
            return (
              <li
                key={o.id}
                id={optId(o.id)}
                role="option"
                aria-selected={o.id === value}
                data-active={o.id === active || undefined}
                className="fp-opt"
                onMouseDown={(e) => e.preventDefault()}
                onMouseMove={() => active !== o.id && setActive(o.id)}
                onClick={() => pick(o.id)}
              >
                <FilamentSwatch colours={o.colours} kind={o.colour_kind} />
                <span className="fp-opt__main">
                  <span className="fp-name">{o.name}</span>
                  {o.vendor && <span className="fp-vendor">{o.vendor}</span>}
                </span>
                <span className="fp-tag">{o.material ?? "—"}</span>
                <span className={`fp-grams${g === NO_SPOOL ? " fp-grams--none" : ""}`}>{g ?? ""}</span>
                <span className="fp-tick" aria-hidden="true">
                  {o.id === value ? "✓" : ""}
                </span>
              </li>
            );
          })}
          {!shown.length && (
            <li className="fp-empty" role="presentation">
              No filament matches “{q}”
            </li>
          )}
        </ul>
      </Popover>
    </>
  );
}
