/**
 * Command palette (docs/02 Global, docs/03 "Command palette"): Ctrl+K or the
 * top-bar field. Mixed results from `GET /api/search` (printers, files,
 * spools #42, filaments, projects, jobs, service tasks) plus actions ("Send…",
 * "Add spool", "Mark <task> done"); recent items when the field is empty.
 * Keyboard-first: ↑/↓ move, Enter runs, Escape closes.
 *
 * A native <dialog> opened with showModal() (Fieldwork .fw-dialog: scrim,
 * focus containment, focus back to the opener). The field is a combobox over
 * a grouped listbox (aria-activedescendant); focus stays in the field.
 * Phone: the dialog fills the screen (the Search page of docs/03).
 */
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { useNavigate } from "react-router-dom";
import { search, type SearchHit } from "../api/search";
import { maintenanceApi } from "../api/maintenance";
import { useFilament } from "../filament/policy";
import { useSend } from "../send/SendProvider";
import { ToastStack, useToasts } from "../ui/Toast";
import { SETTINGS_SECTIONS } from "../pages/Settings";
import {
  ACTIONS,
  buildGroups,
  emptyGroups,
  loadRecent,
  pushRecent,
  RECENT_KEY,
  settingsActions,
  type PaletteOption,
  type Recent,
} from "./paletteLogic";
import "./CommandPalette.css";

const DEBOUNCE_MS = 120;

const KIND_ICON: Record<SearchHit["kind"], string> = {
  printer: "M4 4h16v10H4zM8 18h8M12 14v4",
  file: "M6 3h8l4 4v14H6zM14 3v4h4",
  spool: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zm0 6a3 3 0 1 0 0 6 3 3 0 0 0 0-6z",
  filament: "M4 12c4-8 12 8 16 0",
  project: "M4 5h16v14H4zM4 9h16",
  job: "M5 4h14v16H5zM9 8h6M9 12h6M9 16h4",
  task: "M14 6l4 4-8 8H6v-4zM12 8l4 4",
};

function Icon({ d }: { d: string }) {
  return (
    <svg className="cmdk__icon" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
      <path d={d} />
    </svg>
  );
}

function Swatch({ colours }: { colours: string[] }) {
  if (!colours.length) return null;
  const bg =
    colours.length === 1
      ? `#${colours[0]}`
      : `linear-gradient(90deg, ${colours.map((c, i) => `#${c} ${(i / colours.length) * 100}% ${((i + 1) / colours.length) * 100}%`).join(", ")})`;
  return <span className="cmdk__swatch" style={{ background: bg }} aria-hidden="true" />;
}

function readRecent(): Recent[] {
  try {
    return loadRecent(window.localStorage);
  } catch {
    return [];
  }
}

