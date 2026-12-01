/** Calibration (task 5.4, W10): skew per printer, shrinkage per filament. */
import { request } from "./client";
import type { CalModel } from "./types/CalModel";
import type { FlowSaved } from "./types/FlowSaved";
import type { LibraryEntry } from "./types/LibraryEntry";
import type { MacroPatch } from "./types/MacroPatch";
import type { Plane } from "./types/Plane";
import type { PlaneMeasure } from "./types/PlaneMeasure";
import type { PlaneSkew } from "./types/PlaneSkew";
import type { ShrinkageInput } from "./types/ShrinkageInput";
import type { ShrinkageRecord } from "./types/ShrinkageRecord";
import type { ShrinkageResult } from "./types/ShrinkageResult";
import type { ShrinkFilament } from "./types/ShrinkFilament";
import type { ShrinkSaved } from "./types/ShrinkSaved";
import type { SkewApplied } from "./types/SkewApplied";
import type { SkewPreview } from "./types/SkewPreview";
import type { SkewPrinter } from "./types/SkewPrinter";
import type { SkewRecord } from "./types/SkewRecord";
import type { StarSlice } from "./types/StarSlice";

export type {
  CalModel, MacroPatch, Plane, PlaneMeasure, PlaneSkew, ShrinkageInput, ShrinkageRecord, ShrinkageResult, ShrinkFilament,
  ShrinkSaved, SkewApplied, SkewPreview, SkewPrinter, SkewRecord, FlowSaved, StarSlice,
};

export const calibrationApi = {
  models: () => request<CalModel[]>("GET", "/api/calibration/models"),
  /** Puts the star's STL in the Library folder `Calibration` (for slicing). */
  modelToLibrary: (id: string) => request<LibraryEntry>("POST", `/api/calibration/models/${id}/library`),
  /** Sliced copies of the star in the Library, newest first. */
  modelSliced: (id: string) => request<LibraryEntry[]>("GET", `/api/calibration/models/${id}/sliced`),
  /** Line width and flow ratio embedded in those sliced copies, same order. */
  sliceSettings: (id: string) => request<StarSlice[]>("GET", `/api/calibration/models/${id}/slice-settings`),
  /** Writes the flow ratio into the filament's orcaslicer_config. */
  saveFlow: (filamentId: number, flowRatio: number) =>
    request<FlowSaved>("POST", `/api/calibration/flow/${filamentId}`, { flow_ratio: flowRatio }),
  skewPrinters: () => request<SkewPrinter[]>("GET", "/api/calibration/skew"),
  skewPreview: (planes: PlaneMeasure[]) => request<SkewPreview>("POST", "/api/calibration/skew/preview", { planes }),
  saveMeasurement: (printerId: number, planes: PlaneMeasure[]) =>
    request<SkewRecord>("POST", `/api/calibration/skew/${printerId}/measurements`, { planes }),
  /** Sends SET_SKEW, SKEW_PROFILE SAVE=foreman, SAVE_CONFIG — only from the owner's Apply button. */
  apply: (printerId: number, recordId: number) =>
    request<SkewApplied>("POST", `/api/calibration/skew/${printerId}/apply`, { record_id: recordId, confirm_restart: true }),
  /** Sends SET_SKEW CLEAR=1 — only from the owner's button. */
  clear: (printerId: number) => request<{ sent: string }>("POST", `/api/calibration/skew/${printerId}/clear`, {}),
  macrosPreview: (printerId: number) => request<MacroPatch>("GET", `/api/calibration/skew/${printerId}/macros`),
  macrosApply: (printerId: number, patch: MacroPatch, restart: boolean) =>
    request<{ written: string[]; restarted: boolean }>("POST", `/api/calibration/skew/${printerId}/macros`, {
      approved: patch.files.map((f) => ({ path: f.path, sha: f.sha })),
      restart,
    }),
  shrinkFilaments: () => request<ShrinkFilament[]>("GET", "/api/calibration/shrinkage"),
  shrinkPreview: (input: ShrinkageInput) => request<ShrinkageResult>("POST", "/api/calibration/shrinkage/preview", input),
  saveShrinkage: (filamentId: number, input: ShrinkageInput, printerId: number | null) =>
    request<ShrinkSaved>("POST", `/api/calibration/shrinkage/${filamentId}`, { input, printer_id: printerId }),
};
