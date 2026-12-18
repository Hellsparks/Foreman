/** Slicing with OrcaSlicer (`/api/slicing/*`, docs/slicer.md). */
import { request } from "./client";
import type { GcodeView } from "./types/GcodeView";
import type { ImportReport } from "./types/ImportReport";
import type { PrinterGcode } from "./types/PrinterGcode";
import type { MappedPrinter } from "./types/MappedPrinter";
import type { MappingView } from "./types/MappingView";
import type { OrcaStatus } from "./types/OrcaStatus";
import type { PresetEntry } from "./types/PresetEntry";
import type { PrinterMapping } from "./types/PrinterMapping";
import type { ProcessList } from "./types/ProcessList";
import type { SaveRequest } from "./types/SaveRequest";
import type { QueuePlatesRequest } from "./types/QueuePlatesRequest";
import type { QueuePlatesResult } from "./types/QueuePlatesResult";
import type { SettingsRequest } from "./types/SettingsRequest";
import type { SettingsSchema } from "./types/SettingsSchema";
import type { SettingValue } from "./types/SettingValue";
import type { SliceJobInfo } from "./types/SliceJobInfo";
import type { SliceRequest } from "./types/SliceRequest";
import type { SlicingStatus } from "./types/SlicingStatus";
import type { SwatchRequest } from "./types/SwatchRequest";

export type {
  GcodeView,
  PrinterGcode,
  MappedPrinter,
  MappingView,
  OrcaStatus,
  PresetEntry,
  PrinterMapping,
  ProcessList,
  SettingValue,
  SettingsSchema,
  SliceJobInfo,
  SliceRequest,
};

const nz = (n?: number | null) => (n != null ? `?nozzle=${encodeURIComponent(String(n))}` : "");

let schemaCache: Promise<SettingsSchema> | null = null;

export const slicing = {
  status: () => request<SlicingStatus>("GET", "/api/slicing/status"),
  rescan: () => request<OrcaStatus>("POST", "/api/slicing/rescan"),
  setOrcaPath: (orca_path: string) => request<OrcaStatus>("PUT", "/api/slicing/config", { orca_path }),
  presets: () => request<PresetEntry[]>("GET", "/api/slicing/presets"),
  /** Copy the presets from the OrcaSlicer on this computer (read only). */
  importPresets: () => request<ImportReport>("POST", "/api/slicing/presets/import"),
  /** A preset file (.json) or bundle (.orca_printer / .orca_filament / .zip). */
  uploadPreset: (file: File) =>
    request<ImportReport>("POST", `/api/slicing/presets/upload?name=${encodeURIComponent(file.name)}`, undefined, file),
  mappings: () => request<MappedPrinter[]>("GET", "/api/slicing/printers"),
  mapping: (printerId: number) => request<MappingView>("GET", `/api/slicing/printers/${printerId}`),
  putMapping: (printerId: number, m: PrinterMapping) =>
    request<MappingView>("PUT", `/api/slicing/printers/${printerId}`, m),
  deleteMapping: (printerId: number, nozzle?: number) =>
    request<MappingView>("DELETE", `/api/slicing/printers/${printerId}${nz(nozzle)}`),
  /** The printer's start/end G-code, its preset's, its Klipper macros and a fix. Runs Orca. */
  gcode: (printerId: number, nozzle?: number | null) =>
    request<GcodeView>("GET", `/api/slicing/printers/${printerId}/gcode${nz(nozzle)}`),
  /** Save the printer's own start/end G-code (null / empty: the preset's). */
  putGcode: (printerId: number, g: PrinterGcode) => request<GcodeView>("PUT", `/api/slicing/printers/${printerId}/gcode`, g),
  processes: (printerId: number, nozzle?: number | null) =>
    request<ProcessList>("GET", `/api/slicing/printers/${printerId}/processes${nz(nozzle)}`),
  /** Every merged value (machine + process + filaments + overrides). Runs Orca: about a second. */
  settings: (req: SettingsRequest) => request<SettingValue[]>("POST", "/api/slicing/settings", req),
  schema: () => (schemaCache ??= request<SettingsSchema>("GET", "/api/slicing/schema").catch((e) => {
    schemaCache = null;
    throw e;
  })),
  jobs: () => request<SliceJobInfo[]>("GET", "/api/slicing/jobs"),
  job: (id: string) => request<SliceJobInfo>("GET", `/api/slicing/jobs/${id}`),
  start: (req: SliceRequest) => request<SliceJobInfo>("POST", "/api/slicing/jobs", req),
  cancel: (id: string) => request<SliceJobInfo>("POST", `/api/slicing/jobs/${id}/cancel`),
  discard: (id: string) => request<SliceJobInfo>("DELETE", `/api/slicing/jobs/${id}`),
  /** Every plate as its own print (saves first), optionally as a Project. */
  queuePlates: (id: string, body: QueuePlatesRequest) =>
    request<QueuePlatesResult>("POST", `/api/slicing/jobs/${id}/queue-plates`, body),
  save: (id: string, body: SaveRequest = { format: null, folder: null }) =>
    request<SliceJobInfo>("POST", `/api/slicing/jobs/${id}/save`, body),
  gcodePath: (id: string, plate: number) => `/api/slicing/jobs/${id}/gcode?plate=${plate}`,
  /** A plate's G-code read into the G-code view's binary toolpath. */
  toolpathPath: (id: string, plate: number) => `/api/slicing/jobs/${id}/toolpath?plate=${plate}`,
  swatch: (req: SwatchRequest) => request<SliceJobInfo>("POST", "/api/slicing/swatch", req),
};
