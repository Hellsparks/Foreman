/** Imports from the Models section: start one, follow its transfer over `/ws/events`,
 *  then Open / Slice / Undo from a toast (doc 24 W4, W5). */
import { useCallback, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useEventStream } from "../hooks/useEventStream";
import { lib, type LibraryEntry, type TransferInfo } from "../api/library";
import { modelsApi, type ModelCard } from "../api/modelsWeb";
import { printablesApi } from "../api/printables";
import { useSlicer } from "../slicer/SlicerProvider";
import { isModelName } from "../slicer/models";
import { Button, ProgressBar } from "../ui";
import { rememberImport, SITE_LABEL } from "./logic";

const TOPICS = ["transfer.started", "transfer.progress", "transfer.finished"];

export interface ImportJob {
  key: number;
  card: ModelCard;
  /** What was asked for ("A1 0.4 PLA · 3MF", "3 files"). */
  what: string;
  transferId: string | null;
  state: "starting" | "waiting" | "running" | "done" | "failed" | "already" | "trashed";
  pct: number;
  /** Waiting reason, failure, or the "skipped" remark. */
  note: string | null;
  /** Library files this import brought in (after it finished). */
  entries: LibraryEntry[];
  /** Open the Slicer when it is done. */
  slice: boolean;
}

let nextKey = 0;

const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** Library files a finished import wrote: the import folder's files added since it began. */
/** The Library files a finished import brought in. The server names the first imported
 *  file as the destination (`Models/<site>/<model>/<file>`), so its folder is listed and
 *  every file added since the import began counts (several for a Printables import). */
export async function importedEntries(t: Pick<TransferInfo, "dest_path" | "created_at">): Promise<LibraryEntry[]> {
  const cut = t.dest_path.lastIndexOf("/");
  const base = t.dest_path.slice(cut + 1);
  const isFile = /\.[A-Za-z0-9]{1,6}$/.test(base);
  const listing = await lib.list(isFile ? t.dest_path.slice(0, Math.max(cut, 0)) : t.dest_path);
  const files = listing.entries.filter((e) => e.kind === "file");
  const since = Date.parse(t.created_at) - 10_000;
  const fresh = files.filter((e) => Date.parse(e.added_at) >= since);
  if (fresh.length) return fresh;
  // An import over files already there keeps their dates.
  return isFile ? files.filter((e) => e.name === base) : files;
}

