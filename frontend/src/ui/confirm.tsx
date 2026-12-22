/**
 * `await confirmDialog({ title, body, action })`: the themed "Are you sure?".
 * Use it instead of `window.confirm`, which the browser or OS draws itself (no theme,
 * and it freezes the page). Resolves true on the action, false on Cancel, Escape or a
 * click on the backdrop.
 *
 * A native <dialog> with showModal(): it sits above every sheet and panel, keeps focus
 * inside and gives it back to the button that asked. Cancel has the focus at first.
 */
import { useEffect, useId, useRef } from "react";
import { createRoot } from "react-dom/client";

export interface ConfirmOptions {
  /** The question ("Delete part.gcode?"). */
  title: string;
  /** What happens, in one sentence. */
  body?: string;
  /** The action button: a verb ("Delete"). */
  action: string;
  /** The way out; other than "Cancel" where that would read as the action. */
  dismiss?: string;
  /** Red action button. */
  danger?: boolean;
}

function ConfirmBox({ title, body, action, dismiss = "Cancel", danger, onDone }: ConfirmOptions & { onDone: (yes: boolean) => void }) {
  const ref = useRef<HTMLDialogElement>(null);
  const id = useId();
  useEffect(() => {
    // jsdom has no showModal.
    if (ref.current?.showModal) ref.current.showModal();
    else ref.current?.setAttribute("open", "");
  }, []);
  return (
    <dialog
      ref={ref}
      className="fw-dialog ui-confirm"
      role="alertdialog"
      aria-labelledby={`${id}-t`}
      aria-describedby={body ? `${id}-b` : undefined}
      onCancel={(e) => {
        e.preventDefault();
        onDone(false);
      }}
      onClick={(e) => e.target === ref.current && onDone(false)}
    >
      <div className="ui-confirm__box">
        <h2 id={`${id}-t`} className="ui-confirm__title">
          {title}
        </h2>
        {body && (
          <p id={`${id}-b`} className="ui-confirm__body">
            {body}
          </p>
        )}
        <div className="ui-confirm__foot">
          <button type="button" className="ui-btn" autoFocus onClick={() => onDone(false)}>
            {dismiss}
          </button>
          <button type="button" className={`ui-btn ${danger ? "ui-btn--danger" : "ui-btn--primary"}`} onClick={() => onDone(true)}>
            {action}
          </button>
        </div>
      </div>
    </dialog>
  );
}

export function confirmDialog(options: ConfirmOptions): Promise<boolean> {
  return new Promise((resolve) => {
    const asked = document.activeElement as HTMLElement | null;
    const host = document.createElement("div");
    document.body.appendChild(host);
    const root = createRoot(host);
    let done = false;
    const onDone = (yes: boolean) => {
      if (done) return;
      done = true;
      // After the click that answered it has finished with this tree.
      setTimeout(() => {
        root.unmount();
        host.remove();
        if (asked?.isConnected) asked.focus({ preventScroll: true });
        resolve(yes);
      });
    };
    root.render(<ConfirmBox {...options} onDone={onDone} />);
  });
}
