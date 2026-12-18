/**
 * The one Send flow (UI phase D): pick a file → pick a printer. Opened from the
 * top-bar Send, the phone Start print tab, a Library file's "Send…" and a project
 * plate's "Send…" (all through `useSend().openSend`). Desktop: centred dialog;
 * phone (< 760 px): full-screen sheet with the same content stacked.
 *
 * Grouping comes from `result.group` (`Verdict::group`), buttons from
 * `result.actions` (`Verdict::actions`) via `rowButtons`; nothing here re-decides them.
 */
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { isManualSwaps } from "../api/projects";
import { lib, send, type CompatResult, type LibraryFileDetails, type SendFile } from "../api/library";
import { spools as spoolsApi } from "../api/spools";
import type { LoadedSlot } from "../api/types/LoadedSlot";
import type { SwatchSpool } from "../api/types/SwatchSpool";
import type { PrinterState } from "../api/types/PrinterState";
import { usePhone } from "../hooks/useMediaQuery";
import { useSignedUrl } from "../hooks/useSignedUrl";
import { Checkbox, FilamentPicker, Select, StatusChip, type FilamentOption } from "../ui";
import { OverlayPortal } from "../ui/Popover";
import {
  BADGE,
  fileFacts,
  fitSummary,
  fixLabel,
  fixTool,
  fleetQueue,
  GROUPS,
  focusFirst,
  groupRows,
  outcome,
  plan,
  rowButtons,
  spoolOptions,
  duration,
  grams,
  materials,
  partSize,
  plateThumb,
  type SendMode,
} from "./sendLogic";
import { isModelName } from "../slicer/models";
import { requestSlicer } from "../slicer/SlicerProvider";
import "./SendDialog.css";

export interface SendToast {
  text: string;
  link: { to: string; label: string };
}

interface Props {
  /** Open straight on the printer step for this Library file. */
  fileId: number | null;
  /** Put this printer first in its group and mark it (from the slicer). */
  focusPrinter?: number | null;
  /** Plate of a multi-plate file to start on (from the Slicer). */
  startPlate?: number;
  /** Live printer state per printer id (Shell's event stream). */
  stateOf: (printerId: number) => PrinterState | null;
  onClose: () => void;
  onDone: (t: SendToast) => void;
}

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));
const pid = (r: CompatResult) => Number(r.printer_id);

function Thumb({ url, big }: { url: string | null | undefined; big?: boolean }) {
  const src = useSignedUrl(url ?? null);
  const cls = `sd-thumb${big ? " sd-thumb--big" : ""}`;
  if (!url || !src) return <span className={`${cls} sd-thumb--empty`} aria-hidden="true" />;
  return <img className={cls} src={src} alt="" loading="lazy" />;
}

export default function SendDialog({ fileId: initial, focusPrinter = null, startPlate = 1, stateOf, onClose, onDone }: Props) {
  const phone = usePhone();
  const titleId = useId();
  const box = useRef<HTMLDivElement>(null);
  const [fileId, setFileId] = useState<number | null>(initial);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  useEffect(() => {
    const f = requestAnimationFrame(() => box.current?.querySelector<HTMLElement>("input, button:not(.sd-close)")?.focus());
    return () => cancelAnimationFrame(f);
  }, [fileId]);

  return (
    <OverlayPortal>
      <div className={`sd-scrim${phone ? " sd-scrim--phone" : ""}`} role="presentation" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
        <div ref={box} role="dialog" aria-modal="true" aria-labelledby={titleId} className={`sd${phone ? " sd--phone" : ""}`} data-step={fileId == null ? "file" : "printer"}>
          <div className="sd__head">
            <h2 id={titleId} className="sd__title">
              Send <span className="sd__step">· {fileId == null ? "pick a file" : "pick a printer"}</span>
            </h2>
            <button type="button" className="sd-close" aria-label="Close" onClick={onClose}>
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
                <path d="M5 5l14 14M19 5L5 19" />
              </svg>
            </button>
          </div>
          {fileId == null ? (
            <FileStep onPick={setFileId} onClose={onClose} />
          ) : (
            <PrinterStep fileId={fileId} focusPrinter={focusPrinter} startPlate={fileId === initial ? startPlate : 1} stateOf={stateOf} onChangeFile={() => setFileId(null)} onClose={onClose} onDone={onDone} />
          )}
        </div>
      </div>
    </OverlayPortal>
  );
}

// ── step 1: file ────────────────────────────────────────────────────────────

