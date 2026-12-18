import { useEffect, useState } from "react";
import { api } from "../../api/client";
import type { PrinterStatus } from "../../api/types/PrinterStatus";
import GcodeView from "./GcodeView";
import type { Bed } from "./meta";

interface Props {
  printerId: number;
  status: PrinterStatus | null;
  /** The printer's bed (x, y), mm. */
  bedSize: [number, number] | null;
}

/** A Klipper printer's running file, drawn as far as the print has got. */
export default function PrinterGcodeTab({ printerId, status, bedSize }: Props) {
  const running = status?.gcode?.file ?? null;
  // Kept after the print ends, so the finished model stays on screen.
  const [file, setFile] = useState(running);
  useEffect(() => {
    if (running) setFile(running);
  }, [running]);

  // The last file Klipper names while idle (a relative path; absolute ones can't be read).
  const last = !running && status?.filename && !status.filename.startsWith("/") ? status.filename : null;
  const bed: Bed | null = bedSize ? { x: [0, bedSize[0]], y: [0, bedSize[1]] } : null;
  const live = status?.gcode && status.gcode.file === file ? status.gcode : null;

  return (
    <div className="printer-fill" role="tabpanel" aria-label="G-code">
      {file ? (
        <>
          <p className="gv__file" title={file}>
            {file}
            {!running && " · not printing now"}
          </p>
          <GcodeView url={api.storageToolpathPath(printerId, file)} bed={bed} live={live} />
        </>
      ) : (
        <div className="gv__empty">
          <p>
            Nothing is printing.<span className="gv__why"> The G-code of a print shows here and follows it as it goes.</span>
          </p>
          {last && (
            <button type="button" className="ui-btn ui-btn--secondary" onClick={() => setFile(last)}>
              Show the last file, {last}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
