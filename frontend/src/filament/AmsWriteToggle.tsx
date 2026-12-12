/**
 * Printer page → Spools tab, Bambu only: whether picking a spool for a slot also sets
 * the slot on the printer. Off until the owner switches it on.
 */
import { useEffect, useState } from "react";
import { amsApi, type AmsWrite } from "../api/ams";
import Checkbox from "../ui/Checkbox";

export default function AmsWriteToggle({ printerId, refresh }: {
  printerId: number;
  /** Anything that changes after a load: a one-time switch turns itself off. */
  refresh?: unknown;
}) {
  const [state, setState] = useState<AmsWrite | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const fail = (e: unknown) => setError(e instanceof Error ? e.message : String(e));

  useEffect(() => {
    amsApi.writeState(printerId).then(setState).catch(fail);
  }, [printerId, refresh]);

  if (!state?.supported) {
    return error ? <p className="fil-note fil-note--bad" role="alert">{error}</p> : null;
  }

  const set = async (enabled: boolean) => {
    setBusy(true);
    setError("");
    try {
      setState(await amsApi.setWrite(printerId, enabled));
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div>
      <Checkbox checked={state.enabled} disabled={busy} onChange={(v) => void set(v)}>
        Set the AMS slot on the printer to the spool I pick
      </Checkbox>
      <p className="fil-muted" style={{ fontSize: "var(--fw-font-size)" }}>
        Writes material and colour to the printer, so you enter them once. Never for Bambu RFID spools or during a print.
      </p>
      {error && <p className="fil-note fil-note--bad" role="alert">{error}</p>}
    </div>
  );
}
