/** Bambu Cloud accounts + sign-in (doc 07 §B). The token never reaches the browser. */
import { request } from "./client";
import type { AccountState } from "./types/AccountState";
import type { BambuAccountView } from "./types/BambuAccountView";
import type { CloudDevice } from "./types/CloudDevice";
import type { CodeChannel } from "./types/CodeChannel";
import type { CreateBambuAccount } from "./types/CreateBambuAccount";
import type { DeviceList } from "./types/DeviceList";
import type { DeviceRow } from "./types/DeviceRow";
import type { LinkResult } from "./types/LinkResult";
import type { CloudHistory } from "./types/CloudHistory";
import type { CloudTask } from "./types/CloudTask";
import type { Region } from "./types/Region";

export type {
  AccountState,
  BambuAccountView,
  CloudDevice,
  CloudHistory,
  CloudTask,
  CodeChannel,
  CreateBambuAccount,
  DeviceRow,
  LinkResult,
  Region,
};

const base = "/api/bambu/accounts";

/** Sign-in calls shared by the shared accounts (Settings → Integrations) and a person's own
 *  (Settings → Model sites); the server checks who may touch which. */
function accountCalls(base: string) {
  return {
    list: () => request<BambuAccountView[]>("GET", base),
    create: (body: CreateBambuAccount) => request<BambuAccountView>("POST", base, body),
    remove: (id: number) => request<void>("DELETE", `${base}/${id}`),
    signin: (id: number, password: string) => request<BambuAccountView>("POST", `${base}/${id}/signin`, { password }),
    code: (id: number, code: string) => request<BambuAccountView>("POST", `${base}/${id}/code`, { code }),
    token: (id: number, token: string) => request<BambuAccountView>("POST", `${base}/${id}/token`, { token }),
    /** "Use for MakerWorld downloads" and the daily limit (doc 24 W6, W12). */
    makerworld: (id: number, body: { use_for_makerworld?: boolean | null; daily_limit?: number | null }) =>
      request<BambuAccountView>("PUT", `${base}/${id}/makerworld`, body),
  };
}

export type AccountCalls = ReturnType<typeof accountCalls>;

/** The signed-in person's own Bambu accounts (My account): theirs alone, for MakerWorld. */
export const myBambuApi: AccountCalls = accountCalls("/api/me/bambu/accounts");

export const bambuApi = {
  ...accountCalls(base),
  devices: (id: number) => request<DeviceList>("GET", `${base}/${id}/devices`).then((d) => d.devices),
  /** Attach the device to the printer with its serial, or create one. */
  link: (id: number, serial: string) =>
    request<LinkResult>("POST", `${base}/${id}/devices/${encodeURIComponent(serial)}/link`),
  unlink: (id: number, serial: string) =>
    request<void>("DELETE", `${base}/${id}/devices/${encodeURIComponent(serial)}/link`),
  /** Read-only cloud print history of a linked printer. */
  history: (printerId: number) => request<CloudHistory>("GET", `/api/printers/${printerId}/cloud-history`),
};
