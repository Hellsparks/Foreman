/**
 * Colour picker. Use it instead of `<input type="color">`, whose window the browser or OS
 * draws itself, whatever the theme.
 *
 * ColourField: a swatch button that opens the picker in ui/Popover.
 * ColourPicker: the picker itself, for a place that is already a popover.
 *
 * `onChange` follows every move (a live preview); `onCommit` comes once, when a drag, a key
 * press, a preset or a typed code is done. Values are "#RRGGBB".
 * Keys on the square: arrows move by 1, with Shift by 10.
 */
import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import Popover from "./Popover";
import { clamp, hexToHsv, hsvToHex, normalHex, type Hsv } from "./colourLogic";

interface PickerProps {
  value: string;
  onChange: (hex: string) => void;
  onCommit?: (hex: string) => void;
  /** Colours offered in one tap. */
  presets?: string[];
  /** What the colour is for ("Accent"). */
  "aria-label": string;
}

const FALLBACK = "#808080";

export function ColourPicker({ value, onChange, onCommit, presets, "aria-label": label }: PickerProps) {
  const hex = normalHex(value) ?? FALLBACK;
  const [hsv, setHsv] = useState<Hsv>(() => hexToHsv(hex));
  const [typed, setTyped] = useState<string | null>(null);
  const now = useRef(hsv);

  const set = (next: Hsv) => {
    now.current = next;
    setHsv(next);
    setTyped(null);
  };
  // Changed from outside. Our own changes keep the hue, which grey and black don't have.
  useEffect(() => {
    if (hsvToHex(now.current) !== hex) set(hexToHsv(hex));
  }, [hex]);

  const moved = useRef(false);
  const move = (next: Hsv) => {
    moved.current = true;
    set(next);
    onChange(hsvToHex(next));
  };
  /** Only after a move: a pointer that was merely let go here changes nothing. */
  const commit = () => {
    if (!moved.current) return;
    moved.current = false;
    onCommit?.(hsvToHex(now.current));
  };

  const at = (e: PointerEvent<HTMLDivElement>) => {
    const r = e.currentTarget.getBoundingClientRect();
    move({
      ...now.current,
      s: clamp(((e.clientX - r.left) / (r.width || 1)) * 100, 0, 100),
      v: 100 - clamp(((e.clientY - r.top) / (r.height || 1)) * 100, 0, 100),
    });
  };
  const onKey = (e: KeyboardEvent) => {
    const d = e.shiftKey ? 10 : 1;
    const by = { ArrowLeft: [-d, 0], ArrowRight: [d, 0], ArrowUp: [0, d], ArrowDown: [0, -d] }[e.key];
    if (!by) return;
    e.preventDefault();
    const c = now.current;
    move({ ...c, s: clamp(c.s + by[0], 0, 100), v: clamp(c.v + by[1], 0, 100) });
  };
  const pick = (h: string) => {
    onChange(h);
    set(hexToHsv(h));
    onCommit?.(h);
  };
  // Six digits count at once: closing the picker never loses a code that was typed out.
  const type = (text: string) => {
    const h = text.trim().replace(/^#/, "").length === 6 ? normalHex(text) : null;
    if (h) pick(h);
    setTyped(text);
  };
  /** Leaving the field: a short code ("f80") counts now, anything else goes back. */
  const typedDone = () => {
    const h = typed === null ? null : normalHex(typed);
    setTyped(null);
    if (h && h !== hsvToHex(now.current)) pick(h);
  };

  const shown = hsvToHex(hsv);
  return (
    <div className="ui-colour" role="group" aria-label={label}>
      <div
        className="ui-colour__area"
        style={{ backgroundColor: `hsl(${hsv.h} 100% 50%)` }}
        role="slider"
        tabIndex={0}
        aria-label={`${label}, shade`}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(hsv.s)}
        aria-valuetext={`saturation ${Math.round(hsv.s)} %, brightness ${Math.round(hsv.v)} %`}
        onPointerDown={(e) => {
          if (e.button !== 0) return;
          e.currentTarget.setPointerCapture?.(e.pointerId);
          at(e);
        }}
        onPointerMove={(e) => e.currentTarget.hasPointerCapture?.(e.pointerId) && at(e)}
        onPointerUp={commit}
        onPointerCancel={commit}
        onKeyDown={onKey}
        onKeyUp={(e) => e.key.startsWith("Arrow") && commit()}
      >
        <span className="ui-colour__dot" style={{ left: `${hsv.s}%`, top: `${100 - hsv.v}%`, background: shown }} />
      </div>
      <input
        type="range"
        className="ui-colour__hue"
        min={0}
        max={359}
        value={Math.round(hsv.h) % 360}
        aria-label={`${label}, hue`}
        onChange={(e) => move({ ...now.current, h: Number(e.target.value) })}
        onPointerUp={commit}
        onKeyUp={commit}
      />
      <div className="ui-colour__row">
        <span className="ui-colour__now" style={{ background: shown }} aria-hidden="true" />
        <input
          className="ui-input ui-colour__hex"
          aria-label={`${label}, colour code`}
          spellCheck={false}
          autoComplete="off"
          maxLength={7}
          value={typed ?? shown}
          onChange={(e) => type(e.target.value)}
          onBlur={typedDone}
          onKeyDown={(e) => {
            if (e.key !== "Enter") return;
            e.preventDefault();
            typedDone();
          }}
        />
      </div>
      {presets && presets.length > 0 && (
        <div className="ui-colour__presets">
          {presets.map((p) => (
            <button
              key={p}
              type="button"
              className="ui-colour__preset"
              style={{ background: p }}
              aria-label={p}
              aria-pressed={p === shown}
              onClick={() => pick(p)}
            />
          ))}
        </div>
      )}
    </div>
  );
}

export default function ColourField({ id, className, disabled, ...picker }: PickerProps & { id?: string; className?: string; disabled?: boolean }) {
  const trigger = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const label = picker["aria-label"];
  const hex = normalHex(picker.value) ?? FALLBACK;
  return (
    <>
      <button
        ref={trigger}
        id={id}
        type="button"
        className={`ui-colour-btn${className ? ` ${className}` : ""}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={`${label}: ${hex}`}
        disabled={disabled}
        // preventDefault: inside a <label> the click would come back a second time.
        onClick={(e) => {
          e.preventDefault();
          setOpen((o) => !o);
        }}
      >
        <span className="ui-colour-btn__fill" style={{ background: hex }} />
      </button>
      <Popover anchorRef={trigger} open={open} onClose={() => setOpen(false)} label={label} align="start">
        <ColourPicker {...picker} />
      </Popover>
    </>
  );
}
