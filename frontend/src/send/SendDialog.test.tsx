// @vitest-environment jsdom
/**
 * The one Send flow against a fake server: the real API modules run and `fetch` is
 * stubbed per endpoint, so these tests also pin which endpoints Send calls.
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter, Outlet, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CompatResult } from "../api/types/CompatResult";
import type { LibraryEntry } from "../api/types/LibraryEntry";
import type { SendFile } from "../api/types/SendFile";
import type { Verdict } from "../api/types/Verdict";
import { result, VERDICTS } from "./fixtures";

const mq = vi.hoisted(() => ({ phone: false }));
vi.mock("../hooks/useMediaQuery", () => ({
  usePhone: () => mq.phone,
  useMediaQuery: () => false,
  OVERLAY_INSPECTOR_QUERY: "(max-width: 1199px)",
  PHONE_QUERY: "(max-width: 759px)",
}));
vi.mock("../hooks/useEventStream", () => ({ useEventStream: () => ({ connectionState: "connected", lastHeartbeat: null }) }));

import SendProvider, { useSend } from "./SendProvider";
import StartRedirect from "./StartRedirect";
import TopBar from "../shell/TopBar";
import PhoneNav from "../shell/PhoneNav";
import Library from "../pages/Library";
import ProjectDetail from "../projects/ProjectDetail";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
// jsdom has no scrollIntoView; the FilamentPicker keeps its active row in view with it.
Element.prototype.scrollIntoView ??= () => {};

// ── fake server ──────────────────────────────────────────────────────────────

const entry = (id: number, name: string): LibraryEntry => ({
  id,
  path: name,
  name,
  kind: "file",
  size: 1000,
  hash: null,
  added_at: "2026-12-01T10:00:00Z",
  starred: false,
  deleted_at: null,
  format: "gcode",
  thumb_url: null,
  print_time_secs: 3900,
  tools: [{ index: 0, material: "PLA", colour: "#D32F2F", grams: 12, mm: null, preset: null, spool_id: null }],
  slot_kind: "tool",
  slots: [],
});

let server: {
  checks: CompatResult[][];
  files: SendFile[];
  candidates: unknown[];
  meta?: unknown;
  loaded?: unknown[];
};
let calls: { method: string; url: string; body?: unknown }[];

function fakeFetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  const url = String(input);
  const method = init?.method ?? "GET";
  const body = init?.body ? JSON.parse(String(init.body)) : undefined;
  calls.push({ method, url, body });
  const json = (v: unknown, status = 200) =>
    Promise.resolve(new Response(JSON.stringify(v), { status, headers: { "Content-Type": "application/json" } }));
  const path = url.split("?")[0];
  if (method === "GET" && path === "/api/send/files") return json(server.files);
  const det = /^\/api\/library\/files\/(\d+)$/.exec(path);
  if (method === "GET" && det) return json({ entry: entry(Number(det[1]), `file-${det[1]}.gcode`), meta: server.meta ?? null });
  if (method === "GET" && path === "/api/spools/loaded") return json(server.loaded ?? []);
  if (method === "GET" && /^\/api\/send\/check\/\d+$/.test(path)) {
    // Each check answers the next prepared list (the last one repeats).
    return json(server.checks.length > 1 ? server.checks.shift() : server.checks[0]);
  }
  if (method === "GET" && /^\/api\/printers\/\d+\/spools\/candidates$/.test(path)) return json(server.candidates);
  if (method === "POST" && /^\/api\/printers\/\d+\/spools\/load$/.test(path)) return json({ slot: {}, warnings: [], overridden: false, unloaded_from: [] });
  if (method === "POST" && path === "/api/send") {
    return json({ ok: true, message: "ok", dry_run: false, file: "f", printer_id: body.printer_id ?? null, queue: null });
  }
  // Library page / project page / top bar reads.
  if (method === "GET" && path === "/api/library") return json({ path: "", entries: [entry(7, "bracket.gcode")] });
  if (method === "GET" && path === "/api/locations") return json({ printers: [] });
  if (method === "GET" && path === "/api/transfers") return json({ transfers: [] });
  if (method === "GET" && path === "/api/projects/3") return json(PROJECT);
  if (method === "GET") return json([]);
  return json({ error: `unexpected ${method} ${url}` }, 500);
}

const PROJECT = {
  id: 3,
  name: "Shelf",
  template_id: null,
  template_name: null,
  sets: 1,
  due_date: null,
  status: "active",
  created_at: "2026-12-01T10:00:00Z",
  closed_at: null,
  plates: [
    {
      id: 31,
      name: "Bracket",
      file: { file_id: 7, file_name: "bracket.gcode", thumb_url: null, print_time_secs: 600, slot_kind: "tool", slots: [], missing: false },
      tools: [],
      counts: { copies: 2, printed: 0, printing: 0, queued: 0, remaining: 2 },
      min_copies: 1,
      grams: [],
      live: [],
    },
  ],
  slots: [],
  totals: { prints: 2, printed: 0, printing: 0, queued: 0, remaining: 2, secs_used: 0, grams_used: 0, cost_used: null },
  events: [],
  currency: null,
};

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  calls = [];
  server = { checks: [[]], files: [], candidates: [] };
  vi.stubGlobal("fetch", vi.fn(fakeFetch));
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  document.getElementById("fw-overlay-root")?.remove();
  vi.unstubAllGlobals();
  mq.phone = false;
});

const flush = async () => {
  for (let i = 0; i < 5; i++) await act(async () => await new Promise((r) => setTimeout(r, 0)));
};

let where = "";
function Where() {
  where = useLocation().pathname;
  return null;
}

/** Opens Send the way the Library and Project doors do: with a file id. */
function OpenWith({ fileId }: { fileId?: number }) {
  const { openSend } = useSend();
  return (
    <button type="button" data-testid="door" onClick={() => openSend(fileId)}>
      door
    </button>
  );
}

