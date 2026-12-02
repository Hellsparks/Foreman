// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { CompatResult } from "../api/types/CompatResult";
import type { SendActions } from "../api/types/SendActions";
import type { Verdict } from "../api/types/Verdict";
import SendRow from "./SendRow";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

// Mirrors Verdict::actions() in crates/foreman-core/src/compat.rs (the server fills `actions`).
const ACTIONS: Record<Verdict, SendActions> = {
  ready: { print_now: true, needs_plate_confirm: false, queue: true },
  plate: { print_now: true, needs_plate_confirm: true, queue: true },
  busy: { print_now: false, needs_plate_confirm: false, queue: true },
  material: { print_now: false, needs_plate_confirm: false, queue: true },
  no_spool: { print_now: false, needs_plate_confirm: false, queue: true },
  offline: { print_now: false, needs_plate_confirm: false, queue: true },
  cloud_only: { print_now: false, needs_plate_confirm: false, queue: true },
  too_big: { print_now: false, needs_plate_confirm: false, queue: false },
  nozzle: { print_now: false, needs_plate_confirm: false, queue: false },
  unsupported: { print_now: false, needs_plate_confirm: false, queue: false },
};

const result = (verdict: Verdict, reason = "a long reason that must never be cut off"): CompatResult => ({
  printer_id: 1n,
  printer_name: "klepp-p1s-1",
  verdict,
  reason,
  quick_fix: null,
  filament: "unknown",
  actions: ACTIONS[verdict],
});

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
});

function render(r: CompatResult, plateConfirmed = false) {
  act(() =>
    root.render(<SendRow result={r} busy={false} plateConfirmed={plateConfirmed} onPrintNow={() => {}} onQueue={() => {}} />),
  );
  const buttons = [...host.querySelectorAll("button")];
  return {
    labels: buttons.map((b) => b.textContent),
    printNow: buttons.find((b) => b.textContent === "Print now"),
  };
}

describe("SendRow: actions come from the verdict only", () => {
  it.each(Object.keys(ACTIONS) as Verdict[])("%s", (v) => {
    const { labels } = render(result(v));
    const want = [ACTIONS[v].print_now && "Print now", ACTIONS[v].queue && "Queue"].filter(Boolean);
    expect(labels).toEqual(want);
  });

  it("never offers Print now on cloud mode or cloud-only printers", () => {
    expect(render(result("unsupported", "Not supported (cloud mode)")).labels).toEqual([]);
    expect(render(result("cloud_only", "Cloud only: watch, can't send")).labels).toEqual(["Queue"]);
  });

  it("plate: Print now waits for the plate confirmation", () => {
    expect(render(result("plate")).printNow?.disabled).toBe(true);
    expect(render(result("plate"), true).printNow?.disabled).toBe(false);
  });

  it("always shows the name and the full reason", () => {
    const reason = "Cloud only: watch, can't send";
    render(result("cloud_only", reason));
    expect(host.querySelector(".fw-send-name")?.textContent).toBe("klepp-p1s-1");
    expect(host.querySelector(".fw-send-reason")?.textContent).toBe(reason);
  });
});
