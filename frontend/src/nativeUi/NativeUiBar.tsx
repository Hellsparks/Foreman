/**
 * The thin Foreman title bar over a printer's web UI: "<printer> · Mainsail",
 * reload, open in browser, close. Shared by the desktop popup window (which adds
 * the window controls and uses the window-chrome drag) and the browser panel.
 */
import type { MouseEvent as ReactMouseEvent, PointerEvent as ReactPointerEvent, ReactNode } from "react";
import "../shell/window/window.css";
import "./nativeUi.css";

export default function NativeUiBar({
  printerName,
  kind,
  onReload,
  onOpenInBrowser,
  onClose,
  onMouseDown,
  onPointerDown,
  onDoubleClick,
  windowControls,
}: {
  printerName: string;
  kind: string;
  onReload: () => void;
  onOpenInBrowser: () => void;
  /** Panel close (browser). The desktop window closes through `windowControls`. */
  onClose?: () => void;
  onMouseDown?: (e: ReactMouseEvent<HTMLElement>) => void;
  onPointerDown?: (e: ReactPointerEvent<HTMLElement>) => void;
  onDoubleClick?: (e: ReactMouseEvent<HTMLElement>) => void;
  /** Desktop: minimize / maximize / close of the window itself. */
  windowControls?: ReactNode;
}) {
  return (
    <header
      className="native-ui__bar"
      onMouseDown={onMouseDown}
      onPointerDown={onPointerDown}
      onDoubleClick={onDoubleClick}
    >
      <span className="native-ui__title" title={`${printerName} · ${kind}`}>
        <span className="native-ui__printer">{printerName}</span>
        <span className="native-ui__kind">{kind}</span>
      </span>
      <div className="native-ui__spacer" style={{ flex: 1 }} />
      <button type="button" className="topbar__wc-btn" aria-label={`Reload ${kind}`} title="Reload" onClick={onReload}>
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="square" aria-hidden="true">
          <path d="M20 12a8 8 0 1 1-2.34-5.66M20 4v5h-5" />
        </svg>
      </button>
      <button
        type="button"
        className="topbar__wc-btn"
        aria-label={`Open ${kind} in the browser`}
        title="Open in browser"
        onClick={onOpenInBrowser}
      >
        <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="square" aria-hidden="true">
          <path d="M14 4h6v6M20 4l-9 9M18 14v6H4V6h6" />
        </svg>
      </button>
      {windowControls ?? (
        <button type="button" className="topbar__wc-btn topbar__wc-btn--close" aria-label={`Close ${kind}`} title="Close" onClick={onClose}>
          <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
            <line x1="1" y1="1" x2="9" y2="9" />
            <line x1="9" y1="1" x2="1" y2="9" />
          </svg>
        </button>
      )}
    </header>
  );
}

/** The framed web UI. `reloadKey` changes to reload it. */
export function NativeUiFrame({ url, kind, printerName, reloadKey }: { url: string; kind: string; printerName: string; reloadKey: number }) {
  return (
    <iframe
      key={reloadKey}
      className="native-ui__frame"
      src={url}
      title={`${printerName} · ${kind}`}
      // No sandbox: Mainsail needs its own origin (Moonraker websocket, local storage).
      allow="fullscreen; clipboard-read; clipboard-write"
    />
  );
}
