/**
 * Desktop popup window page (`index.html?window=native-ui&...`): the printer's web
 * UI under a thin Foreman title bar. Drag, double-click maximize, window buttons
 * and the 8 resize zones all come from the protected window-chrome module.
 */
import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ResizeEdges, WindowControls, onTitleBarMouseDown } from "../shell/window";
import NativeUiBar, { NativeUiFrame } from "./NativeUiBar";

export interface NativeUiParams {
  printerId: number;
  printerName: string;
  kind: string;
  url: string;
}

/** The window's parameters from its own URL, or null when this isn't a native-UI window. */
export function nativeUiParams(search: string): NativeUiParams | null {
  const q = new URLSearchParams(search);
  if (q.get("window") !== "native-ui") return null;
  const url = q.get("url") ?? "";
  if (!/^https?:\/\//i.test(url)) return null;
  return {
    printerId: Number(q.get("printer")),
    printerName: q.get("name") ?? "Printer",
    kind: q.get("kind") ?? "Web UI",
    url,
  };
}

export default function NativeUiWindow({ params }: { params: NativeUiParams }) {
  const [reloadKey, setReloadKey] = useState(0);
  return (
    <div className="native-ui native-ui--window">
      <NativeUiBar
        printerName={params.printerName}
        kind={params.kind}
        onReload={() => setReloadKey((k) => k + 1)}
        onOpenInBrowser={() => void invoke("open_in_browser", { url: params.url })}
        onMouseDown={onTitleBarMouseDown}
        windowControls={<WindowControls />}
      />
      <NativeUiFrame url={params.url} kind={params.kind} printerName={params.printerName} reloadKey={reloadKey} />
      <ResizeEdges />
    </div>
  );
}
