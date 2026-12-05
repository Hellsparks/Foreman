/**
 * "Open Mainsail" from anywhere in the app.
 *
 * Desktop app: a separate Foreman window per printer (Rust `open_native_ui`
 * focuses the open one). Browser: an in-app panel per printer with the same thin
 * title bar, dragged by the bar, resized from its edges, maximized by
 * double-clicking the bar; its place is remembered per printer.
 */
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { IS_TAURI, NO_DRAG } from "../shell/window";
import type { PrinterWithStatus } from "../api/client";
import NativeUiBar, { NativeUiFrame } from "./NativeUiBar";
import {
  clampRect,
  closePanel,
  focusPanel,
  openOrFocus,
  placeFor,
  savePlace,
  updatePanel,
  type NativeUiTarget,
  type Panel,
  type Rect,
} from "./panels";

type Open = (t: NativeUiTarget) => void;
const Ctx = createContext<Open | null>(null);

/** The target for a printer, when it has a web UI (server capability). */
export function nativeUiTarget(p: Pick<PrinterWithStatus, "id" | "name" | "capabilities" | "native_ui">): NativeUiTarget | null {
  if (!p.capabilities?.native_ui || !p.native_ui) return null;
  return {
    printerId: p.id,
    printerName: p.name,
    kind: p.native_ui.kind,
    url: p.native_ui.url,
    frameable: p.native_ui.frameable,
  };
}

/** Open (or focus) a printer's web UI. */
export function useOpenNativeUi(): Open {
  const ctx = useContext(Ctx);
  return useCallback(
    (t: NativeUiTarget) => {
      if (IS_TAURI) {
        void invoke("open_native_ui", {
          req: {
            printer_id: t.printerId,
            printer_name: t.printerName,
            kind: t.kind,
            url: t.url,
            frameable: t.frameable !== false,
          },
        }).catch((e) => console.error(`${t.printerName}: ${t.kind} window:`, e));
      } else if (ctx && t.frameable !== false) {
        ctx(t);
      } else {
        window.open(t.url, "_blank", "noopener,noreferrer");
      }
    },
    [ctx],
  );
}

export default function NativeUiHost({ children }: { children: ReactNode }) {
  const [panels, setPanels] = useState<Panel[]>([]);
  const open = useCallback<Open>((t) => {
    setPanels((ps) => openOrFocus(ps, t, () => placeFor(t.printerId, ps.length, window.innerWidth, window.innerHeight)));
  }, []);
  return (
    <Ctx.Provider value={open}>
      {children}
      {!IS_TAURI &&
        panels.map((p) => (
          <NativeUiPanel
            key={p.printerId}
            panel={p}
            front={p.order === Math.max(...panels.map((x) => x.order))}
            onFocus={() => setPanels((ps) => focusPanel(ps, p.printerId))}
            onClose={() => setPanels((ps) => closePanel(ps, p.printerId))}
            onChange={(patch) =>
              setPanels((ps) => {
                const next = updatePanel(ps, p.printerId, patch);
                const me = next.find((x) => x.printerId === p.printerId);
                if (me) savePlace(me);
                return next;
              })
            }
          />
        ))}
    </Ctx.Provider>
  );
}

const EDGES = ["n", "s", "e", "w", "ne", "nw", "se", "sw"] as const;
type Edge = (typeof EDGES)[number];

function resized(start: Rect, edge: Edge, dx: number, dy: number): Rect {
  let { x, y, w, h } = start;
  if (edge.includes("e")) w = start.w + dx;
  if (edge.includes("s")) h = start.h + dy;
  if (edge.includes("w")) {
    w = start.w - dx;
    x = start.x + dx;
  }
  if (edge.includes("n")) {
    h = start.h - dy;
    y = start.y + dy;
  }
  return { x, y, w, h };
}

