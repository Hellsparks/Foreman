import { useState, useCallback, useEffect, useMemo, useRef } from "react";
import { FilamentProvider } from "../filament/policy";
import { Outlet, useLocation, useNavigate } from "react-router-dom";
import { setupApi } from "../api/setup";
import Rail from "./Rail";
import TopBar from "./TopBar";
import { IS_TAURI } from "./window";
import DesktopNotices from "../desktop/DesktopNotices";
import Inspector from "./Inspector";
import NativeUiHost from "../nativeUi/NativeUiHost";
import PhoneNav, { type SheetKey } from "./PhoneNav";
import { NavSlotContext } from "./navSlot";
import { useScrollMemory } from "./useScrollMemory";
import SendProvider from "../send/SendProvider";
import SlicerProvider from "../slicer/SlicerProvider";
import { useEventStream } from "../hooks/useEventStream";
import type { PrinterStatus } from "../api/types/PrinterStatus";
import { needsText, pageNeeds, usePerms } from "../auth/permissions";
import { PageHeader } from "../ui";
import "./Shell.css";

/** Live printer statuses keyed by printer_id. */
export type StatusMap = Record<number, PrinterStatus>;
/** Connection state per printer_id. */
export type ConnectionMap = Record<number, string>;

export interface ShellContext {
  statuses: StatusMap;
  connections: ConnectionMap;
  /** Open the inspector panel (shows whatever the page rendered into it). */
  openInspector: () => void;
  /** Close the inspector panel. */
  closeInspector: () => void;
  /** Whether the inspector is currently open. */
  inspectorOpen: boolean;
  /** ID of the DOM element that pages can portal their inspector content into. */
  inspectorBodyId: string;
}

const INSPECTOR_BODY_ID = "shell-inspector-body";

/**
 * After sign-in on a server whose setup isn't finished, open the wizard once per
 * app load; it continues at the saved step (6.4). Leaving it is allowed.
 */
function useSetupRedirect() {
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const checked = useRef(false);
  // Only someone who can run the wizard gets sent there.
  const admin = usePerms().can("settings.system");
  useEffect(() => {
    if (checked.current || !admin) return;
    checked.current = true;
    setupApi
      .get()
      .then((ov) => {
        if (ov.needs_wizard && pathname !== "/setup") navigate("/setup", { replace: true });
      })
      .catch(() => {
        /* setup state unavailable: stay where we are */
      });
  }, [navigate, pathname, admin]);
}

/** A page the person can't open (typed URL or an old link): what it needs. */
function NoAccess({ needs }: { needs: readonly string[] }) {
  const perms = usePerms();
  return (
    <div>
      <PageHeader title="Not available" />
      <p className="page-placeholder">{needsText(needs.map(perms.label).join(" or "))}</p>
    </div>
  );
}

export default function Shell() {
  useSetupRedirect();
  const perms = usePerms();
  const { pathname } = useLocation();
  const needs = pageNeeds(pathname);
  const allowed = perms.canAny(needs);
  useScrollMemory("main-content");
  const [railCollapsed, setRailCollapsed] = useState(false);
  const [inspectorOpen, setInspectorOpen] = useState(false);

  // Live printer data from the event bus.
  const [statuses, setStatuses] = useState<StatusMap>({});
  const [connections, setConnections] = useState<ConnectionMap>({});

  const handleEvent = useCallback(
    (event: { type: string; [key: string]: unknown }) => {
      if (event.type === "printer_status") {
        const pid = event.printer_id as number;
        const status = event.status as PrinterStatus;
        setStatuses((prev) => ({ ...prev, [pid]: status }));
      } else if (event.type === "printer_connection") {
        const pid = event.printer_id as number;
        const conn = event.event as { kind: string };
        setConnections((prev) => ({ ...prev, [pid]: conn.kind }));
      }
    },
    []
  );

  const { connectionState } = useEventStream(handleEvent);

  const openInspector = useCallback(() => setInspectorOpen(true), []);
  const closeInspector = useCallback(() => setInspectorOpen(false), []);

  const context: ShellContext = {
    statuses,
    connections,
    openInspector,
    closeInspector,
    inspectorOpen,
    inspectorBodyId: INSPECTOR_BODY_ID,
  };

  const stateOf = useCallback((id: number) => statuses[id]?.state ?? null, [statuses]);
  const statusOf = useCallback((id: number) => statuses[id] ?? null, [statuses]);

  // Phone: the bottom bar's sheet, and where the page's section switcher goes.
  const [sheet, setSheet] = useState<{ key: SheetKey; open: boolean }>({ key: "more", open: false });
  const [navSlot, setNavSlot] = useState<HTMLDivElement | null>(null);
  const navSlotValue = useMemo(
    () => ({ slot: navSlot, close: () => setSheet((s) => ({ ...s, open: false })) }),
    [navSlot],
  );

  return (
    <FilamentProvider>
    <SendProvider stateOf={stateOf}>
    <SlicerProvider statusOf={statusOf}>
    <NativeUiHost>
    <NavSlotContext.Provider value={navSlotValue}>
    <div className="shell">
      <Rail
        collapsed={railCollapsed}
        onToggle={() => setRailCollapsed((c) => !c)}
      />

      <div className="shell__body">
        <TopBar connectionState={connectionState} />
        {IS_TAURI && <DesktopNotices />}

        <div className="shell__content">
          <main className="shell__work" id="main-content">
            {allowed ? <Outlet context={context} /> : <NoAccess needs={needs} />}
          </main>

          <Inspector
            open={inspectorOpen}
            onClose={closeInspector}
          >
            {/* Pages inject content here via React portal using INSPECTOR_BODY_ID */}
            <div id={INSPECTOR_BODY_ID} style={{ height: "100%" }} />
          </Inspector>
        </div>

        <PhoneNav sheet={sheet} onSheet={setSheet} slotRef={setNavSlot} />
      </div>
    </div>
    </NavSlotContext.Provider>
    </NativeUiHost>
    </SlicerProvider>
    </SendProvider>
    </FilamentProvider>
  );
}
