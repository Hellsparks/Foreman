/**
 * Holds the one SendDialog for the whole app. Every door calls `useSend().openSend()`:
 * top-bar Send and phone Start print without a file, Library "Send…" and a project
 * plate's "Send…" with one, and `/start` redirects here.
 */
import { createContext, useCallback, useContext, useMemo, useState, type ReactNode } from "react";
import type { PrinterState } from "../api/types/PrinterState";
import { ToastStack, useToasts } from "../ui/Toast";
import SendDialog, { type SendToast } from "./SendDialog";

export interface SendOptions {
  /** Put this printer first and mark it (the slicer's printer). */
  printerId?: number | null;
  /** Start on this plate of a multi-plate file (the Slicer's shown plate). */
  plate?: number;
}

interface SendApi {
  /** Open the Send dialog; with a Library file id it starts on the printer step. */
  openSend: (fileId?: number | null, opts?: SendOptions) => void;
}

const Ctx = createContext<SendApi>({ openSend: () => {} });

export function useSend(): SendApi {
  return useContext(Ctx);
}

export default function SendProvider({
  stateOf,
  children,
}: {
  stateOf: (printerId: number) => PrinterState | null;
  children: ReactNode;
}) {
  // `n` remounts the dialog on every open, so it always starts fresh.
  const [open, setOpen] = useState<{ fileId: number | null; printerId: number | null; plate: number; n: number } | null>(null);
  const { toasts, addToast, removeToast } = useToasts();

  const openSend = useCallback(
    (fileId?: number | null, opts?: SendOptions) =>
      setOpen((o) => ({ fileId: fileId ?? null, printerId: opts?.printerId ?? null, plate: opts?.plate ?? 1, n: (o?.n ?? 0) + 1 })),
    [],
  );
  const close = useCallback(() => setOpen(null), []);
  const done = useCallback((t: SendToast) => addToast(t.text, undefined, t.link), [addToast]);
  const api = useMemo(() => ({ openSend }), [openSend]);

  return (
    <Ctx.Provider value={api}>
      {children}
      {open && <SendDialog key={open.n} fileId={open.fileId} focusPrinter={open.printerId} startPlate={open.plate} stateOf={stateOf} onClose={close} onDone={done} />}
      <ToastStack toasts={toasts} onDismiss={removeToast} />
    </Ctx.Provider>
  );
}
