import { useEffect, useRef, useState } from "react";
import { getBytes } from "../api/client";
import { usePhone } from "../hooks/useMediaQuery";
import { useSheetDismiss } from "../ui/useSheetDismiss";
import { OverlayPortal } from "../ui";
import NavCube from "./gcode/NavCube";
import { firstPlate, parseScene, plateLabel, type Scene } from "./scene";
import { createStage, type Stage } from "./stage";
import "./ModelViewer.css";

/** A Library file to fetch, or a model already in hand (the swatch preview). */
export type ViewerProps = { name: string; onClose: () => void } & ({ fileId: number; scene?: undefined } | { scene: Scene; fileId?: undefined });

/** Full-window 3D view. Loaded on demand (it carries three.js). */
export default function ModelViewer({ fileId, scene: given, name, onClose }: ViewerProps) {
  const phone = usePhone();
  const dismiss = useSheetDismiss(phone, onClose);
  const [model, setModel] = useState<Scene | null>(given ?? null);
  // A model in hand is flat: seen from above, with the navigation cube.
  const flat = fileId === undefined;
  const [view, setView] = useState({ alpha: -Math.PI / 2, beta: 0.01 });
  const [error, setError] = useState("");
  const [plate, setPlate] = useState(1);
  const host = useRef<HTMLDivElement>(null);
  const stage = useRef<Stage | null>(null);
  const close = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (fileId === undefined) return;
    const abort = new AbortController();
    getBytes(`/api/library/files/${fileId}/model`, abort.signal)
      .then((data) => {
        const scene = parseScene(data);
        setPlate(firstPlate(scene));
        setModel(scene);
      })
      .catch((e: unknown) => {
        if (!abort.signal.aborted) setError(e instanceof Error ? e.message : String(e));
      });
    return () => abort.abort();
  }, [fileId]);

  useEffect(() => {
    if (!model?.parts.length || !host.current) return;
    try {
      stage.current = createStage(host.current, model, flat ? { top: true, onView: (alpha, beta) => setView({ alpha, beta }) } : {});
    } catch {
      setError("This browser can't draw 3D (WebGL is off).");
    }
    return () => {
      stage.current?.dispose();
      stage.current = null;
    };
  }, [model, flat]);

  useEffect(() => {
    stage.current?.showPlate(plate);
  }, [model, plate]);

  // Escape closes the view, not the file panel under it.
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    close.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      closeRef.current();
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      before?.focus();
    };
  }, []);

  const empty = !!model && !model.parts.length;

  return (
    <OverlayPortal>
      <div className={`mv-scrim${phone ? " mv-scrim--phone" : ""}`} role="presentation" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
        <div {...dismiss} className="mv" role="dialog" aria-modal="true" aria-label={`3D view of ${name}`}>
          <div className="mv__head">
            <h2 className="mv__title">{name}</h2>
            <button type="button" className="ui-btn ui-btn--secondary" onClick={() => stage.current?.resetView()} disabled={!model?.parts.length}>
              Reset view
            </button>
            <button ref={close} type="button" className="ui-btn ui-btn--secondary" onClick={onClose}>
              Close ×
            </button>
          </div>
          {model && model.parts.length > 0 && model.plates.length > 1 && (
            <div className="mv__plates" role="group" aria-label="Plate">
              {model.plates.map((p) => (
                <button key={p.index} type="button" className="ui-btn ui-btn--small" aria-pressed={plate === p.index} onClick={() => setPlate(p.index)}>
                  {plateLabel(p)}
                </button>
              ))}
            </div>
          )}
          <div className="mv__stage">
            <div ref={host} className="mv__canvas" />
            {flat && !error && <NavCube alpha={view.alpha} beta={view.beta} onLook={(n) => stage.current?.look(n)} />}
            {error ? (
              <p className="mv__note" role="alert">
                {error}
              </p>
            ) : !model ? (
              <p className="mv__note" role="status">
                Loading model…
              </p>
            ) : empty ? (
              <p className="mv__note" role="status">
                This sliced file has no model inside, only G-code. Upload the project 3MF or the STL to see it in 3D.
              </p>
            ) : null}
          </div>
          <div className="mv__foot">
            <span>{phone ? "Drag to turn · pinch to zoom · two fingers to move" : "Drag to turn · scroll to zoom · right-drag to move"}</span>
            {model && !empty && (
              <span>
                {model.triangles.toLocaleString()} triangles{model.simplified ? " · simplified" : ""}
              </span>
            )}
          </div>
        </div>
      </div>
    </OverlayPortal>
  );
}
