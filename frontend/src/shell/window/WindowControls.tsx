import { getCurrentWindow } from "@tauri-apps/api/window";

export default function WindowControls() {
  const win = getCurrentWindow();

  return (
    <div className="topbar__wc" role="group" aria-label="Window controls">
      {/* Minimize */}
      <button
        type="button"
        className="topbar__wc-btn"
        aria-label="Minimize"
        onClick={() => win.minimize()}
      >
        <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
          <line x1="1" y1="5" x2="9" y2="5" />
        </svg>
      </button>

      {/* Maximize / restore */}
      <button
        type="button"
        className="topbar__wc-btn"
        aria-label="Maximize or restore"
        onClick={() => win.toggleMaximize()}
      >
        <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
          <rect x="1" y="1" width="8" height="8" />
        </svg>
      </button>

      {/* Close */}
      <button
        type="button"
        className="topbar__wc-btn topbar__wc-btn--close"
        aria-label="Close"
        onClick={() => win.close()}
      >
        <svg width="10" height="10" viewBox="0 0 10 10" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
          <line x1="1" y1="1" x2="9" y2="9" />
          <line x1="9" y1="1" x2="1" y2="9" />
        </svg>
      </button>
    </div>
  );
}
