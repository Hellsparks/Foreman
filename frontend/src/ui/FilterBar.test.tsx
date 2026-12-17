// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const media = vi.hoisted(() => ({ phone: false }));
vi.mock("../hooks/useMediaQuery", () => ({ usePhone: () => media.phone }));

import FilterBar, { activeFilterCount, type FilterDef } from "./FilterBar";
import EmptyState from "./EmptyState";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  media.phone = false;
});

/** A history-like bar: outcome chips, a printer select, a material field. */
function Harness() {
  const [q, setQ] = useState("");
  const [outcome, setOutcome] = useState("all");
  const [printer, setPrinter] = useState("");
  const [material, setMaterial] = useState("");
  const [low, setLow] = useState(false);
  const filters: FilterDef[] = [
    { kind: "chips", key: "outcome", label: "Outcome", options: [["all", "All"], ["good", "Good"], ["failed", "Failed"]], value: outcome, onChange: setOutcome },
    { kind: "select", key: "printer", label: "Printer", options: [["", "All printers"], ["1", "HellV0"]], value: printer, onChange: setPrinter },
    { kind: "field", key: "material", label: "Material", value: material, onChange: setMaterial },
    { kind: "toggle", key: "low", label: "Low", pressed: low, onChange: setLow },
  ];
  return (
    <FilterBar
      search={{ value: q, onChange: setQ, label: "Search history" }}
      filters={filters}
      count={`${outcome}/${printer || "any"}`}
      onClear={() => {
        setQ("");
        setOutcome("all");
        setPrinter("");
        setMaterial("");
        setLow(false);
      }}
    />
  );
}

const render = () =>
  act(() =>
    root.render(
      <MemoryRouter>
        <Harness />
      </MemoryRouter>,
    ),
  );
const button = (name: string) =>
  [...document.querySelectorAll("button")].find((b) => b.textContent?.trim() === name) as HTMLButtonElement | undefined;
const click = (el: Element | undefined | null) => act(() => (el as HTMLElement).click());
/** Pick an option of a ui/Select: open its list, click the option with that label. */
const setSelect = (el: HTMLButtonElement, optionLabel: string) => {
  click(el);
  const opt = [...document.querySelectorAll('[role="option"]')].find((o) => o.textContent?.includes(optionLabel));
  click(opt);
};

describe("activeFilterCount", () => {
  it("counts only filters away from their default", () => {
    const noop = () => {};
    const f = (over: Partial<Record<string, unknown>>): FilterDef[] => [
      { kind: "chips", key: "a", label: "A", options: [["all", "All"], ["x", "X"]], value: "all", onChange: noop, ...over },
    ] as FilterDef[];
    expect(activeFilterCount(f({}))).toBe(0);
    expect(activeFilterCount(f({ value: "x" }))).toBe(1);
    expect(activeFilterCount(f({ value: "x", defaultValue: "x" }))).toBe(0);
    expect(
      activeFilterCount([
        { kind: "toggle", key: "t", label: "T", pressed: true, onChange: noop },
        { kind: "select", key: "s", label: "S", options: [["", "Any"]], value: "", onChange: noop },
        { kind: "field", key: "f", label: "F", value: "  ", onChange: noop },
        { kind: "field", key: "g", label: "G", value: "PLA", onChange: noop },
      ]),
    ).toBe(2);
  });
});

describe("FilterBar on desktop", () => {
  it("renders search, chips, select and field inline, no Filter button", () => {
    render();
    expect(document.querySelector('input[type="search"][aria-label="Search history"]')).not.toBeNull();
    expect(document.querySelector('[role="group"][aria-label="Outcome"]')).not.toBeNull();
    expect(document.querySelector('button.ui-select[aria-label="Printer"]')).not.toBeNull();
    expect(button("Filter")).toBeUndefined();
    expect(document.querySelector(".phone-sheet")).toBeNull();
  });

  it("chips are one-of, and Clear filters appears only while something is active", () => {
    render();
    expect(button("Clear filters")).toBeUndefined();
    click(button("Failed"));
    expect(button("Failed")?.getAttribute("aria-pressed")).toBe("true");
    expect(button("All")?.getAttribute("aria-pressed")).toBe("false");
    expect(document.querySelector(".ui-fbar__count")?.textContent).toBe("failed/any");
    click(button("Clear filters"));
    expect(button("All")?.getAttribute("aria-pressed")).toBe("true");
    expect(button("Clear filters")).toBeUndefined();
  });
});

describe("FilterBar on phone", () => {
  it("collapses filters behind a Filter button that opens a sheet", () => {
    media.phone = true;
    render();
    // Search goes to the header (no slot in this test), not inline.
    expect(document.querySelector(".ui-fbar__search")).toBeNull();
    const sheet = document.querySelector<HTMLElement>('.phone-sheet[aria-label="Filter"]');
    expect(sheet?.dataset.open).toBe("false");
    const filter = document.querySelector<HTMLButtonElement>(".ui-filter-chip");
    expect(filter?.getAttribute("aria-expanded")).toBe("false");
    click(filter);
    expect(sheet?.dataset.open).toBe("true");
    expect(sheet?.querySelector('[role="group"][aria-label="Outcome"]')).not.toBeNull();
    expect(sheet?.querySelector('button.ui-select[aria-label="Printer"]')).not.toBeNull();
  });

  it("shows a badge with the number of active filters", () => {
    media.phone = true;
    render();
    const badge = () => document.querySelector(".ui-filter-chip .ui-filter-badge");
    expect(badge()).toBeNull();
    click(document.querySelector(".ui-filter-chip"));
    click(button("Good"));
    expect(badge()?.textContent).toBe("1");
    setSelect(document.querySelector('button.ui-select[aria-label="Printer"]') as HTMLButtonElement, "HellV0");
    click(button("Low"));
    expect(badge()?.textContent).toBe("3");
    expect(document.querySelector(".ui-filter-chip")?.getAttribute("data-active")).toBe("true");
    click(button("Clear filters"));
    expect(badge()).toBeNull();
  });
});

describe("EmptyState", () => {
  it("is one line with an optional action", () => {
    const onClick = vi.fn();
    act(() =>
      root.render(
        <MemoryRouter>
          <EmptyState action={{ label: "Add task", onClick }}>No service tasks yet.</EmptyState>
          <EmptyState action={{ label: "New project", to: "/projects/new" }}>No active projects.</EmptyState>
          <EmptyState tone="ok">Nothing due.</EmptyState>
        </MemoryRouter>,
      ),
    );
    const empties = document.querySelectorAll(".ui-empty");
    expect(empties).toHaveLength(3);
    expect(empties[0].querySelector(".ui-empty__text")?.textContent).toBe("No service tasks yet.");
    click(button("Add task"));
    expect(onClick).toHaveBeenCalledOnce();
    expect(empties[1].querySelector("a")?.getAttribute("href")).toBe("/projects/new");
    expect(empties[2].classList.contains("ui-empty--ok")).toBe(true);
    expect(empties[2].querySelector(".ui-empty__action")).toBeNull();
  });
});
