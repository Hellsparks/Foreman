import {
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { useOutletContext, useNavigate } from "react-router-dom";
import { api, viaPath } from "../api/client";
import { useEventStream } from "../hooks/useEventStream";
import type { PrinterWithStatus } from "../api/client";
import type { PrinterStatus } from "../api/types/PrinterStatus";
import type { FirmwareKind } from "../api/types/FirmwareKind";
import type { ShellContext } from "../shell/Shell";
import { SPOOL_TOPICS, spools, type LoadedSlot } from "../api/spools";
import LoadSpoolPanel from "../filament/LoadSpoolPanel";
import { useFilament } from "../filament/policy";
import { Checkbox, StatusChip, ProgressBar, Select, Swatch, Menu, PageHeader } from "../ui";
import { useSignedUrl } from "../hooks/useSignedUrl";
import { usePhone } from "../hooks/useMediaQuery";
import { everyText, maintenanceApi, type TaskTemplate } from "../api/maintenance";
import { setupApi, type Check } from "../api/setup";
import type { MarlinSettings } from "../api/types/MarlinSettings";
import MarlinFields, { useMarlinPresets } from "../setup/MarlinFields";
import { MARLIN_FORM, marlinSettings, validMarlinAddress, type MarlinForm } from "../setup/setupLogic";
import FleetGettingStarted from "../setup/FleetGettingStarted";
import {
  amsChips,
  chipState,
  fwLabel,
  printerMenuItems,
  statusSymbol,
  statusTone,
  statusWord,
  streamedNote,
  tempsLine,
} from "../fleet/cardParts";
import FleetCockpit from "../fleet/FleetCockpit";
import { nativeUiTarget, useOpenNativeUi } from "../nativeUi/NativeUiHost";
import FleetCockpitPhone from "../fleet/FleetCockpitPhone";
import { needsText, usePerms } from "../auth/permissions";
import "./Fleet.css";

// ── helpers ──────────────────────────────────────────────────────────────────

function formatSeconds(secs: number): string {
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  if (h > 0) return `${h} h ${m} m`;
  return `${m} m`;
}

function jobSubLine(status: PrinterStatus | null | undefined): string {
  if (!status) return "";
  if (status.remaining_time != null && status.remaining_time > 0) {
    const eta = new Date(Date.now() + status.remaining_time * 1000);
    const hh = eta.getHours().toString().padStart(2, "0");
    const mm = eta.getMinutes().toString().padStart(2, "0");
    return `${formatSeconds(status.remaining_time)} left · ends ${hh}:${mm}`;
  }
  if (status.print_duration != null && status.print_duration > 0) {
    return `Running ${formatSeconds(status.print_duration)}`;
  }
  return "";
}

// ── Fleet page ───────────────────────────────────────────────────────────────

const CONNECTION_TOPICS = ["printer.connection"];

export default function Fleet() {
  const navigate = useNavigate();
  const {
    statuses,
    connections,
    openInspector,
    closeInspector,
    inspectorOpen,
    inspectorBodyId,
  } = useOutletContext<ShellContext>();

  const [printers, setPrinters] = useState<PrinterWithStatus[]>([]);
  const [loading, setLoading] = useState(true);
  const [menuFor, setMenuFor] = useState<number | null>(null);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [showAddPanel, setShowAddPanel] = useState(false);
  const [slots, setSlots] = useState<LoadedSlot[]>([]);
  const [loadFor, setLoadFor] = useState<number | null>(null);

  // Snapshot timestamps for cache-busting (per printer).
  const [snapTs, setSnapTs] = useState<Record<number, number>>({});
  const snapInterval = useRef<ReturnType<typeof setInterval> | null>(null);

  const loadPrinters = useCallback(async () => {
    try {
      const list = await api.listPrinters();
      setPrinters(list);
    } catch (e) {
      console.error("Failed to load printers:", e);
    } finally {
      setLoading(false);
    }
  }, []);

  // Loaded spools only exist while spools are tracked; without them the cards
  // show the printer's own AMS trays and no load action.
  const { spools: tracksSpools } = useFilament();
  const loadSlots = useCallback(async () => {
    if (!tracksSpools) return setSlots([]);
    try {
      setSlots(await spools.loaded());
    } catch (e) {
      console.error("Failed to load spools:", e);
    }
  }, [tracksSpools]);

  useEffect(() => {
    loadPrinters();
    loadSlots();
  }, [loadPrinters, loadSlots]);

  const onSpoolEvent = useCallback(() => void loadSlots(), [loadSlots]);
  useEventStream(onSpoolEvent, SPOOL_TOPICS);
  // A path switch (LAN ↔ Bambu Cloud) changes what a printer allows: refetch
  // the list so its capabilities follow (websocket, no polling).
  const onConnectionEvent = useCallback(() => void loadPrinters(), [loadPrinters]);
  useEventStream(onConnectionEvent, CONNECTION_TOPICS);
  const phone = usePhone();

  // Refresh snapshots every 10 s.
  useEffect(() => {
    snapInterval.current = setInterval(() => {
      setSnapTs((prev) => {
        const next = { ...prev };
        printers.forEach((p) => { next[p.id] = Date.now(); });
        return next;
      });
    }, 10_000);
    return () => {
      if (snapInterval.current) clearInterval(snapInterval.current);
    };
  }, [printers]);

  // Close inspector when navigating away.
  useEffect(() => {
    return () => closeInspector();
  }, [closeInspector]);

  // Live status merged with REST snapshot.
  const liveStatus = (p: PrinterWithStatus): PrinterStatus | null => {
    return (statuses[p.id] as PrinterStatus | undefined) ?? p.status ?? null;
  };

  const selectPrinter = (id: number) => {
    setSelectedId(id);
    setLoadFor(null);
    openInspector();
  };

  const deselectPrinter = () => {
    setSelectedId(null);
    setLoadFor(null);
    closeInspector();
  };

  const startLoad = (id: number) => {
    setSelectedId(id);
    setLoadFor(id);
    setMenuFor(null);
    openInspector();
  };

  // Summary line.
  const summaryLine = (): string => {
    const count = printers.length;
    if (count === 0) return "No printers";
    const printing = printers.filter(
      (p) => (liveStatus(p)?.state ?? "offline") === "printing"
    ).length;
    const error = printers.filter(
      (p) => (liveStatus(p)?.state ?? "offline") === "error"
    ).length;
    const offline = printers.filter(
      (p) =>
        (connections[p.id] === "offline") ||
        (liveStatus(p)?.state === "offline")
    ).length;
    const parts: string[] = [`${count} printer${count !== 1 ? "s" : ""}`];
    if (printing) parts.push(`${printing} printing`);
    if (error) parts.push(`${error} error${error !== 1 ? "s" : ""}`);
    if (offline) parts.push(`${offline} offline`);
    return parts.join(" · ");
  };

  /** Adds the printer; the error to show in the form, or null. */
  const handleAdd = async (data: AddPrinterData): Promise<string | null> => {
    try {
      const created = await api.createPrinter({
        name: data.name,
        firmware: data.firmware,
        primary_url: data.url || null,
        api_key: data.apiKey || null,
        serial_number: data.serial || null,
        access_code: data.accessCode || null,
        username: data.username || undefined,
        marlin: data.marlin,
        tags: [],
        hardened_nozzle: false,
        slicer_profiles: [],
        sort_order: null,
        fail_after_checks: null,
        return_after_secs: null,
      });
      // Common service tasks the user kept ticked; a new printer starts at zero.
      if (data.templates.length > 0) {
        try {
          await maintenanceApi.fromTemplates(Number(created.id), data.templates, true);
        } catch (e) {
          console.error("Failed to add service tasks:", e);
        }
      }
      setShowAddPanel(false);
      loadPrinters();
      return null;
    } catch (e) {
      return e instanceof Error ? e.message : String(e);
    }
  };

  // Portal target for inspector content.
  const [portalTarget, setPortalTarget] = useState<Element | null>(null);
  useEffect(() => {
    // The inspector body div is rendered by Shell; find it once it's in the DOM.
    const el = document.getElementById(inspectorBodyId);
    setPortalTarget(el);
  }, [inspectorBodyId, inspectorOpen]);

  const selectedPrinter = printers.find((p) => p.id === selectedId) ?? null;

  const perms = usePerms();
  const mayAdd = perms.can("printer.manage");
  const addAction = {
    label: showAddPanel ? "Cancel adding a printer" : "Add printer",
    onClick: () => mayAdd && setShowAddPanel((v) => !v),
    locked: mayAdd ? undefined : needsText(perms.label("printer.manage")),
  };
  const addPanel = showAddPanel && (
    <div className="fleet__add-panel">
      <AddPrinterForm onSubmit={handleAdd} />
    </div>
  );
  // Desktop with printers: the cockpit (plan 09 phase C). Phone: the phone
  // cockpit, also with no printers (its empty state carries Add printer).
  const cockpit = !phone && !loading && printers.length > 0;
  const phoneCockpit = phone && !loading;

  return (
    <div className="fleet">
      {phoneCockpit ? (
        <FleetCockpitPhone
          printers={printers}
          statusOf={liveStatus}
          slots={slots}
          snapTs={snapTs}
          selectedId={selectedId}
          menuFor={menuFor}
          addAction={addAction}
          addPanel={addPanel}
          gettingStarted={<FleetGettingStarted onAdded={() => void loadPrinters()} />}
          onSelect={selectPrinter}
          onMenuToggle={(id) => setMenuFor((prev) => (prev === id ? null : id))}
          onOpenPage={(id) => navigate(`/printer/${id}`)}
          onLoadSpool={startLoad}
        />
      ) : cockpit ? (
        <FleetCockpit
          printers={printers}
          statusOf={liveStatus}
          slots={slots}
          snapTs={snapTs}
          selectedId={selectedId}
          menuFor={menuFor}
          addAction={addAction}
          addPanel={addPanel}
          onSelect={selectPrinter}
          onMenuToggle={(id) => setMenuFor((prev) => (prev === id ? null : id))}
          onOpenPage={(id) => navigate(`/printer/${id}`)}
          onLoadSpool={startLoad}
        />
      ) : (
        <>
      {/* ── Header ──────────────────────────────────────────────────────── */}
      <PageHeader title="Fleet" stats={summaryLine()} primary={addAction} />

      {/* ── Add printer panel ────────────────────────────────────────────── */}
      {addPanel}

      {/* ── Printer grid ─────────────────────────────────────────────────── */}
      {loading ? (
        <section className="fleet__grid page-fill" aria-label="Printers">
          <p className="fleet__loading">Loading printers…</p>
        </section>
      ) : printers.length === 0 ? (
        <section className="page-fill" aria-label="Getting started">
          <FleetGettingStarted onAdded={() => void loadPrinters()} />
        </section>
      ) : (
        <section className="fleet__grid page-fill" aria-label="Printers">
          {printers.map((p) => {
            const st = liveStatus(p);
            const state = st?.state ?? "offline";
            const isSelected = selectedId === p.id;
            const ts = snapTs[p.id] ?? 0;
            return (
              <PrinterCard
                key={p.id}
                printer={p}
                slots={slots.filter((s) => s.printer_id === p.id)}
                onLoadSpool={() => startLoad(p.id)}
                status={st}
                state={state}
                selected={isSelected}
                menuOpen={menuFor === p.id}
                snapshotTs={ts}
                onSelect={() => selectPrinter(p.id)}
                onMenuToggle={() => setMenuFor((prev) => (prev === p.id ? null : p.id))}
                onOpenPage={() => navigate(`/printer/${p.id}`)}
              />
            );
          })}
        </section>
      )}
        </>
      )}

      {/* ── Inspector portal ─────────────────────────────────────────────── */}
      {portalTarget && selectedPrinter && inspectorOpen &&
        createPortal(
          loadFor === selectedPrinter.id ? (
            <LoadSpoolPanel
              printerId={selectedPrinter.id}
              onClose={() => setLoadFor(null)}
              onLoaded={() => void loadSlots()}
            />
          ) : (
            <PrinterInspector
              printer={selectedPrinter}
              status={liveStatus(selectedPrinter)}
              slots={slots.filter((s) => s.printer_id === selectedPrinter.id)}
              onLoadSpool={() => startLoad(selectedPrinter.id)}
              onClose={deselectPrinter}
              onOpenPage={() => navigate(`/printer/${selectedPrinter.id}`)}
            />
          ),
          portalTarget
        )
      }
    </div>
  );
}

// ── PrinterCard ───────────────────────────────────────────────────────────────

export function PrinterCard({
  printer,
  slots,
  onLoadSpool,
  status,
  state,
  selected,
  menuOpen,
  snapshotTs,
  onSelect,
  onMenuToggle,
  onOpenPage,
}: {
  printer: PrinterWithStatus;
  slots: LoadedSlot[];
  onLoadSpool: () => void;
  status: PrinterStatus | null;
  state: string;
  selected: boolean;
  menuOpen: boolean;
  snapshotTs: number;
  onSelect: () => void;
  onMenuToggle: () => void;
  onOpenPage: () => void;
}) {
  const tone = statusTone(chipState(state, status));
  const pct =
    status?.progress != null ? Math.round(status.progress * 100) : 0;
  const hasProgress = pct > 0 && pct < 100;
  const chips = amsChips(status, printer.firmware, slots);
  const openNativeUi = useOpenNativeUi();
  const mayControl = usePerms().can("print.control_own");
  const menuItems = printerMenuItems(printer, state, slots, onOpenPage, onLoadSpool, openNativeUi, mayControl);
  const jobName = status?.filename ?? (!status ? "No report yet" : state === "offline" ? "Not reachable" : "Ready for next job");
  const sub = jobSubLine(status);
  const isOffline = state === "offline";
  // Only printers whose capabilities include a camera are asked for a snapshot (no 404s for Bambu).
  const snapshotUrl = useSignedUrl(isOffline || !printer.capabilities.webcam ? null : api.snapshotPath(printer.id, snapshotTs));

  return (
    <article
      className={`fleet-card${selected ? " fleet-card--selected" : ""}${isOffline ? " fleet-card--offline" : ""}`}
    >
      {/* Row 1: name + firmware tag + backup path label + menu */}
      <div className="fleet-card__toprow">
        <button
          type="button"
          className="fleet-card__name"
          onClick={onSelect}
        >
          {printer.name}
        </button>
        <span className="fleet-card__fw">{fwLabel(printer.firmware)}</span>
        {viaPath(printer) && (
          <span
            className="fleet-card__path-label"
            title={
              printer.reach === "cloud"
                ? "Watched over Bambu Cloud: status only, can't send"
                : `Connected via backup path: ${printer.active_path_name}`
            }
            style={{ fontSize: 11, color: "var(--fw-warning)", fontFamily: "var(--fw-mono)" }}
          >
            via {viaPath(printer)}
          </span>
        )}
        <div style={{ flex: 1 }} />
        <Menu
          label={`Actions for ${printer.name}`}
          open={menuOpen}
          onOpenChange={(o) => o !== menuOpen && onMenuToggle()}
          items={menuItems}
          trigger={(t) => (
            <button {...t} type="button" className="fleet-card__menu-btn" aria-label={`Actions for ${printer.name}`}>
              <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                <circle cx="5" cy="12" r="2" />
                <circle cx="12" cy="12" r="2" />
                <circle cx="19" cy="12" r="2" />
              </svg>
            </button>
          )}
        />
      </div>

      {/* Row 2: status + thumbnail */}
      <div className="fleet-card__mid">
        <div className="fleet-card__status">
          <StatusChip tone={tone} symbol={statusSymbol(chipState(state, status))} word={statusWord(chipState(state, status))} short={hasProgress && state === "printing" ? `${pct}%` : undefined} />
          <div className="fleet-card__job">{jobName}</div>
          {sub && <div className="fleet-card__sub">{sub}</div>}
          {streamedNote(status) && <div className="fleet-card__streamed">{streamedNote(status)}</div>}
        </div>
        <CameraThumb url={snapshotUrl} none={printer.reach === "cloud" ? "NO CAMERA OVER CLOUD" : "NO CAMERA"} />
      </div>

      {/* Progress bar */}
      {hasProgress && (
        <ProgressBar value={pct} />
      )}

      {/* Temps */}
      <div className="fleet-card__temps">{tempsLine(status)}</div>

      {/* Filament chips */}
      {chips.length > 0 && (
        <div className="fleet-card__chips">
          {chips.map((c, i) => (
            <span key={i} className="fleet-card__chip" title={c.source}>
              <Swatch
                kind={c.empty ? "empty" : "solid"}
                color={c.hex}
                size={14}
              />
              {c.label}
            </span>
          ))}
        </div>
      )}

    </article>
  );
}

// ── CameraThumb ───────────────────────────────────────────────────────────────

function CameraThumb({ url, none }: { url: string | null; none: string }) {
  const [err, setErr] = useState(false);
  // Reset error when url changes.
  useEffect(() => setErr(false), [url]);

  return (
    <div className="fleet-card__cam" aria-hidden="true">
      {url && !err ? (
        <img
          src={url}
          alt=""
          className="fleet-card__cam-img"
          onError={() => setErr(true)}
        />
      ) : (
        <span className="fleet-card__cam-label">
          {url ? "NO SIGNAL" : none}
        </span>
      )}
    </div>
  );
}

// ── PrinterInspector (rendered via portal) ────────────────────────────────────

function PrinterInspector({
  printer,
  status,
  slots,
  onLoadSpool,
  onClose,
  onOpenPage,
}: {
  printer: PrinterWithStatus;
  status: PrinterStatus | null;
  slots: LoadedSlot[];
  onLoadSpool: () => void;
  onClose: () => void;
  onOpenPage: () => void;
}) {
  const state = status?.state ?? "offline";
  const tone = statusTone(chipState(state, status));
  const pct =
    status?.progress != null ? Math.round(status.progress * 100) : 0;
  const hasProgress = pct > 0 && pct < 100;
  const chips = amsChips(status, printer.firmware, slots);
  const canLoad = slots.some((s) => s.writable);
  const readOnly = slots.find((s) => !s.writable)?.read_only_reason;
  const webUi = nativeUiTarget(printer);
  const openNativeUi = useOpenNativeUi();

  return (
    <div className="fleet-insp">
      {/* Header */}
      <div className="fleet-insp__header">
        <div className="fleet-insp__header-text">
          <div className="fleet-insp__type">
            Printer · {fwLabel(printer.firmware)}
          </div>
          <h2 className="fleet-insp__name">{printer.name}</h2>
          <StatusChip
            tone={tone}
            symbol={statusSymbol(chipState(state, status))}
            word={statusWord(chipState(state, status))}
          />
        </div>
        <button
          type="button"
          className="fleet-insp__close"
          aria-label="Close inspector"
          onClick={onClose}
        >
          ✕
        </button>
      </div>

      {/* Current job */}
      <div className="fleet-insp__section">
        <div className="fleet-insp__section-label">Current job</div>
        <div className="fleet-insp__job-name">
          {status?.filename ?? (!status ? "No report yet" : state === "offline" ? "Not reachable" : "Ready for next job")}
        </div>
        {jobSubLine(status) && (
          <div className="fleet-insp__job-sub">{jobSubLine(status)}</div>
        )}
        {streamedNote(status) && <div className="fleet-card__streamed">{streamedNote(status)}</div>}
        {hasProgress && (
          <div style={{ marginTop: "var(--fw-space-2)" }}>
            <ProgressBar value={pct} height={8} />
          </div>
        )}
      </div>

      {/* Temperatures */}
      <div className="fleet-insp__section">
        <div className="fleet-insp__section-label">Temperatures</div>
        <div className="fleet-insp__temps">{tempsLine(status)}</div>
      </div>

      {/* Loaded filament */}
      {(chips.length > 0 || canLoad) && (
        <div className="fleet-insp__section">
          <div className="fleet-insp__section-label">Loaded filament</div>
          {chips.map((c, i) => (
            <div key={i} className="fleet-insp__chip-row">
              <Swatch
                kind={c.empty ? "empty" : "solid"}
                color={c.hex}
                size={20}
              />
              <span className="fleet-insp__chip-label">{c.label}</span>
              {c.source && <span className="fleet-insp__job-sub"> · {c.source}</span>}
            </div>
          ))}
          {canLoad ? (
            <button type="button" className="fleet-insp__btn" style={{ marginTop: "var(--fw-space-2)" }} onClick={onLoadSpool}>
              Load spool…
            </button>
          ) : (
            readOnly && <div className="fleet-insp__job-sub">{readOnly}</div>
          )}
        </div>
      )}

      <div style={{ flex: 1 }} />

      {/* Footer buttons */}
      <div className="fleet-insp__footer">
        <button
          type="button"
          className="fleet-insp__btn fleet-insp__btn--primary"
          onClick={onOpenPage}
        >
          Open printer page
        </button>
        {webUi && (
          <button type="button" className="fleet-insp__btn" onClick={() => openNativeUi(webUi)}>
            Open {webUi.kind}
          </button>
        )}
      </div>
    </div>
  );
}

// ── AddPrinterForm ────────────────────────────────────────────────────────────

interface AddPrinterData {
  name: string;
  firmware: FirmwareKind;
  url: string;
  serial: string;
  accessCode: string;
  /** OctoPrint (and keyed Moonraker) API key; PrusaLink's, when set up with one. */
  apiKey: string;
  /** PrusaLink Digest user (`maker`); its password goes in `accessCode`. */
  username: string;
  /** Marlin (TCP): model / bed / nozzle / print mode. */
  marlin?: MarlinSettings;
  /** Maintenance template keys to add (5.3). */
  templates: string[];
}

function AddPrinterForm({ onSubmit }: { onSubmit: (data: AddPrinterData) => Promise<string | null> }) {
  const [name, setName] = useState("");
  const [firmware, setFirmware] = useState<FirmwareKind>("moonraker");
  const [url, setUrl] = useState("");
  const [serial, setSerial] = useState("");
  const [accessCode, setAccessCode] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [username, setUsername] = useState("maker");
  const [password, setPassword] = useState("");
  const isBambu = firmware === "bambu";
  const isOcto = firmware === "octoprint";
  const isPrusa = firmware === "prusalink";
  const isMarlin = firmware === "marlin_tcp";
  const testable = isOcto || isPrusa || isMarlin;
  const [marlin, setMarlin] = useState<MarlinForm>(MARLIN_FORM);
  const presets = useMarlinPresets(isMarlin);
  const marlinOk = isMarlin ? marlinSettings(marlin, presets) : null;
  const [formErr, setFormErr] = useState<string | null>(null);
  // Test button (OctoPrint, PrusaLink): what the probe found, or why it failed.
  const [test, setTest] = useState<{ busy: boolean; ok?: boolean; checks: Check[]; error?: string }>({ busy: false, checks: [] });
  const runTest = async () => {
    setTest({ busy: true, checks: [] });
    try {
      const r = await setupApi.probe({
        firmware,
        host: url.trim(),
        api_key: apiKey.trim() || undefined,
        ...(isPrusa ? { username: username.trim() || undefined, access_code: password || undefined } : {}),
      });
      setTest({ busy: false, ok: r.ok, checks: r.printer.checks });
      if (r.ok && !name.trim()) setName(r.printer.name);
    } catch (e) {
      setTest({ busy: false, checks: [], error: e instanceof Error ? e.message : String(e) });
    }
  };
  const [templates, setTemplates] = useState<TaskTemplate[]>([]);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  useEffect(() => {
    maintenanceApi.templates().then(
      (t) => {
        setTemplates(t);
        setPicked(new Set(t.map((x) => x.key)));
      },
      () => setTemplates([]),
    );
  }, []);

  const [saving, setSaving] = useState(false);
  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (saving || !name.trim()) return;
    if (isBambu ? (!url.trim() || !serial.trim() || !accessCode.trim()) : !url.trim()) return;
    if (isOcto && !apiKey.trim()) return;
    if (isPrusa && !password && !apiKey.trim()) return;
    if (isMarlin) {
      if (!validMarlinAddress(url)) return setFormErr("Enter the address with its port, e.g. 192.168.1.60:8888");
      if (typeof marlinOk === "string") return setFormErr(marlinOk);
    }
    setFormErr(null);
    setSaving(true);
    const err = await onSubmit({
      name: name.trim(),
      firmware,
      url: url.trim(),
      serial: serial.trim(),
      accessCode: isPrusa ? password : accessCode.trim(),
      apiKey: isOcto || isPrusa ? apiKey.trim() : "",
      username: isPrusa && password ? username.trim() || "maker" : "",
      marlin: isMarlin && marlinOk && typeof marlinOk !== "string" ? marlinOk : undefined,
      templates: [...picked],
    });
    setSaving(false);
    if (err) setFormErr(err);
  };

  return (
    <form className="fleet__form" onSubmit={handleSubmit}>
      <div className="fleet__form-row">
        <div className="fleet__form-field">
          <label className="fleet__form-label" htmlFor="add-name">Name</label>
          <input id="add-name" className="fleet__form-input" type="text" value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. HellV0" required />
        </div>
        <div className="fleet__form-field fleet__form-field--short">
          <label className="fleet__form-label" htmlFor="add-fw">Type</label>
          <Select
            id="add-fw"
            block
            value={firmware}
            onChange={(fw) => {
              setFirmware(fw);
              setTest({ busy: false, checks: [] });
            }}
            options={[
              { value: "moonraker" as FirmwareKind, label: "Moonraker" },
              { value: "octoprint" as FirmwareKind, label: "OctoPrint" },
              { value: "prusalink" as FirmwareKind, label: "Prusa (PrusaLink)" },
              { value: "marlin_tcp" as FirmwareKind, label: "Marlin (TCP)" },
              { value: "bambu" as FirmwareKind, label: "Bambu" },
            ]}
          />
        </div>
      </div>
      <div className="fleet__form-row">
        <div className="fleet__form-field">
          <label className="fleet__form-label" htmlFor="add-url">
            {isBambu ? "IP Address" : isOcto ? "OctoPrint URL" : isPrusa ? "Printer URL" : isMarlin ? "Address:port" : "Moonraker URL"}
          </label>
          <input
            id="add-url"
            className="fleet__form-input"
            type={isBambu || isMarlin ? "text" : "url"}
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder={
              isBambu ? "10.0.0.249" : isOcto ? "http://octopi.local" : isPrusa ? "http://192.168.1.50" : isMarlin ? "192.168.1.60:8888" : "http://10.0.0.177"
            }
            required
          />
        </div>
        {isMarlin && (
          <button type="button" className="fleet__form-test" onClick={() => void runTest()} disabled={test.busy || !validMarlinAddress(url)}>
            {test.busy ? "Testing…" : "Test"}
          </button>
        )}
        {isPrusa && (
          <>
            <div className="fleet__form-field fleet__form-field--short">
              <label className="fleet__form-label" htmlFor="add-user">User</label>
              <input id="add-user" className="fleet__form-input" type="text" autoComplete="off" value={username} onChange={(e) => setUsername(e.target.value)} placeholder="maker" />
            </div>
            <div className="fleet__form-field">
              <label className="fleet__form-label" htmlFor="add-password">Password</label>
              <input
                id="add-password"
                className="fleet__form-input"
                type="password"
                autoComplete="off"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder="Printer → Settings → Network → PrusaLink"
              />
            </div>
            <div className="fleet__form-field">
              <label className="fleet__form-label" htmlFor="add-apikey">API key (instead)</label>
              <input id="add-apikey" className="fleet__form-input" type="password" autoComplete="off" value={apiKey} onChange={(e) => setApiKey(e.target.value)} placeholder="Only if set up with a key" />
            </div>
            <button type="button" className="fleet__form-test" onClick={() => void runTest()} disabled={test.busy || !url.trim()}>
              {test.busy ? "Testing…" : "Test"}
            </button>
          </>
        )}
        {isOcto && (
          <>
            <div className="fleet__form-field">
              <label className="fleet__form-label" htmlFor="add-apikey">API key</label>
              <input id="add-apikey" className="fleet__form-input" type="password" autoComplete="off" value={apiKey} onChange={(e) => setApiKey(e.target.value)} placeholder="OctoPrint → Settings → Application Keys" required />
            </div>
            <button type="button" className="fleet__form-test" onClick={() => void runTest()} disabled={test.busy || !url.trim()}>
              {test.busy ? "Testing…" : "Test"}
            </button>
          </>
        )}
        {isBambu && (
          <>
            <div className="fleet__form-field">
              <label className="fleet__form-label" htmlFor="add-serial">Serial</label>
              <input id="add-serial" className="fleet__form-input" type="text" value={serial} onChange={(e) => setSerial(e.target.value)} placeholder="00W00A000000000" required />
            </div>
            <div className="fleet__form-field">
              <label className="fleet__form-label" htmlFor="add-access">Access code</label>
              <input id="add-access" className="fleet__form-input" type="password" value={accessCode} onChange={(e) => setAccessCode(e.target.value)} placeholder="8-digit code" required />
            </div>
          </>
        )}
        <button className="fleet__form-submit" type="submit" disabled={saving}>{saving ? "Adding…" : "Add"}</button>
      </div>
      {isMarlin && (
        <div className="fleet__form-row">
          <MarlinFields value={marlin} onChange={setMarlin} presets={presets} variant="fleet" />
        </div>
      )}
      {formErr && (
        <p className="fleet__form-check" data-ok="false" role="alert">
          {formErr}
        </p>
      )}
      {testable && (test.error || test.checks.length > 0) && (
        <ul className="fleet__form-checks" aria-label="Test result" data-ok={test.ok ? "true" : "false"}>
          {test.error && <li className="fleet__form-check" data-ok="false">{test.error}</li>}
          {test.checks.map((c) => (
            <li key={c.label} className="fleet__form-check" data-ok={c.ok ? "true" : "false"}>
              <span className="fleet__form-check-label">{c.ok ? "✓" : "✕"} {c.label}</span> {c.detail}
            </li>
          ))}
        </ul>
      )}
      {templates.length > 0 && (
        <fieldset className="fleet__form-tasks">
          <legend className="fleet__form-label">Service tasks to start with (optional)</legend>
          {templates.map((t) => (
            <Checkbox
              key={t.key}
              className="fleet__form-task"
              checked={picked.has(t.key)}
              onChange={(v) =>
                setPicked((s) => {
                  const n = new Set(s);
                  if (v) n.add(t.key);
                  else n.delete(t.key);
                  return n;
                })
              }
            >
              <span>
                {t.name} <span className="fleet__form-task-every">· every {everyText(t)}</span>
              </span>
            </Checkbox>
          ))}
        </fieldset>
      )}
    </form>
  );
}