export function useImports(onImported: (card: ModelCard) => void) {
  const [jobs, setJobs] = useState<ImportJob[]>([]);
  const jobsRef = useRef(jobs);
  jobsRef.current = jobs;
  const { openSlicer } = useSlicer();
  const nav = useNavigate();
  const early = useRef(new Map<string, TransferInfo>());
  const onImportedRef = useRef(onImported);
  onImportedRef.current = onImported;

  const patch = useCallback((key: number, p: Partial<ImportJob>) => {
    setJobs((prev) => prev.map((j) => (j.key === key ? { ...j, ...p } : j)));
  }, []);

  const finish = useCallback(
    async (job: ImportJob, t: TransferInfo) => {
      if (t.state !== "done") {
        patch(job.key, { state: "failed", note: t.error ?? "The import stopped." });
        return;
      }
      let entries: LibraryEntry[] = [];
      try {
        entries = await importedEntries(t);
      } catch {
        /* the toast still says it is in the Library; Open goes to the Library */
      }
      patch(job.key, { state: "done", pct: 100, entries, note: t.note });
      rememberImport(job.card);
      onImportedRef.current(job.card);
      const models = entries.filter((e) => isModelName(e.name)).map((e) => e.id);
      // "Slice": the Slicer is the answer, no toast on top of it (owner, 2026-12-18). The
      // toast stays up only while the file downloads.
      if (job.slice && models.length) {
        setJobs((prev) => prev.filter((j) => j.key !== job.key));
        openSlicer({ libraryIds: models });
      }
    },
    [patch, openSlicer],
  );

  const onEvent = useCallback(
    (ev: { type: string; [k: string]: unknown }) => {
      if (!ev.type.startsWith("transfer_")) return;
      const t = ev.transfer as TransferInfo;
      const job = jobsRef.current.find((j) => j.transferId === t.id);
      // A fast import can finish before `start` has its transfer id: keep the news for it.
      if (!job && ev.type === "transfer_finished") early.current.set(t.id, t);
      if (!job || job.state === "done" || job.state === "failed") return;
      if (ev.type === "transfer_finished") {
        void finish(job, t);
        return;
      }
      const pct = t.bytes_total > 0 ? Math.round((t.bytes_done / t.bytes_total) * 100) : job.pct;
      patch(job.key, t.state === "queued" ? { state: "waiting", note: t.note } : { state: "running", pct, note: null });
    },
    [finish, patch],
  );
  useEventStream(onEvent, TOPICS);

  /** Start an import; throws the server's refusal (sign-in needed, …) for the caller to show. */
  const start = useCallback(
    async (card: ModelCard, variantIds: string[], what: string, slice: boolean, again = false) => {
      const out = await modelsApi.import({ site: card.site, model_id: card.id, variant_ids: variantIds, account_id: null, again });
      const job: ImportJob = {
        key: ++nextKey,
        card,
        what,
        transferId: null,
        state: "starting",
        pct: 0,
        note: null,
        entries: [],
        slice,
      };
      if (out.outcome === "already_in_library") {
        const entries = await Promise.all(out.entries.map((e) => lib.details(e.entry_id).then((d) => d.entry).catch(() => null)));
        const have = entries.filter((e): e is LibraryEntry => e !== null);
        // Already here: "Import & slice" goes straight to the Slicer, over Models (no
        // "already in the Library" toast on top of it).
        const models = have.filter((e) => isModelName(e.name)).map((e) => e.id);
        if (slice && models.length) {
          openSlicer({ libraryIds: models });
          return;
        }
        setJobs((prev) => [...prev.slice(-2), { ...job, state: "already", pct: 100, entries: have }]);
        return;
      }
      const t = out.transfer;
      const skipped = out.skipped.length ? `${out.skipped.length} already in the Library, skipped.` : null;
      const next: ImportJob = { ...job, transferId: t.id, state: t.state === "queued" ? "waiting" : "running", note: t.note ?? skipped };
      jobsRef.current = [...jobsRef.current, next];
      setJobs((prev) => [...prev.slice(-2), next]);
      const done = t.state === "done" || t.state === "failed" ? t : early.current.get(t.id);
      early.current.delete(t.id);
      if (done && (done.state === "done" || done.state === "failed" || done.state === "cancelled")) void finish(next, done);
    },
    [finish, openSlicer],
  );

  /** Desktop app, no Printables sign-in (doc 24 W6d): the model's page opens in its own
   *  window, the person presses Download there, and the files go to the Library. */
  const startByHand = useCallback(
    async (card: ModelCard, slice: boolean) => {
      const job: ImportJob = {
        key: ++nextKey,
        card,
        what: "Press Download on the Printables page",
        transferId: null,
        state: "waiting",
        pct: 0,
        note: "Press Download in the Printables window that opened. Close it to stop.",
        entries: [],
        slice,
      };
      jobsRef.current = [...jobsRef.current, job];
      setJobs((prev) => [...prev.slice(-2), job]);
      try {
        const files = await printablesApi.downloadWithWindow(card.id);
        if (!files.length) {
          setJobs((prev) => prev.filter((j) => j.key !== job.key));
          return;
        }
        patch(job.key, { state: "running", pct: 50, note: null, what: `${files.length} file${files.length === 1 ? "" : "s"} → Library` });
        const out = await printablesApi.handImport(card.id, files);
        patch(job.key, { state: "done", pct: 100, entries: out.entries, note: null });
        rememberImport(card);
        onImportedRef.current(card);
        const models = out.entries.filter((e) => isModelName(e.name)).map((e) => e.id);
        if (slice && models.length) {
          setJobs((prev) => prev.filter((j) => j.key !== job.key));
          openSlicer({ libraryIds: models });
        }
      } catch (e) {
        patch(job.key, { state: "failed", note: errText(e) });
      }
    },
    [patch, openSlicer],
  );

  const dismiss = useCallback((key: number) => setJobs((prev) => prev.filter((j) => j.key !== key)), []);

  const open = useCallback(
    (job: ImportJob) => {
      const first = job.entries.find((e) => isModelName(e.name)) ?? job.entries[0];
      nav(first ? `/library?file=${first.id}` : "/library");
    },
    [nav],
  );

  const slice = useCallback(
    (job: ImportJob) => {
      const ids = job.entries.filter((e) => isModelName(e.name)).map((e) => e.id);
      openSlicer(ids.length ? { libraryIds: ids } : undefined);
    },
    [openSlicer],
  );

  const undo = useCallback(
    async (job: ImportJob) => {
      try {
        await lib.trashMany(job.entries.map((e) => e.id));
        patch(job.key, { state: "trashed", note: null });
      } catch (e) {
        patch(job.key, { note: `Could not move it to the Trash: ${errText(e)}` });
      }
    },
    [patch],
  );

  const restore = useCallback(
    async (job: ImportJob) => {
      try {
        await lib.restoreMany(job.entries.map((e) => e.id));
        patch(job.key, { state: "done" });
      } catch (e) {
        patch(job.key, { note: `Could not restore it: ${errText(e)}` });
      }
    },
    [patch],
  );

  return { jobs, start, startByHand, dismiss, open, slice, undo, restore };
}