async function mount(ui: React.ReactNode, at = "/") {
  await act(async () => {
    root.render(
      <MemoryRouter initialEntries={[at]}>
        <SendProvider stateOf={() => "idle"}>
          {ui}
          <Where />
        </SendProvider>
      </MemoryRouter>,
    );
  });
  await flush();
}

const dialog = () => document.querySelector<HTMLElement>('[role="dialog"].sd');
const click = async (el: Element | null | undefined) => {
  expect(el, "element to click").toBeTruthy();
  await act(async () => (el as HTMLElement).click());
  await flush();
};
const byText = (sel: string, text: string, scope: ParentNode = document) =>
  [...scope.querySelectorAll<HTMLElement>(sel)].find((b) => b.textContent?.trim() === text);
const rowOf = (name: string) =>
  [...document.querySelectorAll<HTMLElement>(".sd-row")].find((r) => r.querySelector(".sd-row__name")?.textContent === name)!;
const buttonsOf = (row: HTMLElement) => [...row.querySelectorAll<HTMLButtonElement>(".sd-row__actions button")].map((b) => b.textContent);

async function openOnPrinterStep(rows: CompatResult[][]) {
  server.checks = rows;
  await mount(<OpenWith fileId={7} />);
  await click(document.querySelector('[data-testid="door"]'));
}

// ── tests ────────────────────────────────────────────────────────────────────

