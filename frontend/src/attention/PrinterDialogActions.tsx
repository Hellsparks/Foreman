/**
 * The buttons of a dialog on a printer's own screen, for its "waiting" Attention
 * item: read live from the printer's status (so they can't be stale), pressed only
 * by a person. Foreman never answers a printer dialog by itself. With Prusa's help
 * link for the dialog's code.
 */
import { useEffect, useState } from "react";
import { api } from "../api/client";
import type { PrinterDialog } from "../api/types/PrinterDialog";

const REFRESH_MS = 3000;

export default function PrinterDialogActions({ printerId }: { printerId: number }) {
  const [dialog, setDialog] = useState<PrinterDialog | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    const read = () =>
      api
        .getStatus(printerId)
        .then((s) => live && setDialog(s.dialog ?? null))
        .catch(() => {});
    void read();
    const t = window.setInterval(read, REFRESH_MS);
    return () => {
      live = false;
      window.clearInterval(t);
    };
  }, [printerId]);

  if (!dialog) return null;
  const press = async (button: string) => {
    setBusy(button);
    setErr(null);
    try {
      await api.sendCommand(printerId, "dialog", { dialog_id: dialog.id, button });
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };
  return (
    <div className="attn-dialog">
      {dialog.buttons.length > 0 && (
        <div className="attn-dialog__buttons" role="group" aria-label="Answer on the printer's screen">
          <span className="attn-dialog__label">Printer's buttons:</span>
          {dialog.buttons.map((b) => (
            <button key={b} type="button" className="attn-btn" disabled={busy !== null} onClick={() => void press(b)}>
              {busy === b ? `${b}…` : b}
            </button>
          ))}
        </div>
      )}
      {dialog.help_url && (
        <a className="attn-dialog__help" href={dialog.help_url} target="_blank" rel="noreferrer">
          Prusa help{dialog.code ? ` for #${dialog.code}` : ""}
        </a>
      )}
      {err && (
        <span role="alert" className="attn-error">
          {err}
        </span>
      )}
    </div>
  );
}
