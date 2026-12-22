/**
 * Date and time fields. Use them instead of `<input type="date|time">`, whose calendar
 * and clock popups the browser draws itself, whatever the theme.
 *
 * DateField: a button with the date; opens a month in ui/Popover (weeks start on Monday).
 * Keys in the month: arrows move a day or a week, PageUp/PageDown a month, Home/End to the
 * week's ends, Enter or Space picks, Escape closes. Same "YYYY-MM-DD" (or "") value as the
 * native input.
 */
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import Popover from "./Popover";
import Select from "./Select";
import { monthGrid, parseValue, shift, shiftMonth, toValue, weekday, type Day } from "./dateLogic";

const today = (): Day => {
  const t = new Date();
  return { y: t.getFullYear(), m: t.getMonth(), d: t.getDate() };
};
const format = (d: Day, o: Intl.DateTimeFormatOptions) => new Date(d.y, d.m, d.d, 12).toLocaleDateString(undefined, o);

interface DateFieldProps {
  value: string;
  onChange: (value: string) => void;
  id?: string;
  /** Read before the date ("Due"). Needed: the button's text is only the date. */
  "aria-label": string;
  disabled?: boolean;
  placeholder?: string;
  className?: string;
}

export function DateField({ value, onChange, id, disabled, placeholder = "Pick a date", className, ...aria }: DateFieldProps) {
  const label = aria["aria-label"];
  const trigger = useRef<HTMLButtonElement>(null);
  const grid = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [cursor, setCursor] = useState<Day>(today);
  const picked = parseValue(value);
  const cur = toValue(cursor);
  const now = toValue(today());

  // The day under the cursor has the focus, so arrows work at once and a screen reader reads it.
  const byKeys = useRef(true);
  useEffect(() => {
    if (!open || !byKeys.current) return;
    const f = requestAnimationFrame(() => grid.current?.querySelector<HTMLElement>('[tabindex="0"]')?.focus({ preventScroll: true }));
    return () => cancelAnimationFrame(f);
  }, [open, cur]);

  const show = () => {
    byKeys.current = true;
    setCursor(picked ?? today());
    setOpen(true);
  };
  const done = (v: string) => {
    onChange(v);
    setOpen(false);
    trigger.current?.focus();
  };
  const move = (next: Day, keys = false) => {
    byKeys.current = keys;
    setCursor(next);
  };
  const onKey = (e: KeyboardEvent) => {
    const to: Record<string, () => Day> = {
      ArrowLeft: () => shift(cursor, -1),
      ArrowRight: () => shift(cursor, 1),
      ArrowUp: () => shift(cursor, -7),
      ArrowDown: () => shift(cursor, 7),
      PageUp: () => shiftMonth(cursor, -1),
      PageDown: () => shiftMonth(cursor, 1),
      Home: () => shift(cursor, -weekday(cursor)),
      End: () => shift(cursor, 6 - weekday(cursor)),
    };
    if (!to[e.key]) return;
    e.preventDefault();
    move(to[e.key](), true);
  };

  const weeks = monthGrid(cursor);
  return (
    <>
      <button
        ref={trigger}
        id={id}
        type="button"
        className={`ui-select ui-date${className ? ` ${className}` : ""}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={`${label}: ${picked ? format(picked, { dateStyle: "long" }) : "not set"}`}
        data-value={value}
        disabled={disabled}
        // preventDefault: inside a <label> the click would come back a second time.
        onClick={(e) => {
          e.preventDefault();
          if (open) setOpen(false);
          else show();
        }}
      >
        <span className={`ui-select__value${picked ? "" : " ui-select__value--empty"}`}>
          {picked ? format(picked, { day: "numeric", month: "short", year: "numeric" }) : placeholder}
        </span>
        <span className="ui-select__caret" aria-hidden="true">
          ▾
        </span>
      </button>
      <Popover anchorRef={trigger} open={open} onClose={() => setOpen(false)} label={label} align="start" autoFocus={false} className="ui-cal">
        <div className="ui-cal__head">
          <button type="button" className="ui-cal__nav" aria-label="Previous month" onClick={() => move(shiftMonth(cursor, -1))}>
            ‹
          </button>
          <span className="ui-cal__month" aria-live="polite">
            {format(cursor, { month: "long", year: "numeric" })}
          </span>
          <button type="button" className="ui-cal__nav" aria-label="Next month" onClick={() => move(shiftMonth(cursor, 1))}>
            ›
          </button>
        </div>
        <div ref={grid} role="grid" aria-label={format(cursor, { month: "long", year: "numeric" })} className="ui-cal__grid" onKeyDown={onKey}>
          <div role="row" className="ui-cal__row">
            {weeks[0].map((d) => (
              <span key={toValue(d)} role="columnheader" className="ui-cal__wd" aria-label={format(d, { weekday: "long" })}>
                {format(d, { weekday: "short" }).slice(0, 2)}
              </span>
            ))}
          </div>
          {weeks.map((w) => (
            <div key={toValue(w[0])} role="row" className="ui-cal__row">
              {w.map((d) => {
                const v = toValue(d);
                return (
                  <button
                    key={v}
                    type="button"
                    role="gridcell"
                    className="ui-cal__day"
                    tabIndex={v === cur ? 0 : -1}
                    aria-selected={v === value}
                    aria-current={v === now ? "date" : undefined}
                    aria-label={format(d, { dateStyle: "full" })}
                    data-out={d.m !== cursor.m || undefined}
                    onClick={() => done(v)}
                  >
                    {d.d}
                  </button>
                );
              })}
            </div>
          ))}
        </div>
        <div className="ui-cal__foot">
          <button type="button" className="ui-cal__link" onClick={() => done("")} disabled={!value}>
            Clear
          </button>
          <button type="button" className="ui-cal__link" onClick={() => done(now)}>
            Today
          </button>
        </div>
      </Popover>
    </>
  );
}

const two = (n: number) => String(n).padStart(2, "0");
const HOURS = Array.from({ length: 24 }, (_, h) => ({ value: two(h), label: two(h) }));

/** "HH:MM" (24 h) as two dropdowns, minutes in fives (plus the current one when it is between). */
export function TimeField({ value, onChange, "aria-label": label, disabled }: { value: string; onChange: (value: string) => void; "aria-label": string; disabled?: boolean }) {
  const [h = "00", m = "00"] = value.split(":");
  const minutes = [...new Set([...Array.from({ length: 12 }, (_, i) => two(i * 5)), m])].sort().map((x) => ({ value: x, label: x }));
  return (
    <span className="ui-time" role="group" aria-label={label}>
      <Select aria-label={`${label}, hour`} value={h} onChange={(x) => onChange(`${x}:${m}`)} options={HOURS} disabled={disabled} searchable={false} />
      <span aria-hidden="true">:</span>
      <Select aria-label={`${label}, minutes`} value={m} onChange={(x) => onChange(`${h}:${x}`)} options={minutes} disabled={disabled} searchable={false} />
    </span>
  );
}