function FileStep({ onPick, onClose }: { onPick: (id: number) => void; onClose: () => void }) {
  const navigate = useNavigate();
  const [q, setQ] = useState("");
  const [rows, setRows] = useState<SendFile[] | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    let live = true;
    // Typing waits a moment; the first (recent) list loads at once.
    const t = setTimeout(
      () =>
        send.files(q.trim(), q.trim() ? 20 : 12).then(
          (r) => live && (setRows(r), setError("")),
          (e) => live && setError(errText(e)),
        ),
      q ? 200 : 0,
    );
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [q]);

  return (
    <div className="sd__body sd-files">
      <input
        type="search"
        className="sd-search"
        placeholder="Search print files…"
        aria-label="Search print files"
        value={q}
        onChange={(e) => setQ(e.target.value)}
      />
      <p className="sd-label">{q.trim() ? "Matching files" : "Recent files"}</p>
      {error && (
        <p className="sd-error" role="alert">
          {error}
        </p>
      )}
      {rows == null && !error && <p className="sd-note">Loading…</p>}
      {rows && rows.length === 0 && <p className="sd-note">{q.trim() ? "No print file matches." : "No print files in the Library yet."}</p>}
      <ul className="sd-filelist" role="list">
        {(rows ?? []).map((f) => {
          const fit = fitSummary(f);
          return (
            <li key={f.entry.id}>
              <button type="button" className="sd-file" onClick={() => onPick(f.entry.id)}>
                <Thumb url={f.entry.thumb_url} />
                <span className="sd-file__text">
                  <span className="sd-file__name">{f.entry.name}</span>
                  <span className="sd-file__facts">{fileFacts(f.entry.tools, f.entry.print_time_secs, f.sliced_for) || f.entry.format?.toUpperCase()}</span>
                </span>
                <span className={`sd-file__fit sd-tone--${fit.tone}`}>{fit.text}</span>
              </button>
            </li>
          );
        })}
      </ul>
      <button
        type="button"
        className="sd-linkbtn"
        onClick={() => {
          onClose();
          navigate("/library");
        }}
      >
        Browse all folders in Library →
      </button>
      <button
        type="button"
        className="sd-linkbtn"
        onClick={() => {
          onClose();
          requestSlicer();
        }}
      >
        Slice a model (STL / 3MF) →
      </button>
    </div>
  );
}

// ── step 2: printer ─────────────────────────────────────────────────────────

