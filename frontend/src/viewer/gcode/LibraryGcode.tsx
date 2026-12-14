import { useEffect, useRef, useState } from "react";
import { getGcode, latin1 } from "../../api/client";
import { usePhone } from "../../hooks/useMediaQuery";
import { useSheetDismiss } from "../../ui/useSheetDismiss";
import { OverlayPortal } from "../../ui";
import GcodeView from "./GcodeView";
import "../ModelViewer.css";

interface Props {
  fileId: number;
  name: string;
  onClose: () => void;
}

/** Full-window G-code view of a Library file. Loaded on demand (it carries Babylon.js). */
export default function LibraryGcode({ fileId, name, onClose }: Props) {
  const phone = usePhone();
  const dismiss = useSheetDismiss(phone, onClose);
  const [plate, setPlate] = useState<number | null>(null);
  const [plates, setPlates] = useState<number[]>([]);
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState("");
  const close = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    const abort = new AbortController();
    setText(null);
    setError("");
    const query = plate === null ? "" : `?plate=${plate}`;
    getGcode(`/api/library/files/${fileId}/gcode${query}`, abort.signal)
      .then((g) => {
        setPlates(g.plates);
        setText(latin1(g.bytes));
      })
      .catch((e: unknown) => {
        if (!abort.signal.aborted) setError(e instanceof Error ? e.message : String(e));
      });
    return () => abort.abort();
  }, [fileId, plate]);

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

  return (
    <OverlayPortal>
      <div className={`mv-scrim${phone ? " mv-scrim--phone" : ""}`} role="presentation" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
        <div {...dismiss} className="mv" role="dialog" aria-modal="true" aria-label={`G-code view of ${name}`}>
          <div className="mv__head">
            <h2 className="mv__title">{name}</h2>
            <button ref={close} type="button" className="ui-btn ui-btn--secondary" onClick={onClose}>
              Close ×
            </button>
          </div>
          {plates.length > 1 && (
            <div className="mv__plates" role="group" aria-label="Plate">
              {plates.map((p) => (
                <button key={p} type="button" className="ui-btn ui-btn--small" aria-pressed={(plate ?? plates[0]) === p} onClick={() => setPlate(p)}>
                  Plate {p}
                </button>
              ))}
            </div>
          )}
          <GcodeView text={text} error={error} />
        </div>
      </div>
    </OverlayPortal>
  );
}
