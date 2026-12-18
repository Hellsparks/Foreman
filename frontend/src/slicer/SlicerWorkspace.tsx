/**
 * The slicer workspace (approved mock "Slicer"): one near-fullscreen popup in three
 * stages. Prepare: a 400 px left panel (printer, nozzle, parts and filament, print
 * settings) beside the 3D view with the printer's bed to scale; Slicing: Orca's
 * progress over the view; Result: the G-code preview, what it takes, Save / Send.
 * Nothing goes to a printer unless Send is pressed (the normal Send dialog, with its
 * guards). Phone: full screen, the panel becomes a bottom sheet.
 */
import { lazy, Suspense, useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { api, getBytes, type PrinterWithStatus } from "../api/client";
import { lib, type LibraryEntry } from "../api/library";
import { slicing, type MappingView, type ProcessList, type SettingsSchema, type SliceJobInfo } from "../api/slicing";
import { spools as spoolsApi, type LoadedSlot, type SpoolRow } from "../api/spools";
import type { PrinterStatus } from "../api/types/PrinterStatus";
import { useEventStream } from "../hooks/useEventStream";
import { usePhone } from "../hooks/useMediaQuery";
import { useSend } from "../send/SendProvider";
import { FilamentSwatch, ProgressBar } from "../ui";
import { OverlayPortal } from "../ui/Popover";
import Checkbox from "../ui/Checkbox";
import Select from "../ui/Select";
import { parseScene } from "../viewer/scene";
import { isModelName, isStlName } from "./models";
import RemapPanel from "./RemapPanel";
import SpoolSearch from "./SpoolSearch";
import type { PrinterLimits, SpoolWant } from "./spoolSearch";
import type { SlicerOpen } from "./SlicerProvider";
import { createPrepareStage, type PrepareStage } from "./prepareStage";
import {
  arrange,
  bedOf,
  changeList,
  closeNeedsAsk,
  COMMON,
  duration,
  effective,
  filamentPicks,
  fitProblem,
  flatFaces,
  gramsPerFilament,
  isTempMixError,
  autoMatch,
  filKey,
  filLabel,
  groupFilaments,
  type AutoPick,
  missingFilaments,
  pickQuality,
  plateChecks,
  type FilWant,
  sendTarget,
  groundOf,
  IDENTITY,
  largestFace,
  layOn,
  resetKeys,
  rowChanged,
  rowText,
  sceneTriangles,
  viewColour,
  setValues,
  sizeAfter,
  sortPrinters,
  suggestionOf,
  SUGGESTED_BY,
  autoMapOf,
  stageOf,
  stepValue,
  summary,
  tabChanges,
  TABS,
  text,
  turn,
  type Bed,
  type CommonRow,
  type FilChoice,
  type PrinterChoice,
  type Rot,
  type Tab,
  type Values,
} from "./slicerLogic";
import "./SlicerWorkspace.css";

const GcodeView = lazy(() => import("../viewer/gcode/GcodeView"));

interface Part {
  key: number;
  libraryId: number;
  name: string;
  stl: boolean;
  tri: Float32Array | null;
  colour: string | null;
  rot: Rot;
  /** "as modelled" / "on the face you clicked" / "largest face down". */
  face: string;
  copies: number;
  fil: FilChoice;
  error?: string;
  /** 3MF plates that have parts (from the preview). */
  plates?: number[];
  /** A multi-plate 3MF: each plate's triangles and name, for the plate tabs. */
  plateTris?: Record<number, Float32Array>;
  plateNames?: Record<number, string>;
  /** Per plate, the file's filaments it prints with (1-based; supports included). */
  plateFils?: Record<number, number[]>;
  /** Per triangle of `tri` (and of each plate's triangles), the file filament it prints with. */
  triFils?: Uint8Array;
  plateTriFils?: Record<number, Uint8Array>;
  /** A 3MF project's own filaments (more than one), and what the person picked for each. */
  projWants?: FilWant[];
  projFils?: FilChoice[];
  /** Per file filament: the person chose its slot themselves (a different material is fine). */
  projOk?: boolean[];
  /** Slice only the geometry of `plate`: OrcaSlicer can't open the project. */
  modelOnly?: boolean;
  plate?: number;
}

interface Props {
  start: SlicerOpen;
  /** Files dropped while open. */
  more: { ids: number[]; n: number } | null;
  statusOf: (id: number) => PrinterStatus | null;
  onClose: () => void;
  onToast: (text: string) => void;
}

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));
let partKey = 0;
/** Where parts are laid out before a printer (and its bed) is known. */
const PREVIEW_BED: Bed = { width: 256, depth: 256, height: null };

const STATE_WORD: Record<string, string> = { idle: "Idle", printing: "Printing", paused: "Paused", error: "Error", offline: "Offline" };

function stateText(p: PrinterWithStatus, st: PrinterStatus | null): string {
  const s = st ?? p.status;
  const word = STATE_WORD[s?.state ?? "offline"] ?? s?.state ?? "Offline";
  if (s && (s.state === "printing" || s.state === "paused") && s.remaining_time) return `${word} · free in ${duration(s.remaining_time)}`;
  return word;
}

