/** Phone notifications (Web Push): the server's key and the subscribed devices. */
import { request } from "./client";
import type { NewPushDevice } from "./types/NewPushDevice";
import type { PushDevice } from "./types/PushDevice";
import type { PushOverview } from "./types/PushOverview";

export type { NewPushDevice, PushDevice, PushOverview };

export const pushApi = {
  overview: () => request<PushOverview>("GET", "/api/push"),
  subscribe: (device: NewPushDevice) => request<PushDevice>("POST", "/api/push/subscriptions", device),
  setEvents: (id: number, events: string[]) => request<PushDevice>("PATCH", `/api/push/subscriptions/${id}`, { events }),
  remove: (id: number) => request<void>("DELETE", `/api/push/subscriptions/${id}`),
  test: (id: number) => request<void>("POST", `/api/push/subscriptions/${id}/test`),
};
