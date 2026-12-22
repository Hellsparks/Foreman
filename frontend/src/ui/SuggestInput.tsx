/**
 * A text field with suggestions: type anything, or pick from the list. Use it instead of
 * `<input list>` + `<datalist>`, whose list the browser draws itself, whatever the theme.
 *
 * Keys: ↓ opens the list and moves, ↑ moves, Enter picks the marked row (or does the
 * form's own thing when none is marked), Escape closes the list.
 */
import { useEffect, useId, useMemo, useRef, useState, type InputHTMLAttributes, type KeyboardEvent } from "react";
import Popover from "./Popover";

interface Props extends Omit<InputHTMLAttributes<HTMLInputElement>, "value" | "onChange" | "list" | "type"> {
  value: string;
  onChange: (value: string) => void;
  suggestions: string[];
}

/** What to offer for what's typed: everything while empty or on an exact match, else what contains it. */
export function suggestionsFor(all: string[], typed: string): string[] {
  const uniq = [...new Set(all.filter(Boolean))];
  const n = typed.trim().toLowerCase();
  if (!n || uniq.some((s) => s.toLowerCase() === n)) return uniq;
  return uniq.filter((s) => s.toLowerCase().includes(n));
}

export default function SuggestInput({ value, onChange, suggestions, onKeyDown, onClick, ...rest }: Props) {
  const uid = useId();
  const listId = `${uid}-list`;
  const input = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(-1);
  const shown = useMemo(() => suggestionsFor(suggestions, value), [suggestions, value]);
  const isOpen = open && shown.length > 0;

  useEffect(() => {
    if (isOpen && active >= 0) document.getElementById(`${uid}-${active}`)?.scrollIntoView?.({ block: "nearest" });
  }, [isOpen, active, uid]);

  const show = () => {
    setActive(-1);
    setOpen(true);
  };
  const pick = (s: string) => {
    onChange(s);
    setOpen(false);
    input.current?.focus();
  };
  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!isOpen) show();
      else {
        const step = e.key === "ArrowDown" ? 1 : -1;
        setActive((a) => Math.max(0, Math.min(shown.length - 1, a + step)));
      }
      return;
    }
    if (e.key === "Enter" && isOpen && active >= 0) {
      e.preventDefault();
      pick(shown[active]);
      return;
    }
    if (e.key === "Tab") setOpen(false);
    onKeyDown?.(e);
  };

  return (
    <>
      <input
        {...rest}
        ref={input}
        type="text"
        role="combobox"
        aria-expanded={isOpen}
        aria-controls={isOpen ? listId : undefined}
        aria-autocomplete="list"
        aria-activedescendant={isOpen && active >= 0 ? `${uid}-${active}` : undefined}
        autoComplete="off"
        value={value}
        onChange={(e) => {
          onChange(e.target.value);
          show();
        }}
        onClick={(e) => {
          show();
          onClick?.(e);
        }}
        onKeyDown={onKey}
      />
      <Popover
        anchorRef={input}
        open={isOpen}
        onClose={() => setOpen(false)}
        role="presentation"
        align="start"
        matchWidth
        autoFocus={false}
        className="ui-select__pop"
      >
        <ul id={listId} role="listbox" aria-label="Suggestions" className="ui-select__list">
          {shown.map((s, i) => (
            <li
              key={s}
              id={`${uid}-${i}`}
              role="option"
              aria-selected={s === value}
              data-active={i === active || undefined}
              className="ui-select__opt"
              onMouseDown={(e) => e.preventDefault()}
              onMouseMove={() => active !== i && setActive(i)}
              // Inside a <label>, a click would also be sent to the input and reopen the list.
              onClick={(e) => {
                e.preventDefault();
                pick(s);
              }}
            >
              <span className="ui-select__label">{s}</span>
            </li>
          ))}
        </ul>
      </Popover>
    </>
  );
}
