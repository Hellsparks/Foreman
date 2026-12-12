// @vitest-environment jsdom
/** Queue board: the phone lane switcher and what a watch-only lane offers. */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter, Outlet, Route, Routes } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QueueBoard as Board, QueueLane } from "../api/queue";

const mq = vi.hoisted(() => ({ phone: false }));
vi.mock("../hooks/useMediaQuery", () => ({ usePhone: () => mq.phone }));
vi.mock("../hooks/useEventStream", () => ({ useEventStream: () => ({ connectionState: "connected", lastHeartbeat: null }) }));

import { QueueBoard } from "./QueueBoard";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const lane = (printer_id: number | null, name: string, o: Partial<QueueLane> = {}): QueueLane => ({
  printer_id,
  name,
  plate_clear: true,
  auto_start: false,
  control_unsupported: null,
  status: null,
  items: [],
  ...o,
});

const board = {
  lanes: [
    lane(null, "Fleet queue"),
    lane(1, "Alpha", { plate_clear: false }),
    lane(2, "Cloudy", { plate_clear: false, control_unsupported: "Cloud only: watch, can't send" }),
  ],
} as Board;

let host: HTMLDivElement;
let root: Root;

beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

async function render(phone: boolean) {
  mq.phone = phone;
  await act(async () =>
    root.render(
      <MemoryRouter>
        <Routes>
          <Route element={<Outlet context={{ statuses: {} }} />}>
            <Route path="/" element={<QueueBoard board={board} loadErr={null} load={async () => {}} addToast={() => {}} />} />
          </Route>
        </Routes>
      </MemoryRouter>,
    ),
  );
}

const lanes = () => [...host.querySelectorAll("section.jobs-lane")].map((s) => s.getAttribute("aria-label"));
const plateButtons = (name: string) =>
  [...host.querySelectorAll(`section[aria-label="${name} queue"] button`)].filter((b) => b.textContent === "Plate cleared");

describe("QueueBoard", () => {
  it("desktop shows every lane; a watch-only lane never offers Plate cleared", async () => {
    await render(false);
    expect(lanes()).toEqual(["Fleet queue queue", "Alpha queue", "Cloudy queue"]);
    expect(host.querySelector(".jobs-switch")).toBeNull();
    expect(plateButtons("Alpha")).toHaveLength(1);
    expect(plateButtons("Cloudy")).toHaveLength(0);
  });

  it("phone shows one lane, opening on the one that needs a plate clear", async () => {
    await render(true);
    expect(lanes()).toEqual(["Alpha queue"]);
    const switches = [...host.querySelectorAll<HTMLButtonElement>(".jobs-switch__btn")];
    expect(switches.map((b) => b.getAttribute("aria-pressed"))).toEqual(["false", "true", "false"]);
    await act(async () => switches[2].click());
    expect(lanes()).toEqual(["Cloudy queue"]);
  });
});
