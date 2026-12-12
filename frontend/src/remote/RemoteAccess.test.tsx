// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { remoteApi, type RemoteAccess as Overview } from "../api/remote";
import RemoteAccess from "./RemoteAccess";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

const running: Overview = {
  state: "running",
  dns_name: "farm.tail1234.ts.net",
  tailnet: "tail1234.ts.net",
  magic_dns: true,
  https_certs: true,
  detail: null,
  url: "https://farm.tail1234.ts.net",
  port: 8123,
  serve_command: "tailscale serve --bg 8123",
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

async function show(overview: Overview) {
  vi.spyOn(remoteApi, "overview").mockResolvedValue(overview);
  await act(async () => root.render(<RemoteAccess />));
}
const button = (name: string) =>
  [...host.querySelectorAll("button")].find((b) => (b.getAttribute("aria-label") ?? b.textContent) === name)!;

describe("Remote access", () => {
  it("shows the name, the address and the serve command with the real port", async () => {
    await show(running);
    expect(host.textContent).toContain("✓ Connected");
    expect(host.textContent).toContain("farm.tail1234.ts.net");
    expect(host.textContent).toContain("https://farm.tail1234.ts.net");
    expect(host.textContent).toContain("tailscale serve --bg 8123");
    expect(host.querySelector('[data-testid="certs"]')?.textContent).toContain("Certificates are on");
  });

  it("copies the command", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    await show(running);
    await act(async () => button("Copy serve command").click());
    expect(writeText).toHaveBeenCalledWith("tailscale serve --bg 8123");
    expect(button("Copy serve command").textContent).toBe("Copied");
    vi.unstubAllGlobals();
  });

  it("says what to do without Tailscale and offers no address", async () => {
    await show({ ...running, state: "missing", dns_name: null, tailnet: null, url: null });
    expect(host.textContent).toContain("○ Not installed");
    expect(host.textContent).toContain("Install Tailscale on this machine");
    expect(host.textContent).not.toContain("Address for your phone");
  });

  it("shows what the check found", async () => {
    await show(running);
    vi.spyOn(remoteApi, "check").mockResolvedValue({
      ok: false,
      url: running.url,
      message: "Nothing is listening there. Run the serve command (step 3).",
    });
    await act(async () => button("Check").click());
    const status = host.querySelector('[role="status"]');
    expect(status?.textContent).toContain("✖ Failed");
    expect(status?.textContent).toContain("Nothing is listening there");
  });
});
