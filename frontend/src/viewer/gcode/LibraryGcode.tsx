import { useEffect, useRef, useState } from "react";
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

/** Full-window G-code view of a Library file. Loaded on demand (it carries the viewer). */
export default function LibraryGcode({ fileId, name, onClose }: Props) {
  const phone = usePhone();
  const dismiss = useSheetDismiss(phone, onClose);
  const [plate, setPlate] = useState<number | null>(null);
  const [plates, setPlates] = useState<number[]>([]);
  const close = useRef<HTMLButtonElement>(null);
  const url = `/api/library/files/${fileId}/toolpath${plate === null ? "" : `?plate=${plate}`}`;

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
          <GcodeView url={url} onPlates={setPlates} />
        </div>
      </div>
    </OverlayPortal>
  );
}