export default function CommandPalette({ open, seed, onClose }: { open: boolean; seed: string; onClose: () => void }) {
  const uid = useId();
  const listId = `${uid}-list`;
  const titleId = `${uid}-title`;
  const optId = (key: string) => `${uid}-opt-${key.replace(/[^a-zA-Z0-9_-]/g, "_")}`;
  const dialog = useRef<HTMLDialogElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const navigate = useNavigate();
  const { openSend } = useSend();
  const { spools: tracking } = useFilament();
  const { toasts, addToast, removeToast } = useToasts();

  const [q, setQ] = useState("");
  // The last answer and the query it belongs to. Only an answer for the
  // current query is shown; "searching" is derived, so it can't get stuck.
  const [answer, setAnswer] = useState<{ q: string; hits: SearchHit[]; unavailable: string[]; error: string | null }>({
    q: "",
    hits: [],
    unavailable: [],
    error: null,
  });
  const [active, setActive] = useState(0);
  const [recent, setRecent] = useState<Recent[]>(readRecent);
  const query = q.trim();
  const current = answer.q === query;
  const hits = current ? answer.hits : [];
  const unavailable = current ? answer.unavailable : [];
  const error = current ? answer.error : null;
  const loading = query !== "" && !current;

  const actions = useMemo(
    () => [...ACTIONS, ...settingsActions(SETTINGS_SECTIONS)].filter((a) => tracking || !a.needsSpools),
    [tracking],
  );

  // Open / close the native dialog with the prop. A layout effect, so the
  // dialog has focus before the next key event: Ctrl+K then fast typing must
  // not lose characters to the page.
  useLayoutEffect(() => {
    const d = dialog.current;
    if (!d) return;
    if (open && !d.open) {
      setQ(seed);
      setActive(0);
      setRecent(readRecent());
      d.showModal();
      const el = input.current;
      if (el) {
        el.focus();
        el.setSelectionRange(seed.length, seed.length);
      }
    } else if (!open && d.open) {
      d.close();
    }
  }, [open, seed]);

  // Search, debounced. An answer is stored with its query, so a late answer
  // for an older query is simply never shown.
  useEffect(() => {
    if (!open || !query) return;
    const t = window.setTimeout(() => {
      search.query(query).then(
        (r) => setAnswer({ q: query, hits: r.hits, unavailable: r.unavailable, error: null }),
        (e) => setAnswer({ q: query, hits: [], unavailable: [], error: e instanceof Error ? e.message : String(e) }),
      );
    }, DEBOUNCE_MS);
    return () => window.clearTimeout(t);
  }, [query, open]);

  const groups = useMemo(
    () => (query ? buildGroups(q, hits, actions) : emptyGroups(recent, actions)),
    [q, query, hits, actions, recent],
  );
  const flat = useMemo(() => groups.flatMap((g) => g.options), [groups]);
  useEffect(() => setActive(0), [query, hits]);
  const cur = flat[Math.min(active, flat.length - 1)] ?? null;

  // Keep the active option in view.
  useEffect(() => {
    if (open && cur) document.getElementById(optId(cur.key))?.scrollIntoView?.({ block: "nearest" });
    // optId is stable for a given key.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, cur?.key]);

  const remember = useCallback((r: Recent) => {
    setRecent((prev) => {
      const next = pushRecent(prev, r);
      try {
        window.localStorage.setItem(RECENT_KEY, JSON.stringify(next));
      } catch {
        // Private mode or full storage: recents are a nicety.
      }
      return next;
    });
  }, []);

  const run = (o: PaletteOption) => {
    if (o.type === "hit") {
      remember({ type: "hit", hit: o.hit });
      onClose();
      navigate(o.hit.href);
    } else if (o.type === "action") {
      remember({ type: "action", id: o.action.id });
      onClose();
      if (o.action.command === "send") openSend();
      else if (o.action.href) navigate(o.action.href);
    } else {
      const task = o.hit;
      onClose();
      maintenanceApi.done(task.id, "").then(
        (r) =>
          addToast(`Marked "${task.title}" done`, () => {
            void maintenanceApi.undoDone(r.log.id).catch((e) => addToast(`Undo failed: ${e instanceof Error ? e.message : String(e)}`));
          }),
        (e) => addToast(`Couldn't mark "${task.title}" done: ${e instanceof Error ? e.message : String(e)}`),
      );
    }
  };

  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!flat.length) return;
      const step = e.key === "ArrowDown" ? 1 : -1;
      setActive((a) => (Math.min(a, flat.length - 1) + step + flat.length) % flat.length);
    } else if (e.key === "Enter") {
      e.preventDefault();
      // Typed fast and hit Enter before the answer came: run the top option
      // of that answer when it arrives.
      if (loading) setEnterFor(query);
      else if (cur) run(cur);
    }
  };
  const [enterFor, setEnterFor] = useState<string | null>(null);
  useEffect(() => {
    if (enterFor == null) return;
    if (enterFor !== query) setEnterFor(null);
    else if (!loading) {
      setEnterFor(null);
      if (flat[0]) run(flat[0]);
    }
    // run() is recreated each render; this fires once per pending Enter.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enterFor, query, loading, flat]);

  const label = (o: PaletteOption) =>
    o.type === "hit" ? o.hit.title : o.type === "action" ? o.action.label : `Mark "${o.hit.title}" done`;

  const status = error
    ? `Search failed: ${error}`
    : loading
      ? "Searching…"
      : q.trim() && !flat.length
        ? `Nothing matches "${q.trim()}".`
        : tracking && unavailable.length
          ? "Spoolman isn't answering: spools and filaments weren't searched."
          : "";

  return (
    <>
      <dialog
        ref={dialog}
        className="fw-dialog cmdk"
        aria-labelledby={titleId}
        // Escape: update the state now, in the key press, so a Ctrl+K right
        // after reopens instead of finding the palette "still open".
        onCancel={(e) => {
          e.preventDefault();
          onClose();
        }}
        // The close event is queued: after a quick close + reopen it arrives
        // while the dialog is open again. Only a real close counts.
        onClose={() => {
          if (!dialog.current?.open) onClose();
        }}
        onClick={(e) => {
          // A click on the backdrop (the dialog element itself) closes.
          if (e.target === dialog.current) onClose();
        }}
      >
        <h2 id={titleId} className="cmdk__title">
          Search or run a command
        </h2>
        <div className="cmdk__bar">
          <Icon d="M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM20 20l-4-4" />
          <input
            ref={input}
            className="cmdk__input"
            type="text"
            role="combobox"
            aria-expanded={flat.length > 0}
            aria-controls={listId}
            aria-autocomplete="list"
            aria-activedescendant={cur ? optId(cur.key) : undefined}
            aria-labelledby={titleId}
            placeholder={tracking ? "Printers, files, spools #42, filaments, projects, jobs, tasks…" : "Printers, files, projects, jobs, tasks…"}
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={onKey}
            spellCheck={false}
            autoComplete="off"
          />
          <button type="button" className="cmdk__close" onClick={onClose} aria-label="Close">
            Esc
          </button>
        </div>

        <div id={listId} role="listbox" aria-label="Results" className="cmdk__list">
          {groups.map((g) => (
            <div key={g.label} role="group" aria-label={g.label} className="cmdk__group">
              <div className="cmdk__group-k" aria-hidden="true">
                {g.label}
              </div>
              {g.options.map((o) => {
                const i = flat.indexOf(o);
                const on = cur?.key === o.key;
                const sub = o.type === "hit" ? o.hit.subtitle : o.type === "done" ? `Service · ${o.hit.subtitle ?? ""}` : null;
                return (
                  <div
                    key={o.key}
                    id={optId(o.key)}
                    role="option"
                    aria-selected={on}
                    className={`cmdk__opt${on ? " cmdk__opt--on" : ""}${o.type === "hit" ? "" : " cmdk__opt--cmd"}`}
                    onMouseMove={() => i !== active && setActive(i)}
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={() => run(o)}
                  >
                    {o.type === "hit" ? (
                      <Icon d={KIND_ICON[o.hit.kind]} />
                    ) : o.type === "done" ? (
                      <Icon d="M5 12l5 5L20 7" />
                    ) : (
                      <Icon d="M9 6l6 6-6 6" />
                    )}
                    {o.type === "hit" && <Swatch colours={o.hit.colours} />}
                    <span className="cmdk__opt-main">
                      <span className="cmdk__opt-title">{label(o)}</span>
                      {sub && <span className="cmdk__opt-sub">{sub}</span>}
                    </span>
                    {on && (
                      <span className="cmdk__enter" aria-hidden="true">
                        ↵
                      </span>
                    )}
                  </div>
                );
              })}
            </div>
          ))}
        </div>

        <div className="cmdk__foot">
          <span role="status" aria-live="polite" className="cmdk__status">
            {status}
          </span>
          <span className="cmdk__keys" aria-hidden="true">
            <kbd>↑</kbd>
            <kbd>↓</kbd> move <kbd>↵</kbd> open <kbd>Esc</kbd> close
          </span>
        </div>
      </dialog>
      <ToastStack toasts={toasts} onDismiss={removeToast} />
    </>
  );
}
