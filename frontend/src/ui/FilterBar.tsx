/**
 * One filter bar for every list (plan 09 phase B): search + chip groups +
 * toggles + selects + small fields, one API.
 *
 * Desktop: everything inline in one wrapping row, then the result count.
 * Phone (doc 06 §4): the search moves into the header (search icon), the rest
 * goes behind one "Filter" button with an active-count badge that opens a
 * bottom sheet.
 */
import type { ReactNode } from "react";
import { createPortal } from "react-dom";
import { usePhone } from "../hooks/useMediaQuery";
import FilterSheet from "./FilterSheet";
import { DateField } from "./DateField";
import Select from "./Select";
import SuggestInput from "./SuggestInput";
import { HeaderActions, HeaderSearch, PagePrimarySlot, usePageSearchSlot } from "./PhoneHeader";

export type FilterDef =
  /** One-of chips ("All · Good · Failed"). Active when value ≠ defaultValue. */
  | { kind: "chips"; key: string; label: string; options: [string, ReactNode][]; value: string; onChange: (v: string) => void; defaultValue?: string }
  /** One on/off chip ("Low · under 100 g"). Active when pressed. */
  | { kind: "toggle"; key: string; label: ReactNode; pressed: boolean; onChange: (v: boolean) => void }
  /** A select ("All printers"). Active when value ≠ defaultValue. */
  | { kind: "select"; key: string; label: string; options: [string, string][]; value: string; onChange: (v: string) => void; defaultValue?: string }
  /** A small labelled input (material, spool #, date). Active when not empty. */
  | {
      kind: "field";
      key: string;
      label: string;
      value: string;
      onChange: (v: string) => void;
      type?: "text" | "date";
      placeholder?: string;
      size?: number;
      /** What to offer while typing. */
      suggestions?: string[];
    };

export interface FilterSearch {
  value: string;
  onChange: (v: string) => void;
  /** Accessible name ("Search spools"). */
  label: string;
  placeholder?: string;
}

interface Props {
  search?: FilterSearch;
  filters: FilterDef[];
  /** Resets everything; shown as "Clear filters" while anything is active. */
  onClear?: () => void;
  /** Result count line ("12 shown"). */
  count?: ReactNode;
  /** Accessible name of the bar. */
  label?: string;
  /** A page control that belongs with the filters (desktop: end of the row; phone: in the sheet). */
  extra?: ReactNode;
  className?: string;
}

/** How many filters differ from their default (search not counted). */
export function activeFilterCount(filters: FilterDef[]): number {
  return filters.filter((f) => {
    switch (f.kind) {
      case "chips":
        return f.value !== (f.defaultValue ?? f.options[0]?.[0]);
      case "toggle":
        return f.pressed;
      case "select":
        return f.value !== (f.defaultValue ?? "");
      case "field":
        return f.value.trim() !== "";
    }
  }).length;
}

function Control({ f }: { f: FilterDef }) {
  switch (f.kind) {
    case "chips":
      return (
        <div role="group" aria-label={f.label} className="ui-fbar__chips">
          {f.options.map(([v, label]) => (
            <button key={v} type="button" className="ui-fbar__chip" aria-pressed={f.value === v} onClick={() => f.onChange(v)}>
              {label}
            </button>
          ))}
        </div>
      );
    case "toggle":
      return (
        <button type="button" className="ui-fbar__chip ui-fbar__toggle" aria-pressed={f.pressed} onClick={() => f.onChange(!f.pressed)}>
          {f.label}
        </button>
      );
    case "select":
      return (
        <Select
          className="ui-fbar__select"
          aria-label={f.label}
          value={f.value}
          onChange={f.onChange}
          options={f.options.map(([value, label]) => ({ value, label }))}
        />
      );
    case "field": {
      if (f.type === "date") {
        return (
          <div className="ui-fbar__field">
            <span className="ui-fbar__field-k">{f.label}</span>
            <DateField aria-label={f.label} value={f.value} onChange={f.onChange} placeholder={f.placeholder ?? "Any day"} />
          </div>
        );
      }
      return (
        <label className="ui-fbar__field">
          <span className="ui-fbar__field-k">{f.label}</span>
          {f.suggestions ? (
            <SuggestInput value={f.value} placeholder={f.placeholder} size={f.size} suggestions={f.suggestions} onChange={f.onChange} />
          ) : (
            <input type="text" value={f.value} placeholder={f.placeholder} size={f.size} onChange={(e) => f.onChange(e.target.value)} />
          )}
        </label>
      );
    }
  }
}

export default function FilterBar({ search, filters, onClear, count, label = "Filters", extra, className }: Props) {
  const phone = usePhone();
  const searchSlot = usePageSearchSlot();
  const active = activeFilterCount(filters);
  const anything = active > 0 || (search?.value ?? "") !== "";
  const clear = onClear && anything && (
    <button type="button" className="ui-fbar__clear" onClick={onClear}>
      Clear filters
    </button>
  );

  if (phone) {
    return (
      <div className={`ui-fbar ui-fbar--phone${className ? ` ${className}` : ""}`} role="search" aria-label={label}>
        {search &&
          (searchSlot ? (
            createPortal(<HeaderSearch value={search.value} onChange={search.onChange} label={search.label} />, searchSlot)
          ) : (
            <HeaderActions>
              <HeaderSearch value={search.value} onChange={search.onChange} label={search.label} />
            </HeaderActions>
          ))}
        {filters.length > 0 || extra ? (
          <FilterSheet active={active} extra={count != null ? <span className="ui-fbar__count">{count}</span> : undefined}>
            {filters.map((f) => (
              <div key={f.key} className="ui-fbar__group">
                {/* A field carries its own label. */}
                {f.kind !== "field" && <span className="ui-fbar__group-k">{f.kind === "toggle" ? "Show" : f.label}</span>}
                <Control f={f} />
              </div>
            ))}
            {extra}
            {clear}
          </FilterSheet>
        ) : (
          count != null && <span className="ui-fbar__count">{count}</span>
        )}
        <PagePrimarySlot />
      </div>
    );
  }

  return (
    <div className={`ui-fbar${className ? ` ${className}` : ""}`} role="search" aria-label={label}>
      <div className="ui-fbar__row">
        {search && (
          <input
            type="search"
            className="ui-fbar__search"
            aria-label={search.label}
            placeholder={search.placeholder ?? search.label}
            value={search.value}
            onChange={(e) => search.onChange(e.target.value)}
          />
        )}
        {filters.map((f) => (
          <Control key={f.key} f={f} />
        ))}
        {clear}
        {extra}
        <PagePrimarySlot />
      </div>
      {count != null && <div className="ui-fbar__count">{count}</div>}
    </div>
  );
}