function PrinterStep({
  fileId,
  focusPrinter,
  startPlate = 1,
  stateOf,
  onChangeFile,
  onClose,
  onDone,
}: {
  fileId: number;
  focusPrinter: number | null;
  /** The plate to start on (a multi-plate file opened from the Slicer). */
  startPlate?: number;
  stateOf: (id: number) => PrinterState | null;
  onChangeFile: () => void;
  onClose: () => void;
  onDone: (t: SendToast) => void;
}) {
  const navigate = useNavigate();
  const [details, setDetails] = useState<LibraryFileDetails | null>(null);
  const [rows, setRows] = useState<CompatResult[] | null>(null);
  const [error, setError] = useState("");
  const [copies, setCopies] = useState(1);
  const [plateOk, setPlateOk] = useState<Record<number, boolean>>({});
  const [busy, setBusy] = useState(false);
  const [fixFor, setFixFor] = useState<number | null>(null);
  const [swapAsk, setSwapAsk] = useState<{ msg: string; retry: () => void } | null>(null);

  // Bambu: which plate of a multi-plate 3MF, and the pre-print options.
  const [plate, setPlate] = useState(startPlate);
  const [levelling, setLevelling] = useState(true);
  const [flowCali, setFlowCali] = useState(false);
  const [timelapse, setTimelapse] = useState(false);

  const recheck = useCallback(
    () =>
      send.check(fileId, plate > 1 ? plate : undefined).then(
        (r) => setRows(r),
        (e) => setError(errText(e)),
      ),
    [fileId, plate],
  );

  const first = useRef(true);
  useEffect(() => {
    // A new file starts on plate 1; the first one on the plate it was opened with.
    if (first.current) first.current = false;
    else setPlate(1);
  }, [fileId]);

  useEffect(() => {
    setDetails(null);
    setRows(null);
    lib.details(fileId).then(setDetails, (e) => setError(errText(e)));
  }, [fileId]);

  useEffect(() => {
    void recheck();
  }, [recheck]);

  const name = details?.entry.name ?? "this file";
  const plates = details?.meta?.plates ?? [];
  // A sliced 3MF: Bambu prints it by plate and takes the pre-print options.
  const isPlated = plates.length > 0;
  const plateMeta = plates.find((p) => p.index === plate);
  const tools = (plateMeta?.tools?.length ? plateMeta.tools : details?.meta?.tools) ?? details?.entry.tools ?? [];

  const go = async (mode: SendMode, r: CompatResult | null, acceptSwaps = false, withoutSpool = false) => {
    if (busy) return;
    setBusy(true);
    setError("");
    setSwapAsk(null);
    const printer = r ? { id: pid(r), name: r.printer_name } : null;
    const calls = plan(mode, printer?.id ?? null, copies);
    let done = 0;
    try {
      for (const c of calls) {
        await send.send({
          file_id: fileId,
          ...c,
          ...(done === 0 && c.mode === "print_now" ? { plate_confirm: !!(printer && plateOk[printer.id]) } : {}),
          ...(done === 0 && c.mode === "print_now" && withoutSpool ? { without_spool: true } : {}),
          accept_manual_swaps: acceptSwaps,
          ...(isPlated ? { plate, bed_levelling: levelling, flow_cali: flowCali, timelapse } : {}),
        });
        done++;
      }
    } catch (e) {
      if (done === 0) {
        if (isManualSwaps(e)) setSwapAsk({ msg: e.message, retry: () => void go(mode, r, true, withoutSpool) });
        else setError(errText(e));
        setBusy(false);
        return;
      }
      const t = outcome(mode, name, printer, done, calls.length);
      onDone({ ...t, text: `${t.text}: ${errText(e)}` });
      onClose();
      return;
    }
    onDone(outcome(mode, name, printer, done, calls.length));
    onClose();
  };

  const groups = focusFirst(groupRows(rows ?? []), focusPrinter);
  const fleet = fleetQueue(rows ?? []);
  const meta = details?.meta;
  const g = grams(tools);
  const colours = [...new Set(tools.map((t) => t.colour).filter((c): c is string => !!c))];

  return (
    <div className="sd__body sd-pick">
      <aside className="sd-facts" aria-label="File">
        <Thumb url={plateThumb(details?.entry.thumb_url, isPlated ? plate : 1)} big />
        <p className="sd-facts__name">{details?.entry.name ?? "Loading…"}</p>
        <dl className="sd-facts__list">
          <dt>Material</dt>
          <dd>{materials(tools) ?? "—"}</dd>
          <dt>Filament</dt>
          <dd>{g != null ? `${Math.round(g)} g` : "—"}</dd>
          <dt>Time</dt>
          <dd>{duration(meta?.print_time_secs ?? details?.entry.print_time_secs) ?? "—"}</dd>
          <dt>Part</dt>
          <dd>{partSize(meta)}</dd>
          {meta?.bed_width && meta?.bed_depth ? (
            <>
              <dt>Made for</dt>
              <dd>
                a {Math.round(meta.bed_width)} × {Math.round(meta.bed_depth)} mm bed
              </dd>
            </>
          ) : null}
          <dt>Sliced for</dt>
          <dd>
            {meta?.sliced_for
              ? `${meta.sliced_for.printer_name} · ${meta.sliced_for.machine}`
              : (meta?.printer_settings_id ?? meta?.printer_model ?? "—")}
          </dd>
          <dt>Colours</dt>
          <dd>
            {colours.length
              ? colours.map((c) => (
                  <span key={c} className="sd-dot" style={{ background: `#${c.replace(/^#/, "")}` }} title={c} aria-label={c} />
                ))
              : "—"}
          </dd>
        </dl>
        <div className="sd-copies" role="group" aria-label="Copies">
          <span className="sd-label">Copies</span>
          <button type="button" className="sd-step" aria-label="Fewer copies" disabled={copies <= 1} onClick={() => setCopies(copies - 1)}>
            −
          </button>
          <output className="sd-copies__n" aria-live="polite">
            {copies}
          </output>
          <button type="button" className="sd-step" aria-label="More copies" disabled={copies >= 50} onClick={() => setCopies(copies + 1)}>
            +
          </button>
        </div>
        {copies > 1 && <p className="sd-note">{copies} copies = {copies} jobs. Print now starts one and queues the rest on that printer.</p>}
        {plates.length > 1 && (
          <label className="sd-copies">
            <span className="sd-label">Plate</span>
            <Select
              aria-label="Plate"
              value={plate}
              onChange={setPlate}
              options={plates.map((p) => ({
                value: p.index,
                label: `Plate ${p.index}${p.print_time_secs ? ` · ${duration(p.print_time_secs)}` : ""}`,
              }))}
            />
          </label>
        )}
        {isPlated && (
          <fieldset className="sd-bambu" aria-label="Bambu print options">
            <legend className="sd-label">Bambu options</legend>
            <Checkbox checked={levelling} onChange={setLevelling}>Bed levelling</Checkbox>
            <Checkbox checked={flowCali} onChange={setFlowCali}>Flow calibration</Checkbox>
            <Checkbox checked={timelapse} onChange={setTimelapse}>Timelapse</Checkbox>
            <p className="sd-note">Filaments go to the slots that report a matching material and colour.</p>
          </fieldset>
        )}
        <button type="button" className="sd-linkbtn" onClick={onChangeFile}>
          ← Change file
        </button>
      </aside>

      <div className="sd-printers">
        {details && isModelName(details.entry.name) && (
          <div className="sd-warn" role="status">
            <span>This is a 3D model, not a print file: slice it for a printer first.</span>
            <button
              type="button"
              className="ui-btn ui-btn--primary"
              onClick={() => {
                requestSlicer({ libraryIds: [fileId] });
                onClose();
              }}
            >
              Slice first
            </button>
          </div>
        )}
        {error && (
          <p className="sd-error" role="alert">
            {error}
          </p>
        )}
        {swapAsk && (
          <div className="sd-warn" role="alert">
            <span>⚠ {swapAsk.msg}</span>
            <button type="button" className="ui-btn ui-btn--small" disabled={busy} onClick={swapAsk.retry}>
              Send anyway
            </button>
            <button type="button" className="ui-btn ui-btn--small" onClick={() => setSwapAsk(null)}>
              Cancel
            </button>
          </div>
        )}
        {rows == null && !error && <p className="sd-note">Checking printers…</p>}
        {rows && rows.length === 0 && <p className="sd-note">No printers yet. Add one on the Fleet page.</p>}
        {GROUPS.map(({ key, title }) =>
          groups[key].length ? (
            <section key={key} className="sd-group" data-group={key} aria-label={title}>
              <h3 className="sd-label">
                {title} · {groups[key].length}
              </h3>
              <ul className="sd-rows" role="list">
                {groups[key].map((r) => (
                  <PrinterRow
                    key={pid(r)}
                    r={r}
                    focus={pid(r) === focusPrinter}
                    state={stateOf(pid(r))}
                    busy={busy}
                    plateOk={!!plateOk[pid(r)]}
                    onPlate={(v) => setPlateOk((p) => ({ ...p, [pid(r)]: v }))}
                    onSend={(mode) => void go(mode, r)}
                    onUntracked={() => void go("print_now", r, false, true)}
                    onSettings={() => {
                      navigate(`/settings/slicing?printer=${pid(r)}`);
                      onClose();
                    }}
                    onReslice={
                      meta?.sliced_for?.sources.length
                        ? () => {
                            {
                              const sf = meta.sliced_for!;
                              requestSlicer({
                                libraryIds: sf.sources.map(Number),
                                copies: sf.copies,
                                process: sf.process,
                                overrides: sf.overrides,
                                spoolId: sf.swatch_spool?.id ?? null,
                                printerId: pid(r),
                              });
                            }
                            onClose();
                          }
                        : null
                    }
                    fixOpen={fixFor === pid(r)}
                    onFix={() => setFixFor(fixFor === pid(r) ? null : pid(r))}
                    swatch={!!meta?.sliced_for?.swatch_spool}
                    fix={
                      meta?.sliced_for?.swatch_spool ? (
                        <SwatchSpoolFix
                          printerId={pid(r)}
                          spool={meta.sliced_for.swatch_spool}
                          onLoaded={async () => {
                            setFixFor(null);
                            await recheck();
                          }}
                        />
                      ) : (
                        <SpoolFix
                          printerId={pid(r)}
                          {...fixTool(tools)}
                          onLoaded={async () => {
                            setFixFor(null);
                            await recheck();
                          }}
                        />
                      )
                    }
                  />
                ))}
              </ul>
            </section>
          ) : null,
        )}
        <div className="sd-fleet">
          <button
            type="button"
            className="ui-btn sd-btn"
            disabled={busy || !rows || !fleet.enabled}
            aria-describedby={fleet.reason ? "sd-fleet-why" : undefined}
            onClick={() => void go("fleet_queue", null)}
          >
            Add to fleet queue{copies > 1 ? ` × ${copies}` : ""}
          </button>
          <span id="sd-fleet-why" className="sd-note">
            {rows && (fleet.reason ?? "The next free printer that can take it prints it.")}
          </span>
        </div>
      </div>
    </div>
  );
}