function slotColour(s: LoadedSlot): string[] {
  const sp = s.spool;
  if (sp) return sp.multi_color_hexes.length ? sp.multi_color_hexes : sp.color_hex ? [sp.color_hex] : [];
  const c = s.tray?.color?.replace(/^#/, "").slice(0, 6);
  return c ? [c] : [];
}

// The quality picked last for a printer + nozzle, kept in this browser.
const qualityKey = (printerId: number, nozzle: number) => `foreman.slicer.quality.${printerId}.${nozzle}`;
function lastQuality(printerId: number, nozzle: number): string | null {
  try {
    return localStorage.getItem(qualityKey(printerId, nozzle));
  } catch {
    return null;
  }
}
function rememberQuality(printerId: number, nozzle: number, process: string) {
  try {
    localStorage.setItem(qualityKey(printerId, nozzle), process);
  } catch {
    // Private mode: nothing kept.
  }
}

function slotName(s: LoadedSlot): string {
  return s.spool?.name ?? s.tray?.material ?? "Empty";
}

export default function SlicerWorkspace({ start, more, statusOf, onClose, onToast }: Props) {
  const phone = usePhone();
  const titleId = useId();
  const { openSend } = useSend();

  // ── data ──
  const [printers, setPrinters] = useState<PrinterWithStatus[]>([]);
  const [mapped, setMapped] = useState<Set<number>>(new Set());
  /** Each printer's nozzle sizes and profiles (suggestions for the ones not set up). */
  const [views, setViews] = useState<Record<number, MappingView>>({});
  const [orca, setOrca] = useState<string>("");
  const [schema, setSchema] = useState<SettingsSchema | null>(null);
  const [printerId, setPrinterId] = useState<number | null>(start.printerId ?? null);
  const [view, setView] = useState<MappingView | null>(null);
  const [nozzle, setNozzle] = useState<number | null>(null);
  const [procs, setProcs] = useState<ProcessList | null>(null);
  /** Which printer and nozzle `procs` belongs to: no request mixes one printer with another's quality. */
  const [procsFor, setProcsFor] = useState("");
  const [process, setProcess] = useState<string | null>(start.process ?? null);
  const [base, setBase] = useState<Values>({});
  const [bed, setBed] = useState<Bed | null>(null);
  const [slots, setSlots] = useState<LoadedSlot[]>([]);
  const [stock, setStock] = useState<SpoolRow[] | null>(null);
  /** The printer's hottest nozzle (°C), for the spool search: what it can print. */
  const [maxNozzleTemp, setMaxNozzleTemp] = useState<number | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    setMaxNozzleTemp(null);
    if (printerId != null)
      api.getCapabilities(Number(printerId)).then(
        (c) => live && setMaxNozzleTemp(c.max_nozzle_temp ?? null),
        () => {},
      );
    return () => {
      live = false;
    };
  }, [printerId]);

  // ── edit state ──
  const [parts, setParts] = useState<Part[]>([]);
  const [sel, setSel] = useState(0);
  const [overrides, setOverrides] = useState<Values>(start.overrides ?? {});
  const [tab, setTab] = useState<Tab>("support");
  const [allOpen, setAllOpen] = useState(false);
  /** The file filament being remapped or loaded (0-based), if any. */
  const [remap, setRemap] = useState<string | null>(null);
  const [faceTool, setFaceTool] = useState(false);
  const [arrangeOn, setArrangeOn] = useState(true);
  const [orient, setOrient] = useState(false);
  /** The person's pick for each file filament (by `filKey`), shared by every part printing it. */
  const [groupPicks, setGroupPicks] = useState<Record<string, FilChoice>>({});
  /** File filaments the person mapped themselves (a different material is then fine). */
  const [groupOk, setGroupOk] = useState<Record<string, boolean>>({});
  /** The 3D view in the file's own colours instead of what is loaded. */
  const [asDesigned, setAsDesigned] = useState(false);
  const lookToggle = (where: "panel" | "view") => (
    <span className={`slx-look${where === "view" ? " slx-look--view" : ""}`} role="group" aria-label={where === "view" ? "Colours in the view" : "Colours shown"}>
      <button type="button" className="ui-btn ui-btn--small" aria-pressed={asDesigned} onClick={() => setAsDesigned(true)}>
        As designed
      </button>
      <button type="button" className="ui-btn ui-btn--small" aria-pressed={!asDesigned} onClick={() => setAsDesigned(false)}>
        As loaded
      </button>
    </span>
  );
  // Phone: the page ends at the on-screen keyboard, and a field that gets focus scrolls
  // into the part left free.
  const body = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const v = window.visualViewport;
    if (!phone || !v) return;
    const root = document.documentElement;
    const fit = () => {
      root.style.setProperty("--slx-vvh", `${Math.round(v.height)}px`);
      const el = document.activeElement;
      if (el instanceof HTMLElement && body.current?.contains(el) && el.matches("input, textarea, [contenteditable]"))
        el.scrollIntoView({ block: "center" });
    };
    fit();
    v.addEventListener("resize", fit);
    return () => {
      v.removeEventListener("resize", fit);
      root.style.removeProperty("--slx-vvh");
    };
  }, [phone]);

  // ── job ──
  const [job, setJob] = useState<SliceJobInfo | null>(null);
  const [plate, setPlate] = useState(1);
  /** Prepare: the plate to slice (0 = all). */
  const [slicePlate, setSlicePlate] = useState(0);
  /** The plate of a multi-plate 3MF shown in Prepare (0 = its first). */
  const [viewPlate, setViewPlate] = useState(0);
  const [askClose, setAskClose] = useState(false);
  const [busy, setBusy] = useState(false);
  /** The result left by "Back to edit": replaced by the next slice. */
  const editing = useRef<SliceJobInfo | null>(null);
  const stage = stageOf(job);
  /** The 3D bed stays up while Orca works (under the progress). */
  const showPrep = stage !== "result";

  // Printers, mappings, Orca, schema.
  useEffect(() => {
    api.listPrinters().then(setPrinters, (e) => setError(errText(e)));
    slicing.mappings().then((m) => setMapped(new Set(m.map((x) => x.printer_id))), () => {});
    slicing.status().then(
      (s) => setOrca(s.orca.found ? `OrcaSlicer ${s.orca.version ?? ""} · found as ${s.orca.how ?? "?"}` : `OrcaSlicer not found${s.orca.reason ? `: ${s.orca.reason}` : ""}`),
      () => {},
    );
    slicing.schema().then(setSchema, () => {});
  }, []);

  // Parts from the Library.
  const addParts = useCallback((ids: number[], copies: number[] = [], spool: number | null = null) => {
    for (const [i, id] of ids.entries()) {
      const key = ++partKey;
      const n = Math.max(1, copies[i] ?? 1);
      const fil: FilChoice = spool != null ? { kind: "spool", spoolId: spool } : { kind: "auto" };
      setParts((ps) => [...ps, { key, libraryId: id, name: `#${id}`, stl: true, tri: null, colour: null, rot: IDENTITY, face: "as modelled", copies: n, fil }]);
      lib.details(id).then(
        (d) => {
          const stl = isStlName(d.entry.name);
          // A multi-colour 3MF project: one pick per filament of its own.
          const wants = !stl && d.entry.slots.length > 1 ? d.entry.slots.map((s) => ({ material: s.material, colour: s.colour })) : undefined;
          setParts((ps) => ps.map((p) => (p.key === key ? { ...p, name: d.entry.name, stl, projWants: wants } : p)));
        },
        () => {},
      );
      getBytes(`/api/library/files/${id}/model`)
        .then((b) => {
          const scene = parseScene(b);
          const plates = [...new Set(scene.parts.map((p) => p.plate))].sort((a, b) => a - b);
          const real = plates.filter((n) => n > 0);
          const plateTris: Record<number, Float32Array> = {};
          const plateNames: Record<number, string> = {};
          const plateFils: Record<number, number[]> = {};
          const plateTriFils: Record<number, Uint8Array> = {};
          if (real.length > 1) {
            for (const n of real) {
              const t = sceneTriangles(scene, n);
              plateTris[n] = t.tri;
              plateTriFils[n] = t.fils;
            }
            for (const pl of scene.plates) if (pl.index > 0 && pl.name) plateNames[pl.index] = pl.name;
          }
          for (const pl of scene.plates) if (pl.index > 0 && pl.filaments?.length) plateFils[pl.index] = pl.filaments;
          const all = sceneTriangles(scene);
          return { tri: all.tri, colour: all.colour, triFils: all.fils, plates, plateTris: real.length > 1 ? plateTris : undefined, plateTriFils, plateNames, plateFils };
        })
        .then(
          ({ tri, colour, triFils, plates, plateTris, plateTriFils, plateNames, plateFils }) => {
            // A project laid out on several plates keeps its layout: no auto-arrange by default.
            if (plateTris) setArrangeOn(false);
            setParts((ps) =>
              ps.map((p) => (p.key === key ? { ...p, tri, colour, triFils, plates, plateTris, plateTriFils, plateNames, plateFils } : p)),
            );
          },
          (e) => setParts((ps) => ps.map((p) => (p.key === key ? { ...p, error: errText(e) } : p))),
        );
    }
  }, []);
  const started = useRef(false);
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    addParts(start.libraryIds ?? [], start.copies, start.spoolId ?? null);
  }, [addParts, start.libraryIds, start.copies, start.spoolId]);
  useEffect(() => {
    if (more) addParts(more.ids);
  }, [more, addParts]);

  // Every printer's setup. A Bambu printer whose model names its Orca profile is
  // set up on the spot; a guess (Klipper) waits for "Use it".
  const autoTried = useRef(new Set<number>());
  useEffect(() => {
    for (const p of printers) {
      if (autoTried.current.has(p.id)) continue;
      autoTried.current.add(p.id);
      slicing.mapping(p.id).then(
        async (v) => {
          const auto = mapped.has(p.id) ? null : autoMapOf(p.firmware, v);
          if (auto) {
            try {
              v = await slicing.putMapping(p.id, auto);
              setMapped((m) => new Set(m).add(p.id));
              onToast(`Set up ${p.name} for slicing with ${auto.machine_preset} (change it in Settings › Slicing).`);
            } catch {
              // Left for "Use it".
            }
          }
          setViews((vs) => ({ ...vs, [p.id]: v }));
        },
        () => {},
      );
    }
  }, [printers, mapped, onToast]);

  const setUpPrinter = useCallback(
    async (id: number) => {
      const s = suggestionOf(views[id]);
      if (!s) throw new Error("No suggested profile: pick one in Settings › Slicing.");
      const v = await slicing.putMapping(id, s.mapping);
      setViews((vs) => ({ ...vs, [id]: v }));
      setMapped((m) => new Set(m).add(id));
      setPrinterId(id);
      setView(v);
      setNozzle(v.current);
    },
    [views],
  );

  // The printer list, best first.
  const choices: PrinterChoice[] = useMemo(
    () =>
      sortPrinters(
        printers.map((p) => {
          const st = statusOf(p.id) ?? p.status;
          return {
            id: p.id,
            name: p.name,
            state: st?.state ?? "offline",
            mapped: mapped.has(p.id),
            match: false,
            left: st?.remaining_time ?? null,
          };
        }),
      ),
    [printers, mapped, statusOf],
  );
  useEffect(() => {
    if (printerId == null && choices.length && choices[0].mapped) setPrinterId(choices[0].id);
  }, [choices, printerId]);

  // Printer → its nozzles and slots.
  useEffect(() => {
    if (printerId == null) return;
    setView(null);
    setNozzle(null);
    slicing.mapping(printerId).then(
      (v) => {
        setView(v);
        setNozzle(v.current);
      },
      (e) => setError(errText(e)),
    );
    spoolsApi.slots(printerId).then(setSlots, () => setSlots([]));
  }, [printerId]);

  // Printer + nozzle → qualities.
  useEffect(() => {
    if (printerId == null || nozzle == null) return;
    slicing.processes(printerId, nozzle).then(
      (p) => {
        setProcs(p);
        setProcsFor(`${printerId}:${nozzle}`);
        setProcess((cur) => (cur && p.processes.includes(cur) ? cur : pickQuality(p.processes, p.default_process, lastQuality(printerId, nozzle))));
      },
      (e) => setError(errText(e)),
    );
  }, [printerId, nozzle]);

  // Printer + nozzle + quality → the preset's values and the bed.
  const [loadingValues, setLoadingValues] = useState(false);
  useEffect(() => {
    if (printerId == null || nozzle == null || !procs?.mapped || !process) return;
    if (procsFor !== `${printerId}:${nozzle}` || !procs.processes.includes(process)) return;
    let live = true;
    setLoadingValues(true);
    slicing
      .settings({ printer_id: printerId, nozzle, machine: null, process, filaments: [], overrides: {} })
      .then(
        (vals) => {
          if (!live) return;
          const m: Values = {};
          for (const v of vals) m[v.key] = v.value;
          setBase(m);
          setBed(bedOf(m));
          setError("");
        },
        (e) => live && setError(errText(e)),
      )
      .finally(() => live && setLoadingValues(false));
    return () => {
      live = false;
    };
  }, [printerId, nozzle, process, procs, procsFor]);

  // Slice progress.
  const jobId = job?.id ?? null;
  const onEvent = useCallback(
    (e: { type: string; [k: string]: unknown }) => {
      if (e.type !== "slice_job") return;
      const j = e.job as SliceJobInfo;
      if (j.id === jobId) setJob(j);
    },
    [jobId],
  );
  useEventStream(onEvent, ["slice"]);
  // Fallback poll while slicing (the event stream may be reconnecting).
  useEffect(() => {
    if (stage !== "slicing" || !jobId) return;
    const t = setInterval(() => slicing.job(jobId).then(setJob, () => {}), 2000);
    return () => clearInterval(t);
  }, [stage, jobId]);
  useEffect(() => {
    if (job?.state === "failed") setError(job.error ?? "Slicing failed.");
  }, [job?.state, job?.error]);

  // ── derived ──
  const printer = printers.find((p) => p.id === printerId) ?? null;
  const limits = useMemo<PrinterLimits>(() => ({ hardened: !!printer?.hardened_nozzle, maxNozzleTemp }), [printer?.hardened_nozzle, maxNozzleTemp]);
  const get =useCallback((k: string) => effective(base, overrides, k), [base, overrides]);
  // A multi-colour 3MF: each of its filaments on the loaded slot that matches best,
  // until the person picks another.
  const loadedLike = slots.map((s) => ({ tool: s.tool, material: s.spool?.material ?? s.tray?.material ?? null, colour: slotColour(s)[0] ?? null }));
  // The file filaments on the bed, once each (material + colour): one pick serves every
  // part that prints it. Auto picks follow what is loaded until the person picks.
  const projWantsOf = (p: Part) => (p.projWants && !p.modelOnly ? p.projWants : null);
  const groups = groupFilaments(parts.map(projWantsOf));
  const autoPicks = autoMatch(
    groups.map((g) => g.want),
    loadedLike,
  );
  const autoOf: Record<string, AutoPick> = Object.fromEntries(groups.map((g, k) => [g.key, autoPicks[k]]));
  const groupChoice = (key: string): FilChoice => groupPicks[key] ?? autoOf[key]?.choice ?? { kind: "auto" };
  // A part's own pick (an exception) wins over the shared one.
  const projFilsOf = (p: Part): FilChoice[] => (p.projWants ?? []).map((w, i) => p.projFils?.[i] ?? groupChoice(filKey(w)));
  // The one multi-colour 3MF project on the bed, and its filaments the printer doesn't have.
  const projPart = parts.length === 1 && parts[0].projWants && !parts[0].modelOnly ? parts[0] : null;
  const acceptedOf = (p: Part) => (p.projWants ?? []).map((w, i) => !!groupOk[filKey(w)] || !!p.projOk?.[i]);
  const missing = projPart?.projWants ? missingFilaments(projPart.projWants, projFilsOf(projPart), loadedLike, acceptedOf(projPart)) : [];
  /** One shared pick for a file filament: every part printing it follows (the person chose it). */
  const loadStock = () => {
    if (!stock) spoolsApi.list().then(setStock, () => setStock([]));
  };
  const pickGroup = (key: string, c: FilChoice) => {
    setGroupPicks((m) => ({ ...m, [key]: c }));
    setGroupOk((m) => ({ ...m, [key]: true }));
  };
  /**
   * Print this file filament from `tool`, and the filaments that printed from `tool` from
   * this one's old slot: white-on-1 / black-on-2 against an AMS loaded the other way is one tap.
   */
  const swapGroup = (key: string, tool: number) => {
    const old = groupChoice(key);
    const others = groups.filter((g) => g.key !== key && groupChoice(g.key).kind === "slot" && (groupChoice(g.key) as { slot: number }).slot === tool);
    setGroupPicks((m) => ({ ...m, [key]: { kind: "slot", slot: tool }, ...Object.fromEntries(others.map((g) => [g.key, old])) }));
    setGroupOk((m) => ({ ...m, [key]: true, ...Object.fromEntries(others.map((g) => [g.key, true])) }));
  };
  /** Per slot, the colours of the other file filaments printing from it, for the picker. */
  const slotUsers = (except: string): Record<number, string[]> =>
    groups.reduce<Record<number, string[]>>((m, g) => {
      const c = groupChoice(g.key);
      if (g.key !== except && c.kind === "slot") (m[c.slot] ??= []).push((g.want.colour ?? "").replace(/^#/, ""));
      return m;
    }, {});
  // A multi-plate 3MF shows the plate picked in the tabs.
  const triOf = (p: Part) => (viewPlate && p.plateTris?.[viewPlate]) || p.tri;
  const triFilsOf = (p: Part) => (viewPlate && p.plateTris?.[viewPlate] ? p.plateTriFils?.[viewPlate] : p.triFils);
  /** What a filament pick prints with: its colour and name ("auto" = the first slot, as Slice does). */
  const lookOf = (c: FilChoice): { hex: string | null; name: string; where: string } | null => {
    const spool = c.kind === "spool" ? stock?.find((r) => r.spool.id === c.spoolId)?.spool : undefined;
    if (spool) return { hex: spool.color_hex ?? spool.multi_color_hexes[0] ?? null, name: `#${spool.id} ${spool.name}`, where: "from stock" };
    const slot = c.kind === "slot" ? slots.find((s) => s.tool === c.slot) : c.kind === "auto" ? slots[0] : undefined;
    return slot ? { hex: slotColour(slot)[0] ?? null, name: slotName(slot), where: slot.label } : null;
  };
  /**
   * How each part shows in the 3D view, and the legend: a project's filaments in the
   * colours of the slots or spools they're mapped to (the file's own colour while
   * nothing is), any other part in its filament's colour.
   */
  const looks = parts.map((p) => {
    if (p.projWants && !p.modelOnly) {
      const picks = projFilsOf(p);
      const fils = p.projWants.map((w, i) => {
        const l = asDesigned ? null : lookOf(picks[i]);
        return { n: i + 1, hex: (l?.hex ?? w.colour)?.replace(/^#/, "") ?? null, name: l?.name ?? "the file's colour", where: l?.where ?? "", material: w.material };
      });
      return { colour: p.colour, fils };
    }
    const l = asDesigned ? null : lookOf(p.fil);
    const hex = (l?.hex ?? p.colour)?.replace(/^#/, "") ?? null;
    return { colour: hex, fils: [{ n: 0, hex, name: l?.name ?? "the file's colour", where: l?.where ?? "", material: null as string | null }] };
  });
  const sizes = parts.map((p) => {
    const t = triOf(p);
    return t ? sizeAfter(t, p.rot) : ([0, 0, 0] as [number, number, number]);
  });
  const tooBig = fitProblem(
    parts.map((p, i) => ({ name: p.name, size: sizes[i] })),
    bed,
  );
  const placed = useMemo(
    // No printer yet: the parts still show, laid out on a stand-in 256 mm bed.
    () => arrange(sizes.map((s) => [s[0], s[1]] as [number, number]), parts.map((p) => p.copies), bed ?? PREVIEW_BED),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [bed, parts, viewPlate],
  );
  const plates = placed.reduce((a, p) => Math.max(a, p.plate + 1), 0);
  const anyFace = parts.some((p) => p.face !== "as modelled");
  // A change made before the preset was read, or one a new quality already has, is no change.
  useEffect(() => setOverrides((o) => setValues(base, {}, o)), [base]);
  const changed = Object.keys(overrides).length;
  const label = useCallback(
    (k: string) => {
      const d = schema?.settings.find((s) => s.key === k);
      return d?.full_label || d?.label || k;
    },
    [schema],
  );
  const isBool = useCallback((k: string) => schema?.settings.find((s) => s.key === k)?.type === "bool", [schema]);
  const installedOther = view?.installed != null && nozzle != null && Math.abs(view.installed - nozzle) > 0.001;

  const block: string | null =
    printerId == null
      ? "Pick a printer."
      : procsFor !== `${printerId}:${nozzle}` || !procs || (procs.mapped && procs.processes.length > 0 && !procs.processes.includes(process ?? ""))
        ? "Reading the printer's qualities…"
        : !procs.mapped
        ? `No slicing profile for a ${nozzle} mm nozzle on ${printer?.name ?? "this printer"}.`
        : !parts.length
          ? "Add a part to slice."
          : parts.some((p) => p.error)
            ? `${parts.find((p) => p.error)?.name} could not be read.`
            : parts.some((p) => !p.tri)
              ? "Loading the parts…"
              : loadingValues
                ? "Reading the preset…"
                : missing.length && projPart?.projWants
                  ? `Filament ${missing[0] + 1} (${projPart.projWants[missing[0]].material ?? "?"}) isn't loaded on ${printer?.name ?? "the printer"}: remap it or load a spool.`
                  : tooBig;

  // ── 3D view (Prepare) ──
  const host = useRef<HTMLDivElement>(null);
  const view3d = useRef<PrepareStage | null>(null);
  const [glError, setGlError] = useState("");
  /** The part and filament under the pointer in the 3D view. */
  const [tip, setTip] = useState<{ part: number; fil: number; x: number; y: number } | null>(null);
  const selRef = useRef(sel);
  selRef.current = sel;
  const partsRef = useRef(parts);
  partsRef.current = parts;
  useEffect(() => {
    if (!showPrep || !host.current) return;
    try {
      view3d.current = createPrepareStage(host.current, {
        onSelect: (i) => setSel(i),
        onFace: (i, n) => {
          setParts((ps) => ps.map((p, j) => (j === i ? { ...p, rot: layOn(n), face: "on the face you clicked" } : p)));
          setFaceTool(false);
          setOrient(false);
        },
        onHover: setTip,
      });
    } catch (e) {
      setGlError(`No 3D view: ${errText(e)}`);
    }
    return () => {
      view3d.current?.dispose();
      view3d.current = null;
    };
  }, [showPrep]);
  useEffect(() => {
    view3d.current?.setBed(bed ?? PREVIEW_BED);
  }, [bed, stage]);
  // The legend: the filaments on the plate in view (a project) or each part's filament.
  // A file filament shows once however many parts print it (and once more per part that
  // picked something else for it).
  const legend = (() => {
    const out: { key: string; hex: string | null; from: string | null; label: string; to: string }[] = [];
    const seen = new Set<string>();
    parts.forEach((p, i) => {
      const look = looks[i];
      if (!look || !p.tri) return;
      if (p.projWants && !p.modelOnly) {
        // The filaments the triangles in view print with (the file's per-plate lists miss painted ones).
        const tf = triFilsOf(p);
        const on = new Set<number>();
        if (tf) for (let k = 0; k < tf.length; k++) on.add(tf[k]);
        if (!tf || on.size === 0 || (on.size === 1 && on.has(0))) look.fils.forEach((f) => on.add(f.n));
        for (const f of look.fils) {
          if (!on.has(f.n)) continue;
          const w = p.projWants[f.n - 1];
          const to = missing.includes(f.n - 1) ? "not loaded" : `${f.name}${f.where ? ` · ${f.where}` : ""}`;
          const key = `${filKey(w)}→${to}`;
          if (seen.has(key)) continue;
          seen.add(key);
          const single = groups.length === p.projWants.length && parts.filter(projWantsOf).length === 1;
          out.push({ key, hex: f.hex, from: w.colour, label: single ? `Filament ${f.n} ${filLabel(w)}` : filLabel(w), to });
        }
        return;
      }
      const f = look.fils[0];
      out.push({ key: `${p.key}`, hex: f.hex, from: null, label: p.name, to: `${f.name}${f.where ? ` · ${f.where}` : ""}` });
    });
    return out;
  })();
  const tipText = (() => {
    const p = tip ? parts[tip.part] : undefined;
    const look = tip ? looks[tip.part] : undefined;
    if (!tip || !p || !look) return null;
    const f = p.projWants && !p.modelOnly ? look.fils[tip.fil - 1] : look.fils[0];
    if (!f) return p.name;
    const to = f.n > 0 && missing.includes(f.n - 1) ? "not loaded" : `${f.name}${f.where ? ` · ${f.where}` : ""}`;
    return f.n > 0 ? `${p.name} · Filament ${f.n}${f.material ? ` ${f.material}` : ""} → ${to}` : `${p.name} · ${to}`;
  })();
  // Redrawn when a filament is remapped (slot loaded, spool picked) too.
  const looksKey = JSON.stringify(looks);
  useEffect(() => {
    view3d.current?.setParts(
      parts
        .map((p, i) => ({ p, look: looks[i] }))
        .filter(({ p }) => triOf(p))
        .map(({ p, look }) => ({
          tri: triOf(p) as Float32Array,
          rot: p.rot,
          colour: look.colour ? viewColour(look.colour) : null,
          fils: triFilsOf(p),
          palette: Object.fromEntries(look.fils.filter((f) => f.n > 0 && f.hex).map((f) => [f.n, viewColour(f.hex as string)])),
        })),
      placed,
      0,
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [parts, placed, stage, viewPlate, looksKey]);
  useEffect(() => {
    view3d.current?.select(parts.length ? sel : null);
  }, [sel, parts.length, stage, placed]);
  useEffect(() => {
    view3d.current?.setFaceTool(faceTool);
  }, [faceTool, stage]);

  // ── actions ──
  const selPart = parts[sel] ?? null;
  const setPart = (i: number, f: (p: Part) => Part) => setParts((ps) => ps.map((p, j) => (j === i ? f(p) : p)));
  const rotate = (axis: "x" | "y" | "z") =>
    selPart && setPart(sel, (p) => ({ ...p, rot: turn(p.rot, axis), face: axis === "z" && p.face !== "as modelled" ? p.face : "turned by hand" }));
  const largest = () => {
    if (!selPart?.tri) return;
    const f = largestFace(flatFaces(selPart.tri));
    if (f) setPart(sel, (p) => ({ ...p, rot: layOn(f.normal), face: "largest face down" }));
    setOrient(false);
  };

  // One multi-plate 3MF project: slice all its plates or just one (doc 25 multi-plate).
  const projectPlates = parts.length === 1 && !parts[0].stl && !parts[0].modelOnly ? (parts[0].plates ?? []).filter((n) => n > 0) : [];
  const onePlate = projectPlates.includes(slicePlate) ? slicePlate : 0;
  // Prepare's plate tabs: the plates of the one multi-plate 3MF on the bed.
  const prepPart = parts.length === 1 && parts[0].plateTris && !parts[0].modelOnly ? parts[0] : null;
  const prepPlates = prepPart ? Object.keys(prepPart.plateTris ?? {}).map(Number).sort((a, b) => a - b) : [];
  const prepNames = prepPart?.plateNames ?? {};
  const shownPlate = prepPlates.includes(viewPlate) ? viewPlate : (prepPlates[0] ?? 0);
  // Each plate's filaments as they'll print: a missing one, or a mix Orca may refuse.
  const checks =
    prepPart?.plateFils && projPart?.projWants ? plateChecks(prepPart.plateFils, projPart.projWants, projFilsOf(projPart), loadedLike, missing) : {};
  const checkNote = (n: number) => {
    const c = checks[n];
    if (!c) return "";
    if (c.missing.length) return `needs filament ${c.missing.join(", ")} (${c.missing.map((f) => projPart?.projWants?.[f - 1]?.material ?? "?").join(", ")}), not loaded`;
    if (c.mixed) return `${c.materials.join(" + ")}: OrcaSlicer may refuse this mix; the other plates still slice`;
    return c.materials.join(" + ");
  };

  const slice = async (use: Part[] = parts) => {
    if (block || busy || printerId == null) return;
    setBusy(true);
    setError("");
    try {
      // A previous unsaved result is replaced.
      const prev = editing.current;
      editing.current = null;
      if (prev && prev.state === "done") await slicing.discard(prev.id).catch(() => {});
      // A multi-colour 3MF project alone: every filament of its own, in its order.
      const proj = use.length === 1 && use[0].projWants && !use[0].modelOnly ? projFilsOf(use[0]) : null;
      const { filaments, index } = proj
        ? {
            filaments: proj.map((c) => ({
              slot: c.kind === "slot" ? c.slot : null,
              spool_id: c.kind === "spool" ? c.spoolId : null,
              filament_id: null,
              preset: null,
            })),
            index: [1],
          }
        : filamentPicks(use.map((p) => p.fil));
      const j = await slicing.start({
        printer_id: printerId,
        nozzle,
        machine: null,
        process,
        parts: use.map((p, i) => ({
          library_id: p.libraryId,
          copies: p.copies,
          filament: index[i],
          ground: p.stl ? groundOf(p.rot) : null,
          model_only: !!p.modelOnly,
          plate: p.modelOnly ? (p.plate ?? null) : null,
        })),
        filaments,
        arrange: arrangeOn,
        orient: orient && !anyFace,
        overrides,
        name: use[0]?.name ?? null,
        plate: use === parts && onePlate ? onePlate : null,
      });
      setPlate(use === parts && onePlate ? onePlate : 1);
      setJob(j);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const cancelSlice = async () => {
    if (!job) return;
    try {
      setJob(await slicing.cancel(job.id));
    } catch (e) {
      setError(errText(e));
    }
  };

  const save = async (): Promise<SliceJobInfo | null> => {
    if (!job) return null;
    if (job.state === "saved") return job;
    setBusy(true);
    try {
      const j = await slicing.save(job.id);
      setJob(j);
      onToast(`Saved ${j.name} to Library › Sliced${printer ? ` › ${printer.name}` : ""}.`);
      return j;
    } catch (e) {
      setError(errText(e));
      return null;
    } finally {
      setBusy(false);
    }
  };

  const discard = async () => {
    if (job && job.state === "done") await slicing.discard(job.id).catch(() => {});
    setJob(null);
  };

  /** Send saves the slice (nothing is lost), closes the Slicer and opens Send on
   *  its own: never under the Slicer. */
  const send = async () => {
    const j = await save();
    const to = j ? sendTarget(j, plate) : null;
    if (to) {
      onClose();
      openSend(to.fileId, { printerId: j?.printer_id ?? null, plate: to.plate });
    }
  };

  /** Every plate as its own print: on the printer's queue, or as a Project. */
  const queueAll = async (asProject: boolean) => {
    if (!job) return;
    setBusy(true);
    setError("");
    try {
      const r = await slicing.queuePlates(job.id, { printer_id: asProject ? null : printerId, as_project: asProject, accept_manual_swaps: false });
      setJob(r.job);
      onToast(
        asProject
          ? `Project made with ${r.queued} plate${r.queued === 1 ? "" : "s"}, all on the fleet queue.`
          : `${r.queued} plate${r.queued === 1 ? "" : "s"} queued on ${printer?.name ?? "the printer"}.`,
      );
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const close = useCallback(() => {
    if (closeNeedsAsk(job)) setAskClose(true);
    else if (stage === "slicing") {
      if (job) void slicing.cancel(job.id).catch(() => {});
      onClose();
    } else {
      // A result left by "Back to edit" and never saved goes with the popup.
      const prev = editing.current;
      if (prev && prev.state === "done") void slicing.discard(prev.id).catch(() => {});
      onClose();
    }
  }, [job, stage, onClose]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || document.querySelector(".sd-scrim")) return;
      if (remap != null) setRemap(null);
      else if (allOpen) setAllOpen(false);
      else if (askClose) setAskClose(false);
      else close();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [allOpen, askClose, close, remap]);

  // ── render ──
  const STEPS: { id: typeof stage; label: string }[] = [
    { id: "prepare", label: "1 Prepare" },
    { id: "slicing", label: "2 Slicing" },
    { id: "result", label: "3 Result" },
  ];

  const panel =
    stage === "result" && job ? (
      <ResultPanel job={job} spilled={arrangeOn && parts.every((p) => p.stl || p.modelOnly)} printerName={printer?.name ?? "—"} slots={slots} picks={parts.map((p) => p.fil)} base={base} overrides={overrides} label={label} isBool={isBool} />
    ) : (
      <div className="slx-panel__body">
        <PrinterPicker
          choices={choices}
          printers={printers}
          value={printerId}
          onChange={setPrinterId}
          views={views}
          onSetUp={setUpPrinter}
          slots={slots}
          bed={bed}
          fit={tooBig}
          statusOf={statusOf}
          onSettings={onClose}
        />
        {view && <NozzleRow view={view} value={nozzle} onChange={setNozzle} warn={installedOther} />}
        <section className="slx-sec" aria-label="Parts and filament">
          <h3 className="slx-label">Parts and filament</h3>
          {groups.length > 0 && <div className="slx-fils__head">{lookToggle("panel")}</div>}
          {groups.length > 0 && (
            <ul className="slx-fils" aria-label="Filaments">
              {groups.map((g) => {
                const nParts = new Set(g.uses.map((u) => u.part)).size;
                const one = parts.filter(projWantsOf).length === 1;
                const name = one ? `Filament ${g.uses[0].index + 1} · ${filLabel(g.want)}` : filLabel(g.want);
                const missingHere = projPart ? g.uses.some((u) => missing.includes(u.index)) : false;
                return (
                  <li key={g.key} className="slx-fils__row">
                    <span className="slx-fils__want">
                      <FilamentSwatch colours={g.want.colour ? [g.want.colour.replace(/^#/, "")] : []} size={14} />
                      <span>{name}</span>
                      {!one && <span className="slx-note-sm">{nParts === 1 ? "1 part" : `${nParts} parts`}</span>}
                    </span>
                    {missingHere && (
                      <span className="slx-projfils__missing">
                        No {g.want.material ?? "such"} loaded.
                        <button type="button" className="ui-btn ui-btn--small" onClick={() => setRemap(g.key)}>
                          Remap or load…
                        </button>
                      </span>
                    )}
                    <FilRow
                      choice={groupChoice(g.key)}
                      onFil={(c) => pickGroup(g.key, c)}
                      want={g.want}
                      title={`${name}${one ? "" : ` · ${nParts === 1 ? "1 part" : `${nParts} parts`}`}: print it with`}
                      flag={!groupPicks[g.key] && autoOf[g.key]?.far ? "no close colour, pick one" : null}
                      usedBy={slotUsers(g.key)}
                      onSwap={(tool) => swapGroup(g.key, tool)}
                      onLoad={printerId != null && slots.some((s) => s.writable) ? () => setRemap(g.key) : undefined}
                      slots={slots}
                      stock={stock}
                      loadStock={loadStock}
                      printerName={printer?.name ?? "the printer"}
                      guessed={job?.guessed ?? []}
                      limits={limits}
                    />
                  </li>
                );
              })}
            </ul>
          )}
          {parts.map((p, i) => (
            <PartCard
              key={p.key}
              part={p}
              size={sizes[i]}
              selected={i === sel}
              onSelect={() => setSel(i)}
              onCopies={(n) => setPart(i, (x) => ({ ...x, copies: n }))}
              onRemove={() => {
                setParts((ps) => ps.filter((_, j) => j !== i));
                setSel((s) => Math.max(0, Math.min(s, parts.length - 2)));
              }}
              onFil={(f) => setPart(i, (x) => ({ ...x, fil: f }))}
              projFils={p.projWants && !p.modelOnly ? projFilsOf(p) : null}
              onProjFil={(k, f) =>
                setPart(i, (x) => {
                  // null: back to the shared pick.
                  const next: (FilChoice | undefined)[] = [...(x.projFils ?? [])];
                  next[k] = f ?? undefined;
                  const ok = [...(x.projOk ?? [])];
                  ok[k] = !!f;
                  return { ...x, projFils: next as FilChoice[], projOk: ok };
                })
              }
              swatches={looks[i]?.fils.map((f) => f.hex) ?? []}
              slots={slots}
              stock={stock}
              loadStock={loadStock}
              printerName={printer?.name ?? "the printer"}
              guessed={job?.guessed ?? []}
              limits={limits}
            />
          ))}
          <AddParts onAdd={addParts} />
          {projectPlates.length > 1 && (
            <label className="slx-plate-pick">
              <span>Plates to slice</span>
              <Select
                aria-label="Plates to slice"
                value={slicePlate}
                onChange={(v) => {
                  setSlicePlate(v);
                  if (v) setViewPlate(v);
                }}
                options={[
                  { value: 0, label: `All ${projectPlates.length} plates` },
                  ...projectPlates.map((n) => ({ value: n, label: `Plate ${n} only${prepNames[n] ? ` · ${prepNames[n]}` : ""}` })),
                ]}
              />
            </label>
          )}
        </section>
        <section className="slx-sec" aria-label="Print settings">
          <div className="slx-sec__head">
            <h3 className="slx-label">Print settings</h3>
            <button type="button" className="ui-btn ui-btn--small" onClick={() => setAllOpen(true)} aria-expanded={allOpen}>
              All settings{changed ? ` · ${changed} changed` : ""}
            </button>
          </div>
          <label className="slx-field">
            <span className="slx-field__label">Quality</span>
            <Select
              aria-label="Quality"
              block
              value={process}
              onChange={(v: string) => {
                setProcess(v);
                if (printerId != null && nozzle != null) rememberQuality(printerId, nozzle, v);
              }}
              disabled={!procs?.processes.length}
              options={(procs?.processes ?? []).map((p) => ({ value: p, label: p }))}
            />
          </label>
          <p className="slx-summary" aria-live="polite">
            {loadingValues ? "Reading the preset…" : summary(get)}
          </p>
          <div className="slx-tabs" role="tablist" aria-label="Setting groups">
            {TABS.map((t) => {
              const n = tabChanges(t.id, overrides);
              return (
                <button key={t.id} type="button" role="tab" aria-selected={tab === t.id} className="slx-tab" onClick={() => setTab(t.id)}>
                  {t.label}
                  {n ? ` · ${n}` : ""}
                </button>
              );
            })}
          </div>
          {/* Not while the preset is read: a change is kept only if it differs from the preset. */}
          <fieldset role="tabpanel" className="slx-rows" disabled={loadingValues} aria-busy={loadingValues}>
            {COMMON.filter((r) => r.tab === tab && (!r.visible || r.visible(get))).map((r) => (
              <CommonRowView
                key={r.id}
                row={r}
                get={get}
                base={base}
                changed={rowChanged(r, overrides)}
                onSet={(vals) => setOverrides((o) => setValues(base, o, vals))}
                onReset={() => setOverrides((o) => resetKeys(o, r.keys))}
              />
            ))}
          </fieldset>
        </section>
      </div>
    );

  const toolbar = stage === "prepare" && (
    <div className="slx-tools" role="toolbar" aria-label="Part tools">
      <button
        type="button"
        className="ui-btn ui-btn--small"
        aria-pressed={faceTool}
        disabled={!selPart?.stl || !selPart.tri}
        title={selPart && !selPart.stl ? "Face tools work on STL parts" : undefined}
        onClick={() => setFaceTool((f) => !f)}
      >
        Lay on face
      </button>
      <button type="button" className="ui-btn ui-btn--small" disabled={!selPart?.stl || !selPart.tri} onClick={largest}>
        Largest face down
      </button>
      {(["x", "y", "z"] as const).map((a) => (
        <button key={a} type="button" className="ui-btn ui-btn--small" disabled={!selPart?.stl || !selPart.tri} onClick={() => rotate(a)}>
          {a.toUpperCase()} 90°
        </button>
      ))}
      <span className="slx-tools__div" aria-hidden="true" />
      <Checkbox compact className="slx-check" checked={arrangeOn} onChange={setArrangeOn}>
        Auto-arrange
      </Checkbox>
      <Checkbox compact className="slx-check" title={anyFace ? "off: you picked a face" : undefined} checked={orient && !anyFace} disabled={anyFace} onChange={setOrient}>
        Auto-orient
      </Checkbox>
      <span className="slx-tools__sel">Selected: {selPart?.name ?? "—"}</span>
    </div>
  );
  const hint =
    stage === "prepare"
      ? faceTool
        ? `Click a flat face of ${selPart?.name ?? "the part"}: it goes down on the bed. Copies share it.`
        : bed
          ? `Bed ${Math.round(bed.width)} × ${Math.round(bed.depth)} mm${plates > 1 ? ` · about ${plates} plates` : ""} · click a part to select it`
          : printer
            ? procs?.mapped && procs.processes.length === 0
              ? `${printer.name}'s profile has no quality presets, so its bed isn't known: pick its profile in Settings › Slicing.`
              : `Loading ${printer.name}'s bed…`
            : "No printer picked: the parts sit on a stand-in 256 × 256 mm bed."
      : null;

  const status =
    stage === "prepare"
      ? block ??
        `${prepPlates.length > 1 ? `1 project · ${prepPlates.length} plates` : `${parts.length} part${parts.length === 1 ? "" : "s"}`} · ${process ?? "—"} · ${changed} setting${changed === 1 ? "" : "s"} changed · nothing is sent until you press Send`
      : stage === "slicing"
        ? `Slicing for ${printer?.name ?? "the printer"}…`
        : job?.state === "saved"
          ? `Saved to Library › Sliced as ${job.name}.`
          : "Not saved yet: Save keeps it in the Library, Send saves it first.";

  const nPlates = job?.plates.length ?? 0;
  // Desktop: over the left of the 3D view. Phone: over the whole popup.
  const remapGroup = remap != null ? groups.find((g) => g.key === remap) : undefined;
  const remapPanel = remapGroup && stage === "prepare" && printerId != null && (
    <RemapPanel
      index={remapGroup.uses[0].index}
      want={remapGroup.want}
      printerId={printerId}
      printerName={printer?.name ?? "the printer"}
      slots={slots}
      usedBy={groups.reduce<Record<number, number[]>>((m, g) => {
        const c = groupChoice(g.key);
        if (g.key !== remapGroup.key && c.kind === "slot") (m[c.slot] ??= []).push(g.uses[0].index + 1);
        return m;
      }, {})}
      onUse={(tool) => {
        pickGroup(remapGroup.key, { kind: "slot", slot: tool });
        setRemap(null);
      }}
      onLoaded={(tool, note) => {
        pickGroup(remapGroup.key, { kind: "slot", slot: tool });
        setRemap(null);
        onToast(note);
        spoolsApi.slots(printerId).then(setSlots, () => {});
      }}
      onClose={() => setRemap(null)}
    />
  );
  const allSettings = allOpen && stage === "prepare" && (
    <AllSettings
      schema={schema}
      base={base}
      overrides={overrides}
      title={`${process ?? "—"} on ${printer?.name ?? "—"}`}
      onSet={(k, v) => setOverrides((o) => setValues(base, o, { [k]: v }))}
      onReset={(k) => setOverrides((o) => resetKeys(o, [k]))}
      onClose={() => setAllOpen(false)}
    />
  );

  return (
    <OverlayPortal>
      <div className={`slx-scrim${phone ? " slx-scrim--phone" : ""}`} role="presentation">
        <div role="dialog" aria-modal="true" aria-labelledby={titleId} className={`slx${phone ? " slx--phone" : ""}`} data-stage={stage}>
          <header className="slx__head">
            <h2 id={titleId} className="slx__title">
              Slicer
            </h2>
            <ol className="slx-steps" aria-label="Steps">
              {STEPS.map((s) => (
                <li key={s.id} className="slx-step" aria-current={s.id === stage ? "step" : undefined}>
                  {s.label}
                </li>
              ))}
            </ol>
            {!phone && <span className="slx__orca">{orca}</span>}
            <button type="button" className="slx-close" aria-label="Close" onClick={close}>
              ✕
            </button>
          </header>
          {error && (
            <div className="slx-error" role="alert">
              {error.split("\n\nDetails:\n")[0].replace(/^(internal error|invalid input): /, "")}
              {error.includes("\n\nDetails:\n") && (
                <details className="slx-error__details">
                  <summary>Details</summary>
                  <code>{error.split("\n\nDetails:\n")[1]}</code>
                </details>
              )}
            </div>
          )}
          {error && job?.state === "failed" && isTempMixError(error) && (
            <div className="slx-modelonly" role="region" aria-label="Filaments too far apart">
              <p className="slx-note-sm">
                <strong>OrcaSlicer won&apos;t print these filaments together.</strong> A plate uses filaments whose temperatures are too far apart (for example PLA
                with PETG support interfaces). Pick the same kind of filament for every filament of the file (above, under the part), or slice the plates that
                don&apos;t mix them one at a time with &ldquo;Plates to slice&rdquo;.
              </p>
            </div>
          )}
          {error && job?.state === "failed" && !isTempMixError(error) && parts.some((p) => !p.stl && !p.modelOnly) && (
            <ModelOnlyOffer
              parts={parts}
              busy={busy}
              onSlice={(plates) => {
                const next = parts.map((p) => (!p.stl && !p.modelOnly ? { ...p, modelOnly: true, plate: plates[p.key] } : p));
                setParts(next);
                void slice(next);
              }}
            />
          )}
          <div className="slx__body" ref={body}>
            <aside inert={stage === "slicing"} className="slx-panel" aria-label={stage === "result" ? "Result" : "Slicing setup"}>
              {panel}
            </aside>
            <div className="slx-view">
              {toolbar}
              {hint && <p className="slx-hint">{hint}</p>}
              {stage === "prepare" && prepPlates.length > 1 && (
                <div className="slx-plates slx-plates--prep" role="group" aria-label="Plates in the file">
                  {prepPlates.map((n) => (
                    <button
                      key={n}
                      type="button"
                      className="ui-btn ui-btn--small"
                      aria-pressed={shownPlate === n}
                      title={[prepNames[n] ? `Plate ${n}: ${prepNames[n]}` : `Plate ${n}`, checkNote(n)].filter(Boolean).join(" · ")}
                      data-check={checks[n]?.missing.length ? "missing" : checks[n]?.mixed ? "mixed" : checks[n] ? "ok" : undefined}
                      onClick={() => setViewPlate(n)}
                    >
                      Plate {n}
                      {(checks[n]?.missing.length || checks[n]?.mixed) && (
                        <span className="slx-plates__flag" aria-label={checkNote(n)}>
                          !
                        </span>
                      )}
                    </button>
                  ))}
                  {(prepNames[shownPlate] || checks[shownPlate]) && (
                    <span className="slx-plates__name">
                      {[prepNames[shownPlate], checkNote(shownPlate)].filter(Boolean).join(" · ")}
                    </span>
                  )}
                </div>
              )}
              {stage === "result" && job && job.refused.length > 0 && (
                <div className="slx-refused" role="region" aria-label="Plates not sliced">
                  <p className="slx-note-sm">
                    <strong>
                      {job.refused.length === 1 ? `Plate ${job.refused[0].index} wasn't` : `Plates ${job.refused.map((r) => r.index).join(", ")} weren't`} sliced
                    </strong>
                    {isTempMixError(job.refused[0].reason)
                      ? ": OrcaSlicer won't print their filaments together (temperatures too far apart). The other plates are here."
                      : `: ${job.refused[0].reason}`}
                  </p>
                  <div className="slx-ask__row">
                    <button
                      type="button"
                      className="ui-btn ui-btn--small"
                      onClick={() => {
                        editing.current = job;
                        setJob(null);
                        if (missing.length && projPart?.projWants) setRemap(filKey(projPart.projWants[missing[0]]));
                      }}
                    >
                      Remap filaments
                    </button>
                    {job.refused.map((r) => (
                      <button
                        key={r.index}
                        type="button"
                        className="ui-btn ui-btn--small"
                        onClick={() => {
                          editing.current = job;
                          setJob(null);
                          setSlicePlate(r.index);
                          setViewPlate(r.index);
                        }}
                      >
                        Slice plate {r.index} on its own
                      </button>
                    ))}
                  </div>
                </div>
              )}
              {stage === "result" && nPlates > 1 && (
                <div className="slx-plates" role="group" aria-label="Plates">
                  {job?.plates.map((p) => (
                    <button key={p.index} type="button" className="ui-btn ui-btn--small" aria-pressed={plate === p.index} onClick={() => setPlate(p.index)}>
                      Plate {p.index}
                    </button>
                  ))}
                </div>
              )}
              <div className="slx-view__stage">
                {stage === "result" ? (
                  <Suspense fallback={<p className="slx-note">Loading the G-code view…</p>}>
                    <GcodeView url={jobId ? slicing.toolpathPath(jobId, plate) : null} />
                  </Suspense>
                ) : (
                  <div ref={host} className="slx-canvas" aria-label="3D view of the bed" />
                )}
                {stage !== "result" && groups.length > 0 && lookToggle("view")}
                {stage !== "result" && legend.length > 0 && (
                  <ul className="slx-legend" aria-label="Colours in the 3D view">
                    {legend.map((l) => (
                      <li key={l.key}>
                        {l.from && <FilamentSwatch colours={[l.from.replace(/^#/, "")]} size={12} />}
                        <span className="slx-legend__name">{l.label}</span>
                        {l.from && <span aria-hidden="true">→</span>}
                        <FilamentSwatch colours={l.hex ? [l.hex] : []} size={12} />
                        <span className="slx-legend__to">{l.to}</span>
                      </li>
                    ))}
                  </ul>
                )}
                {stage !== "result" && tip && tipText && (
                  <div className="slx-tip" role="tooltip" style={{ left: tip.x + 14, top: tip.y + 14 }}>
                    {tipText}
                  </div>
                )}
                {glError && <p className="slx-note">{glError}</p>}
                {stage === "slicing" && job && (
                  <div className="slx-progress" role="status">
                    <p className="slx-progress__title">Slicing for {printer?.name ?? "the printer"}…</p>
                    <ProgressBar value={job.progress?.percent ?? 0} label="Slicing progress" height={8} />
                    <p className="slx-progress__step">
                      <span>{job.progress?.message ?? (job.state === "queued" ? "Waiting for the slicer…" : "Starting OrcaSlicer…")}</span>
                      <span>{job.progress?.percent ?? 0} %</span>
                    </p>
                    <button type="button" className="ui-btn ui-btn--secondary" onClick={() => void cancelSlice()}>
                      Cancel
                    </button>
                  </div>
                )}
                {!phone && allSettings}
                {!phone && remapPanel}
              </div>
            </div>
          </div>
          {phone && allSettings}
          {phone && remapPanel}
          <footer className="slx__foot">
            <span className={`slx-status${stage === "prepare" && block ? " slx-status--warn" : ""}`} role="status">
              {status}
            </span>
            {stage === "prepare" && (
              <>
                <button type="button" className="ui-btn ui-btn--secondary" onClick={close}>
                  Cancel
                </button>
                <button type="button" className="ui-btn ui-btn--primary" disabled={!!block || busy} title={block ?? undefined} onClick={() => void slice()}>
                  Slice
                </button>
              </>
            )}
            {stage === "result" && (
              <>
                <button type="button" className="ui-btn ui-btn--secondary" onClick={() => {
                    editing.current = job;
                    setJob(null);
                  }}>
                  ← Back to edit
                </button>
                <button type="button" className="ui-btn ui-btn--secondary" disabled={busy || job?.state === "saved"} onClick={() => void discard()}>
                  Discard
                </button>
                <button type="button" className="ui-btn ui-btn--secondary" disabled={busy || job?.state === "saved"} onClick={() => void save()}>
                  {job?.state === "saved" ? "Saved" : "Save"}
                </button>
                {nPlates > 1 && (
                  <>
                    <button type="button" className="ui-btn ui-btn--secondary" disabled={busy || printerId == null} onClick={() => void queueAll(false)}>
                      Queue all {nPlates} plates
                    </button>
                    <button type="button" className="ui-btn ui-btn--secondary" disabled={busy} title="A Project with one row per plate, each tracked; its prints go on the fleet queue" onClick={() => void queueAll(true)}>
                      As a project
                    </button>
                  </>
                )}
                <button type="button" className="ui-btn ui-btn--primary" disabled={busy} onClick={() => void send()}>
                  {nPlates > 1 ? `Send plate ${plate}…` : "Send…"}
                </button>
              </>
            )}
          </footer>
          {askClose && (
            <div className="slx-ask" role="alertdialog" aria-labelledby={`${titleId}-ask`}>
              <p id={`${titleId}-ask`} className="slx-ask__title">
                Keep this slice?
              </p>
              <div className="slx-ask__row">
                <button
                  type="button"
                  className="ui-btn ui-btn--primary"
                  onClick={async () => {
                    if (await save()) onClose();
                  }}
                >
                  Save to Library
                </button>
                <button
                  type="button"
                  className="ui-btn ui-btn--secondary"
                  onClick={async () => {
                    await discard();
                    onClose();
                  }}
                >
                  Discard
                </button>
                <button type="button" className="ui-btn ui-btn--secondary" onClick={() => setAskClose(false)}>
                  Stay
                </button>
              </div>
            </div>
          )}
        </div>
      </div>
    </OverlayPortal>
  );
}

// ── printer ─────────────────────────────────────────────────────────────────

function PrinterPicker({
  choices,
  printers,
  value,
  onChange,
  views,
  onSetUp,
  slots,
  bed,
  fit,
  statusOf,
  onSettings,
}: {
  /** Leaving for Settings › Slicing closes the Slicer (it sits on top). */
  onSettings: () => void;
  choices: PrinterChoice[];
  printers: PrinterWithStatus[];
  value: number | null;
  onChange: (id: number) => void;
  views: Record<number, MappingView>;
  /** Save the suggested profile for this printer, then pick it. */
  onSetUp: (id: number) => Promise<void>;
  slots: LoadedSlot[];
  bed: Bed | null;
  fit: string | null;
  statusOf: (id: number) => PrinterStatus | null;
}) {
  const noneSetUp = choices.length > 0 && !choices.some((c) => c.mapped);
  const [open, setOpen] = useState(false);
  const [q, setQ] = useState("");
  const [busyId, setBusyId] = useState<number | null>(null);
  const [err, setErr] = useState("");
  const box = useRef<HTMLDivElement>(null);
  // Nothing set up yet: show the list (with its "Use it" buttons) straight away.
  const shownOnce = useRef(false);
  // Wait for every printer's setup: a Bambu printer may be set up on its own first.
  const looked = choices.every((c) => views[c.id]);
  useEffect(() => {
    if (noneSetUp && looked && !shownOnce.current) {
      shownOnce.current = true;
      setOpen(true);
    }
  }, [noneSetUp, looked]);
  useEffect(() => {
    if (!open) return;
    const off = (e: MouseEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    window.addEventListener("mousedown", off);
    return () => window.removeEventListener("mousedown", off);
  }, [open]);
  const cur = printers.find((p) => p.id === value) ?? null;
  const shown = choices.filter((c) => c.name.toLowerCase().includes(q.trim().toLowerCase()));
  const setUp = async (id: number) => {
    setBusyId(id);
    setErr("");
    try {
      await onSetUp(id);
      setOpen(false);
    } catch (e) {
      setErr(errText(e));
    } finally {
      setBusyId(null);
    }
  };
  return (
    <section className="slx-sec slx-printer" aria-label="Printer" ref={box}>
      <h3 className="slx-label">Printer</h3>
      <button type="button" className="slx-printer__btn" aria-haspopup="true" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        <span className="slx-printer__name">{cur?.name ?? (noneSetUp ? "Set up slicing profiles" : "Pick a printer")}</span>
        {cur && <span className="slx-printer__state">{stateText(cur, statusOf(cur.id))}</span>}
        <span className="slx-printer__slots" aria-label="Loaded filament">
          {slots.slice(0, 8).map((s) => (
            <FilamentSwatch key={s.tool} colours={slotColour(s)} size={12} />
          ))}
        </span>
        <span className={`slx-printer__fit${fit ? " slx-printer__fit--bad" : ""}`}>
          {bed ? (fit ? "a part is too big" : `Bed ${Math.round(bed.width)} × ${Math.round(bed.depth)} mm · everything fits`) : ""}
        </span>
        <span aria-hidden="true" className="slx-printer__caret">
          {open ? "▴" : "▾"}
        </span>
      </button>
      {open && (
        <div className="slx-printer__menu">
          {noneSetUp && <p className="slx-note-sm">No printer has a slicing profile yet. Use the suggested one, or pick one in Settings.</p>}
          {choices.length > 6 && (
            <input className="slx-input" type="search" placeholder="Search printers" aria-label="Search printers" value={q} onChange={(e) => setQ(e.target.value)} autoFocus />
          )}
          <ul aria-label="Printers" className="slx-printer__list">
            {shown.map((c) => {
              const p = printers.find((x) => x.id === c.id);
              const s = c.mapped ? null : suggestionOf(views[c.id]);
              return (
                <li key={c.id}>
                  <button
                    type="button"
                    className="slx-printer__opt"
                    aria-current={c.id === value ? "true" : undefined}
                    title={c.mapped ? undefined : "Set this printer up for slicing first"}
                    disabled={!c.mapped}
                    onClick={() => {
                      onChange(c.id);
                      setOpen(false);
                    }}
                  >
                    <span className="slx-printer__name">{c.name}</span>
                    <span className="slx-printer__state">{p ? stateText(p, statusOf(c.id)) : c.state}</span>
                  </button>
                  {!c.mapped && (
                    <div className="slx-printer__setup">
                      {s ? (
                        <>
                          <span className="slx-printer__why">
                            Suggested: <b>{s.mapping.machine_preset}</b> (from {SUGGESTED_BY[s.by]})
                          </span>
                          <button type="button" className="ui-btn ui-btn--small ui-btn--primary" disabled={busyId != null} onClick={() => void setUp(c.id)}>
                            {busyId === c.id ? "Setting up…" : "Use it"}
                          </button>
                        </>
                      ) : (
                        <span className="slx-printer__why">{views[c.id] ? "No matching Orca profile found." : "Looking for a profile…"}</span>
                      )}
                      <Link className="slx-link" to={`/settings/slicing?printer=${c.id}`} onClick={onSettings}>
                        Choose another…
                      </Link>
                    </div>
                  )}
                </li>
              );
            })}
          </ul>
          {err && <p className="slx-warn">{err}</p>}
          <Link className="slx-link" to="/settings/slicing" onClick={onSettings}>
            All slicing profiles in Settings →
          </Link>
        </div>
      )}
    </section>
  );
}

/** OrcaSlicer refused a 3MF project: slice its geometry only, with the picked presets. */
function ModelOnlyOffer({ parts, busy, onSlice }: { parts: Part[]; busy: boolean; onSlice: (plates: Record<number, number>) => void }) {
  const projects = parts.filter((p) => !p.stl && !p.modelOnly);
  const first = (p: Part) => (p.plates?.includes(1) ? 1 : (p.plates?.[0] ?? 1));
  const [plates, setPlates] = useState<Record<number, number>>(() => Object.fromEntries(projects.map((p) => [p.key, first(p)])));
  return (
    <div className="slx-modelonly" role="region" aria-label="Slice the model only">
      <p>
        <strong>Slice the model only, with your settings?</strong> OrcaSlicer couldn't use {projects.length === 1 ? "this 3MF as a project" : "these 3MFs as projects"}. Foreman can
        take just the shapes and slice them with the printer, quality and filament picked here. Left behind: the project's own print settings, colour
        painting, modifiers and its other plates.
      </p>
      {projects
        .filter((p) => (p.plates?.length ?? 0) > 1)
        .map((p) => (
          <label key={p.key} className="slx-modelonly__plate">
            <span>{p.name}: plate</span>
            <Select
              aria-label={`Plate of ${p.name}`}
              value={plates[p.key] ?? first(p)}
              onChange={(v) => setPlates((m) => ({ ...m, [p.key]: v }))}
              options={(p.plates ?? []).map((n) => ({ value: n, label: n === 0 ? "Off the plates" : `Plate ${n}` }))}
            />
          </label>
        ))}
      <button type="button" className="ui-btn ui-btn--primary" disabled={busy} onClick={() => onSlice(plates)}>
        Slice the model only, with my settings
      </button>
    </div>
  );
}

function NozzleRow({ view, value, onChange, warn }: { view: MappingView; value: number | null; onChange: (n: number) => void; warn: boolean }) {
  const sizes = view.nozzles.filter((n) => n.mapping || n.installed);
  return (
    <section className="slx-sec" aria-label="Nozzle">
      <div className="slx-seg" role="radiogroup" aria-label="Nozzle size">
        <span className="slx-field__label">Nozzle</span>
        {sizes.map((n) => (
          <button
            key={n.nozzle}
            type="button"
            role="radio"
            aria-checked={value != null && Math.abs(n.nozzle - value) < 0.001}
            className="slx-seg__opt"
            title={n.installed ? "Fitted (the printer reports it)" : undefined}
            onClick={() => onChange(n.nozzle)}
          >
            {n.installed ? "● " : ""}
            {n.nozzle}
          </button>
        ))}
      </div>
      {warn && view.installed != null && (
        <p className="slx-warn">
          Not installed ({view.installed} is). Send will ask you to swap first.
        </p>
      )}
    </section>
  );
}

// ── parts ───────────────────────────────────────────────────────────────────

function PartCard({
  part,
  size,
  selected,
  onSelect,
  onCopies,
  onRemove,
  onFil,
  projFils,
  onProjFil,
  swatches,
  slots,
  stock,
  loadStock,
  printerName,
  guessed,
  limits,
}: {
  part: Part;
  size: [number, number, number];
  selected: boolean;
  onSelect: () => void;
  onCopies: (n: number) => void;
  onRemove: () => void;
  onFil: (f: FilChoice) => void;
  /** A multi-colour 3MF project: the pick for each of its own filaments. */
  projFils: FilChoice[] | null;
  /** A pick for this part only; null = back to the shared pick. */
  onProjFil: (i: number, f: FilChoice | null) => void;
  /** The colours the part prints in (as mapped), one per file filament. */
  swatches: (string | null)[];
  slots: LoadedSlot[];
  stock: SpoolRow[] | null;
  loadStock: () => void;
  printerName: string;
  guessed: string[];
  limits: PrinterLimits;
}) {
  const fil = { slots, stock, loadStock, printerName, guessed, limits };
  const [own, setOwn] = useState(false);
  // A project prints with the shared picks above; its own picks are exceptions.
  const ownRows = projFils && part.projWants ? part.projWants.map((w, i) => ({ w, i })).filter(({ i }) => own || part.projFils?.[i]) : [];
  return (
    <div className={`slx-part${selected ? " slx-part--sel" : ""}`} onClick={onSelect}>
      <div className="slx-part__row">
        <span className="slx-part__name">{part.name}</span>
        <button type="button" className="slx-x" aria-label={`Remove ${part.name}`} onClick={(e) => (e.stopPropagation(), onRemove())}>
          ✕
        </button>
      </div>
      <div className="slx-part__row slx-part__meta">
        <span>
          {part.error
            ? part.error
            : part.tri
              ? part.plateTris
                ? `${Object.keys(part.plateTris).length} plates · as laid out in the file`
                : `${Math.round(size[0])} × ${Math.round(size[1])} × ${Math.round(size[2])} mm · ${part.face}`
              : "Loading…"}
        </span>
        <span className="slx-stepper" role="group" aria-label="Copies">
          <button type="button" aria-label="Fewer copies" disabled={part.copies <= 1} onClick={(e) => (e.stopPropagation(), onCopies(part.copies - 1))}>
            −
          </button>
          <output aria-live="polite">{part.copies}</output>
          <button type="button" aria-label="More copies" disabled={part.copies >= 200} onClick={(e) => (e.stopPropagation(), onCopies(part.copies + 1))}>
            +
          </button>
        </span>
      </div>
      {projFils && part.projWants ? (
        <>
          <div className="slx-part__row">
            <span className="slx-part__swatches" aria-label="Its colours">
              {swatches.map((h, k) => (
                <FilamentSwatch key={k} colours={h ? [h] : []} size={14} />
              ))}
            </span>
            <button
              type="button"
              className="slx-reset"
              aria-expanded={own}
              onClick={(e) => {
                e.stopPropagation();
                setOwn((o) => !o);
              }}
            >
              {own ? "Done" : "Different filament for this part…"}
            </button>
          </div>
          {ownRows.length > 0 && (
            <ul className="slx-projfils" aria-label={`${part.name}: its own picks`}>
              {ownRows.map(({ w, i }) => (
                <li key={i}>
                  <span className="slx-projfils__want">
                    <FilamentSwatch colours={w.colour ? [w.colour.replace(/^#/, "")] : []} size={12} />
                    <span className="slx-note-sm">
                      Filament {i + 1} · {w.material ?? "?"}
                    </span>
                    {part.projFils?.[i] && (
                      <>
                        <span className="slx-badge slx-badge--info">only this part</span>
                        <button type="button" className="slx-reset" onClick={(e) => (e.stopPropagation(), onProjFil(i, null))}>
                          Use the shared pick
                        </button>
                      </>
                    )}
                  </span>
                  <FilRow choice={projFils[i] ?? { kind: "auto" }} onFil={(f) => onProjFil(i, f)} want={w} title={`${part.name} · Filament ${i + 1}: print it with`} {...fil} />
                </li>
              ))}
            </ul>
          )}
        </>
      ) : (
        <FilRow choice={part.fil} onFil={onFil} want={{ colour: part.colour }} {...fil} />
      )}
    </div>
  );
}

/** One filament pick: the button showing it and the picker to change it. */
function FilRow({
  choice,
  onFil,
  slots,
  stock,
  loadStock,
  printerName,
  guessed,
  limits,
  want,
  title,
  flag,
  usedBy,
  onSwap,
  onLoad,
}: {
  choice: FilChoice;
  onFil: (f: FilChoice) => void;
  slots: LoadedSlot[];
  stock: SpoolRow[] | null;
  loadStock: () => void;
  printerName: string;
  guessed: string[];
  limits: PrinterLimits;
  /** The file's filament this pick is for (sorts the spool search). */
  want: SpoolWant;
  /** The picker's title ("PLA · 3 parts"). */
  title?: string;
  /** A flag on the chip ("no close colour, pick one"). */
  flag?: string | null;
  /** Per slot, the colours of other file filaments printing from it (offers "Swap"). */
  usedBy?: Record<number, string[]>;
  onSwap?: (tool: number) => void;
  /** Load a spool of it into a slot (the remap and load panel). */
  onLoad?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const slot = choice.kind === "slot" ? slots.find((s) => s.tool === choice.slot) : choice.kind === "auto" ? slots[0] : undefined;
  const spool = choice.kind === "spool" ? stock?.find((s) => s.spool.id === choice.spoolId)?.spool : undefined;
  const filName = spool ? `#${spool.id} ${spool.name}` : choice.kind === "spool" ? `Spool #${choice.spoolId}` : slot ? slotName(slot) : "Generic PLA";
  const colours = spool ? spoolColours(spool) : slot ? slotColour(slot) : [];
  const isGuess = guessed.some((g) => g.includes(filName));
  const badge = flag
    ? { t: flag, tone: "warn" }
    : isGuess
      ? { t: "guessed", tone: "warn" }
      : choice.kind === "spool"
        ? { t: "from stock", tone: "info" }
        : slot
          ? { t: slot.label, tone: "ok" }
          : { t: "generic", tone: "warn" };
  // A spool picked earlier needs the stock list for its name and colour.
  useEffect(() => {
    if (choice.kind === "spool" && !stock) loadStock();
  }, [choice.kind, stock, loadStock]);
  return (
    <div className="slx-filrow">
      <button
        type="button"
        className="slx-fil"
        aria-haspopup="dialog"
        onClick={(e) => {
          e.stopPropagation();
          loadStock();
          setOpen(true);
        }}
      >
        <FilamentSwatch colours={colours} size={14} />
        <span className="slx-fil__name">{filName}</span>
        <span className={`slx-badge slx-badge--${badge.tone}`}>{badge.t}</span>
      </button>
      {open && (
        <SpoolSearch
          title={title}
          slots={slots.map((s) => ({ tool: s.tool, label: s.label, name: slotName(s), colours: slotColour(s), users: usedBy?.[s.tool] ?? [] }))}
          currentSlot={choice.kind === "slot" ? choice.slot : null}
          onPickSlot={(tool) => {
            onFil({ kind: "slot", slot: tool });
            setOpen(false);
          }}
          onSwapSlot={
            onSwap && choice.kind === "slot"
              ? (tool) => {
                  onSwap(tool);
                  setOpen(false);
                }
              : undefined
          }
          onLoad={
            onLoad
              ? () => {
                  onLoad();
                  setOpen(false);
                }
              : undefined
          }
          stock={stock}
          want={want}
          limits={limits}
          printerName={printerName}
          current={choice.kind === "spool" ? choice.spoolId : null}
          onPick={(id) => {
            onFil({ kind: "spool", spoolId: id });
            setOpen(false);
          }}
          onClose={() => setOpen(false)}
        />
      )}
    </div>
  );
}

/** A stock spool's colours (a multi-colour spool has no single `color_hex`). */
function spoolColours(s: SpoolRow["spool"]): string[] {
  return s.multi_color_hexes.length ? s.multi_color_hexes : s.color_hex ? [s.color_hex] : [];
}

function AddParts({ onAdd }: { onAdd: (ids: number[]) => void }) {
  const [open, setOpen] = useState(false);
  const [path, setPath] = useState("");
  const [q, setQ] = useState("");
  const [rows, setRows] = useState<LibraryEntry[] | null>(null);
  const [drag, setDrag] = useState(false);
  const [err, setErr] = useState("");
  const file = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (!open) return;
    let live = true;
    setRows(null);
    lib.list(path).then(
      (r) => live && setRows(r.entries),
      (e) => live && setErr(errText(e)),
    );
    return () => {
      live = false;
    };
  }, [open, path]);
  const upload = (files: File[]) => {
    const ok = files.filter((f) => isModelName(f.name));
    if (!ok.length) return setErr("Drop STL or 3MF files.");
    setErr("");
    lib.upload("Models", ok).then(
      (r) => onAdd(r.entries.filter((e) => isModelName(e.name)).map((e) => e.id)),
      (e) => setErr(errText(e)),
    );
  };
  const words = q.trim().toLowerCase();
  const shown = (rows ?? []).filter((e) => (e.kind === "folder" || isModelName(e.name)) && (!words || e.name.toLowerCase().includes(words)));
  const up = path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "";
  return (
    <div
      className={`slx-add${drag ? " slx-add--drag" : ""}`}
      onDragOver={(e) => {
        e.preventDefault();
        setDrag(true);
      }}
      onDragLeave={() => setDrag(false)}
      onDrop={(e) => {
        e.preventDefault();
        setDrag(false);
        upload([...e.dataTransfer.files]);
      }}
    >
      <p className="slx-add__line">
        <button type="button" className="slx-linkbtn" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
          + Add from Library
        </button>
        <span className="slx-note-sm">, or drop STL / 3MF here (</span>
        <button type="button" className="slx-linkbtn" onClick={() => file.current?.click()}>
          browse
        </button>
        <span className="slx-note-sm">)</span>
      </p>
      <input ref={file} type="file" accept=".stl,.3mf" multiple hidden onChange={(e) => upload([...(e.target.files ?? [])])} />
      {err && <p className="slx-warn">{err}</p>}
      {open && (
        <div className="slx-add__pick">
          <div className="slx-add__bar">
            {path && (
              <button type="button" className="ui-btn ui-btn--small" onClick={() => setPath(up)}>
                ← Up
              </button>
            )}
            <span className="slx-note-sm">Library{path ? ` › ${path.split("/").join(" › ")}` : ""}</span>
          </div>
          <input className="slx-input" type="search" placeholder="Filter this folder" aria-label="Filter this folder" value={q} onChange={(e) => setQ(e.target.value)} />
          <ul className="slx-add__list">
            {rows == null && <li className="slx-note-sm">Loading…</li>}
            {rows && shown.length === 0 && <li className="slx-note-sm">No folder, STL or 3MF here.</li>}
            {shown.map((r) => (
              <li key={r.id}>
                <button
                  type="button"
                  className="slx-fil__opt"
                  onClick={() => {
                    if (r.kind === "folder") {
                      setPath(r.path);
                      setQ("");
                    } else {
                      onAdd([r.id]);
                      setOpen(false);
                    }
                  }}
                >
                  <span>{r.kind === "folder" ? `▸ ${r.name}` : r.name}</span>
                </button>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}

// ── settings ────────────────────────────────────────────────────────────────

function CommonRowView({
  row,
  get,
  base,
  changed,
  onSet,
  onReset,
}: {
  row: CommonRow;
  get: (k: string) => unknown;
  base: Values;
  changed: boolean;
  onSet: (v: Values) => void;
  onReset: () => void;
}) {
  const baseGet = (k: string) => base[k];
  const sub = changed ? `preset: ${rowText(row, baseGet)} · ${row.keys.join(" + ")}` : null;
  return (
    <div className={`slx-row${changed ? " slx-row--changed" : ""}`}>
      <div className="slx-row__text">
        <span className="slx-row__label">{row.label}</span>
        {sub && <span className="slx-row__sub">{sub}</span>}
      </div>
      <div className="slx-row__ctl">
        {row.kind === "seg" && (
          <div className="slx-seg" role="radiogroup" aria-label={row.label}>
            {row.options.map((o) => (
              <button key={o.value} type="button" role="radio" aria-checked={row.read(get) === o.value} className="slx-seg__opt" onClick={() => onSet(row.write(o.value))}>
                {o.label}
              </button>
            ))}
          </div>
        )}
        {row.kind === "select" && (
          <Select
            aria-label={row.label}
            size="sm"
            value={row.read(get)}
            onChange={(v: string) => onSet(row.write(v))}
            options={[
              ...(row.options.some((o) => o.value === row.read(get)) ? [] : [{ value: row.read(get), label: row.read(get) }]),
              ...row.options.map((o) => ({ value: o.value, label: o.label })),
            ]}
          />
        )}
        {row.kind === "step" && (
          <span className="slx-stepper" role="group" aria-label={row.label}>
            <button type="button" aria-label={`Less ${row.label.toLowerCase()}`} onClick={() => onSet({ [row.key]: stepValue(row, get(row.key), -1) })}>
              −
            </button>
            <output aria-live="polite">{rowText(row, get)}</output>
            <button type="button" aria-label={`More ${row.label.toLowerCase()}`} onClick={() => onSet({ [row.key]: stepValue(row, get(row.key), 1) })}>
              +
            </button>
          </span>
        )}
        {changed && (
          <button type="button" className="slx-reset" onClick={onReset}>
            Reset
          </button>
        )}
      </div>
    </div>
  );
}

function AllSettings({
  schema,
  base,
  overrides,
  title,
  onSet,
  onReset,
  onClose,
}: {
  schema: SettingsSchema | null;
  base: Values;
  overrides: Values;
  title: string;
  onSet: (k: string, v: string) => void;
  onReset: (k: string) => void;
  onClose: () => void;
}) {
  const [q, setQ] = useState("");
  const [onlyChanged, setOnlyChanged] = useState(false);
  const cats = useMemo(() => {
    const seen: string[] = [];
    for (const s of schema?.settings ?? []) if (s.category && s.preset === "process" && !seen.includes(s.category)) seen.push(s.category);
    return seen;
  }, [schema]);
  const [cat, setCat] = useState<string | null>(null);
  const curCat = cat ?? cats[0] ?? null;
  const words = q.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const shown = (schema?.settings ?? []).filter(
    (s) =>
      s.category &&
      s.preset === "process" &&
      s.key in base &&
      (onlyChanged
        ? s.key in overrides
        : words.length
          ? words.every((w) => `${s.label ?? ""} ${s.key} ${s.category}`.toLowerCase().includes(w))
          : s.category === curCat),
  );
  return (
    <div className="slx-all" role="dialog" aria-label="All settings">
      <div className="slx-all__head">
        <p className="slx-all__title">
          All settings <span className="slx-note-sm">{title}</span>
        </p>
        <button type="button" className="slx-close" aria-label="Close all settings" onClick={onClose}>
          ✕
        </button>
      </div>
      <div className="slx-all__bar">
        <input className="slx-input" type="search" placeholder="Search every setting" aria-label="Search settings" value={q} onChange={(e) => setQ(e.target.value)} />
        <Checkbox compact className="slx-check" checked={onlyChanged} onChange={setOnlyChanged}>
          Changed only
        </Checkbox>
      </div>
      {!words.length && !onlyChanged && (
        <div className="slx-tabs slx-tabs--wrap" role="tablist" aria-label="Categories">
          {cats.map((c) => {
            const n = (schema?.settings ?? []).filter((s) => s.category === c && s.key in overrides).length;
            return (
              <button key={c} type="button" role="tab" aria-selected={c === curCat} className="slx-tab" onClick={() => setCat(c)}>
                {c}
                {n ? ` · ${n}` : ""}
              </button>
            );
          })}
        </div>
      )}
      <ul className="slx-all__list">
        {!schema && <li className="slx-note-sm">Loading the settings list…</li>}
        {schema && shown.length === 0 && (
          <li className="slx-note-sm">{onlyChanged ? 'Nothing changed yet. Untick "Changed only" to see every setting in this group.' : "No setting matches."}</li>
        )}
        {shown.map((s) => {
          const changed = s.key in overrides;
          const v = text(changed ? overrides[s.key] : base[s.key]);
          return (
            <li key={s.key} className={`slx-row${changed ? " slx-row--changed" : ""}`}>
              <div className="slx-row__text">
                <span className="slx-row__label" title={s.tooltip ?? undefined}>
                  {s.label ?? s.key}
                </span>
                <span className="slx-row__sub">{changed ? `preset: ${text(base[s.key]) || "—"} · ${s.key}` : s.key}</span>
              </div>
              <div className="slx-row__ctl">
                {s.type === "bool" ? (
                  <Checkbox compact aria-label={s.label ?? s.key} checked={v === "1"} onChange={(on) => onSet(s.key, on ? "1" : "0")} />
                ) : s.enum_values.length ? (
                  <Select
                    aria-label={s.label ?? s.key}
                    size="sm"
                    value={v}
                    onChange={(nv: string) => onSet(s.key, nv)}
                    options={[
                      ...(s.enum_values.includes(v) ? [] : [{ value: v, label: v }]),
                      ...s.enum_values.map((ev, i) => ({ value: ev, label: s.enum_labels[i] || ev })),
                    ]}
                  />
                ) : (
                  <ValueInput value={v} unit={s.sidetext} label={s.label ?? s.key} onCommit={(nv) => onSet(s.key, nv)} />
                )}
                {changed && (
                  <button type="button" className="slx-reset" onClick={() => onReset(s.key)}>
                    Reset
                  </button>
                )}
              </div>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

function ValueInput({ value, unit, label, onCommit }: { value: string; unit: string | null; label: string; onCommit: (v: string) => void }) {
  const [v, setV] = useState(value);
  useEffect(() => setV(value), [value]);
  return (
    <span className="slx-value">
      <input
        className="slx-input slx-input--short"
        aria-label={label}
        value={v}
        onChange={(e) => setV(e.target.value)}
        onBlur={() => v !== value && onCommit(v)}
        onKeyDown={(e) => e.key === "Enter" && v !== value && onCommit(v)}
      />
      {unit && <span className="slx-note-sm">{unit}</span>}
    </span>
  );
}

// ── result ──────────────────────────────────────────────────────────────────

function ResultPanel({
  job,
  printerName,
  slots,
  picks,
  base,
  overrides,
  label,
  isBool,
  spilled,
}: {
  job: SliceJobInfo;
  /** Loose parts arranged by Orca (no 3MF project): extra plates mean they overflowed. */
  spilled: boolean;
  printerName: string;
  slots: LoadedSlot[];
  picks: FilChoice[];
  base: Values;
  overrides: Values;
  label: (k: string) => string;
  isBool: (k: string) => boolean;
}) {
  const time = job.plates.reduce((a, p) => a + p.time_secs, 0);
  const grams = job.plates.reduce((a, p) => a + p.weight_g, 0);
  const layers = job.plates.reduce((a, p) => Math.max(a, p.layer_count), 0);
  const per = gramsPerFilament(job);
  const { filaments } = filamentPicks(picks);
  const changes = changeList(base, overrides, label, isBool);
  return (
    <div className="slx-panel__body">
      <p className="slx-result__for">
        Sliced for {printerName} · {job.process}
        {job.nozzle != null ? ` · ${job.nozzle} mm nozzle` : ""}
      </p>
      <dl className="slx-facts">
        <dt>Time</dt>
        <dd>{duration(time)}</dd>
        <dt>Filament</dt>
        <dd>{grams.toFixed(1)} g</dd>
        <dt>Plates</dt>
        <dd>{job.plates.length}</dd>
        <dt>Layers</dt>
        <dd>{layers}</dd>
      </dl>
      {spilled && job.plates.length > 1 && (
        <p className="slx-spill" role="status">
          The parts didn&apos;t fit on one bed, so they were spread over {job.plates.length} plates. Each plate prints on its own.
        </p>
      )}
      <section className="slx-sec" aria-label="Filament">
        <h3 className="slx-label">Filament</h3>
        <ul className="slx-uses">
          {[...per.entries()].map(([id, g]) => {
            const pick = filaments[id - 1];
            const slot = pick?.slot != null ? slots.find((s) => s.tool === pick.slot) : undefined;
            const left = slot?.spool?.remaining_weight ?? null;
            const short = left != null && g > left;
            return (
              <li key={id} className={short ? "slx-uses--short" : undefined}>
                {slot && <FilamentSwatch colours={slotColour(slot)} size={12} />}
                <span>{job.filaments[id - 1] ?? `Filament ${id}`}</span>
                <span>
                  {g.toFixed(1)} g{left != null ? ` used of ${Math.round(left)} g left` : ""}
                  {short ? " · not enough" : ""}
                </span>
              </li>
            );
          })}
        </ul>
      </section>
      <section className="slx-sec" aria-label="Changed from the preset">
        <h3 className="slx-label">Changed from the preset</h3>
        {changes.length ? (
          <ul className="slx-list">
            {changes.map((c) => (
              <li key={c}>{c}</li>
            ))}
          </ul>
        ) : (
          <p className="slx-note-sm">Nothing. Sliced with the preset as it is.</p>
        )}
      </section>
      <section className="slx-sec" aria-label="Warnings">
        <h3 className="slx-label">Warnings</h3>
        {job.warnings.length || job.guessed.length ? (
          <ul className="slx-list">
            {job.warnings.map((w, i) => (
              <li key={i} className="slx-warn">
                {w.reason || w.message}
              </li>
            ))}
            {job.guessed.map((g) => (
              <li key={g} className="slx-warn">
                {g}: no Orca profile matches this filament exactly, so its material's generic one was used. Check temperatures before printing.
              </li>
            ))}
          </ul>
        ) : (
          <p className="slx-note-sm">None. Orca reported a clean slice.</p>
        )}
      </section>
    </div>
  );
}
