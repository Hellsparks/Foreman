/** Test fixtures for the Send flow: the server's Verdict::actions() / group() table. */
import type { CompatResult } from "../api/types/CompatResult";
import type { SendActions } from "../api/types/SendActions";
import type { SendGroup } from "../api/types/SendGroup";
import type { Verdict } from "../api/types/Verdict";

export const ACTIONS: Record<Verdict, SendActions> = {
  ready: { print_now: true, needs_plate_confirm: false, queue: true },
  plate: { print_now: true, needs_plate_confirm: true, queue: true },
  busy: { print_now: false, needs_plate_confirm: false, queue: true },
  material: { print_now: false, needs_plate_confirm: false, queue: true },
  no_spool: { print_now: false, needs_plate_confirm: false, queue: true },
  too_big: { print_now: false, needs_plate_confirm: false, queue: false },
  nozzle: { print_now: false, needs_plate_confirm: false, queue: false },
  offline: { print_now: false, needs_plate_confirm: false, queue: true },
  unsupported: { print_now: false, needs_plate_confirm: false, queue: false },
  cloud_only: { print_now: false, needs_plate_confirm: false, queue: false },
  gcode: { print_now: false, needs_plate_confirm: false, queue: false },
  macros: { print_now: false, needs_plate_confirm: false, queue: false },
  not_enough: { print_now: false, needs_plate_confirm: false, queue: true },
};

export const GROUP: Record<Verdict, SendGroup> = {
  ready: "now",
  plate: "now",
  busy: "now",
  material: "fix",
  no_spool: "fix",
  too_big: "cannot",
  nozzle: "cannot",
  offline: "fix",
  unsupported: "cannot",
  cloud_only: "cannot",
  gcode: "cannot",
  macros: "cannot",
  not_enough: "fix",
};

export const VERDICTS = Object.keys(ACTIONS) as Verdict[];

export const result = (id: number, verdict: Verdict, o: Partial<CompatResult> = {}): CompatResult => ({
  printer_id: id as unknown as bigint,
  printer_name: `P${id}`,
  verdict,
  reason: `reason ${verdict}`,
  quick_fix: null,
  filament: "unknown",
  unconfirmed: false,
  without_spool: false,
  actions: ACTIONS[verdict],
  group: GROUP[verdict],
  ...o,
});
