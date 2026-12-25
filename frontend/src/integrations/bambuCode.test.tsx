// @vitest-environment jsdom
/** The code field shows wherever a Bambu sign-in waits for its code, and takes a spaced paste. */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { BambuAccountView } from "../api/bambu";
import type { ModelDetail } from "../api/types/ModelDetail";
import ModelInspector from "../models/ModelInspector";
import { useAccounts } from "../models/useModelsContext";
import BambuCloudSettings from "./BambuCloudSettings";

(globalThis as unknown as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock("../hooks/useMediaQuery", () => ({ usePhone: () => true }));

const DETAIL: ModelDetail = {
  card: {
    site: "makerworld", id: "1", title: "Test", url: "https://makerworld.com/models/1", cover: null,
    designer: { name: "D", id: null, url: null, avatar: null }, licence: null, downloads: null, likes: null,
    prints: null, published_at: null, nsfw: false, paid: false, in_library: false,
  },
  model_id: null, description_html: "", images: [], tags: [], categories: [], licence: null,
  updated_at: null, variants: [], default_variant: null, review_count: null,
};

let host: HTMLDivElement;
let root: Root;
let account: BambuAccountView | null;
let sentCode: string | null;

const acct = (p: Partial<BambuAccountView>): BambuAccountView => ({
  id: 1, label: "Mine", region: "global", email: "a@example.com", has_token: false, token_expires_at: null,
  last_ok_at: null, last_error: null, token_rejected_at: null, printer_count: 0, created_at: "2026-11-18T00:00:00Z",
  state: "signed_out", days_left: null, code_channel: null, makerworld_use: false, makerworld_daily_limit: null,
  user_id: 1, ...p,
});

function reply(path: string, init?: RequestInit): unknown {
  const post = init?.method === "POST";
  if (path.endsWith("/signin")) {
    // As the server does: an account with a token keeps that token's state.
    account = { ...account!, code_channel: "email", state: account!.has_token ? account!.state : "code_required" };
    return account;
  }
  if (path.endsWith("/code")) {
    sentCode = (JSON.parse(String(init?.body)) as { code: string }).code;
    account = acct({ has_token: true, state: "connected" });
    return account;
  }
  if (path.endsWith("/bambu/accounts")) {
    if (post) account = acct({});
    return post ? account : account ? [account] : [];
  }
  if (path.endsWith("/devices")) return { devices: [] };
  if (path.endsWith("/usage")) return [];
  if (path.endsWith("/settings")) return { makerworld_default: null };
  if (path.endsWith("/status")) return { usable: false, sign_in: null };
  return DETAIL;
}

beforeEach(() => {
  account = null;
  sentCode = null;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => Response.json(reply(new URL(url, "http://x").pathname, init))));
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
  vi.unstubAllGlobals();
});

const settle = () => act(async () => { await new Promise((r) => setTimeout(r, 20)); });
const codeField = () => host.querySelector<HTMLInputElement>('input[autocomplete="one-time-code"]');
async function type(sel: string, value: string) {
  const el = host.querySelector<HTMLInputElement>(sel);
  if (!el) throw new Error(`no ${sel}`);
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(el, value);
    el.dispatchEvent(new Event("input", { bubbles: true }));
  });
}
async function press(name: string) {
  const b = [...host.querySelectorAll("button")].find((x) => x.textContent === name);
  if (!b) throw new Error(`no button ${name}`);
  await act(async () => b.click());
  await settle();
}
async function enterCode() {
  expect(codeField()).not.toBeNull();
  expect(codeField()!.hasAttribute("maxlength")).toBe(false); // it would cut a spaced paste
  await type('input[autocomplete="one-time-code"]', "123 456");
  expect(codeField()!.value).toBe("123456");
  await press("Verify");
  expect(sentCode).toBe("123456");
  expect(codeField()).toBeNull();
}

function Model() {
  return (
    <ModelInspector
      target={{ site: "makerworld", id: "1" }} card={null} fleet={[]} accounts={useAccounts()}
      imports={{} as never} canImport onClose={() => {}} onDesigner={() => {}}
    />
  );
}
async function mount(el: React.ReactNode) {
  await act(async () => root.render(<MemoryRouter>{el}</MemoryRouter>));
  await settle();
}

it.each(["connected", "expiring", "expired", "error"] as const)("signing in again while %s asks for the code", async (state) => {
  account = acct({ has_token: true, state });
  await mount(<BambuCloudSettings />);
  await press("Re-authenticate");
  await type('input[type="password"]', "pw");
  await press("Sign in");
  expect(host.textContent).toContain("Code needed");
  await enterCode();
  expect(host.textContent).toContain("Connected");
});

it("a model page asks for a pending code while the old token still counts as signed in", async () => {
  account = acct({ has_token: true, state: "connected", code_channel: "email" });
  await mount(<Model />);
  expect(host.textContent).toContain("Pick a print profile"); // Import stays available
  await enterCode();
});

it("signing in from a model page asks for the code there", async () => {
  await mount(<Model />);
  await press("Sign in with Bambu");
  await type('input[type="email"]', "a@example.com");
  await type('input[type="password"]', "pw");
  await press("Sign in");
  await enterCode();
});

it("a model page opened while a code is pending asks for it, and can start over", async () => {
  account = acct({ state: "code_required", code_channel: "email" });
  await mount(<Model />);
  expect(codeField()).not.toBeNull();
  await press("Start over");
  await type('input[type="password"]', "pw");
  await press("Sign in");
  await enterCode();
});
