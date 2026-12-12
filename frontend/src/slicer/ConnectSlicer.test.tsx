// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { api } = vi.hoisted(() => ({
  api: { slicers: vi.fn(), listApiKeys: vi.fn(), createApiKey: vi.fn() },
}));
vi.mock("../api/client", () => ({ api }));

import ConnectSlicer, { orderUrls, SlicerSettings } from "./ConnectSlicer";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const overview = (last_upload: unknown = null, allow_slicer_print = true) => ({
  urls: ["http://foreman.local:9090", "http://10.0.0.2:9090"],
  allow_slicer_print,
  printers: [
    { id: 3, name: "Sim", path: "/slicer/3", last_upload },
    { id: 4, name: "A1", path: "/slicer/4", last_upload: null },
  ],
});

let host: HTMLDivElement;
let root: Root;
beforeEach(() => {
  api.slicers.mockResolvedValue(overview());
  api.listApiKeys.mockResolvedValue([]);
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  vi.clearAllMocks();
});

const render = (node: React.ReactNode) => act(async () => root.render(<MemoryRouter>{node}</MemoryRouter>));
const values = () => [...document.querySelectorAll("input")].map((i) => i.value);
const button = (text: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === text);
const text = () => document.body.textContent ?? "";

describe("orderUrls", () => {
  it("puts the address the page was opened on first", () => {
    expect(orderUrls(["http://a:1", "http://b:1"], "http://b:1")).toEqual(["http://b:1", "http://a:1"]);
    expect(orderUrls(["http://a:1"], "tauri://localhost")).toEqual(["http://a:1"]);
  });
});

describe("Connect your slicer", () => {
  it("shows this printer's URL, on every address", async () => {
    await render(<ConnectSlicer printerId={3} bambu={false} />);
    expect(values()).toEqual(["http://foreman.local:9090/slicer/3", "http://10.0.0.2:9090/slicer/3"]);
    expect(text()).not.toContain("3rd-party print host");
  });

  it("adds the Bambu profile step for a Bambu printer", async () => {
    await render(<ConnectSlicer printerId={3} bambu />);
    expect(text()).toContain("Use 3rd-party print host");
    expect(text()).toContain("Use 3MF instead of G-code");
  });

  it("makes a key on request and shows the secret once", async () => {
    api.createApiKey.mockResolvedValue({ key: { id: 1, name: "Slicer", prefix: "fmk_ab" }, secret: "fmk_abSECRET" });
    await render(<ConnectSlicer printerId={3} bambu={false} />);
    expect(api.createApiKey).not.toHaveBeenCalled();
    await act(async () => button("Make a slicer key")!.click());
    expect(api.createApiKey).toHaveBeenCalledWith("Slicer");
    expect(values()).toContain("fmk_abSECRET");
  });

  it("names existing slicer keys by prefix and no other keys", async () => {
    api.listApiKeys.mockResolvedValue([
      { id: 1, name: "Slicer (setup)", prefix: "fmk_aa" },
      { id: 2, name: "Home Assistant", prefix: "fmk_zz" },
    ]);
    await render(<ConnectSlicer printerId={3} bambu={false} />);
    expect(text()).toContain("Slicer (setup) (fmk_aa…)");
    expect(text()).not.toContain("Home Assistant");
    expect(button("Make a new slicer key")).toBeTruthy();
  });

  it("says when nothing has arrived, and when print from slicer is off", async () => {
    api.slicers.mockResolvedValue(overview(null, false));
    await render(<ConnectSlicer printerId={3} bambu={false} />);
    expect(text()).toContain("Nothing received yet");
    expect(text()).toContain("Off now: the file is only stored");
  });

  it("shows the last upload with its file, age and queue state", async () => {
    const at = new Date(Date.now() - 4 * 60_000).toISOString();
    api.slicers.mockResolvedValue(overview({ at, file: "benchy.gcode", queued: true, note: null }));
    await render(<ConnectSlicer printerId={3} bambu={false} />);
    expect(text()).toContain("benchy.gcode");
    expect(text()).toContain("4 min ago");
    expect(text()).toContain("queued");
  });

  it("lists every printer in Settings", async () => {
    await render(<SlicerSettings />);
    expect(values()).toContain("http://foreman.local:9090/slicer/3");
    expect(values()).toContain("http://foreman.local:9090/slicer/4");
  });
});
