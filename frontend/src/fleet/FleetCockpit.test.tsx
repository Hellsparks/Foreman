// @vitest-environment jsdom
/**
 * Fleet cockpit against a fake server: the real API modules run and `fetch` is
 * stubbed per endpoint, so these tests also pin which endpoints the cockpit reads.
 */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AttentionItem, PrinterFeatures, PrinterWithStatus } from "../api/client";
import type { Job } from "../api/jobs";
import type { QueueBoard } from "../api/queue";
import type { PrinterStatus } from "../api/types/PrinterStatus";

const mq = vi.hoisted(() => ({ phone: false }));
vi.mock("../hooks/useMediaQuery", () => ({ usePhone: () => mq.phone }));
// No websocket in tests; live updates are the server's job events.
vi.mock("../hooks/useEventStream", () => ({ useEventStream: () => ({ connectionState: "connected", lastHeartbeat: null }) }));

import FleetCockpit from "./FleetCockpit";
import FleetCockpitPhone from "./FleetCockpitPhone";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const FULL: PrinterFeatures = {
  native_ui: false, speed_levels: false, fans: false, console_send_only: false,
  watch_only: false,
  console: true,
  macros: true,
  jog: true,
  z_babystep: true,
  motors_off: true,
  extruder: true,
  set_temps: true,
  print_control: true,
  webcam: false,
  files: true,
  terminal: true,
  send: true,
};
const WATCH = Object.fromEntries(Object.keys(FULL).map((k) => [k, k === "watch_only"])) as PrinterFeatures;

const status = (state: PrinterStatus["state"], extra: Partial<PrinterStatus> = {}): PrinterStatus => ({
  state,
  nozzle: null,
  bed: null,
  progress: null,
  filename: null,
  print_duration: null,
  display_message: null,
  layer: null,
  total_layers: null,
  remaining_time: null,
  fans: null,
  ams_trays: [],
  hms_codes: [],
  print_end: null,
  print_message: null,
  filament_used_mm: null,
  tool_estimates_mm: [],
  print_end_guessed: false,
  waiting_at_printer: false,
  tool_used_mm: [],
  tool_progress: [],
  streamed_by_foreman: false, tray_identity: [],
  ...extra,
});

const printer = (id: number, name: string, st: PrinterStatus, o: Partial<PrinterWithStatus> = {}): PrinterWithStatus => ({
  id,
  name,
  firmware: "moonraker",
  primary_url: null,
  api_key: null,
  serial_number: null,
  access_code: null,
  tags: [],
  hardened_nozzle: false,
  lan_developer_mode: false,
  bambu_firmware: null,
  sort_order: id,
  fail_after_checks: 3,
  return_after_secs: 60,
  created_at: "",
  updated_at: "",
  status: st,
  active_path_index: 0,
  active_path_name: "LAN",
  capabilities: FULL,
  plate_clear: true,
  auto_start_from_queue: false,
  ...o,
});

const lane = (printer_id: number | null, name: string, plate_clear = true) => ({
  printer_id,
  name,
  plate_clear,
  auto_start: false,
  control_unsupported: null,
  status: null,
  items: [] as QueueBoard["lanes"][number]["items"],
});

const waiting = (id: number, printer_id: number | null, file: string) => ({
  item: {
    id,
    file_id: id,
    file_name: file,
    source: "manual",
    added_by: "owner",
    added_at: "2026-12-02T10:00:00Z",
    status: "waiting",
    printer_id,
    from_fleet: false,
    position: 0,
    error: null,
    updated_at: "2026-12-02T10:00:00Z",
    project_plate_id: null,
  },
  thumb_url: null,
  material: "PLA",
  colour: "#ff0000",
  print_time_secs: 1800,
  grams: 10,
  tone: "ok",
  tag: "",
}) as QueueBoard["lanes"][number]["items"][number];

