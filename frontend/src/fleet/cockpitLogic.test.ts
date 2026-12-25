import { describe, expect, it } from "vitest";
import type { AttentionItem, PrinterFeatures } from "../api/client";
import type { Job } from "../api/jobs";
import type { QueueBoard, QueueCard, QueueLane } from "../api/queue";
import type { LoadedSlot } from "../api/spools";
import type { PrinterStatus } from "../api/types/PrinterStatus";
import { chipState, statusWord } from "./cardParts";
import {
  actionableNeeds,
  cardVerdict,
  filterCounts,
  justFinished,
  progressLine,
  statsLine,
  upNext,
  WATCH_ONLY_NOTE,
  type CardInput,
} from "./cockpitLogic";

const FULL: PrinterFeatures = {
  native_ui: true, speed_levels: false, fans: false, console_send_only: false,
  watch_only: false,
  console: true,
  macros: true,
  jog: true,
  z_babystep: true,
  motors_off: true,
  extruder: true,
  set_temps: true,
  print_control: true,
  webcam: true,
  files: true,
  terminal: true,
  send: true,
};
// What printer_features() gives a printer watched over Bambu Cloud.
const WATCH: PrinterFeatures = Object.fromEntries(Object.keys(FULL).map((k) => [k, k === "watch_only"])) as PrinterFeatures;

const slot = (spool_id: number | null, writable = true): LoadedSlot => ({
  printer_id: 1,
  printer_name: "HellV0",
  tool: 0,
  label: "T0",
  spool_id,
  spool: null,
  tray: null,
  writable,
  read_only_reason: null,
});

const input = (o: Partial<CardInput> = {}): CardInput => ({
  state: "idle",
  features: FULL,
  plateClear: true,
  autoStart: false,
  ownWaiting: 0,
  fleetWaiting: 0,
  slots: [],
  ...o,
});

describe("cardVerdict: one primary action only when a human must act", () => {
  it("plate not cleared on an idle printer → Plate cleared", () => {
    expect(cardVerdict(input({ plateClear: false })).action?.kind).toBe("plate_cleared");
  });
  it("printing / paused / error / offline → no action, a note", () => {
    for (const state of ["printing", "paused", "error", "offline"]) {
      const v = cardVerdict(input({ state, plateClear: false, ownWaiting: 2 }));
      expect(v.action).toBeNull();
      expect(v.note).not.toBe("");
    }
    expect(cardVerdict(input({ state: "printing" })).note).toBe("Printing - nothing needed");
  });
  it("waiting at the printer: no resume hint, no queue action, says where to answer", () => {
    for (const state of ["paused", "idle"]) {
      const v = cardVerdict(input({ state, waitingAtPrinter: true, ownWaiting: 1, slots: [slot(7)] }));
      expect(v).toEqual({ action: null, note: "Waiting at the printer - answer on its screen" });
    }
    expect(chipState("paused", { waiting_at_printer: true } as PrinterStatus)).toBe("waiting");
    expect(chipState("offline", { waiting_at_printer: true } as PrinterStatus)).toBe("offline");
    expect(chipState("paused", null)).toBe("paused");
    expect(statusWord("waiting")).toBe("Waiting at the printer");
  });
  it("no report yet: connecting, neither idle nor offline", () => {
    expect(statusWord(chipState("offline", null))).toBe("Connecting");
    expect(statusWord(chipState("offline", { state: "offline" } as PrinterStatus))).toBe("Offline");
    expect(cardVerdict(input({ state: "offline", connecting: true }))).toEqual({ action: null, note: "Connecting: no report yet" });
  });
  it("watch-only never gets a control button, whatever its state", () => {
    for (const state of ["idle", "printing", "offline"]) {
      const v = cardVerdict(input({ state, features: WATCH, plateClear: false, ownWaiting: 3, slots: [slot(null)] }));
      expect(v.action).toBeNull();
      expect(v.note).toBe(WATCH_ONLY_NOTE);
    }
  });
  it("a job waits and no spool is loaded → Load spool", () => {
    expect(cardVerdict(input({ ownWaiting: 1, slots: [slot(null)] })).action?.kind).toBe("load_spool");
    // A spool is loaded: not this action.
    expect(cardVerdict(input({ ownWaiting: 1, slots: [slot(7)] })).action?.kind).toBe("start_next");
    // Slots Foreman can't load (Bambu AMS): never Load spool.
    expect(cardVerdict(input({ ownWaiting: 1, slots: [slot(null, false)] })).action?.kind).toBe("start_next");
    // Nothing waits on this printer: no reason to load.
    expect(cardVerdict(input({ slots: [slot(null)] })).action).toBeNull();
  });
  it("a job waits, auto-start off → Start next; auto-start on → nothing needed", () => {
    expect(cardVerdict(input({ fleetWaiting: 1 })).action?.kind).toBe("start_next");
    expect(cardVerdict(input({ fleetWaiting: 1, autoStart: true })).action).toBeNull();
  });
  it("no send capability → no Start next", () => {
    expect(cardVerdict(input({ ownWaiting: 1, features: { ...FULL, send: false } })).action).toBeNull();
  });
  it("idle with nothing queued → no action", () => {
    expect(cardVerdict(input())).toEqual({ action: null, note: "Idle - nothing queued" });
  });
});

