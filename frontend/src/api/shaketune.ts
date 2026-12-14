/** Shake&Tune history (doc 15). Reading only; nothing here moves a printer. */
import { request } from "./client";
import { signedUrl } from "./conn";
import type { ShakeTuneCompared } from "./types/ShakeTuneCompared";
import type { ShakeTuneTrends } from "./types/ShakeTuneTrends";
import type { ShakeTuneKind } from "./types/ShakeTuneKind";
import type { ShakeTuneOverview } from "./types/ShakeTuneOverview";
import type { ShakeTunePatch } from "./types/ShakeTunePatch";
import type { ShakeTuneRun } from "./types/ShakeTuneRun";
import type { ShakeTuneRunDetail } from "./types/ShakeTuneRunDetail";
import type { ShakeTuneScan } from "./types/ShakeTuneScan";
import type { ShakeTuneSettings } from "./types/ShakeTuneSettings";

export type { ShakeTuneCompared, ShakeTuneTrends, ShakeTuneKind,ShakeTuneOverview, ShakeTunePatch, ShakeTuneRun, ShakeTuneRunDetail, ShakeTuneScan };

export const shaketuneApi = {
  overview: () => request<ShakeTuneOverview>("GET", "/api/shaketune/overview"),
  runs: (printerId?: number) => request<ShakeTuneRun[]>("GET", `/api/shaketune/runs${printerId ? `?printer=${printerId}` : ""}`),
  compare: (ids: number[]) => request<ShakeTuneCompared[]>("GET", `/api/shaketune/compare?ids=${ids.join(",")}`),
  trends: (printerId: number) => request<ShakeTuneTrends>("GET", `/api/shaketune/trends?printer=${printerId}`),
  run: (id: number) => request<ShakeTuneRunDetail>("GET", `/api/shaketune/runs/${id}`),
  update: (id: number, patch: ShakeTunePatch) => request<ShakeTuneRunDetail>("PATCH", `/api/shaketune/runs/${id}`, patch),
  recompute: (id: number) => request<ShakeTuneRunDetail>("POST", `/api/shaketune/runs/${id}/recompute`, {}),
  scan: (printerId: number) => request<ShakeTuneScan>("POST", `/api/printers/${printerId}/shaketune/scan`, {}),
  saveSettings: (s: ShakeTuneSettings) => request<ShakeTuneSettings>("PUT", "/api/shaketune/settings", s),
  graphUrl: (id: number) => signedUrl(`/api/shaketune/runs/${id}/png`),
  rawUrl: (id: number) => signedUrl(`/api/shaketune/runs/${id}/raw`),
};