const job = (id: number, file: string, o: Partial<Job> = {}): Job =>
  ({
    id,
    printer_id: 1,
    printer_name: "HellV0",
    file_id: null,
    file_name: file,
    queue_item_id: null,
    started_at: "2026-12-02T08:00:00Z",
    ended_at: "2026-12-02T09:00:00Z",
    duration_secs: 3600,
    end: "complete",
    outcome: null,
    fail_reason: null,
    error: null,
    usage_reporter: "foreman",
    grams_planned: null,
    grams_used: null,
    grams_deducted: 0,
    material: "PLA",
    tools: [],
    thumb_url: null,
    swatch_filament_id: null,
    ...o,
  }) as Job;

// ── fake server ──────────────────────────────────────────────────────────────

let server: { board: QueueBoard; attention: AttentionItem[]; jobs: Job[] };
let calls: { method: string; url: string; body?: unknown }[];

function fakeFetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  const url = String(input);
  const method = init?.method ?? "GET";
  const body = init?.body ? JSON.parse(String(init.body)) : undefined;
  calls.push({ method, url, body });
  const json = (v: unknown, status = 200) =>
    Promise.resolve(new Response(JSON.stringify(v), { status, headers: { "Content-Type": "application/json" } }));
  const path = url.split("?")[0];
  if (method === "GET" && path === "/api/queue") return json(server.board);
  if (method === "GET" && path === "/api/attention") return json(server.attention);
  if (method === "GET" && path === "/api/jobs") return json({ jobs: server.jobs, total: server.jobs.length });
  const rate = /^\/api\/jobs\/(\d+)$/.exec(path);
  if (method === "PATCH" && rate) {
    // The same record Jobs History lists: update it in place.
    const j = server.jobs.find((x) => x.id === Number(rate[1]));
    if (!j) return json({ error: "not found" }, 404);
    Object.assign(j, { outcome: body.outcome, fail_reason: body.fail_reason });
    return json(j);
  }
  if (method === "POST" && /^\/api\/printers\/\d+\/plate-cleared$/.test(path)) {
    return Promise.resolve(new Response(null, { status: 204 }));
  }
  return json({ error: `unexpected ${method} ${url}` }, 500);
}

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  calls = [];
  server = { board: { lanes: [lane(null, "Fleet queue")] }, attention: [], jobs: [] };
  vi.stubGlobal("fetch", vi.fn(fakeFetch));
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
  mq.phone = false;
});

