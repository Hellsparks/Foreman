/**
 * Holds the one slicer workspace for the whole app. Doors: the Library inspector's
 * "Slice", Send's "Slice first" on a model, phone Start print's "Slice a model",
 * Tools → Swatches "Edit in Slicer", and STL / 3MF files dropped on any page (they
 * go to the Library's "Models" folder first). All call `useSlicer().openSlicer`.
 */
import { createContext, lazy, Suspense, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { lib } from "../api/library";
import type { PrinterStatus } from "../api/types/PrinterStatus";
import { ToastStack, useToasts } from "../ui/Toast";
import { isModelName } from "./models";

const SlicerWorkspace = lazy(() => import("./SlicerWorkspace"));

export interface SlicerOpen {
  /** Library STL / 3MF files to start with. */
  libraryIds?: number[];
  printerId?: number | null;
  /** "Re-slice": copies of each part (same order), and the earlier slice's
   *  print profile and changed settings, kept where the new printer has them. */
  copies?: number[];
  process?: string | null;
  overrides?: Record<string, unknown>;
  /** A swatch's own spool: every part starts on it (from stock if not loaded). */
  spoolId?: number | null;
}

interface SlicerApi {
  openSlicer: (o?: SlicerOpen) => void;
}

const Ctx = createContext<SlicerApi>({ openSlicer: () => {} });

export function useSlicer(): SlicerApi {
  return useContext(Ctx);
}

const EVENT = "foreman:open-slicer";

/** Open the slicer from outside its provider (the Send dialog sits above it). */
export function requestSlicer(o: SlicerOpen = {}) {
  window.dispatchEvent(new CustomEvent<SlicerOpen>(EVENT, { detail: o }));
}

/** Library folder for models dropped on a page. */
export const DROP_FOLDER = "Models";

export default function SlicerProvider({ statusOf, children }: { statusOf: (id: number) => PrinterStatus | null; children: ReactNode }) {
  const [open, setOpen] = useState<(SlicerOpen & { n: number }) | null>(null);
  /** Files dropped while the workspace is open: added as parts. */
  const [more, setMore] = useState<{ ids: number[]; n: number } | null>(null);
  const { toasts, addToast, removeToast } = useToasts();
  const openRef = useRef(open);
  openRef.current = open;

  const openSlicer = useCallback((o?: SlicerOpen) => setOpen((cur) => ({ ...(o ?? {}), n: (cur?.n ?? 0) + 1 })), []);
  const close = useCallback(() => setOpen(null), []);

  useEffect(() => {
    const on = (e: Event) => openSlicer((e as CustomEvent<SlicerOpen>).detail);
    window.addEventListener(EVENT, on);
    return () => window.removeEventListener(EVENT, on);
  }, [openSlicer]);

  // Models dropped anywhere that no page handled.
  useEffect(() => {
    const models = (e: DragEvent) => [...(e.dataTransfer?.items ?? [])].some((i) => i.kind === "file");
    const over = (e: DragEvent) => {
      if (models(e)) e.preventDefault();
    };
    const drop = (e: DragEvent) => {
      if (e.defaultPrevented) return;
      const files = [...(e.dataTransfer?.files ?? [])].filter((f) => isModelName(f.name));
      if (!files.length) return;
      e.preventDefault();
      lib.upload(DROP_FOLDER, files).then(
        (r) => {
          const ids = r.entries.filter((x) => isModelName(x.name)).map((x) => x.id);
          if (!ids.length) return;
          if (openRef.current) setMore((m) => ({ ids, n: (m?.n ?? 0) + 1 }));
          else openSlicer({ libraryIds: ids });
        },
        (err) => addToast(`Could not add ${files.length === 1 ? files[0].name : `${files.length} files`}: ${err instanceof Error ? err.message : String(err)}`),
      );
    };
    window.addEventListener("dragover", over);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragover", over);
      window.removeEventListener("drop", drop);
    };
  }, [addToast, openSlicer]);

  const api = useMemo(() => ({ openSlicer }), [openSlicer]);
  return (
    <Ctx.Provider value={api}>
      {children}
      {open && (
        <Suspense fallback={null}>
          <SlicerWorkspace key={open.n} start={open} more={more} statusOf={statusOf} onClose={close} onToast={(t) => addToast(t)} />
        </Suspense>
      )}
      {/* Above the slicer's bottom bar, never over Slice / Send. */}
      <div className="slx-toasts">
        <ToastStack toasts={toasts} onDismiss={removeToast} />
      </div>
    </Ctx.Provider>
  );
}