function NativeUiPanel({
  panel,
  front,
  onFocus,
  onClose,
  onChange,
}: {
  panel: Panel;
  front: boolean;
  onFocus: () => void;
  onClose: () => void;
  onChange: (patch: Partial<Rect & { maximized: boolean }>) => void;
}) {
  const [reloadKey, setReloadKey] = useState(0);
  // While dragging or resizing, the iframe must not swallow the pointer.
  const [busy, setBusy] = useState(false);
  const gesture = useRef<{ edge: Edge | "move"; sx: number; sy: number; start: Rect } | null>(null);

  const begin = (edge: Edge | "move") => (e: ReactPointerEvent<HTMLElement>) => {
    if (e.button !== 0) return;
    if (edge === "move" && (panel.maximized || (e.target instanceof Element && e.target.closest(NO_DRAG)))) return;
    e.preventDefault();
    onFocus();
    e.currentTarget.setPointerCapture(e.pointerId);
    gesture.current = { edge, sx: e.clientX, sy: e.clientY, start: { x: panel.x, y: panel.y, w: panel.w, h: panel.h } };
    setBusy(true);
  };
  const move = (e: ReactPointerEvent<HTMLElement>) => {
    const g = gesture.current;
    if (!g) return;
    const dx = e.clientX - g.sx;
    const dy = e.clientY - g.sy;
    const r = g.edge === "move" ? { ...g.start, x: g.start.x + dx, y: g.start.y + dy } : resized(g.start, g.edge, dx, dy);
    onChange(clampRect(r, window.innerWidth, window.innerHeight));
  };
  const end = () => {
    gesture.current = null;
    setBusy(false);
  };

  // Keep the panel inside the window when the browser window shrinks.
  useEffect(() => {
    const fit = () => onChange(clampRect(panel, window.innerWidth, window.innerHeight));
    window.addEventListener("resize", fit);
    return () => window.removeEventListener("resize", fit);
  });

  const style = panel.maximized
    ? { zIndex: 900 + panel.order }
    : { left: panel.x, top: panel.y, width: panel.w, height: panel.h, zIndex: 900 + panel.order };

  return (
    <section
      className={`native-ui native-ui--panel${panel.maximized ? " native-ui--max" : ""}${front ? " native-ui--front" : ""}${busy ? " native-ui--busy" : ""}`}
      style={style}
      aria-label={`${panel.printerName} · ${panel.kind}`}
      onPointerDownCapture={onFocus}
    >
      <NativeUiBar
        printerName={panel.printerName}
        kind={panel.kind}
        onReload={() => setReloadKey((k) => k + 1)}
        onOpenInBrowser={() => window.open(panel.url, "_blank", "noopener,noreferrer")}
        onClose={onClose}
        onPointerDown={begin("move")}
        onDoubleClick={(e) => {
          if (e.target instanceof Element && e.target.closest(NO_DRAG)) return;
          onChange({ maximized: !panel.maximized });
        }}
      />
      <NativeUiFrame url={panel.url} kind={panel.kind} printerName={panel.printerName} reloadKey={reloadKey} />
      {!panel.maximized &&
        EDGES.map((edge) => (
          <div
            key={edge}
            className={`native-ui__edge native-ui__edge--${edge}`}
            aria-hidden="true"
            onPointerDown={begin(edge)}
            onPointerMove={move}
            onPointerUp={end}
            onPointerCancel={end}
          />
        ))}
      {/* The bar holds the pointer capture while dragging; follow it from the window. */}
      <PointerSink active={busy && gesture.current?.edge === "move"} onMove={move} onEnd={end} />
    </section>
  );
}

/** While dragging by the bar, follow the pointer anywhere in the page. */
function PointerSink({ active, onMove, onEnd }: { active: boolean; onMove: (e: ReactPointerEvent<HTMLElement>) => void; onEnd: () => void }) {
  useEffect(() => {
    if (!active) return;
    const mv = (e: PointerEvent) => onMove(e as unknown as ReactPointerEvent<HTMLElement>);
    window.addEventListener("pointermove", mv);
    window.addEventListener("pointerup", onEnd);
    window.addEventListener("pointercancel", onEnd);
    return () => {
      window.removeEventListener("pointermove", mv);
      window.removeEventListener("pointerup", onEnd);
      window.removeEventListener("pointercancel", onEnd);
    };
  }, [active, onMove, onEnd]);
  return null;
}
