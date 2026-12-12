/** "Set AMS 1 · slot 1 to PLA #C12E1E?": asked before a mismatched spool is written. */
import Button from "../ui/Button";

export default function ConfirmWrite({
  question,
  busy,
  onConfirm,
  onCancel,
}: {
  question: string;
  busy: boolean;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const colour = /#([0-9A-F]{6})\?$/.exec(question)?.[1];
  return (
    <div className="fil-note fil-note--info" role="alertdialog" aria-label="Write to the printer">
      <p style={{ margin: 0 }}>
        {colour && (
          <span
            aria-hidden="true"
            style={{ display: "inline-block", width: 14, height: 14, marginRight: 8, background: `#${colour}` }}
          />
        )}
        <b>{question}</b>
      </p>
      <p style={{ margin: "var(--fw-space-2) 0" }}>This changes what the printer says is in the slot.</p>
      <div style={{ display: "flex", gap: "var(--fw-space-2)", flexWrap: "wrap" }}>
        <Button variant="primary" disabled={busy} onClick={onConfirm}>
          Write and load
        </Button>
        <Button variant="secondary" disabled={busy} onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </div>
  );
}