const STATE_WORD: Partial<Record<PrinterState, string>> = {
  idle: "Idle",
  printing: "Printing",
  paused: "Paused",
  error: "Error",
  offline: "Offline",
};

function PrinterRow({
  r,
  focus = false,
  state,
  busy,
  plateOk,
  onPlate,
  onSend,
  onUntracked,
  onReslice,
  onSettings,
  swatch,
  fixOpen,
  onFix,
  fix,
}: {
  r: CompatResult;
  focus?: boolean;
  state: PrinterState | null;
  busy: boolean;
  plateOk: boolean;
  onPlate: (v: boolean) => void;
  onSend: (mode: SendMode) => void;
  /** "Print without a spool", after its confirm. */
  onUntracked: () => void;
  /** "Re-slice for …": the parts this slice was made from, in the Slicer. */
  onReslice: (() => void) | null;
  /** Opens this printer's row in Settings › Slicing (start/end G-code). */
  onSettings?: () => void;
  /** The swatch's own spool: the fix names it. */
  swatch?: boolean;
  fixOpen: boolean;
  onFix: () => void;
  fix: React.ReactNode;
}) {
  const b = BADGE[r.verdict];
  const buttons = rowButtons(r);
  // A swatch names its spool ("Load #5 PLA Basic White").
  const fixText = r.group === "fix" ? (swatch && r.quick_fix ? `${r.quick_fix}…` : fixLabel(r.verdict)) : null;
  const [askUntracked, setAskUntracked] = useState(false);
  // A slice Foreman made can be made again for any printer that can't take it as
  // it is (another bed, other macros, or a Bambu needing a .gcode.3mf).
  const reslice = (r.verdict === "gcode" || r.verdict === "macros" || r.verdict === "unsupported") && onReslice;
  return (
    <li className={`sd-row${focus ? " sd-row--focus" : ""}`} data-verdict={r.verdict}>
      <div className="sd-row__head">
        <span className="sd-row__name">{r.printer_name}</span>
        {focus && r.group !== "cannot" && <span className="sd-row__state">Sliced for this printer</span>}
        <StatusChip tone={b.tone} symbol={b.tone === "ok" ? "●" : b.tone === "bad" ? "✖" : "○"} word={b.word} />
        {state && <span className="sd-row__state">{STATE_WORD[state] ?? state}</span>}
      </div>
      <p className="sd-row__reason">{r.reason}</p>
      {r.unconfirmed && <p className="sd-row__reason">? Filament unconfirmed: no spool is assigned to the AMS slot, only what the printer says.</p>}
      {r.actions.needs_plate_confirm && buttons.includes("print_now") && (
        <Checkbox checked={plateOk} onChange={onPlate}>
          Plate is clear: I removed the last print
        </Checkbox>
      )}
      {(fixText || buttons.length > 0 || r.without_spool || reslice || (r.verdict === "macros" && onSettings)) && (
        <div className="sd-row__actions">
          {reslice && (
            <button type="button" className="ui-btn ui-btn--primary sd-btn" disabled={busy} onClick={reslice}>
              Re-slice for {r.printer_name}
            </button>
          )}
          {r.verdict === "macros" && onSettings && (
            <button type="button" className="ui-btn sd-btn" onClick={onSettings}>
              Start G-code settings
            </button>
          )}
          {fixText && (
            <button type="button" className="ui-btn ui-btn--primary sd-btn" aria-expanded={fixOpen} disabled={busy} onClick={onFix}>
              {fixText}
            </button>
          )}
          {buttons.includes("print_now") && (
            <button
              type="button"
              className="ui-btn ui-btn--primary sd-btn"
              disabled={busy || (r.actions.needs_plate_confirm && !plateOk)}
              onClick={() => onSend("print_now")}
            >
              Print now
            </button>
          )}
          {buttons.includes("queue") && (
            <button type="button" className="ui-btn sd-btn" disabled={busy} onClick={() => onSend("queue")}>
              Queue on {r.printer_name}
            </button>
          )}
          {r.without_spool && (
            <button type="button" className="ui-btn sd-btn" aria-expanded={askUntracked} disabled={busy} onClick={() => setAskUntracked(!askUntracked)}>
              Print without a spool
            </button>
          )}
        </div>
      )}
      {askUntracked && r.without_spool && (
        <div className="sd-warn" role="alert">
          <span>Filament won't be tracked for this job: no spool is charged, and the job shows "untracked filament".</span>
          <button
            type="button"
            className="ui-btn ui-btn--primary ui-btn--small"
            disabled={busy}
            onClick={() => {
              setAskUntracked(false);
              onUntracked();
            }}
          >
            Print untracked
          </button>
          <button type="button" className="ui-btn ui-btn--small" onClick={() => setAskUntracked(false)}>
            Cancel
          </button>
        </div>
      )}
      {fixOpen && fix}
    </li>
  );
}

