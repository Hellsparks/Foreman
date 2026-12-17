/**
 * Themed dropdown. Use it for every single choice from a list instead of a native
 * `<select>`: the browser draws a native select's open list itself (white on Linux and
 * Windows, whatever the theme), and WebKitGTK can't restyle it.
 *
 * - Closed: a button showing the chosen label and a caret (`.ui-select`).
 * - Open: a listbox in ui/Popover (portalled, so no parent overflow clips it), at least as
 *   wide as the button. Over 12 options it gets a search field, like FilamentPicker.
 * - Keys, closed: ↓/↑/Alt+↓ open it; typing a letter jumps to the next match without opening.
 *   Open: ↑/↓/Home/End/PageUp/PageDown move, Enter/Space pick, typing jumps (or searches),
 *   Escape closes (focus back on the button), Tab closes and moves on.
 * - A `<label htmlFor={id}>` works: clicking the label opens the list.
 */
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import Popover from "./Popover";

export interface SelectOption<T extends string | number = string> {
  value: T;
  label: ReactNode;
  /** Plain text for search and type-ahead when `label` isn't a string. */
  text?: string;
  disabled?: boolean;
}

interface SelectProps<T extends string | number> {
  value: T | null | undefined;
  onChange: (value: T) => void;
  options: SelectOption<T>[];
  /** Id on the button, for `<label htmlFor>`. */
  id?: string;
  /** Accessible name when there's no visible label. */
  "aria-label"?: string;
  "aria-labelledby"?: string;
  "aria-describedby"?: string;
  "aria-invalid"?: boolean;
  "data-testid"?: string;
  disabled?: boolean;
  required?: boolean;
  placeholder?: string;
  title?: string;
  /** Layout hooks of the place it sits in (width, flex); the look comes from `.ui-select`. */
  className?: string;
  /** `sm` = the dense list/table height. */
  size?: "md" | "sm";
  /** Fill the width of its container, like a text field in a form. */
  block?: boolean;
  /** Force the search field on or off (default: on above 12 options). */
  searchable?: boolean;
}

const textOf = <T extends string | number>(o: SelectOption<T>): string =>
  o.text ?? (typeof o.label === "string" || typeof o.label === "number" ? String(o.label) : String(o.value));

