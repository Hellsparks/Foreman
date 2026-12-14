// @vitest-environment jsdom
/** Dismiss against the server's real answer: 204 with no body. */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { AttentionItem } from "../api/client";
import AttentionList from "./AttentionList";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const item: AttentionItem = { id: 7, printer_id: null, kind: "error", title: "Heater fault", body: null, created_at: "2026-01-01 00:00:00" };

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
  vi.unstubAllGlobals();
});

it("removes a dismissed item and shows no error", async () => {
  const fetch = vi.fn((_url: string, _init?: RequestInit) => Promise.resolve(new Response(null, { status: 204 })));
  vi.stubGlobal("fetch", fetch);
  const onResolved = vi.fn();
  act(() =>
    root.render(
      <MemoryRouter>
        <AttentionList items={[item]} onResolved={onResolved} />
      </MemoryRouter>,
    ),
  );
  const dismiss = [...host.querySelectorAll("button")].find((b) => b.textContent === "Dismiss");
  await act(async () => {
    dismiss?.click();
    await new Promise((r) => setTimeout(r, 0));
  });
  expect(fetch.mock.calls[0][0]).toContain("/api/attention/7/dismiss");
  expect(onResolved).toHaveBeenCalledWith(7);
  expect(host.querySelector('[role="alert"]')).toBeNull();
});