// ── inline spool fix ────────────────────────────────────────────────────────

function SpoolFix({ printerId, tool, material, onLoaded }: { printerId: number; tool: number; material: string | null; onLoaded: () => Promise<void> }) {
  const labelId = useId();
  const [options, setOptions] = useState<FilamentOption[] | null>(null);
  const [pick, setPick] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let live = true;
    spoolsApi.candidates(printerId, tool).then(
      (c) => live && setOptions(spoolOptions(c, material)),
      (e) => live && setError(errText(e)),
    );
    return () => {
      live = false;
    };
  }, [printerId, tool, material]);

  const load = async () => {
    if (pick == null) return;
    setBusy(true);
    setError("");
    try {
      await spoolsApi.load(printerId, tool, pick);
      await onLoaded();
    } catch (e) {
      setError(errText(e));
      setBusy(false);
    }
  };

  return (
    <div className="sd-fix">
      <span id={labelId} className="sd-label">
        {material ? `${material} spool for tool ${tool}` : `Spool for tool ${tool}`}
      </span>
      {options == null && !error && <p className="sd-note">Loading spools…</p>}
      {options && options.length === 0 && <p className="sd-note">No {material ?? ""} spool in stock.</p>}
      {options && options.length > 0 && (
        <div className="sd-fix__row">
          <FilamentPicker options={options} value={pick} onChange={setPick} labelledBy={labelId} placeholder={`Pick a ${material ?? ""} spool`} />
          <button type="button" className="ui-btn ui-btn--primary sd-btn" disabled={busy || pick == null} onClick={() => void load()}>
            {busy ? "Loading…" : "Load"}
          </button>
        </div>
      )}
      {error && (
        <p className="sd-error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

/** A swatch's own spool: the owner says which slot (AMS) or toolhead it is in,
 *  confirms it is physically there, and Foreman assigns it; the card then re-checks. */
function SwatchSpoolFix({ printerId, spool, onLoaded }: { printerId: number; spool: SwatchSpool; onLoaded: () => Promise<void> }) {
  const [slots, setSlots] = useState<LoadedSlot[] | null>(null);
  const [slot, setSlot] = useState<number | null>(null);
  const [there, setThere] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    let live = true;
    spoolsApi.loaded().then(
      (all) => {
        if (!live) return;
        const mine = all.filter((s) => s.printer_id === printerId);
        setSlots(mine);
        setSlot(mine.length === 1 ? mine[0].tool : null);
      },
      (e) => live && setError(errText(e)),
    );
    return () => {
      live = false;
    };
  }, [printerId]);

  const chosen = slots?.find((s) => s.tool === slot) ?? null;
  const assign = async () => {
    if (slot == null) return;
    setBusy(true);
    setError("");
    try {
      await spoolsApi.load(printerId, slot, spool.id);
      await onLoaded();
    } catch (e) {
      setError(errText(e));
      setBusy(false);
    }
  };

  return (
    <div className="sd-fix">
      <span className="sd-label">Put {spool.name} in the printer</span>
      {slots == null && !error && <p className="sd-note">Loading slots…</p>}
      {slots && slots.length > 1 && (
        <div className="sd-fix__row">
          <Select
            aria-label="Slot"
            block
            placeholder="Which slot?"
            value={slot}
            onChange={(v: number) => setSlot(v)}
            options={slots.map((s) => ({ value: s.tool, label: `${s.label}${s.spool ? ` (now ${s.spool.name})` : ""}` }))}
          />
        </div>
      )}
      {chosen && (
        <Checkbox checked={there} onChange={setThere}>
          {spool.name} is in {chosen.label}
        </Checkbox>
      )}
      <div className="sd-fix__row">
        <button type="button" className="ui-btn ui-btn--primary sd-btn" disabled={busy || slot == null || !there} onClick={() => void assign()}>
          {busy ? "Assigning…" : "Assign"}
        </button>
      </div>
      {error && (
        <p className="sd-error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
