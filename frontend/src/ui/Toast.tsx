import { useState, useCallback } from "react";
import { Link } from "react-router-dom";

export interface ToastItem {
  id: number;
  text: string;
  onUndo?: () => void;
  /** In-app link after the text (e.g. "Open HellV0"); needs a router above the stack. */
  link?: { to: string; label: string };
}

interface ToastStackProps {
  toasts: ToastItem[];
  onDismiss: (id: number) => void;
}

/** Fixed-position toast stack, bottom-right. Renders nothing when empty. */
export function ToastStack({ toasts, onDismiss }: ToastStackProps) {
  if (toasts.length === 0) return null;
  return (
    <div role="status" aria-live="polite" className="ui-toast-stack">
      {toasts.map((t) => (
        <div key={t.id} className="ui-toast">
          <span className="ui-toast__text">{t.text}</span>
          {t.link && (
            <Link className="ui-toast__link" to={t.link.to} onClick={() => onDismiss(t.id)}>
              {t.link.label}
            </Link>
          )}
          {t.onUndo && (
            <button
              type="button"
              className="ui-toast__undo"
              onClick={() => {
                t.onUndo?.();
                onDismiss(t.id);
              }}
            >
              Undo
            </button>
          )}
          <button
            type="button"
            className="ui-toast__dismiss"
            aria-label="Dismiss notification"
            onClick={() => onDismiss(t.id)}
          >
            ✕
          </button>
        </div>
      ))}
    </div>
  );
}

let _nextId = 0;

/** Manages a list of toasts; pair with <ToastStack>. */
export function useToasts() {
  const [toasts, setToasts] = useState<ToastItem[]>([]);

  const addToast = useCallback((text: string, onUndo?: () => void, link?: ToastItem["link"]) => {
    const id = ++_nextId;
    setToasts((prev) => [...prev, { id, text, onUndo, link }].slice(-3));
  }, []);

  const removeToast = useCallback((id: number) => {
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  return { toasts, addToast, removeToast };
}
