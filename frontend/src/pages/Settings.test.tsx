// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { media, stub } = vi.hoisted(() => ({
  media: { phone: false },
  // Sections are stubs: this test is about layout and routing only.
  stub: (name: string) => () => <section data-testid={name}>{name} body</section>,
}));
vi.mock("../hooks/useMediaQuery", () => ({ usePhone: () => media.phone }));
vi.mock("../settings/AppearanceSection", () => ({ default: stub("appearance") }));
vi.mock("../settings/PrintersSection", () => ({ default: stub("printers") }));
vi.mock("../slicer/ConnectSlicer", () => ({ SlicerSettings: stub("slicers") }));
vi.mock("../filament/FilamentSettings", () => ({ default: stub("filament") }));
vi.mock("../integrations/BambuCloudSettings", () => ({ default: stub("bambu") }));
vi.mock("../auth/SecuritySettings", () => ({ default: stub("security") }));
vi.mock("../settings/PeopleSection", () => ({ default: stub("people") }));
vi.mock("../backup/BackupSettings", () => ({ default: stub("backup") }));
vi.mock("../setup/RerunSetup", () => ({ default: stub("setup") }));
vi.mock("../desktop/AboutSettings", () => ({ AboutSettings: stub("about"), AppSettings: stub("app") }));

import Settings, { SETTINGS_SECTIONS } from "./Settings";
import { makePerms, PermsProvider } from "../auth/permissions";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLDivElement;
let root: Root;
let path = "";
function Where() {
  path = useLocation().pathname;
  return null;
}
beforeEach(() => {
  host = document.createElement("div");
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(() => {
  act(() => root.unmount());
  document.body.innerHTML = "";
  media.phone = false;
});

const open = (url: string) =>
  act(() =>
    root.render(
      <MemoryRouter initialEntries={[url]}>
        <Routes>
          <Route path="/settings/*" element={<Settings />} />
        </Routes>
        <Where />
      </MemoryRouter>,
    ),
  );
const shown = () => [...document.querySelectorAll("[data-testid]")].map((e) => e.getAttribute("data-testid"));
const links = () => [...document.querySelectorAll<HTMLAnchorElement>(".set-nav__link")];
const click = (el: Element | undefined | null) =>
  act(() => (el as HTMLElement).dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 })));

describe("Settings sections", () => {
  it("lists the sections in the agreed order", () => {
    expect(SETTINGS_SECTIONS.map((s) => s.label)).toEqual([
      "Appearance",
      "Model sites",
      "Printers",
      "Slicing",
      "Slicers",
      "Filament",
      "Integrations",
      "People",
      "Security & access",
      "Remote access",
      "Notifications",
      "Backup",
      "Setup",
      "About",
    ]);
  });

  it("a Viewer sees only their own sections; admin ones are not reachable", () => {
    const viewer = makePerms(
      {
        username: "anna",
        kind: "session",
        user_id: 2,
        display_name: "Anna",
        role: "viewer",
        role_label: "Viewer",
        permissions: ["fleet.view", "camera.view", "queue.view", "library.view", "filament.view", "self.notifications"],
        all_printers: true,
        printer_ids: [],
        expires_at: null,
        must_change_password: false,
      },
      null,
    );
    act(() =>
      root.render(
        <PermsProvider value={viewer}>
          <MemoryRouter initialEntries={["/settings/people"]}>
            <Routes>
              <Route path="/settings/*" element={<Settings />} />
            </Routes>
            <Where />
          </MemoryRouter>
        </PermsProvider>,
      ),
    );
    expect(links().map((a) => a.textContent)).toEqual(["Appearance", "Model sites", "Security & access", "Notifications", "About"]);
    // A typed URL to a section they can't use falls back to the first one.
    expect(path).toBe("/settings/appearance");
  });
});

describe("Settings on desktop", () => {
  it("/settings opens the first section", () => {
    open("/settings");
    expect(path).toBe("/settings/appearance");
    expect(shown()).toEqual(["appearance"]);
  });

  it("deep-links one section and marks it current in the list", () => {
    open("/settings/backup");
    expect(shown()).toEqual(["backup"]);
    expect(links()).toHaveLength(SETTINGS_SECTIONS.length);
    const cur = links().filter((a) => a.getAttribute("aria-current") === "page");
    expect(cur.map((a) => a.textContent)).toEqual(["Backup"]);
  });

  // One render per URL: MemoryRouter ignores new initialEntries on re-render.
  it.each(["security", "about"])("/settings/%s shows only that section", (id) => {
    open(`/settings/${id}`);
    expect(shown()).toEqual([id]);
  });

  it("clicking a section swaps the right side and the URL", () => {
    open("/settings/appearance");
    click(links().find((a) => a.textContent === "Printers"));
    expect(path).toBe("/settings/printers");
    expect(shown()).toEqual(["printers"]);
  });

  it("an unknown section falls back to the first", () => {
    open("/settings/nope");
    expect(path).toBe("/settings/appearance");
    expect(shown()).toEqual(["appearance"]);
  });
});

describe("Settings on phone", () => {
  it("/settings is the list, no section", () => {
    media.phone = true;
    open("/settings");
    expect(path).toBe("/settings");
    expect(links()).toHaveLength(SETTINGS_SECTIONS.length);
    expect(shown()).toEqual([]);
  });

  it("a section opens alone with a back button to the list", () => {
    media.phone = true;
    open("/settings/backup");
    expect(shown()).toEqual(["backup"]);
    expect(links()).toHaveLength(0);
    const back = [...document.querySelectorAll("button")].find((b) => b.textContent?.includes("Settings"));
    click(back);
    expect(path).toBe("/settings");
    expect(shown()).toEqual([]);
    expect(links()).toHaveLength(SETTINGS_SECTIONS.length);
  });
});