export type Imports = ReturnType<typeof useImports>;

function jobText(j: ImportJob): string {
  const from = SITE_LABEL[j.card.site];
  switch (j.state) {
    case "starting":
    case "running":
      return `Importing ${j.card.title} from ${from}…`;
    case "waiting":
      return j.transferId === null ? `${j.card.title}: download it on Printables` : `${j.card.title} is waiting to download`;
    case "done":
      return `${j.card.title} is in the Library${j.slice ? ". Opening the Slicer…" : ""}`;
    case "already":
      return `${j.card.title} is in the Library already`;
    case "failed":
      return `Importing ${j.card.title} failed`;
    case "trashed":
      return `${j.card.title} moved to the Trash`;
  }
}

/** Import toasts, bottom right: progress, then Open · Slice · Undo. */
export function ImportToasts({ imports }: { imports: Imports }) {
  const { jobs, dismiss, open, slice, undo, restore } = imports;
  if (!jobs.length) return null;
  return (
    <div className="ui-toast-stack mdl-toasts" role="status" aria-live="polite">
      {jobs.map((j) => {
        const busy = j.state === "starting" || j.state === "running" || j.state === "waiting";
        const done = j.state === "done" || j.state === "already";
        return (
          <div key={j.key} className="ui-toast mdl-toast">
            <div className="mdl-toast__head">
              <strong className="ui-toast__text">{jobText(j)}</strong>
              <button type="button" className="ui-toast__dismiss" aria-label="Dismiss notification" onClick={() => dismiss(j.key)}>
                ✕
              </button>
            </div>
            {busy && (
              <>
                <ProgressBar value={j.state === "waiting" ? 0 : j.pct} label={`Importing ${j.card.title}`} />
                <span className="mdl-mono mdl-muted">{j.note ?? j.what}</span>
              </>
            )}
            {!busy && j.note && <span className="mdl-mono mdl-muted">{j.note}</span>}
            {done && (
              <div className="mdl-toast__actions">
                <Button variant="small" onClick={() => open(j)}>
                  Open
                </Button>
                <Button variant="small" onClick={() => slice(j)} disabled={!j.entries.some((e) => isModelName(e.name))}>
                  Slice
                </Button>
                {j.state === "done" && j.entries.length > 0 && (
                  <Button variant="small" onClick={() => void undo(j)}>
                    Undo
                  </Button>
                )}
              </div>
            )}
            {j.state === "trashed" && (
              <div className="mdl-toast__actions">
                <Button variant="small" onClick={() => void restore(j)}>
                  Restore
                </Button>
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
