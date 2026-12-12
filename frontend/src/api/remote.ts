/** Settings → Remote access (read-only on the server side). */
import { request } from "./client";
import type { RemoteAccess } from "./types/RemoteAccess";
import type { RemoteCheck } from "./types/RemoteCheck";

export type { RemoteAccess, RemoteCheck };

export const remoteApi = {
  overview: () => request<RemoteAccess>("GET", "/api/remote-access"),
  /** The server asks itself through the ts.net address; can take 30 s the first time. */
  check: () => request<RemoteCheck>("POST", "/api/remote-access/check"),
};
