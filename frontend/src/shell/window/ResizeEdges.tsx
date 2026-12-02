import { useEffect, useState, type MouseEvent as ReactMouseEvent } from "react";
import { getCurrentWindow, type Window } from "@tauri-apps/api/window";

/** Not exported by @tauri-apps/api 2.x, so taken from the method it feeds. */
type ResizeDirection = Parameters<Window["startResizeDragging"]>[0];

/** Edge and corner grab zones, with the class suffix that places and styles each. */
export const RESIZE_ZONES: [ResizeDirection, string][] = [
  ["North", "n"],
  ["South", "s"],
  ["East", "e"],
  ["West", "w"],
  ["NorthEast", "ne"],
  ["NorthWest", "nw"],
  ["SouthEast", "se"],
  ["SouthWest", "sw"],
];

/**
 * Resize handles for the frameless desktop window (decorations: false has no
 * edges of its own). Each zone starts a compositor resize from its mousedown,
 * which is what Wayland needs. Hidden while maximized, where there is nothing
 * to resize and the zones would only eat clicks at the screen edge.
 */
export default function ResizeEdges() {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    const win = getCurrentWindow();
    let live = true;
    const sync = () => {
      void win.isMaximized().then((m) => {
        if (live) setMaximized(m);
      });
    };
    sync();
    const unlisten = win.onResized(sync);
    return () => {
      live = false;
      void unlisten.then((f) => f());
    };
  }, []);

  if (maximized) return null;

  const start = (dir: ResizeDirection) => (e: ReactMouseEvent<HTMLDivElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    void getCurrentWindow().startResizeDragging(dir);
  };

  return (
    <>
      {RESIZE_ZONES.map(([dir, cls]) => (
        <div key={cls} className={`resize-edge resize-edge--${cls}`} aria-hidden="true" onMouseDown={start(dir)} />
      ))}
    </>
  );
}