export default function Select<T extends string | number>({
  value,
  onChange,
  options,
  id,
  disabled,
  placeholder = "Choose…",
  title,
  className,
  size = "md",
  block,
  searchable,
  ...aria
}: SelectProps<T>) {
  const uid = useId();
  const listId = `${uid}-list`;
  const optId = (i: number) => `${uid}-opt-${i}`;
  const trigger = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [q, setQ] = useState("");
  const [active, setActive] = useState(-1);
  const [minW, setMinW] = useState<number | undefined>(undefined);
  const typed = useRef({ text: "", at: 0 });

  const withSearch = searchable ?? options.length > 12;
  const selIdx = options.findIndex((o) => o.value === value);
  const selected = selIdx >= 0 ? options[selIdx] : null;
  const shown = useMemo(() => {
    const n = q.trim().toLowerCase();
    return options.map((o, i) => ({ o, i })).filter(({ o }) => !n || textOf(o).toLowerCase().includes(n));
  }, [options, q]);

  const enabled = (i: number) => i >= 0 && i < options.length && !options[i].disabled;

  useEffect(() => {
    if (!open) return;
    const f = requestAnimationFrame(() => (withSearch ? search.current : list.current)?.focus({ preventScroll: true }));
    return () => cancelAnimationFrame(f);
  }, [open, withSearch]);

  useEffect(() => {
    if (!open || active < 0) return;
    document.getElementById(optId(active))?.scrollIntoView?.({ block: "nearest" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, active]);

  // Keep the active row on something shown.
  useEffect(() => {
    if (!open) return;
    if (!shown.some(({ i }) => i === active)) setActive(shown.find(({ i }) => enabled(i))?.i ?? -1);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, shown]);

  const openList = () => {
    if (disabled) return;
    setMinW(trigger.current?.getBoundingClientRect().width);
    setQ("");
    setActive(enabled(selIdx) ? selIdx : options.findIndex((o) => !o.disabled));
    setOpen(true);
  };
  const close = (refocus = true) => {
    setOpen(false);
    setQ("");
    if (refocus) trigger.current?.focus();
  };
  const pick = (i: number) => {
    if (!enabled(i)) return;
    if (options[i].value !== value) onChange(options[i].value);
    close();
  };

  /** Type-ahead: the next enabled option (after `from`) starting with what was typed in the last 700 ms. */
  const typeAhead = (key: string, from: number): number => {
    const now = Date.now();
    typed.current = { text: now - typed.current.at < 700 ? typed.current.text + key.toLowerCase() : key.toLowerCase(), at: now };
    const t = typed.current.text;
    const start = t.length > 1 ? from : from + 1;
    for (let k = 0; k < options.length; k++) {
      const i = (Math.max(0, start) + k) % options.length;
      if (enabled(i) && textOf(options[i]).toLowerCase().startsWith(t)) return i;
    }
    return -1;
  };

  const onTriggerKey = (e: KeyboardEvent<HTMLButtonElement>) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      openList();
    } else if (e.key.length === 1 && e.key !== " " && !e.ctrlKey && !e.metaKey && !e.altKey) {
      // Like a native select: typing changes the value without opening.
      const i = typeAhead(e.key, selIdx);
      if (i >= 0 && options[i].value !== value) onChange(options[i].value);
    }
  };

  const onListKey = (e: KeyboardEvent<HTMLElement>) => {
    const order = shown.map(({ i }) => i).filter(enabled);
    const pos = order.indexOf(active);
    const go = (n: number) => {
      e.preventDefault();
      if (order.length) setActive(order[Math.max(0, Math.min(order.length - 1, n))]);
    };
    if (e.key === "ArrowDown") go(pos + 1);
    else if (e.key === "ArrowUp") go(pos - 1);
    else if (e.key === "PageDown") go(pos + 8);
    else if (e.key === "PageUp") go(pos - 8);
    else if (e.key === "Home" && !q) go(0);
    else if (e.key === "End" && !q) go(order.length - 1);
    else if (e.key === "Enter" || (e.key === " " && !withSearch)) {
      e.preventDefault();
      pick(active);
    } else if (e.key === "Tab") {
      close();
    } else if (!withSearch && e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      const i = typeAhead(e.key, active);
      if (i >= 0) setActive(i);
    }
    // Escape: Popover closes and puts focus back on the button.
  };

  const cls = ["ui-select", size === "sm" ? "ui-select--sm" : "", block ? "ui-select--block" : "", className ?? ""].filter(Boolean).join(" ");

  return (
    <>
      <button
        ref={trigger}
        id={id}
        type="button"
        className={cls}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-label={aria["aria-label"]}
        aria-labelledby={aria["aria-labelledby"]}
        aria-describedby={aria["aria-describedby"]}
        aria-invalid={aria["aria-invalid"] || undefined}
        aria-required={aria.required || undefined}
        data-testid={aria["data-testid"]}
        data-value={value ?? ""}
        title={title}
        disabled={disabled}
        onClick={() => (open ? close() : openList())}
        onKeyDown={onTriggerKey}
      >
        <span className={`ui-select__value${selected ? "" : " ui-select__value--empty"}`}>
          {selected ? selected.label : placeholder}
        </span>
        <span className="ui-select__caret" aria-hidden="true">
          ▾
        </span>
      </button>
      <Popover
        anchorRef={trigger}
        open={open}
        onClose={() => close(false)}
        role="presentation"
        align="start"
        autoFocus={false}
        className="ui-select__pop"
      >
        {withSearch && (
          <div className="ui-select__search">
            <input
              ref={search}
              className="ui-input"
              type="text"
              role="combobox"
              aria-expanded="true"
              aria-controls={listId}
              aria-autocomplete="list"
              aria-activedescendant={active >= 0 ? optId(active) : undefined}
              aria-label="Search the list"
              placeholder="Search…"
              autoComplete="off"
              spellCheck={false}
              value={q}
              onChange={(e) => setQ(e.target.value)}
              onKeyDown={onListKey}
            />
          </div>
        )}
        <ul
          ref={list}
          id={listId}
          role="listbox"
          tabIndex={withSearch ? undefined : -1}
          aria-label={aria["aria-label"]}
          aria-labelledby={aria["aria-labelledby"]}
          aria-activedescendant={!withSearch && active >= 0 ? optId(active) : undefined}
          className="ui-select__list"
          style={{ minWidth: minW }}
          onKeyDown={withSearch ? undefined : onListKey}
        >
          {shown.map(({ o, i }) => (
            <li
              key={String(o.value)}
              id={optId(i)}
              role="option"
              aria-selected={i === selIdx}
              aria-disabled={o.disabled || undefined}
              data-active={i === active || undefined}
              className="ui-select__opt"
              onMouseDown={(e) => e.preventDefault()}
              onMouseMove={() => !o.disabled && active !== i && setActive(i)}
              onClick={() => pick(i)}
            >
              <span className="ui-select__label">{o.label}</span>
              <span className="ui-select__tick" aria-hidden="true">
                {i === selIdx ? "✓" : ""}
              </span>
            </li>
          ))}
          {!shown.length && (
            <li className="ui-select__empty" role="presentation">
              Nothing matches “{q}”
            </li>
          )}
        </ul>
      </Popover>
    </>
  );
}
