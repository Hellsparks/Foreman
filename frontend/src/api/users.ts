/** People, roles and permissions (doc 22 phase 1). */
import { request as req } from "./client";
import { getConnection } from "./conn";
import type { AuditEvent } from "./types/AuditEvent";
import type { Invite } from "./types/Invite";
import type { LinkInfo } from "./types/LinkInfo";
import type { Role } from "./types/Role";
import type { User } from "./types/User";

export type { AuditEvent, Invite, LinkInfo, Role, User };

/** `GET /api/auth/me`: who is signed in and what they may do. */
export interface Me {
  username: string;
  kind: "session" | "api_key";
  user_id: number | null;
  display_name: string;
  role: Role;
  role_label: string;
  /** Permission ids, e.g. `print.start`. */
  permissions: string[];
  all_printers: boolean;
  printer_ids: number[];
  expires_at: string | null;
  must_change_password: boolean;
}

export interface PermissionDef {
  id: string;
  group: string;
  label: string;
}

export interface RoleDef {
  id: Role;
  label: string;
  rank: number;
  permissions: string[];
}

export interface Catalogue {
  permissions: PermissionDef[];
  roles: RoleDef[];
}

export interface PeopleList {
  users: User[];
  invites: Invite[];
  assignable_roles: Role[];
  me: number | null;
}

/** An invite or reset link, shown once. */
export interface LinkResult {
  url: string;
  qr_svg: string | null;
  /** Unix seconds. */
  expires_at: number;
  invite?: Invite | null;
}

/** Where the person's phone should open the link: the server's own address. */
function baseUrl(): string {
  const b = getConnection().base;
  return b || window.location.origin;
}

export interface SessionResponse {
  username: string;
  expires_at: number;
  token?: string;
  must_change_password?: boolean;
}

export const usersApi = {
  me: () => req<Me>("GET", "/api/auth/me", undefined, undefined, false),
  catalogue: () => req<Catalogue>("GET", "/api/auth/roles"),
  list: () => req<PeopleList>("GET", "/api/users"),
  create: (body: { username: string; display_name: string; password: string; role: Role; expires_at?: string | null }) =>
    req<User>("POST", "/api/users", body),
  update: (
    id: number,
    body: { display_name?: string; role?: Role; disabled?: boolean; expires_at?: string | null },
  ) => req<User>("PATCH", `/api/users/${id}`, body),
  remove: (id: number) => req<void>("DELETE", `/api/users/${id}`),
  resetLink: (id: number) => req<LinkResult>("POST", `/api/users/${id}/reset`, { base_url: baseUrl() }),
  signOut: (id: number) => req<{ signed_out: number }>("POST", `/api/users/${id}/sign-out`),
  invite: (body: { display_name: string; role: Role; access_ends?: string | null }) =>
    req<LinkResult>("POST", "/api/users/invites", { ...body, base_url: baseUrl() }),
  renewInvite: (id: number) => req<LinkResult>("POST", `/api/users/invites/${id}/renew`, { base_url: baseUrl() }),
  cancelInvite: (id: number) => req<void>("DELETE", `/api/users/invites/${id}`),
  // Open: the person has no session yet.
  linkInfo: (token: string) => req<LinkInfo>("POST", "/api/auth/link", { token }, undefined, false),
  redeem: (body: { token: string; username?: string; password: string; remember: boolean; return_token?: boolean }) =>
    req<SessionResponse>("POST", "/api/auth/link/redeem", body, undefined, false),
  // Myself
  changePassword: (current: string, next: string) =>
    req<{ ok: boolean }>("POST", "/api/auth/password", { current, new: next }),
  signOutOthers: () => req<{ signed_out: number }>("POST", "/api/auth/sign-out-everywhere"),
  audit: (q: { user_id?: number; before?: number; limit?: number } = {}) => {
    const p = new URLSearchParams();
    Object.entries(q).forEach(([k, v]) => v != null && p.set(k, String(v)));
    const qs = p.toString();
    return req<AuditEvent[]>("GET", `/api/audit${qs ? `?${qs}` : ""}`);
  },
};
