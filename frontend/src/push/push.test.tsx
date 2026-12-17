// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { notifyApi, type NotifyOverview } from "../api/notify";
import { pushApi, type PushOverview } from "../api/push";
import swSource from "../pwa/sw.js?raw";
import NotificationSettings from "./NotificationSettings";
import { deviceLabel, support } from "./device";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const overview: PushOverview = {
  public_key: "BAAA",
  devices: [
    {
      id: 7,
      endpoint: "https://web.push.apple.com/x",
      label: "iPhone · Safari",
      events: ["print_done", "error"],
      created_at: "2026-12-13T00:00:00Z",
      last_ok_at: null,
      last_error: null,
    },
  ],
};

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
  vi.restoreAllMocks();
});

const rules: NotifyOverview = {
  categories: ["print_done", "offline", "filament"],
  presets: [
    { preset: "full", levels: { print_done: "push", offline: "inbox", filament: "inbox" } },
    { preset: "watch_only", levels: { print_done: "inbox", offline: "off", filament: "off" } },
  ],
  printers: [
    {
      printer_id: 4,
      name: "P1S left",
      firmware: "bambu",
      rules: { printer_id: 4, preset: "full", levels: { print_done: "push", offline: "inbox", filament: "inbox" } },
    },
  ],
};

async function show() {
  vi.spyOn(pushApi, "overview").mockResolvedValue(overview);
  vi.spyOn(notifyApi, "overview").mockResolvedValue(rules);
  await act(async () => root.render(<NotificationSettings />));
}
const button = (name: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === name);

const btn = (label: string) => [...host.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent?.trim() === label);
const group = (label: string) => host.querySelector<HTMLElement>(`[role=group][aria-label="${label}"]`)!;
const pressed = (g: HTMLElement) => g.querySelector<HTMLButtonElement>("button[aria-pressed=true]")?.textContent?.trim();

describe("per-printer notification rules", () => {
  it("shows the preset and applies another with one click", async () => {
    const save = vi.spyOn(notifyApi, "setPreset").mockResolvedValue({ ...rules.printers[0].rules, preset: "watch_only" });
    await show();
    expect(pressed(group("P1S left: preset"))).toBe("Full");
    const watch = [...group("P1S left: preset").querySelectorAll("button")].find((b) => b.textContent === "Watch only")!;
    await act(async () => watch.click());
    expect(save).toHaveBeenCalledWith(4, "watch_only");
    expect(pressed(group("P1S left: preset"))).toBe("Watch only");
  });

  it("opens a printer's kinds and changes one", async () => {
    const save = vi.spyOn(notifyApi, "setLevel").mockResolvedValue(rules.printers[0].rules);
    await show();
    await act(async () => btn("Customize")!.click());
    const offline = group("P1S left: Offline");
    expect(pressed(offline)).toContain("Inbox");
    const off = [...offline.querySelectorAll("button")].find((b) => b.textContent?.includes("Off"))!;
    await act(async () => off.click());
    expect(save).toHaveBeenCalledWith(4, "offline", "off");
  });
});

describe("notification settings", () => {
  it("lists devices with their switches and saves a change", async () => {
    const save = vi.spyOn(pushApi, "setEvents").mockResolvedValue(overview.devices[0]);
    await show();
    const boxes = [...host.querySelectorAll<HTMLInputElement>(".push__events input[type=checkbox]")];
    expect(boxes.map((b) => b.checked)).toEqual([true, true, false, false, false]);
    await act(async () => boxes[4].click());
    expect(save).toHaveBeenCalledWith(7, ["print_done", "error", "offline"]);
  });

  it("sends a test and shows why one failed", async () => {
    const test = vi.spyOn(pushApi, "test").mockRejectedValue(new Error("push service answered 403"));
    await show();
    await act(async () => button("Send test")!.click());
    expect(test).toHaveBeenCalledWith(7);
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("403");
  });

  it("explains why this browser can't subscribe", async () => {
    await show(); // jsdom has no PushManager
    expect(host.textContent).toContain("can't receive push notifications");
    expect(button("Notify this device")).toBeUndefined();
  });

  it("asks an iPhone to install the app first", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (iPhone; CPU iPhone OS 18_4) Safari/604.1");
    window.matchMedia = (() => ({ matches: false })) as unknown as typeof window.matchMedia;
    expect(support()).toBe("ios-install");
    expect(deviceLabel()).toBe("iPhone · Safari");
  });

  it("tells an iPad that says it is a Mac from a real Mac", () => {
    const ua = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Version/18.4 Safari/605.1.15";
    expect(deviceLabel(ua, 5)).toBe("iPad · Safari");
    expect(deviceLabel(ua, 0)).toBe("Mac · Safari");
  });
});

describe("service worker push", () => {
  function worker() {
    const listeners: Record<string, (e: unknown) => void> = {};
    const shown: [string, { body: string; data: { url: string } }][] = [];
    const opened: string[] = [];
    const self = {
      location: { origin: "https://foreman.local" },
      addEventListener: (type: string, fn: (e: unknown) => void) => void (listeners[type] = fn),
      registration: {
        showNotification: async (title: string, o: { body: string; data: { url: string } }) => void shown.push([title, o]),
      },
      clients: { matchAll: async () => [], openWindow: async (url: string) => void opened.push(url) },
    };
    new Function("self", swSource.replace("__SHELL__", "[]"))(self);
    const fire = async (type: string, event: object) => {
      let done: Promise<unknown> = Promise.resolve();
      listeners[type]({ ...event, waitUntil: (p: Promise<unknown>) => void (done = p) });
      await done;
    };
    return { fire, shown, opened };
  }

  it("shows what the server sent, and something even when it can't read it", async () => {
    const w = worker();
    await w.fire("push", {
      data: { json: () => ({ web_push: 8030, notification: { title: "Sim: print finished", body: "a.gcode" } }) },
    });
    await w.fire("push", { data: null });
    expect(w.shown.map(([t, o]) => [t, o.body])).toEqual([
      ["Sim: print finished", "a.gcode"],
      ["Foreman", ""],
    ]);
  });

  it("alerts again when a notification replaces one with the same tag", async () => {
    const w = worker();
    await w.fire("push", { data: { json: () => ({ notification: { title: "t", tag: "foreman-test" } }) } });
    await w.fire("push", { data: null });
    // Without a tag, asking to renotify makes showNotification throw.
    expect(w.shown.map(([, o]) => (o as { renotify?: boolean }).renotify)).toEqual([true, false]);
  });

  it("opens only its own pages from a notification", async () => {
    const w = worker();
    const click = (url: string) => w.fire("notificationclick", { notification: { close: () => {}, data: { url } } });
    await click("https://foreman.local/attention");
    await click("https://elsewhere.example/steal");
    expect(w.opened).toEqual(["https://foreman.local/attention", "https://foreman.local/attention"]);
  });
});
