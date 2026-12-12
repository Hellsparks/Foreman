/** The dialog on a Prusa printer's own screen (runout, "remove the print", errors),
 *  with its buttons, answered over Foreman Connect. */
import { useState } from "react";
import type { PrinterDialog } from "../api/types/PrinterDialog";

export default function PrinterDialogBanner({
  dialog,
  onAnswer,
}: {
  dialog: PrinterDialog;
  /** Press a button; rejects with the printer's reason. */
  onAnswer: (dialogId: number, button: string) => Promise<void>;
}) {
  const [busy, setBusy] = useState<string | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const press = async (button: string) => {
    setBusy(button);
    setErr(null);
    try {
      await onAnswer(dialog.id, button);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(null);
    }
  };
  return (
    <section
      role="alertdialog"
      aria-label="Dialog on the printer's screen"
      style={{
        display: "flex",
        flexDirection: "column",
        gap: "var(--fw-space-2)",
        padding: "var(--fw-space-3)",
        marginBottom: "var(--fw-space-2)",
        border: "var(--fw-border-width) solid var(--fw-warning)",
        borderRadius: "var(--fw-radius)",
        background: "var(--fw-raised)",
      }}
    >
      <span style={{ fontSize: 12, color: "var(--fw-muted)" }}>
        On the printer's screen{dialog.code ? ` · #${dialog.code}` : ""}
      </span>
      {dialog.title && <strong style={{ fontSize: 14 }}>{dialog.title}</strong>}
      {dialog.text && <span style={{ fontSize: 13, whiteSpace: "pre-wrap" }}>{dialog.text}</span>}
      {!dialog.title && !dialog.text && dialog.code && <span style={{ fontSize: 13 }}>Printer message #{dialog.code}</span>}
      {dialog.help_url && (
        <a href={dialog.help_url} target="_blank" rel="noreferrer" style={{ fontSize: 12, color: "var(--fw-info)" }}>
          Prusa help{dialog.code ? ` for #${dialog.code}` : ""}
        </a>
      )}
      <div style={{ display: "flex", gap: "var(--fw-space-2)", flexWrap: "wrap" }}>
        {dialog.buttons.map((b) => (
          <button
            key={b}
            type="button"
            disabled={busy !== null}
            onClick={() => void press(b)}
            style={{
              minHeight: 32,
              padding: "0 12px",
              border: "var(--fw-border-width) solid var(--fw-border)",
              borderRadius: "var(--fw-radius)",
              background: "transparent",
              cursor: "pointer",
              fontSize: 13,
            }}
          >
            {busy === b ? `${b}…` : b}
          </button>
        ))}
      </div>
      {err && (
        <span role="alert" style={{ fontSize: 12, color: "var(--fw-danger)" }}>
          {err}
        </span>
      )}
    </section>
  );
}