async function render(printers: PrinterWithStatus[], opts: { phone?: boolean; onAdd?: () => void } = {}) {
  mq.phone = !!opts.phone;
  const Cockpit = opts.phone ? FleetCockpitPhone : FleetCockpit;
  await act(async () => {
    root.render(
      <MemoryRouter>
        <Cockpit
          printers={printers}
          statusOf={(p) => p.status}
          slots={[]}
          snapTs={{}}
          selectedId={null}
          menuFor={null}
          addAction={{ label: "Add printer", onClick: opts.onAdd ?? (() => {}) }}
          addPanel={null}
          onSelect={() => {}}
          onMenuToggle={() => {}}
          onOpenPage={() => {}}
          onLoadSpool={() => {}}
        />
      </MemoryRouter>,
    );
  });
  // Let the three loaders (queue, attention, jobs) settle.
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

const cardOf = (name: string) => host.querySelector<HTMLElement>(`article[aria-label="${name}"]`)!;
const buttons = (el: Element) => [...el.querySelectorAll("button")].map((b) => b.textContent?.trim());
const foot = (name: string) => cardOf(name).querySelector(".cockpit-card__foot")!;

describe("FleetCockpit cards: the primary action follows state and capabilities", () => {
  it("Plate cleared only on the idle printer that needs it; printing and watch-only get a note", async () => {
    server.board = {
      lanes: [lane(null, "Fleet queue"), lane(1, "HellV0", false), lane(2, "Voron", false), lane(3, "P1S", false)],
    };
    await render([
      printer(1, "HellV0", status("idle")),
      printer(2, "Voron", status("printing", { progress: 0.4, filename: "a.gcode" })),
      printer(3, "P1S", status("idle"), { firmware: "bambu", capabilities: WATCH, reach: "cloud", active_path_name: "Bambu Cloud" }),
    ]);
    expect(buttons(foot("HellV0"))).toContain("Plate cleared");
    expect(buttons(foot("Voron"))).not.toContain("Plate cleared");
    expect(foot("Voron").textContent).toContain("Printing - nothing needed");
    // Watch-only: no control button at all, only the ⋯ menu.
    expect(buttons(foot("P1S"))).toEqual([""]);
    expect(foot("P1S").textContent).toContain("Watch-only: Foreman can see it, not control it");
    expect(cardOf("P1S").querySelector(".cockpit-card__path--warn")?.textContent).toBe("via Bambu Cloud · watch-only");
    expect(cardOf("P1S").textContent).toContain("No camera over Bambu Cloud");
  });

  it("says when Foreman streams the print (Marlin over TCP)", async () => {
    server.board = { lanes: [lane(null, "Fleet queue"), lane(1, "Ender", false), lane(2, "Voron", false)] };
    await render([
      printer(1, "Ender", status("printing", { progress: 0.2, filename: "a.gcode", streamed_by_foreman: true }), { firmware: "marlin_tcp" }),
      printer(2, "Voron", status("printing", { progress: 0.4, filename: "b.gcode" })),
    ]);
    expect(cardOf("Ender").querySelector(".cockpit-card__streamed")?.textContent).toBe("Streamed by Foreman - keep the server running");
    expect(cardOf("Ender").querySelector(".cockpit-card__fw")?.textContent).toBe("MARLIN");
    expect(cardOf("Voron").querySelector(".cockpit-card__streamed")).toBeNull();
  });

  it("Start next when a job waits and auto-start is off; nothing when the queue is empty", async () => {
    server.board = { lanes: [lane(null, "Fleet queue"), lane(1, "HellV0"), lane(2, "Voron")] };
    server.board.lanes[1].items = [waiting(5, 1, "bracket.gcode")];
    await render([printer(1, "HellV0", status("idle")), printer(2, "Voron", status("idle"))]);
    expect(buttons(foot("HellV0"))).toContain("Start next");
    expect(buttons(foot("Voron"))).not.toContain("Start next");
    expect(foot("Voron").textContent).toContain("Idle - nothing queued");
  });

  it("Plate cleared posts to the printer's plate-cleared endpoint", async () => {
    server.board = { lanes: [lane(null, "Fleet queue"), lane(1, "HellV0", false)] };
    await render([printer(1, "HellV0", status("idle"))]);
    const btn = [...foot("HellV0").querySelectorAll("button")].find((b) => b.textContent === "Plate cleared")!;
    await act(async () => {
      btn.click();
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(calls.some((c) => c.method === "POST" && c.url === "/api/printers/1/plate-cleared")).toBe(true);
  });
});

describe("Needs you strip", () => {
  it("is hidden when no attention item has a concrete action", async () => {
    server.attention = [
      { id: 1, printer_id: 1, kind: "offline", title: "HellV0: offline", body: null, created_at: "2026-12-02T10:00:00Z" },
      { id: 2, printer_id: null, kind: "backup_failed", title: "Backup failed", body: null, created_at: "2026-12-02T10:00:00Z" },
    ];
    await render([printer(1, "HellV0", status("idle"))]);
    expect(host.querySelector('section[aria-label="Needs you"]')).toBeNull();
  });

  it("shows one row per actionable item with its one action", async () => {
    server.attention = [
      { id: 1, printer_id: 1, kind: "print_finished", title: "HellV0: print finished — clear the plate", body: null, created_at: "2026-12-02T10:00:00Z" },
      { id: 2, printer_id: 1, kind: "offline", title: "HellV0: offline", body: null, created_at: "2026-12-02T10:00:00Z" },
    ];
    await render([printer(1, "HellV0", status("idle"))]);
    const strip = host.querySelector('section[aria-label="Needs you"]')!;
    expect(strip).not.toBeNull();
    expect(strip.querySelectorAll("li")).toHaveLength(1);
    expect(buttons(strip)).toEqual(["Plate cleared"]);
  });
});

describe("Right rail", () => {
  it("reads Up next from GET /api/queue and Just finished from GET /api/jobs", async () => {
    server.board = { lanes: [lane(null, "Fleet queue"), lane(1, "HellV0")] };
    server.board.lanes[0].items = [waiting(7, null, "fleet-head.gcode")];
    server.board.lanes[1].items = [waiting(8, 1, "hellv0-next.gcode")];
    server.jobs = [job(31, "running.gcode", { end: "running", ended_at: null }), job(30, "benchy.gcode")];
    await render([printer(1, "HellV0", status("idle"))]);

    expect(calls.some((c) => c.method === "GET" && c.url === "/api/queue")).toBe(true);
    expect(calls.some((c) => c.method === "GET" && c.url.startsWith("/api/jobs?"))).toBe(true);
    const upNext = host.querySelector('section[aria-label="Up next"]')!;
    expect(upNext.textContent).toContain("fleet-head.gcode");
    expect(upNext.textContent).toContain("hellv0-next.gcode");
    const finished = host.querySelector('section[aria-label="Just finished"]')!;
    expect(finished.textContent).toContain("benchy.gcode");
    expect(finished.textContent).not.toContain("running.gcode");
  });

  it("rating from the rail updates the job record (PATCH /api/jobs/:id, as Jobs History does)", async () => {
    server.jobs = [job(30, "benchy.gcode")];
    await render([printer(1, "HellV0", status("idle"))]);
    const finished = host.querySelector('section[aria-label="Just finished"]')!;
    const good = [...finished.querySelectorAll("button")].find((b) => b.textContent === "Good")!;
    await act(async () => {
      good.click();
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(calls).toContainEqual({ method: "PATCH", url: "/api/jobs/30", body: { outcome: "good", fail_reason: null } });
    // The server-side record Jobs History lists is the one that changed.
    expect(server.jobs[0].outcome).toBe("good");
    expect(good.getAttribute("aria-pressed")).toBe("true");
    expect(finished.textContent).toContain("✓ Good");
  });
});

// ── Phone (< 760 px): same logic, phone layout ──────────────────────────────

/** One fleet in every state the cards decide on, with two actionable needs. */
function mixedFleet() {
  server.board = {
    lanes: [lane(null, "Fleet queue"), lane(1, "HellV0", false), lane(2, "Voron"), lane(3, "P1S"), lane(4, "Ender"), lane(5, "Mini")],
  };
  server.board.lanes[2].items = [waiting(5, 2, "bracket.gcode")];
  server.attention = [
    { id: 1, printer_id: 1, kind: "print_finished", title: "HellV0: print finished — clear the plate", body: null, created_at: "2026-12-02T10:00:00Z" },
    { id: 2, printer_id: 4, kind: "maintenance:7", title: "Ender: lubricate rods", body: null, created_at: "2026-12-02T10:00:00Z" },
    { id: 3, printer_id: 5, kind: "offline", title: "Mini: offline", body: null, created_at: "2026-12-02T10:00:00Z" },
  ];
  return [
    printer(1, "HellV0", status("idle")),
    printer(2, "Voron", status("idle")),
    printer(3, "P1S", status("idle"), { firmware: "bambu", capabilities: WATCH, reach: "cloud", active_path_name: "Bambu Cloud" }),
    printer(4, "Ender", status("printing", { progress: 0.63, filename: "vase.gcode", layer: 120, total_layers: 300, remaining_time: 3900 })),
    printer(5, "Mini", status("offline")),
  ];
}

/** Per printer: the label of its primary action, or null. */
function cardActions(primarySel: string): Record<string, string | null> {
  const out: Record<string, string | null> = {};
  for (const a of host.querySelectorAll<HTMLElement>("article[aria-label]")) {
    out[a.getAttribute("aria-label")!] = a.querySelector(primarySel)?.textContent?.trim() ?? null;
  }
  return out;
}

const needButtons = () => buttons(host.querySelector('section[aria-label="Needs you"]')!);

describe("Phone cockpit", () => {
  it("offers the same actions as desktop for the same state (shared logic)", async () => {
    const fleet = mixedFleet();
    await render(fleet);
    const desktop = { cards: cardActions(".cockpit-card__primary"), needs: needButtons(), stats: host.querySelector(".ui-page-head__stats")?.textContent };
    act(() => root.unmount());
    root = createRoot(host);
    await render(mixedFleet(), { phone: true });
    const phone = { cards: cardActions(".cockpit-pcard__primary"), needs: needButtons() };

    expect(desktop.cards).toEqual({ HellV0: "Plate cleared", Voron: "Start next", P1S: null, Ender: null, Mini: null });
    expect(phone.cards).toEqual(desktop.cards);
    expect(desktop.needs).toEqual(["Plate cleared", "Mark done"]);
    expect(phone.needs).toEqual(desktop.needs);
    // Phone cards carry the progress line and the watch-only path like desktop.
    expect(cardOf("Ender").textContent).toContain("63% · layer 120/300 · 1 h 5 m left");
    expect(cardOf("P1S").querySelector(".cockpit-card__path--warn")?.textContent).toBe("via Bambu Cloud · watch-only");
    expect(cardOf("P1S").textContent).toContain("No camera over Bambu Cloud");
    expect(desktop.stats).toBe("5 printers · 1 printing · 3 need you");
  });

  it("filter chips sit in one row with counts and filter the cards", async () => {
    await render(mixedFleet(), { phone: true });
    const row = host.querySelector('[role="group"][aria-label="Printer filters"]')!;
    expect(buttons(row)).toEqual(["All 5", "Printing 1", "Needs you 3", "Idle 1"]);
    const printing = [...row.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Printing"))!;
    act(() => printing.click());
    expect([...host.querySelectorAll("article[aria-label]")].map((a) => a.getAttribute("aria-label"))).toEqual(["Ender"]);
  });

  it("Up next and Just finished are collapsed with their count; open shows 44 px rating", async () => {
    server.board = { lanes: [lane(null, "Fleet queue"), lane(1, "HellV0")] };
    server.board.lanes[0].items = [waiting(7, null, "fleet-head.gcode")];
    server.jobs = [job(30, "benchy.gcode"), job(29, "clip.gcode")];
    await render([printer(1, "HellV0", status("idle"))], { phone: true });
    const up = host.querySelector('section[aria-label="Up next"]')!;
    const fin = host.querySelector('section[aria-label="Just finished"]')!;
    const toggle = (s: Element) => s.querySelector<HTMLButtonElement>(".cockpit-pfold__toggle")!;
    expect(toggle(up).getAttribute("aria-expanded")).toBe("false");
    expect(toggle(up).textContent).toBe("Up next1");
    expect(toggle(fin).textContent).toBe("Just finished2");
    expect(fin.textContent).not.toContain("benchy.gcode");
    act(() => toggle(fin).click());
    expect(fin.textContent).toContain("benchy.gcode");
    expect(fin.querySelectorAll(".cockpit-rate__btn")).toHaveLength(4);
  });

  it("empty state shows a visible Add printer button", async () => {
    const onAdd = vi.fn();
    await render([], { phone: true, onAdd });
    const empty = host.querySelector(".ui-empty")!;
    expect(empty.textContent).toContain("No printers yet.");
    const add = [...empty.querySelectorAll("button")].find((b) => b.textContent === "Add printer")!;
    expect(add).toBeTruthy();
    act(() => add.click());
    expect(onAdd).toHaveBeenCalledOnce();
  });
});