const att = (id: number, kind: string, printer_id: number | null = 1): AttentionItem => ({
  id,
  printer_id,
  kind,
  title: `${kind} ${id}`,
  body: null,
  created_at: "2026-12-02T10:00:00Z",
});

describe("actionableNeeds: Attention items with one concrete action", () => {
  const features = (id: number) => (id === 1 ? FULL : id === 2 ? WATCH : undefined);
  it("nothing actionable → empty (the strip hides)", () => {
    expect(actionableNeeds([], features)).toEqual([]);
    expect(actionableNeeds([att(1, "offline"), att(2, "error"), att(3, "path_switched"), att(4, "backup_failed", null)], features)).toEqual([]);
  });
  it("finished print → Plate cleared; overdue service → Mark done", () => {
    const n = actionableNeeds([att(1, "print_finished"), att(2, "maintenance:9"), att(3, "offline")], features);
    expect(n.map((x) => [x.item.id, x.action.label])).toEqual([
      [1, "Plate cleared"],
      [2, "Mark done"],
    ]);
  });
  it("a watch-only printer's finished print is not a button here", () => {
    expect(actionableNeeds([att(1, "print_finished", 2)], features)).toEqual([]);
  });
  it("an unknown printer is skipped", () => {
    expect(actionableNeeds([att(1, "print_finished", 99)], features)).toEqual([]);
  });
});

describe("filters and stats", () => {
  const rows = [
    { state: "printing", needsYou: false },
    { state: "paused", needsYou: false },
    { state: "idle", needsYou: true },
    { state: "idle", needsYou: false },
    { state: "offline", needsYou: false },
  ];
  it("counts per chip", () => {
    expect(filterCounts(rows)).toEqual({ all: 5, printing: 2, needs: 1, idle: 1 });
  });
  it("stats line", () => {
    expect(statsLine(rows)).toBe("5 printers · 2 printing · 1 needs you");
    expect(statsLine([])).toBe("No printers");
  });
});

const card = (id: number, printer_id: number | null, status: QueueCard["item"]["status"] = "waiting"): QueueCard => ({
  item: {
    id,
    file_id: id,
    file_name: `part-${id}.gcode`,
    source: "manual",
    added_by: "owner",
    added_at: "2026-12-02T10:00:00Z",
    status,
    printer_id,
    from_fleet: false,
    position: id,
    error: null,
    updated_at: "2026-12-02T10:00:00Z",
    project_plate_id: null,
    plate: null,
  },
  thumb_url: null,
  material: "PLA",
  colour: "#ff0000",
  print_time_secs: 3600,
  grams: 12,
  tone: "ok",
  tag: "",
});
const lane = (printer_id: number | null, name: string, items: QueueCard[]): QueueLane => ({
  printer_id,
  name,
  plate_clear: true,
  auto_start: false,
  control_unsupported: null,
  status: null,
  items,
});

describe("upNext: fleet queue head, then each printer's next job", () => {
  const board: QueueBoard = {
    lanes: [
      lane(null, "Fleet queue", [card(1, null), card(2, null), card(3, null)]),
      lane(5, "HellV0", [card(10, 5, "printing"), card(11, 5), card(12, 5)]),
      lane(6, "P1S", []),
      lane(7, "A1", [card(20, 7)]),
    ],
  };
  it("orders and caps", () => {
    expect(upNext(board).map((r) => [r.id, r.where])).toEqual([
      [1, "Fleet queue"],
      [2, "Fleet queue"],
      [11, "HellV0"],
      [20, "A1"],
    ]);
    expect(upNext(board, 3)).toHaveLength(3);
    expect(upNext(null)).toEqual([]);
  });
});

describe("justFinished", () => {
  const job = (id: number, end: Job["end"], endedDay: number) =>
    ({ id, end, started_at: "2026-11-01T00:00:00Z", ended_at: end === "running" ? null : `2026-11-${String(endedDay).padStart(2, "0")}T00:00:00Z` }) as Job;
  it("leaves running jobs out, newest end first, five", () => {
    const list = [job(9, "running", 0), ...[8, 7, 6, 5, 4].map((i) => job(i, "complete", i)), job(3, "cancelled", 20)];
    expect(justFinished(list).map((j) => j.id)).toEqual([3, 8, 7, 6, 5]);
  });
});

describe("progressLine", () => {
  it("reports what the printer has", () => {
    expect(progressLine({ progress: 0.42, layer: 120, total_layers: 300, remaining_time: 3900 })).toBe(
      "42% · layer 120/300 · 1 h 5 m left",
    );
    expect(progressLine({ progress: 0.1, layer: null, total_layers: null, remaining_time: null })).toBe("10%");
  });
  it("adds toolswaps and the next stop when the file is known", () => {
    const at = (in_secs: number, filament_change: boolean) =>
      progressLine({
        progress: 0.5, layer: null, total_layers: null, remaining_time: 3600,
        gcode: { toolchanges: [10, 66], next_pause: { in_secs, filament_change, colour: null } },
      });
    expect(at(720, true)).toBe("50% · 1 h 0 m left · swap 10/66 · filament change in 12 m");
    expect(at(30, false)).toBe("50% · 1 h 0 m left · swap 10/66 · pause now");
  });
});