describe("printer step", () => {
  it("lists every printer in the group of its verdict, with the full reason", async () => {
    const long = "file needs 300×300 mm, bed is 120×120 mm — this reason is long and must wrap, never be cut";
    await openOnPrinterStep([VERDICTS.map((v, i) => result(i + 1, v, v === "too_big" ? { reason: long } : {}))]);
    const names = (g: string) => [...document.querySelectorAll(`.sd-group[data-group="${g}"] .sd-row`)].map((r) => r.getAttribute("data-verdict"));
    expect(names("now")).toEqual(["ready", "plate", "busy"]);
    expect(names("fix")).toEqual(["material", "no_spool", "offline", "not_enough"]);
    expect(names("cannot")).toEqual(["too_big", "nozzle", "unsupported", "cloud_only", "gcode", "macros"]);
    expect(rowOf("P6").querySelector(".sd-row__reason")?.textContent).toBe(long);
    expect(document.querySelector('.sd-group[data-group="now"] h3')?.textContent).toBe("Can print now · 3");
  });

  it("shows only the buttons the verdict's actions allow", async () => {
    await openOnPrinterStep([VERDICTS.map((v, i) => result(i + 1, v))]);
    const by: Record<Verdict, string[]> = {
      ready: ["Print now", "Queue on P1"],
      plate: ["Print now", "Queue on P2"],
      busy: ["Queue on P3"],
      material: ["Swap spool…", "Queue on P4"],
      no_spool: ["Load spool…", "Queue on P5"],
      too_big: [],
      nozzle: [],
      offline: ["Queue on P8"],
      unsupported: [],
      cloud_only: [],
      gcode: [],
      macros: ["Start G-code settings"],
      not_enough: ["Swap spool…", "Queue on P13"],
    };
    VERDICTS.forEach((v, i) => expect(buttonsOf(rowOf(`P${i + 1}`)), v).toEqual(by[v]));
    // Plate: Print now waits for the plate confirmation.
    const plate = rowOf("P2");
    const now = byText("button", "Print now", plate) as HTMLButtonElement;
    expect(now.disabled).toBe(true);
    await click(plate.querySelector('input[type="checkbox"]'));
    expect(now.disabled).toBe(false);
  });

  it("follows result.actions even when it differs from the usual table", async () => {
    await openOnPrinterStep([[result(1, "ready", { actions: { print_now: false, needs_plate_confirm: false, queue: true } })]]);
    expect(buttonsOf(rowOf("P1"))).toEqual(["Queue on P1"]);
  });

  it("loads a spool inline and re-evaluates the row", async () => {
    server.candidates = [
      { spool: { id: 41, name: "Galaxy Black", vendor: "Prusa", material: "PLA", modifier: null, color_hex: "111111", multi_color_hexes: [], multi_color_direction: null, remaining_weight: 800 }, loaded: [], warnings: [], blocked: false },
      { spool: { id: 42, name: "Clear", vendor: null, material: "PETG", modifier: null, color_hex: "EEEEEE", multi_color_hexes: [], multi_color_direction: null, remaining_weight: 900 }, loaded: [], warnings: [], blocked: false },
    ];
    await openOnPrinterStep([[result(1, "no_spool")], [result(1, "ready", { reason: "idle · Galaxy Black PLA loaded" })]]);
    expect(rowOf("P1").closest(".sd-group")?.getAttribute("data-group")).toBe("fix");

    await click(byText(".sd-row button", "Load spool…"));
    expect(calls.some((c) => c.url === "/api/printers/1/spools/candidates?tool=0")).toBe(true);
    // The picker offers the file's material only.
    await click(document.querySelector(".sd-fix .fp-trigger, .sd-fix button[aria-haspopup='listbox']"));
    const opts = [...document.querySelectorAll('[role="option"]')].map((o) => o.querySelector(".fp-name")?.textContent);
    expect(opts).toEqual(["#41 Galaxy Black"]);
    await click(document.querySelector('[role="option"]'));
    await click(byText(".sd-fix button", "Load"));

    expect(calls.find((c) => c.method === "POST" && c.url === "/api/printers/1/spools/load")?.body).toEqual({ tool: 0, spool_id: 41, override_reason: null });
    expect(calls.filter((c) => c.url === "/api/send/check/7")).toHaveLength(2);
    const row = rowOf("P1");
    expect(row.closest(".sd-group")?.getAttribute("data-group")).toBe("now");
    expect(row.querySelector(".sd-row__reason")?.textContent).toBe("idle · Galaxy Black PLA loaded");
    expect(buttonsOf(row)).toEqual(["Print now", "Queue on P1"]);
    expect(dialog()).toBeTruthy();
  });

  it("disables Add to fleet queue with a reason when no printer could ever take the file", async () => {
    await openOnPrinterStep([[result(1, "too_big"), result(2, "nozzle"), result(3, "unsupported")]]);
    const fleet = byText("button", "Add to fleet queue") as HTMLButtonElement;
    expect(fleet.disabled).toBe(true);
    expect(document.getElementById("sd-fleet-why")?.textContent).toBe("No printer in the fleet can ever take this file");
  });

  it("keeps Add to fleet queue on while some printer could take it", async () => {
    await openOnPrinterStep([[result(1, "too_big"), result(2, "busy")]]);
    expect((byText("button", "Add to fleet queue") as HTMLButtonElement).disabled).toBe(false);
  });

  it("offers Print without a spool only when spools are the only blocker, after a confirm", async () => {
    await openOnPrinterStep([[result(1, "no_spool", { without_spool: true }), result(2, "no_spool"), result(3, "offline")]]);
    expect(byText("button", "Print without a spool", rowOf("P2"))).toBeFalsy();
    expect(byText("button", "Print without a spool", rowOf("P3"))).toBeFalsy();
    await click(byText("button", "Print without a spool", rowOf("P1")));
    expect(rowOf("P1").querySelector('[role="alert"]')?.textContent).toContain("Filament won't be tracked for this job");
    expect(calls.some((c) => c.url === "/api/send")).toBe(false);
    await click(byText("button", "Print untracked", rowOf("P1")));
    const sends = calls.filter((c) => c.url === "/api/send").map((c) => c.body as { mode: string; printer_id?: number; without_spool?: boolean });
    expect(sends).toHaveLength(1);
    expect([sends[0].mode, sends[0].printer_id, sends[0].without_spool]).toEqual(["print_now", 1, true]);
  });

  it("blocks another printer's slice with the reason, nothing to send", async () => {
    const reason = "Sliced for HellV0 (Voron 0.1 0.4 nozzle). P1 doesn't slice with that profile: slice it again for P1.";
    await openOnPrinterStep([[result(1, "gcode", { reason, quick_fix: "Re-slice for P1" })]]);
    expect(rowOf("P1").querySelector(".sd-row__reason")?.textContent).toBe(reason);
    expect(buttonsOf(rowOf("P1"))).toEqual([]);
  });

  it("a swatch asks for its own spool: pick the slot, confirm it's there, assign", async () => {
    server.meta = {
      format: "3mf",
      tools: [{ index: 0, material: "PLA", colour: "#FAFAFA", grams: 3, mm: null, preset: null, spool_id: null }],
      plates: [],
      slots: [],
      sliced_for: { printer_id: 1, printer_name: "P1", machine: "Bambu Lab A1 0.4 nozzle", nozzle: 0.4, also_fits: [], sources: [], copies: [], process: null, overrides: {}, swatch_spool: { id: 5, name: "#5 PLA Basic White" } },
    };
    server.loaded = [
      { printer_id: 1, printer_name: "P1", tool: 0, label: "AMS 1 · slot 1", spool_id: 6, spool: { id: 6, name: "PLA Basic Grey" } },
      { printer_id: 1, printer_name: "P1", tool: 2, label: "AMS 1 · slot 3", spool_id: null, spool: null },
    ];
    const reason = "Load #5 PLA Basic White: this swatch is for that spool.";
    await openOnPrinterStep([[result(1, "no_spool", { reason, quick_fix: "Load #5 PLA Basic White", without_spool: false })], [result(1, "ready")]]);
    const row = rowOf("P1");
    expect(row.querySelector(".sd-row__reason")?.textContent).toBe(reason);
    expect(buttonsOf(row)).not.toContain("Print without a spool");
    await click(byText("button", "Load #5 PLA Basic White…", row));
    const assign = byText("button", "Assign", row) as HTMLButtonElement;
    expect(assign.disabled).toBe(true);
    const select = row.querySelector<HTMLSelectElement>('select[aria-label="Slot"]')!;
    await act(async () => {
      select.value = "2";
      select.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await click(row.querySelector('input[type="checkbox"]'));
    expect(row.textContent).toContain("#5 PLA Basic White is in AMS 1 · slot 3");
    await click(byText("button", "Assign", row));
    const load = calls.find((c) => c.method === "POST" && /spools\/load$/.test(c.url));
    expect(load?.url).toBe("/api/printers/1/spools/load");
    expect(load?.body).toMatchObject({ tool: 2, spool_id: 5 });
    expect(rowOf("P1").getAttribute("data-verdict")).toBe("ready");
  });

  it("a start G-code mismatch says so, without 'Sliced for this printer'", async () => {
    const reason = "Its start/end G-code calls PRINT_START, but P1 names them START_PRINT. Re-slice: Foreman now uses P1's own macros.";
    await openOnPrinterStep([[result(1, "macros", { reason, quick_fix: "Re-slice for P1" })]]);
    const row = rowOf("P1");
    expect(row.textContent).toContain("Start G-code doesn't match");
    expect(row.textContent).not.toContain("Sliced for this printer");
    expect(row.querySelector(".sd-row__reason")?.textContent).toBe(reason);
    expect(byText("button", "Start G-code settings", row)).toBeTruthy();
  });

  it("a Bambu that can't take Foreman's plain G-code slice gets Re-slice", async () => {
    server.meta = {
      format: "gcode",
      tools: [],
      plates: [],
      slots: [],
      sliced_for: { printer_id: 2, printer_name: "HellV0", machine: "Voron 0.1 0.4 nozzle", nozzle: 0.4, also_fits: [], sources: [31], copies: [1], process: null, overrides: {}, swatch_spool: null },
    };
    const reason = "Plain G-code isn't supported on Bambu printers yet: slice it as a .gcode.3mf";
    await openOnPrinterStep([[result(1, "unsupported", { reason })]]);
    expect(byText("button", "Re-slice for P1", rowOf("P1"))).toBeTruthy();
  });

  it("sends N copies as N jobs, closes and toasts with a link", async () => {
    await openOnPrinterStep([[result(1, "ready")]]);
    await click(document.querySelector('[aria-label="More copies"]'));
    await click(document.querySelector('[aria-label="More copies"]'));
    await click(byText("button", "Print now", rowOf("P1")));
    const sends = calls.filter((c) => c.url === "/api/send").map((c) => c.body as { mode: string; printer_id?: number });
    expect(sends.map((s) => [s.mode, s.printer_id])).toEqual([
      ["print_now", 1],
      ["queue", 1],
      ["queue", 1],
    ]);
    expect(dialog()).toBeNull();
    expect(document.querySelector(".ui-toast__text")?.textContent).toBe("Printing file-7.gcode on P1 · 2 more copies queued");
    expect(document.querySelector<HTMLAnchorElement>(".ui-toast__link")?.getAttribute("href")).toBe("/printer/1");
  });
});

describe("file step", () => {
  it("lists recent files with how many printers can take each, then moves to the printer step", async () => {
    server.files = [
      { entry: entry(7, "bracket.gcode"), now: 1, fix: 0, sliced_for: "Voron 0.4" },
      { entry: entry(8, "huge.gcode"), now: 0, fix: 0, sliced_for: null },
    ];
    server.checks = [[result(1, "ready")]];
    await mount(<OpenWith />);
    await click(document.querySelector('[data-testid="door"]'));
    expect(dialog()?.getAttribute("data-step")).toBe("file");
    expect(calls.some((c) => c.url === "/api/send/files?q=&limit=12")).toBe(true);
    const rows = [...document.querySelectorAll(".sd-file")];
    expect(rows.map((r) => r.querySelector(".sd-file__fit")?.textContent)).toEqual(["1 printer can take it", "no printer can take it"]);
    expect(rows[0].querySelector(".sd-file__facts")?.textContent).toBe("PLA · 12 g · 1 h 05 m · sliced for Voron 0.4");
    await click(rows[0]);
    expect(dialog()?.getAttribute("data-step")).toBe("printer");
    expect(calls.some((c) => c.url === "/api/send/check/7")).toBe(true);
  });
});

describe("every door opens the same dialog", () => {
  it("top-bar Send opens it on the file step", async () => {
    await mount(<TopBar connectionState="connected" />);
    await click(document.querySelector('[aria-label="Send a file to a printer"]'));
    expect(dialog()?.getAttribute("data-step")).toBe("file");
  });

  it("phone Start print opens it on the file step, full screen", async () => {
    mq.phone = true;
    await mount(<PhoneNav sheet={{ key: "more", open: false }} onSheet={() => {}} slotRef={() => {}} />);
    await click(byText(".phone-nav button", "Start print"));
    expect(dialog()?.getAttribute("data-step")).toBe("file");
    expect(dialog()?.classList.contains("sd--phone")).toBe(true);
  });

  it("/start redirects to Fleet and opens it", async () => {
    await mount(
      <Routes>
        <Route path="/start" element={<StartRedirect />} />
        <Route path="/fleet" element={<p>fleet</p>} />
      </Routes>,
      "/start",
    );
    expect(where).toBe("/fleet");
    expect(dialog()?.getAttribute("data-step")).toBe("file");
  });

  it("a Library file's Send… opens it on the printer step for that file", async () => {
    server.checks = [[result(1, "ready")]];
    const ctx = { statuses: {}, connections: {}, openInspector: () => {}, closeInspector: () => {}, inspectorOpen: false, inspectorBodyId: "x" };
    await mount(
      <Routes>
        <Route element={<Outlet context={ctx} />}>
          <Route path="/library" element={<Library />} />
        </Route>
      </Routes>,
      "/library",
    );
    await click(document.querySelector('[aria-label="Inspect file bracket.gcode"]'));
    // The old inline send section is gone; one button opens the shared flow.
    expect(document.querySelector(".fw-send-panel")).toBeNull();
    await click(byText("button", "Send…"));
    expect(dialog()?.getAttribute("data-step")).toBe("printer");
    expect(calls.some((c) => c.url === "/api/send/check/7")).toBe(true);
  });

  it("a project plate's Send… opens it on the printer step for the plate's file", async () => {
    server.checks = [[result(1, "ready")]];
    await mount(
      <Routes>
        <Route path="/projects/:id" element={<ProjectDetail />} />
      </Routes>,
      "/projects/3",
    );
    await click(byText("button", "Send…"));
    expect(dialog()?.getAttribute("data-step")).toBe("printer");
    expect(calls.some((c) => c.url === "/api/send/check/7")).toBe(true);
  });
});
