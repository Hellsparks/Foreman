import { useCallback, useEffect, useImperativeHandle, useRef, useState } from "react";
import type { CSSProperties, Ref } from "react";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { api, ApiError } from "../api/client";
import type { FilesInfo, PrinterSsh, SftpEntry, ShellMacro, TextFile } from "../api/client";
import { Checkbox, confirmDialog, EdgePanel, EmptyState, FilterBar, Menu, Radio, Select, ToastStack, useToasts } from "../ui";
import { usePhone } from "../hooks/useMediaQuery";
import { useSignedUrl } from "../hooks/useSignedUrl";
import { THEME_APPLIED_EVENT } from "../theme/events";
import { gridFont } from "../theme/fonts";
import "./PrinterFiles.css";
import { CodeArea } from "./CodeArea";
import { isConfigName } from "./klipperSyntax";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Everything else opens in the editor, extension or none (`authorized_keys`);
 *  the server refuses what turns out not to be text. */
const BINARY_RE = /\.(gcode|3mf|stl|step|png|jpe?g|gif|webp|bmp|ico|mp4|avi|zip|gz|xz|bz2|tar|7z|bin|so|o|a|pyc|db|sqlite3?|uf2|elf|hex|pdf|ttf|woff2?)$/i;
const isTextName = (name: string) => !BINARY_RE.test(name);
const IMAGE_RE = /\.(png|jpe?g|gif|webp|bmp)$/i;
const DANGER_RE = /\b(sudo|rm|reboot|shutdown|dd|mkfs)\b/;

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function errCode(e: unknown): string | null {
  return e instanceof ApiError ? e.code : null;
}

function fmtSize(n: number | null): string {
  if (n == null) return "";
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(n < 10240 ? 1 : 0)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

function fmtDate(secs: number | null): string {
  if (secs == null) return "";
  const d = new Date(secs * 1000);
  return d.toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  });
}

type Sort = "name" | "new" | "size";
const SORTS: ReadonlyArray<{ id: Sort; label: string }> = [
  { id: "name", label: "Sort by name" },
  { id: "new", label: "Newest first" },
  { id: "size", label: "Largest first" },
];

/** Finger travel that reloads the list. */
const PULL = 70;

/** Phone: dragging the list down from the top of the page reloads it. */
function usePullToRefresh(refresh: () => void) {
  const run = useRef(refresh);
  run.current = refresh;
  const [box, setBox] = useState<HTMLDivElement | null>(null);
  const [pulled, setPulled] = useState(0);
  useEffect(() => {
    if (!box) return;
    let from: number | null = null;
    let travel = 0;
    const start = (e: TouchEvent) => {
      const top = (document.getElementById("main-content")?.scrollTop ?? 0) <= 0;
      // Not inside a menu or the file sheet.
      const own = (e.target as Element).closest('[role="menu"], [role="dialog"]');
      from = top && !own && e.touches.length === 1 ? e.touches[0].clientY : null;
      travel = 0;
    };
    const move = (e: TouchEvent) => {
      if (from === null) return;
      travel = Math.max(0, e.touches[0].clientY - from);
      setPulled(travel);
    };
    const end = () => {
      if (from !== null && travel >= PULL) run.current();
      from = null;
      setPulled(0);
    };
    box.addEventListener("touchstart", start, { passive: true });
    box.addEventListener("touchmove", move, { passive: true });
    box.addEventListener("touchend", end);
    box.addEventListener("touchcancel", end);
    return () => {
      box.removeEventListener("touchstart", start);
      box.removeEventListener("touchmove", move);
      box.removeEventListener("touchend", end);
      box.removeEventListener("touchcancel", end);
    };
  }, [box]);
  return { ref: setBox, pulled };
}

const SPLIT_KEY = "fw-files-split";
const SPLIT_MIN = 20;
const SPLIT_MAX = 80;

/** Draggable divider between the file list and the preview; width % remembered per browser. */
function useSplitter() {
  const ref = useRef<HTMLDivElement>(null);
  const [pct, setPct] = useState(() => {
    const v = Number(localStorage.getItem(SPLIT_KEY));
    return v >= SPLIT_MIN && v <= SPLIT_MAX ? v : 50;
  });
  useEffect(() => {
    localStorage.setItem(SPLIT_KEY, String(Math.round(pct)));
  }, [pct]);
  const clamp = (v: number) => Math.min(SPLIT_MAX, Math.max(SPLIT_MIN, v));

  const onPointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    const box = ref.current?.getBoundingClientRect();
    if (!box || e.button !== 0) return;
    e.preventDefault();
    const handle = e.currentTarget;
    handle.setPointerCapture(e.pointerId);
    const move = (ev: PointerEvent) => setPct(clamp(((ev.clientX - box.left) / box.width) * 100));
    const up = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      handle.removeEventListener("pointercancel", up);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
    handle.addEventListener("pointercancel", up);
  };

  const onKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    const step = e.shiftKey ? 10 : 2;
    if (e.key === "ArrowLeft") setPct((p) => clamp(p - step));
    else if (e.key === "ArrowRight") setPct((p) => clamp(p + step));
    else if (e.key === "Home") setPct(SPLIT_MIN);
    else if (e.key === "End") setPct(SPLIT_MAX);
    else return;
    e.preventDefault();
  };

  return { ref, pct, onPointerDown, onKeyDown, reset: () => setPct(50) };
}

function parentOf(p: string): string {
  const i = p.lastIndexOf("/");
  return i <= 0 ? "/" : p.slice(0, i);
}

function joinPath(dir: string, name: string): string {
  return dir === "/" ? `/${name}` : `${dir}/${name}`;
}

function cssVar(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

// ---------------------------------------------------------------------------
// Files tab
// ---------------------------------------------------------------------------

export function TerminalTab({ printerId, firmware }: { printerId: number; firmware: string }) {
  if (firmware === "bambu") {
    return (
      <div className="pf" role="tabpanel" aria-label="Terminal">
        <div className="pf-note">Bambu printers have no SSH, so there is no terminal.</div>
      </div>
    );
  }
  return (
    <div className="pf" role="tabpanel" aria-label="Terminal">
      <SshTerminal printerId={printerId} />
      <span className="pf-hint pf-hint--term">
        A real terminal (xterm.js, SSH from the Foreman server). It stays open while you switch tabs; commands you type
        and macros you run are recorded in the printer's audit log. Idle auto-close is set in Config → SSH.
      </span>
    </div>
  );
}

export function FilesTab({
  printerId,
  firmware,
  isPrinting,
  active,
}: {
  printerId: number;
  firmware: string;
  isPrinting: boolean;
  /** The tab is showing (it stays mounted when hidden). */
  active: boolean;
}) {
  const label = "Files";
  const phone = usePhone();
  const [info, setInfo] = useState<FilesInfo | null>(null);
  const [closed, setClosed] = useState(false);
  const [connErr, setConnErr] = useState<{ msg: string; code: string | null } | null>(null);
  const { toasts, addToast, removeToast } = useToasts();

  const connect = useCallback(() => {
    setConnErr(null);
    setClosed(false);
    api
      .filesInfo(printerId)
      .then(setInfo)
      .catch((e) => setConnErr({ msg: errText(e), code: errCode(e) }));
  }, [printerId]);

  const disconnect = async () => {
    try {
      await api.closeSshSession(printerId);
    } catch {
      /* already closed */
    }
    setInfo(null);
    setClosed(true);
  };

  useEffect(() => {
    if (firmware !== "bambu") connect();
  }, [connect, firmware]);

  if (firmware === "bambu") {
    return (
      <div className="pf" role="tabpanel" aria-label={label}>
        <div className="pf-note">
          Bambu printers have no SSH. Files are browsed over the printer's built-in FTPS (SD card, LAN mode).
        </div>
      </div>
    );
  }

  const trust = async () => {
    try {
      await api.trustHostKey(printerId);
      addToast("Trusted the new host key");
      connect();
    } catch (e) {
      addToast(`Trust failed: ${errText(e)}`);
    }
  };

  const conn = info ? `${info.user}@${info.host}:${info.port}` : closed ? "disconnected" : "connecting…";

  return (
    <div className="pf" role="tabpanel" aria-label={label}>
      {/* Phone: the list's ⋯ holds "Close connection"; the line only shows while there is none. */}
      {(!phone || !info) && (
        <div className="pf-topbar">
          <span className="pf-conn">{conn}</span>
          {info && <span className="pf-proto">● SFTP over SSH</span>}
          {info && (
            <button type="button" className="pf-btn pf-btn--sm" onClick={() => void disconnect()}>
              Close connection
            </button>
          )}
        </div>
      )}

      {closed && !connErr && (
        <div className="pf-note">
          <span style={{ flex: "1 1 260px" }}>Connection closed.</span>
          <button type="button" className="pf-btn" onClick={connect}>
            Connect
          </button>
        </div>
      )}

      {connErr && (
        <div className={`pf-note ${connErr.code === "host_key_changed" ? "pf-note--bad" : "pf-note--warn"}`}>
          <span style={{ flex: "1 1 260px" }}>
            {connErr.code === "ssh_not_configured" ? "SSH is not set up for this printer. Add it in the Config tab → SSH." : connErr.msg}
          </span>
          {connErr.code === "host_key_changed" && (
            <button type="button" className="pf-btn pf-btn--danger" onClick={trust}>
              Trust new host key
            </button>
          )}
          {connErr.code !== "ssh_not_configured" && (
            <button type="button" className="pf-btn" onClick={connect}>
              Retry
            </button>
          )}
        </div>
      )}

      {info && (
        <FileBrowser
          printerId={printerId}
          info={info}
          isPrinting={isPrinting}
          active={active}
          toast={addToast}
          onDisconnect={() => void disconnect()}
        />
      )}

      <ToastStack toasts={toasts} onDismiss={removeToast} />
    </div>
  );
}

// ---------------------------------------------------------------------------
// File browser + editor
// ---------------------------------------------------------------------------

function FileBrowser({
  printerId,
  info,
  isPrinting,
  active,
  toast,
  onDisconnect,
}: {
  printerId: number;
  info: FilesInfo;
  isPrinting: boolean;
  active: boolean;
  toast: (text: string) => void;
  onDisconnect: () => void;
}) {
  const phone = usePhone();
  const [sort, setSort] = useState<Sort>("name");
  // Unsaved text by path: closing a file (a swipe on phone) never loses it.
  const drafts = useRef(new Map<string, string>());
  const roots = info.roots;
  const [path, setPath] = useState(roots.config);
  const [query, setQuery] = useState("");
  const [entries, setEntries] = useState<SftpEntry[]>([]);
  const [listErr, setListErr] = useState("");
  const [loading, setLoading] = useState(false);
  const [sel, setSel] = useState<SftpEntry | null>(null);
  const [file, setFile] = useState<TextFile | null>(null);
  const [fileErr, setFileErr] = useState("");
  const [edit, setEdit] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [delArm, setDelArm] = useState(false);
  const [restartArm, setRestartArm] = useState(false);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [newFolder, setNewFolder] = useState<string | null>(null);
  const uploadRef = useRef<HTMLInputElement>(null);
  const split = useSplitter();

  const load = useCallback(
    (p: string) => {
      setLoading(true);
      setListErr("");
      api
        .listFiles(printerId, p)
        .then(setEntries)
        .catch((e) => {
          setEntries([]);
          setListErr(errText(e));
        })
        .finally(() => setLoading(false));
    },
    [printerId],
  );

  useEffect(() => load(path), [load, path]);

  const { ref: pullRef, pulled } = usePullToRefresh(() => load(path));

  const needle = query.trim().toLowerCase();
  const shown = needle ? entries.filter((e) => e.name.toLowerCase().includes(needle)) : entries;

  const go = (p: string) => {
    setQuery("");
    setPath(p);
    setSel(null);
    setFile(null);
    setEdit(null);
    setDelArm(false);
    setRestartArm(false);
    setRenaming(null);
  };

  const open = (e: SftpEntry) => {
    if (e.kind === "directory") {
      go(e.path);
      return;
    }
    setSel(e);
    setFile(null);
    setFileErr("");
    setEdit(drafts.current.get(e.path) ?? null);
    setDelArm(false);
    setRestartArm(false);
    setRenaming(null);
    if (isTextName(e.name)) {
      api
        .readFile(printerId, e.path)
        .then(setFile)
        .catch((err) => setFileErr(errText(err)));
    }
  };

  // Breadcrumbs relative to home when inside it.
  const home = roots.home;
  const inHome = path === home || path.startsWith(`${home}/`);
  const rel = inHome ? path.slice(home.length) : path;
  const parts = rel.split("/").filter(Boolean);
  const base = inHome ? home : "";
  const crumbs = [{ label: inHome ? "~" : "/", path: inHome ? home : "/" }].concat(
    parts.map((n, i) => ({ label: n, path: `${base}/${parts.slice(0, i + 1).join("/")}` })),
  );

  const places = [
    { label: "config", path: roots.config },
    { label: "gcodes", path: roots.gcodes },
    { label: "logs", path: roots.logs },
  ];

  const isText = !!sel && isTextName(sel.name);
  const downloadHref = useSignedUrl(sel ? api.downloadPath(printerId, sel.path) : null);
  const previewSrc = useSignedUrl(sel && IMAGE_RE.test(sel.name) ? api.previewPath(printerId, sel.path) : null);
  const original = file?.content ?? "";
  const text = edit ?? original;
  const dirty = edit !== null && edit !== original;
  const readOnly = !file || file.read_only;
  const isKlipperCfg = !!sel && sel.path.startsWith(`${roots.config}/`) && sel.name.endsWith(".cfg");
  const isLog = !!sel && (sel.path === roots.logs || sel.path.startsWith(`${roots.logs}/`));

  /** The edited text of the open file; `null` drops it. */
  const type = (value: string | null) => {
    setEdit(value);
    if (!sel) return;
    if (value === null || value === original) drafts.current.delete(sel.path);
    else drafts.current.set(sel.path, value);
  };

  const closeFile = () => {
    setSel(null);
    setFile(null);
    setEdit(null);
    setDelArm(false);
    setRestartArm(false);
    setRenaming(null);
  };

  const remove = async () => {
    if (!sel) return;
    setBusy(true);
    try {
      await api.deleteFile(printerId, sel.path);
      toast(`Deleted ${sel.name}`);
      drafts.current.delete(sel.path);
      closeFile();
      load(path);
    } catch (e) {
      toast(`Delete failed: ${errText(e)}`);
    } finally {
      setBusy(false);
      setDelArm(false);
    }
  };

  const save = async (restart: boolean) => {
    if (!sel) return;
    setBusy(true);
    try {
      if (restart) {
        await api.saveAndRestart(printerId, sel.path, text);
        toast(`Saved ${sel.name} · .bak kept · FIRMWARE_RESTART sent`);
      } else {
        const r = await api.writeFile(printerId, sel.path, text);
        toast(`Saved ${sel.name}${r.backup ? " · backup .bak kept" : ""}`);
      }
      setFile({ ...(file as TextFile), content: text });
      type(null);
      load(path);
    } catch (e) {
      toast(`${restart ? "Not restarted" : "Save failed"}: ${errText(e)}`);
    } finally {
      setBusy(false);
      setRestartArm(false);
    }
  };

  const del = async () => {
    if (!sel) return;
    if (!delArm) {
      setDelArm(true);
      return;
    }
    await remove();
  };

  const doRename = async () => {
    if (!sel || renaming == null) return;
    const name = renaming.trim();
    if (!name || name.includes("/") || name === sel.name) {
      setRenaming(null);
      return;
    }
    setBusy(true);
    try {
      const r = await api.renameFile(printerId, sel.path, joinPath(parentOf(sel.path), name));
      toast(`Renamed to ${name}`);
      setSel({ ...sel, name, path: r.path });
      setRenaming(null);
      load(path);
    } catch (e) {
      toast(`Rename failed: ${errText(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const doMkdir = async () => {
    const name = (newFolder ?? "").trim();
    setNewFolder(null);
    if (!name || name.includes("/")) return;
    try {
      await api.mkdir(printerId, joinPath(path, name));
      toast(`Created ${name}`);
      load(path);
    } catch (e) {
      toast(`New folder failed: ${errText(e)}`);
    }
  };

  const doUpload = async (files: FileList | null) => {
    if (!files) return;
    for (const f of Array.from(files)) {
      try {
        await api.uploadFile(printerId, joinPath(path, f.name), f);
        toast(`Uploaded ${f.name} to ${path}`);
      } catch (e) {
        toast(`Upload of ${f.name} failed: ${errText(e)}`);
      }
    }
    if (uploadRef.current) uploadRef.current.value = "";
    load(path);
  };

  const inLogs = path === roots.logs || path.startsWith(`${roots.logs}/`);

  const stateLabel = isLog
    ? "read-only · log"
    : file?.truncated
      ? "read-only · large file (tail)"
      : dirty
        ? "unsaved changes"
        : "saved";

  const edNote = isLog
    ? `Logs are read-only. Download for the full file.${file?.truncated ? " Showing the last 2 MB." : ""}`
    : file?.truncated
      ? "Too large to edit here — showing the last 2 MB. Download it instead."
      : isKlipperCfg
        ? "Saving keeps a .bak copy. Klipper only reads it after FIRMWARE_RESTART."
        : "Saving keeps a .bak copy next to the file.";

  const restartLabel = isPrinting
    ? "Restart refused while printing"
    : restartArm
      ? "Click again to save + restart"
      : "Save + FIRMWARE_RESTART";

  if (phone) {
    const sorted = [...shown].sort((a, b) => {
      if ((a.kind === "directory") !== (b.kind === "directory")) return a.kind === "directory" ? -1 : 1;
      if (sort === "new") return (b.modified ?? 0) - (a.modified ?? 0);
      if (sort === "size") return (b.size ?? 0) - (a.size ?? 0);
      return a.name.localeCompare(b.name);
    });
    const download = () => {
      if (!sel || !downloadHref) return;
      const a = document.createElement("a");
      a.href = downloadHref;
      a.download = sel.name;
      a.click();
    };
    return (
      <div className="pfm" ref={pullRef}>
        <div className="pfm-head">
          <div className="pfm-row">
            <span className="pfm-dot" role="img" aria-label={`Connected over SFTP as ${info.user}@${info.host}`} />
            <Menu
              label="Folders"
              items={[
                { heading: true, label: "Path", key: "h-path" },
                ...crumbs.map((c) => ({ label: `${c.path === path ? "✓ " : ""}${c.label}`, sub: true, key: `p-${c.path}`, onSelect: () => go(c.path) })),
                { heading: true, label: "Jump to", key: "h-jump" },
                ...[{ label: "printer_data", path: parentOf(roots.config) }, ...places].map((q) => ({
                  label: q.label,
                  sub: true,
                  key: `j-${q.label}`,
                  onSelect: () => go(q.path),
                })),
              ]}
              trigger={(t) => (
                <button {...t} type="button" className="pfm-folder">
                  <span>{crumbs[crumbs.length - 1].label}</span> <span aria-hidden="true">▾</span>
                </button>
              )}
            />
            <span className="pfm-gap" />
            <span className="pfm-count">
              {needle ? `${shown.length} of ${entries.length}` : `${entries.length} ${entries.length === 1 ? "item" : "items"}`}
            </span>
            <Menu
              label="File list actions"
              items={[
                { heading: true, label: `${info.user}@${info.host}:${info.port}`, key: "h-conn" },
                { label: "Refresh", onSelect: () => load(path) },
                { label: "New folder", disabled: inLogs, onSelect: () => setNewFolder("") },
                ...SORTS.map((s) => ({ label: `${sort === s.id ? "✓ " : ""}${s.label}`, onSelect: () => setSort(s.id), key: s.id })),
                { label: "Close connection", onSelect: onDisconnect },
              ]}
              trigger={(t) => (
                <button {...t} type="button" className="pfm-more" aria-label="File list actions">
                  ⋯
                </button>
              )}
            />
          </div>
          <div className="pfm-row">
            <input
              type="search"
              className="pfm-search"
              aria-label="Filter this folder"
              placeholder="Filter this folder"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            <button type="button" className="pf-btn--primary" onClick={() => uploadRef.current?.click()} disabled={inLogs}>
              Upload
            </button>
            <input ref={uploadRef} type="file" multiple hidden onChange={(e) => void doUpload(e.target.files)} />
          </div>
          {newFolder !== null && (
            <form
              className="pfm-row"
              onSubmit={(e) => {
                e.preventDefault();
                void doMkdir();
              }}
            >
              <input
                className="pfm-search"
                autoFocus
                aria-label="New folder name"
                placeholder="Folder name"
                value={newFolder}
                onChange={(e) => setNewFolder(e.target.value)}
              />
              <button type="submit" className="pf-btn">
                Create
              </button>
              <button type="button" className="pf-btn" onClick={() => setNewFolder(null)}>
                Cancel
              </button>
            </form>
          )}
        </div>

        <div role="list" className="pfm-list">
          {pulled > 0 && <div className="pfm-pull">{pulled >= PULL ? "Release to refresh" : "Pull to refresh"}</div>}
          {loading && <div className="pf-empty">Loading…</div>}
          {!loading && path !== "/" && !needle && (
            <button type="button" role="listitem" className="pfm-item" aria-label="Up one folder" onClick={() => go(parentOf(path))}>
              <span className="pfm-item__icon" aria-hidden="true">
                ↑
              </span>
              <span className="pfm-item__name">..</span>
            </button>
          )}
          {!loading && listErr && <div className="pf-empty pf-err">{listErr}</div>}
          {!loading && !listErr && entries.length === 0 && <EmptyState>Empty folder.</EmptyState>}
          {!loading && entries.length > 0 && shown.length === 0 && (
            <EmptyState action={{ label: "Clear filter", onClick: () => setQuery("") }}>Nothing here matches “{query.trim()}”.</EmptyState>
          )}
          {!loading &&
            sorted.map((e) => (
              <button key={e.path} type="button" role="listitem" className="pfm-item" onClick={() => open(e)}>
                <span className="pfm-item__icon" aria-hidden="true">
                  {e.kind === "directory" ? "▸" : "·"}
                </span>
                <span className="pfm-item__name">
                  {e.name}
                  {e.kind === "directory" ? "/" : ""}
                </span>
                <span className="pfm-item__meta">
                  {[drafts.current.has(e.path) ? "unsaved" : "", e.kind === "directory" ? "" : fmtSize(e.size), fmtDate(e.modified)]
                    .filter(Boolean)
                    .join(" · ")}
                </span>
              </button>
            ))}
        </div>

        <EdgePanel side="right" label="File" available={false} open={active && !!sel} onOpenChange={(o) => !o && closeFile()}>
          {sel && (
            <div className="pfm-file">
              <div className="pfm-file__head">
                <b className="pfm-file__name">{sel.name}</b>
                {isText && file && (dirty || readOnly) && <span className={`pf-state${dirty ? " pf-state--dirty" : ""}`}>{stateLabel}</span>}
                <Menu
                  label="File actions"
                  items={[
                    { label: "Download", disabled: !downloadHref, onSelect: download },
                    { label: "Rename", disabled: isLog || busy, onSelect: () => setRenaming(sel.name) },
                    ...(isText ? [{ label: "Revert", disabled: !dirty || busy, onSelect: () => type(null) }] : []),
                    {
                      label: "Delete…",
                      danger: true,
                      disabled: isLog || busy,
                      onSelect: async () => {
                        if (await confirmDialog({ title: `Delete ${sel.name} from the printer?`, action: "Delete", danger: true })) void remove();
                      },
                    },
                  ]}
                  trigger={(t) => (
                    <button {...t} type="button" className="pfm-more" aria-label="File actions">
                      ⋯
                    </button>
                  )}
                />
                <button type="button" className="pfm-more" aria-label="Close file" onClick={closeFile}>
                  ✕
                </button>
              </div>
              {renaming !== null && (
                <form
                  className="pfm-row pfm-file__rename"
                  onSubmit={(e) => {
                    e.preventDefault();
                    void doRename();
                  }}
                >
                  <input className="pfm-search" autoFocus aria-label="New name" value={renaming} onChange={(e) => setRenaming(e.target.value)} />
                  <button type="submit" className="pf-btn" disabled={busy}>
                    Rename
                  </button>
                  <button type="button" className="pf-btn" onClick={() => setRenaming(null)}>
                    Cancel
                  </button>
                </form>
              )}
              {isText ? (
                fileErr ? (
                  <div className="pf-empty pf-err">{fileErr}</div>
                ) : !file ? (
                  <div className="pf-empty">Loading…</div>
                ) : (
                  <>
                    <CodeArea
                      highlight={isConfigName(sel.name)}
                      className="pfm-editor"
                      data-swipe-through
                      aria-label="File contents"
                      spellCheck={false}
                      autoCapitalize="off"
                      autoCorrect="off"
                      readOnly={readOnly}
                      value={text}
                      onChange={(e) => type(e.target.value)}
                    />
                    {!readOnly && !isLog && (
                      <div className="pfm-file__foot">
                        <span className="pfm-note">{isKlipperCfg ? "Keeps a .bak · Klipper reads it after a restart" : "Keeps a .bak"}</span>
                        <div className="pfm-save">
                          <button type="button" className="pf-btn--primary" onClick={() => void save(false)} disabled={!dirty || busy}>
                            Save
                          </button>
                          {isKlipperCfg && (
                            <Menu
                              label="Other ways to save"
                              items={[
                                {
                                  label: isPrinting ? "Restart refused while printing" : "Save + FIRMWARE_RESTART…",
                                  disabled: isPrinting || busy,
                                  onSelect: async () => {
                                    if (await confirmDialog({ title: `Save ${sel.name} and restart the firmware?`, body: "Foreman saves the file and sends FIRMWARE_RESTART.", action: "Save + restart" })) void save(true);
                                  },
                                },
                              ]}
                              trigger={(t) => (
                                <button {...t} type="button" className="pf-btn--primary pfm-save__more" aria-label="Other ways to save">
                                  ▾
                                </button>
                              )}
                            />
                          )}
                        </div>
                      </div>
                    )}
                  </>
                )
              ) : IMAGE_RE.test(sel.name) ? (
                <div className="pf-image">{previewSrc && <img src={previewSrc} alt={sel.name} />}</div>
              ) : (
                <div className="pf-empty">
                  {/\.(gcode|3mf)$/i.test(sel.name) ? "Open it in Library to print or queue it." : "Binary file. Download to open it."}
                </div>
              )}
            </div>
          )}
        </EdgePanel>
      </div>
    );
  }

  return (
    <div className={`pf-split${sel ? "" : " pf-split--nosel"}`} ref={split.ref} style={{ "--pf-split": `${split.pct}%` } as CSSProperties}>
      <section aria-label="File browser" className="pf-panel pf-panel--browser">
        <div className="pf-bar">
          {crumbs.map((c) => (
            <button key={c.path} type="button" className="pf-crumb" onClick={() => go(c.path)}>
              {c.label}
            </button>
          ))}
          <span style={{ flex: 1 }} />
          {places.map((q) => (
            <button key={q.label} type="button" className="pf-btn pf-btn--sm" onClick={() => go(q.path)}>
              {q.label}
            </button>
          ))}
        </div>
        <div className="pf-bar">
          <button type="button" className="pf-btn" onClick={() => go(parentOf(path))} disabled={path === "/"}>
            ↑ Up
          </button>
          <button type="button" className="pf-btn" onClick={() => uploadRef.current?.click()} disabled={inLogs}>
            Upload…
          </button>
          <input
            ref={uploadRef}
            type="file"
            multiple
            hidden
            onChange={(e) => void doUpload(e.target.files)}
          />
          {newFolder === null ? (
            <button type="button" className="pf-btn" onClick={() => setNewFolder("")} disabled={inLogs}>
              New folder
            </button>
          ) : (
            <input
              className="pf-input"
              autoFocus
              aria-label="New folder name"
              placeholder="folder name ↵"
              value={newFolder}
              onChange={(e) => setNewFolder(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void doMkdir();
                if (e.key === "Escape") setNewFolder(null);
              }}
              onBlur={() => setNewFolder(null)}
            />
          )}
          <button type="button" className="pf-btn" onClick={() => load(path)}>
            Refresh
          </button>
        </div>
        {active && entries.length > 0 && (
          <FilterBar
            className="pf-filter"
            label="Filter files"
            search={{ value: query, onChange: setQuery, label: "Filter this folder" }}
            filters={[]}
            count={needle ? `${shown.length} of ${entries.length}` : `${entries.length} ${entries.length === 1 ? "item" : "items"}`}
          />
        )}
        <div role="list" className="pf-list">
          {loading && <div className="pf-empty">Loading…</div>}
          {!loading && listErr && <div className="pf-empty pf-err">{listErr}</div>}
          {!loading && !listErr && entries.length === 0 && <EmptyState>Empty folder.</EmptyState>}
          {!loading && entries.length > 0 && shown.length === 0 && (
            <EmptyState action={{ label: "Clear filter", onClick: () => setQuery("") }}>Nothing here matches “{query.trim()}”.</EmptyState>
          )}
          {!loading &&
            shown.map((e) => (
              <button
                key={e.path}
                type="button"
                role="listitem"
                className="pf-row"
                aria-current={sel?.path === e.path}
                onClick={() => open(e)}
              >
                <span className="pf-row__icon" aria-hidden="true">
                  {e.kind === "directory" ? "▸" : "·"}
                </span>
                <span className="pf-row__name">
                  {e.name}
                  {e.kind === "directory" ? "/" : ""}
                </span>
                <span className="pf-row__meta pf-row__meta--size">{fmtSize(e.size)}</span>
                <span className="pf-row__meta">{fmtDate(e.modified)}</span>
              </button>
            ))}
        </div>
        {!sel && <div className="pf-hint pf-hint--list">Pick a file to read, edit or download it.</div>}
      </section>

      {sel && (
      <>
      <div
        className="pf-divider"
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize file list and preview (double-click to reset)"
        aria-valuemin={SPLIT_MIN}
        aria-valuemax={SPLIT_MAX}
        aria-valuenow={Math.round(split.pct)}
        tabIndex={0}
        onPointerDown={split.onPointerDown}
        onKeyDown={split.onKeyDown}
        onDoubleClick={split.reset}
      />

      <section aria-label="File" className={`pf-panel pf-panel--file${dirty ? " pf-panel--dirty" : ""}`}>
            <div className="pf-bar">
              {renaming === null ? (
                <b className="pf-fname">{sel.path}</b>
              ) : (
                <input
                  className="pf-input"
                  style={{ flex: "1 1 140px" }}
                  autoFocus
                  aria-label="New name"
                  value={renaming}
                  onChange={(e) => setRenaming(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") void doRename();
                    if (e.key === "Escape") setRenaming(null);
                  }}
                />
              )}
              {isText && file && (
                <span className={`pf-state${dirty ? " pf-state--dirty" : ""}`}>{stateLabel}</span>
              )}
              <a className="pf-btn" href={downloadHref ?? undefined} download={sel.name}>
                Download
              </a>
              {renaming === null ? (
                <button type="button" className="pf-btn" onClick={() => setRenaming(sel.name)} disabled={isLog || busy}>
                  Rename
                </button>
              ) : (
                <button type="button" className="pf-btn" onClick={() => void doRename()} disabled={busy}>
                  OK
                </button>
              )}
              <button type="button" className="pf-btn pf-btn--danger" onClick={() => void del()} disabled={isLog || busy}>
                {delArm ? "Delete? Click again" : "Delete"}
              </button>
            </div>
            {isText ? (
              <>
                {fileErr ? (
                  <div className="pf-empty pf-err">{fileErr}</div>
                ) : !file ? (
                  <div className="pf-empty">Loading…</div>
                ) : (
                  <CodeArea
                    highlight={isConfigName(sel.name)}
                    className="pf-editor"
                    aria-label="File contents"
                    spellCheck={false}
                    readOnly={readOnly}
                    value={text}
                    onChange={(e) => type(e.target.value)}
                  />
                )}
                <div className="pf-bar pf-bar--bottom">
                  <span className="pf-ednote">{edNote}</span>
                  <button type="button" className="pf-btn" onClick={() => type(null)} disabled={!dirty || busy}>
                    Revert
                  </button>
                  <button
                    type="button"
                    className="pf-btn--primary"
                    onClick={() => void save(false)}
                    disabled={!dirty || busy || readOnly}
                  >
                    Save
                  </button>
                  {isKlipperCfg && (
                    <button
                      type="button"
                      className="pf-btn"
                      title={isPrinting ? "FIRMWARE_RESTART is refused while the printer is printing" : undefined}
                      disabled={isPrinting || busy || readOnly}
                      onClick={() => (restartArm ? void save(true) : setRestartArm(true))}
                    >
                      {restartLabel}
                    </button>
                  )}
                </div>
              </>
            ) : IMAGE_RE.test(sel.name) ? (
              <div className="pf-image">
                <a href={previewSrc ?? undefined} target="_blank" rel="noopener noreferrer" title="Open full size">
                  {previewSrc && <img src={previewSrc} alt={sel.name} />}
                </a>
              </div>
            ) : (
              <div className="pf-empty">
                {/\.(gcode|3mf)$/i.test(sel.name)
                  ? "G-code/3MF. Download it, or open it in Library to print or queue it."
                  : "Binary file. Download to open it."}
              </div>
            )}
      </section>
      </>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Terminal (xterm.js ⇄ /ws/printers/{id}/terminal ⇄ SSH PTY)
// ---------------------------------------------------------------------------

const BUILTIN_SNIPS = [
  { label: "uptime", cmd: "uptime" },
  { label: "df -h /", cmd: "df -h /" },
  { label: "klipper status", cmd: "systemctl status klipper --no-pager" },
  { label: "tail klippy.log", cmd: "tail -n 20 ~/printer_data/logs/klippy.log" },
];

interface SnipForm {
  id: number | null;
  name: string;
  commands: string;
  all: boolean;
  ask: boolean;
}

function xtermTheme() {
  return {
    background: cssVar("--fw-surface"),
    foreground: cssVar("--fw-text"),
    cursor: cssVar("--fw-accent"),
    cursorAccent: cssVar("--fw-surface"),
    selectionBackground: cssVar("--fw-info-bg"),
  };
}

function SshTerminal({ printerId }: { printerId: number }) {
  const hostRef = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const wsRef = useRef<WebSocket | null>(null);
  const [status, setStatus] = useState<"connecting" | "ready" | "closed" | "error">("connecting");
  const [statusMsg, setStatusMsg] = useState("");
  const [errCodeState, setErrCodeState] = useState<string | null>(null);
  const [conn, setConn] = useState<{ user: string; host: string; port: number } | null>(null);
  const [size, setSize] = useState({ cols: 120, rows: 32 });
  const [paste, setPaste] = useState<string[] | null>(null);
  const [macros, setMacros] = useState<ShellMacro[]>([]);
  const [armed, setArmed] = useState<number | null>(null);
  const [form, setForm] = useState<SnipForm | null>(null);
  const [formErr, setFormErr] = useState("");
  const [session, setSession] = useState(0);

  const loadMacros = useCallback(() => {
    api.listShellMacros(printerId).then(setMacros).catch(() => setMacros([]));
  }, [printerId]);

  useEffect(loadMacros, [loadMacros]);

  const send = useCallback((msg: unknown) => {
    const ws = wsRef.current;
    if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(msg));
  }, []);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const term = new Terminal({
      fontFamily: "monospace", // until gridFont() below has the skin's
      fontSize: 12,
      cursorBlink: true,
      theme: xtermTheme(),
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(host);
    fit.fit();
    termRef.current = term;
    setSize({ cols: term.cols, rows: term.rows });

    let ws: WebSocket | null = null;
    let disposed = false;
    setStatus("connecting");
    setStatusMsg("");
    setErrCodeState(null);

    const attach = (sock: WebSocket) => {
      sock.binaryType = "arraybuffer";
      ws = sock;
      wsRef.current = sock;
      // StrictMode/reconnects can leave an older socket closing; ignore its events.
      const current = () => wsRef.current === sock;
      sock.onmessage = (ev) => {
        if (!current()) return;
        if (typeof ev.data === "string") {
          try {
            const m = JSON.parse(ev.data) as {
              type: string;
              message?: string;
              code?: string | null;
              reason?: string;
              user?: string;
              host?: string;
              port?: number;
            };
            if (m.type === "ready") {
              setStatus("ready");
              setConn({ user: m.user ?? "", host: m.host ?? "", port: m.port ?? 22 });
              term.focus();
            } else if (m.type === "error") {
              setStatus("error");
              setStatusMsg(m.message ?? "error");
              setErrCodeState(m.code ?? null);
              term.writeln(`\r\n[foreman] ${m.message ?? "error"}`);
            } else if (m.type === "exit") {
              setStatus("closed");
              if (m.reason === "idle") {
                setStatusMsg("closed after idle timeout");
                term.writeln("\r\n[foreman] connection closed after idle timeout");
              }
            }
          } catch {
            /* ignore malformed control frame */
          }
        } else {
          term.write(new Uint8Array(ev.data as ArrayBuffer));
        }
      };
      sock.onclose = () => {
        if (current()) setStatus((s) => (s === "error" ? s : "closed"));
      };
    };

    api
      .terminalWsUrl(printerId, term.cols, term.rows)
      .then((url) => {
        if (!disposed) attach(new WebSocket(url));
      })
      .catch((e: unknown) => {
        if (disposed) return;
        setStatus("error");
        setStatusMsg(errText(e));
      });

    const onData = term.onData((d) => {
      if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: "input", data: d }));
    });

    // Multi-line paste needs confirmation; intercept before xterm's own handler.
    const onPaste = (e: ClipboardEvent) => {
      const t = e.clipboardData?.getData("text") ?? "";
      if (/\r?\n/.test(t.trim())) {
        e.preventDefault();
        e.stopImmediatePropagation();
        setPaste(t.trim().split(/\r?\n/));
      }
    };
    host.addEventListener("paste", onPaste, true);

    // Fit only when the bounded host really changed size, debounced: the host's
    // size comes from the layout, never from the terminal, so this can't loop.
    let fitTimer: ReturnType<typeof setTimeout> | null = null;
    let last = { w: host.clientWidth, h: host.clientHeight };
    let fontChanged = false;
    const refit = () => {
      fitTimer = null;
      const w = host.clientWidth;
      const h = host.clientHeight;
      // Hidden tab (display: none) reports 0×0; keep the last size.
      if (w === 0 || h === 0 || (!fontChanged && w === last.w && h === last.h)) return;
      last = { w, h };
      fontChanged = false;
      const before = { cols: term.cols, rows: term.rows };
      fit.fit();
      if (term.cols === before.cols && term.rows === before.rows) return;
      setSize({ cols: term.cols, rows: term.rows });
      if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify({ type: "resize", cols: term.cols, rows: term.rows }));
    };
    const ro = new ResizeObserver(() => {
      if (fitTimer) clearTimeout(fitTimer);
      fitTimer = setTimeout(refit, 100);
    });
    ro.observe(host);

    // Follow theme/mode switches on <html>, and skins.
    const mo = new MutationObserver(() => {
      term.options.theme = xtermTheme();
    });
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-fw-theme", "data-fw-mode"] });
    const onSkin = () => {
      term.options.theme = xtermTheme();
      void gridFont(cssVar("--fw-mono")).then((font) => {
        if (disposed || term.options.fontFamily === font) return;
        term.options.fontFamily = font;
        fontChanged = true; // same box, other cells: fit again (now, or when the tab shows)
        refit();
      });
    };
    onSkin();
    window.addEventListener(THEME_APPLIED_EVENT, onSkin);

    return () => {
      window.removeEventListener(THEME_APPLIED_EVENT, onSkin);
      ro.disconnect();
      if (fitTimer) clearTimeout(fitTimer);
      mo.disconnect();
      host.removeEventListener("paste", onPaste, true);
      onData.dispose();
      disposed = true;
      ws?.close();
      term.dispose();
      wsRef.current = null;
      termRef.current = null;
    };
  }, [printerId, session]);

  const typeLine = (cmd: string) => {
    send({ type: "input", data: `${cmd}\r` });
    termRef.current?.focus();
  };

  const runMacro = (m: ShellMacro) => {
    if (m.ask_before_run && armed !== m.id) {
      setArmed(m.id);
      return;
    }
    setArmed(null);
    send({ type: "macro", id: m.id });
    termRef.current?.focus();
  };

  const saveForm = async () => {
    if (!form) return;
    setFormErr("");
    const body = {
      name: form.name.trim(),
      commands: form.commands,
      scope: form.all ? "all_ssh" : "printer",
      ask_before_run: form.ask,
    };
    try {
      if (form.id == null) await api.createShellMacro(printerId, body);
      else await api.updateShellMacro(printerId, form.id, body);
      setForm(null);
      loadMacros();
    } catch (e) {
      setFormErr(errText(e));
    }
  };

  const deleteForm = async () => {
    if (!form || form.id == null) return;
    try {
      await api.deleteShellMacro(printerId, form.id);
      setForm(null);
      loadMacros();
    } catch (e) {
      setFormErr(errText(e));
    }
  };

  const statusText =
    status === "ready"
      ? ""
      : status === "connecting"
        ? " · connecting…"
        : statusMsg
          ? ` · ${statusMsg}`
          : " · disconnected";

  const closeConnection = () => {
    setStatusMsg("closed");
    wsRef.current?.close();
    setStatus("closed");
    termRef.current?.writeln("\r\n[foreman] connection closed");
  };

  const trust = async () => {
    try {
      await api.trustHostKey(printerId);
      setSession((n) => n + 1);
    } catch (e) {
      setStatusMsg(`trust failed: ${errText(e)}`);
    }
  };

  return (
    <section aria-label="SSH terminal" className="pf-term">
      <div className="pf-term__bar">
        <span className="pf-term__label">
          {conn ? `${conn.user}@${conn.host}:${conn.port}` : "SSH"} · xterm {size.cols}×{size.rows}
          {statusText}
        </span>
        {status === "ready" && (
          <span className="pf-snip">
            <button type="button" onClick={closeConnection}>
              Close connection
            </button>
          </span>
        )}
        {errCodeState === "host_key_changed" && (
          <span className="pf-snip pf-snip--armed">
            <button type="button" onClick={() => void trust()}>
              Trust new host key
            </button>
          </span>
        )}
        {(status === "closed" || status === "error") && (
          <span className="pf-snip">
            <button type="button" onClick={() => setSession((n) => n + 1)}>
              {status === "closed" ? "Connect" : "Reconnect"}
            </button>
          </span>
        )}
        {BUILTIN_SNIPS.map((s) => (
          <span key={s.label} className="pf-snip">
            <button type="button" title={s.cmd} onClick={() => typeLine(s.cmd)} disabled={status !== "ready"}>
              {s.label}
            </button>
          </span>
        ))}
        {macros.map((m) => (
          <span key={m.id} className={`pf-snip pf-snip--user${armed === m.id ? " pf-snip--armed" : ""}`}>
            <button type="button" title={m.commands} onClick={() => runMacro(m)} disabled={status !== "ready"}>
              {armed === m.id ? `run “${m.name}”? click again` : m.name}
            </button>
            <button
              type="button"
              aria-label={`Edit ${m.name}`}
              onClick={() =>
                setForm({ id: m.id, name: m.name, commands: m.commands, all: m.scope === "all_ssh", ask: m.ask_before_run })
              }
            >
              ✎
            </button>
          </span>
        ))}
        <span className="pf-snip">
          <button
            type="button"
            className="pf-btn--dashed"
            onClick={() => setForm({ id: null, name: "", commands: "", all: false, ask: false })}
          >
            + Add
          </button>
        </span>
      </div>

      {form && (
        <div className="pf-snipform">
          <label style={{ flex: "0 1 160px" }}>
            Button name
            <input
              className="pf-input"
              value={form.name}
              placeholder="e.g. restart cam"
              onChange={(e) => setForm({ ...form, name: e.target.value })}
            />
          </label>
          <label style={{ flex: "1 1 260px" }}>
            Command
            <textarea
              rows={3}
              spellCheck={false}
              value={form.commands}
              placeholder={"sudo systemctl restart crowsnest\none command per line, or a whole script"}
              onChange={(e) => {
                const v = e.target.value;
                setForm({ ...form, commands: v, ask: form.ask || DANGER_RE.test(v) });
              }}
            />
          </label>
          <label>
            Show on
            <Select
              size="sm"
              value={form.all ? "all" : "this"}
              onChange={(v) => setForm({ ...form, all: v === "all" })}
              options={[
                { value: "this", label: "This printer" },
                { value: "all", label: "All SSH printers" },
              ]}
            />
          </label>
          <Checkbox
            className="pf-snipform__check"
            checked={form.ask}
            disabled={DANGER_RE.test(form.commands)}
            onChange={(v) => setForm({ ...form, ask: v })}
          >
            Ask before running
          </Checkbox>
          <button
            type="button"
            className="pf-btn--primary"
            onClick={() => void saveForm()}
            disabled={!form.name.trim() || !form.commands.trim()}
          >
            {form.id == null ? "Add button" : "Save"}
          </button>
          {form.id != null && (
            <button type="button" className="pf-btn pf-btn--sm pf-btn--danger" onClick={() => void deleteForm()}>
              Delete
            </button>
          )}
          <button type="button" className="pf-btn pf-btn--sm" onClick={() => setForm(null)}>
            Cancel
          </button>
          {formErr && <span className="pf-err">{formErr}</span>}
          <span className="pf-snipform__note">
            Saved in Foreman, not on the printer. “All SSH printers” shows it on every printer you can SSH into. Runs in
            this terminal so you see the output; the audit log records it.
          </span>
        </div>
      )}

      {/* The padding lives on the frame: the fit addon measures the host's computed
          height, which under border-box would include it and add a row per fit. */}
      <div className="pf-xterm">
        <div ref={hostRef} className="pf-xterm__host" />
      </div>

      {paste && (
        <div className="pf-paste" role="alertdialog" aria-label="Confirm multi-line paste">
          <span className="pf-paste__title">
            Paste {paste.length} lines? They run one after another, like typing each and pressing Enter.
          </span>
          <pre className="pf-paste__lines">{paste.join("\n")}</pre>
          <div style={{ display: "flex", gap: 6 }}>
            <button
              type="button"
              className="pf-btn--primary"
              onClick={() => {
                send({ type: "input", data: `${paste.join("\r")}\r` });
                setPaste(null);
                termRef.current?.focus();
              }}
            >
              Run all {paste.length}
            </button>
            <button
              type="button"
              className="pf-btn pf-btn--sm"
              onClick={() => {
                send({ type: "input", data: paste.join(" && ") });
                setPaste(null);
                termRef.current?.focus();
              }}
            >
              Paste as one line
            </button>
            <button
              type="button"
              className="pf-btn pf-btn--sm"
              onClick={() => {
                setPaste(null);
                termRef.current?.focus();
              }}
            >
              Cancel
            </button>
          </div>
        </div>
      )}
    </section>
  );
}

// ---------------------------------------------------------------------------
// SSH settings (Config tab)
// ---------------------------------------------------------------------------

const IDLE_OPTIONS = [
  { label: "5 minutes", value: 300 },
  { label: "15 minutes", value: 900 },
  { label: "1 hour", value: 3600 },
  { label: "4 hours", value: 14400 },
  { label: "Never (close manually)", value: 0 },
];

export interface SshSettingsHandle {
  /** Persist SSH settings if the user changed anything. Throws on failure. */
  save(): Promise<void>;
}

export function SshSettings({
  printerId,
  firmware,
  className,
  ref,
}: {
  printerId: number;
  firmware: string;
  className?: string;
  ref?: Ref<SshSettingsHandle>;
}) {
  const [cfg, setCfg] = useState<PrinterSsh | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [touched, setTouched] = useState(false);
  const [user, setUser] = useState("pi");
  const [port, setPort] = useState(22);
  const [auth, setAuth] = useState<"key" | "password">("key");
  const [password, setPassword] = useState("");
  const [idle, setIdle] = useState(900);
  const [pubKey, setPubKey] = useState("");
  const [host, setHost] = useState("");
  /** The password for "Install key"; `null` while the box is closed. */
  const [once, setOnce] = useState<string | null>(null);
  const [msg, setMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);

  const apply = (c: PrinterSsh) => {
    setCfg(c);
    setUser(c.ssh_user);
    setPort(c.ssh_port);
    setAuth(c.auth_type === "password" ? "password" : "key");
    setIdle(c.idle_timeout_secs);
  };

  useEffect(() => {
    if (firmware === "bambu") return;
    api
      .getSsh(printerId)
      .then(apply)
      .catch(() => setCfg(null))
      .finally(() => setLoaded(true));
    api
      .getSshPublicKey()
      .then((r) => setPubKey(r.public_key))
      .catch(() => {});
    api
      .sshHost(printerId)
      .then((r) => setHost(r.host))
      .catch(() => {});
  }, [printerId, firmware]);

  useImperativeHandle(
    ref,
    () => ({
      save: async () => {
        if (!touched || firmware === "bambu") return;
        if (!user.trim()) throw new Error("SSH user is required");
        const c = await api.upsertSsh(printerId, {
          ssh_user: user.trim(),
          ssh_port: port,
          auth_type: auth,
          password: auth === "password" && password ? password : null,
          idle_timeout_secs: idle,
        });
        apply(c);
        setPassword("");
        setTouched(false);
        setMsg(null);
      },
    }),
    [touched, firmware, user, port, auth, password, idle, printerId],
  );

  if (firmware === "bambu") return null;

  const change = <T,>(set: (v: T) => void) => (v: T) => {
    set(v);
    setTouched(true);
  };

  const test = async () => {
    setBusy(true);
    setMsg(null);
    try {
      const r = await api.testSsh(printerId);
      setMsg({ ok: true, text: `Connected as ${r.user}@${r.host} · home ${r.home}` });
      apply(await api.getSsh(printerId));
    } catch (e) {
      setMsg({ ok: false, text: errText(e) });
      api.getSsh(printerId).then(apply).catch(() => {});
    } finally {
      setBusy(false);
    }
  };

  const trust = async () => {
    setBusy(true);
    try {
      apply(await api.trustHostKey(printerId));
      setMsg({ ok: true, text: "New host key trusted" });
    } catch (e) {
      setMsg({ ok: false, text: errText(e) });
    } finally {
      setBusy(false);
    }
  };

  const remove = async () => {
    if (!(await confirmDialog({ title: "Remove SSH settings for this printer?", action: "Remove", danger: true }))) return;
    try {
      await api.deleteSsh(printerId);
      setCfg(null);
      setMsg({ ok: true, text: "SSH settings removed" });
    } catch (e) {
      setMsg({ ok: false, text: errText(e) });
    }
  };

  const copy = (text: string, what: string) => {
    const failedCopy = () => setMsg({ ok: false, text: "Copy failed: select the text and copy it by hand" });
    // Missing on plain http.
    if (!navigator.clipboard) return failedCopy();
    navigator.clipboard
      .writeText(text)
      .then(() => setMsg({ ok: true, text: `${what} copied` }))
      .catch(failedCopy);
  };

  const who = user.trim() || "pi";
  const keyFile = `${who === "root" ? "/root" : `/home/${who}`}/.ssh/authorized_keys`;
  // Runs from bash, fish or PowerShell: the printer's shell does the work.
  const oneLiner =
    pubKey && host
      ? `ssh ${port === 22 ? "" : `-p ${port} `}${who}@${host} "mkdir -p ~/.ssh; printf '\\n%s\\n' '${pubKey}' >> ~/.ssh/authorized_keys; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys"`
      : "";

  const install = async () => {
    if (!once) return;
    setBusy(true);
    setMsg(null);
    try {
      await api.installSshKey(printerId, once);
      setOnce(null);
      const r = await api.testSsh(printerId);
      setMsg({ ok: true, text: `Key installed. Connected as ${r.user}@${r.host} with it.` });
      apply(await api.getSsh(printerId));
    } catch (e) {
      setMsg({ ok: false, text: errText(e) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className={`pf-ssh${className ? ` ${className}` : ""}`} aria-label="SSH">
      <h2>SSH</h2>
      <span className="pf-hint">
        Used for the Files tab (SFTP) and the terminal. Connects to the active connection path's host.
      </span>

      {cfg?.pending_host_key_fingerprint && (
        <div className="pf-note pf-note--bad">
          <span style={{ flex: "1 1 260px" }}>
            Host key changed. The printer now presents{" "}
            <span className="pf-mono">{cfg.pending_host_key_fingerprint}</span>; Foreman refuses to connect until you
            trust it. Only do this if you know why it changed (e.g. reinstalled OS).
          </span>
          <button type="button" className="pf-btn pf-btn--danger" onClick={() => void trust()} disabled={busy}>
            Trust new host key
          </button>
        </div>
      )}

      <div className="pf-ssh__grid">
        <label>
          User
          <input className="pf-ssh__field" value={user} onChange={(e) => change(setUser)(e.target.value)} spellCheck={false} />
        </label>
        <label>
          Port
          <input
            className="pf-ssh__field"
            type="number"
            min={1}
            max={65535}
            value={port}
            onChange={(e) => change(setPort)(Number(e.target.value))}
          />
        </label>
        <label>
          Close idle connections after
          <Select size="sm" block value={idle} onChange={(v) => change(setIdle)(v)} options={IDLE_OPTIONS} />
        </label>
      </div>

      <div role="radiogroup" aria-label="Authentication" className="pf-ssh__row">
        <Radio compact className="pf-ssh__radio" name="pf-ssh-auth" checked={auth === "key"} onChange={() => change(setAuth)("key")}>
          Foreman key (recommended)
        </Radio>
        <Radio compact className="pf-ssh__radio" name="pf-ssh-auth" checked={auth === "password"} onChange={() => change(setAuth)("password")}>
          Password
        </Radio>
      </div>

      {auth === "key" ? (
        <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
          <span className="pf-hint">
            Foreman's key goes on its own line in this file, on the printer{host ? ` (${host})` : ""}:
          </span>
          <pre className="pf-ssh__key">{keyFile}</pre>

          {once === null ? (
            <div className="pf-ssh__row">
              <button type="button" className="pf-btn--primary" onClick={() => setOnce("")} disabled={busy || !cfg || touched}>
                Install key…
              </button>
              <span className="pf-hint">
                {!cfg || touched ? "Press Save changes first." : "Asks for the password once; it is not stored."}
              </span>
            </div>
          ) : (
            <form
              className="pf-ssh__row"
              onSubmit={(e) => {
                e.preventDefault();
                void install();
              }}
            >
              <input
                className="pf-ssh__field"
                type="password"
                autoFocus
                autoComplete="off"
                aria-label={`Password for ${who} on the printer`}
                placeholder={`Password for ${who}`}
                value={once}
                onChange={(e) => setOnce(e.target.value)}
              />
              <button type="submit" className="pf-btn--primary" disabled={busy || !once}>
                {busy ? "Installing…" : "Install"}
              </button>
              <button type="button" className="pf-btn" onClick={() => setOnce(null)}>
                Cancel
              </button>
            </form>
          )}

          <span className="pf-hint">Or run this in a terminal on any computer that reaches the printer:</span>
          <pre className="pf-ssh__key">{oneLiner || "…"}</pre>
          <div className="pf-ssh__row">
            <button type="button" className="pf-btn pf-btn--sm" onClick={() => copy(oneLiner, "Command")} disabled={!oneLiner}>
              Copy command
            </button>
            <button type="button" className="pf-btn pf-btn--sm" onClick={() => copy(pubKey, "Public key")} disabled={!pubKey}>
              Copy public key only
            </button>
          </div>
        </div>
      ) : (
        <label>
          Password
          <input
            className="pf-ssh__field"
            type="password"
            autoComplete="new-password"
            value={password}
            placeholder={cfg?.has_password ? "•••••• stored (encrypted) — type to replace" : ""}
            onChange={(e) => change(setPassword)(e.target.value)}
          />
        </label>
      )}

      <div className="pf-hint">
        Host key:{" "}
        <span className="pf-mono">
          {cfg?.host_key_fingerprint ?? "not pinned yet — pinned on first connect"}
        </span>
      </div>

      <div className="pf-ssh__row">
        <button
          type="button"
          className="pf-btn"
          onClick={() => void test()}
          disabled={busy || !cfg || touched}
          title={touched ? "Save changes first" : undefined}
        >
          Test connection
        </button>
        {cfg && (
          <button type="button" className="pf-btn pf-btn--danger" onClick={() => void remove()} disabled={busy}>
            Remove SSH
          </button>
        )}
        {!cfg && loaded && !touched && <span className="pf-hint">Not set up — fill in and press Save changes.</span>}
        {touched && <span className="pf-hint">Unsaved — press Save changes.</span>}
        {msg && (
          <span role="status" className={msg.ok ? "pf-ok" : "pf-err"}>
            {msg.text}
          </span>
        )}
        {!loaded && <span className="pf-hint">Loading…</span>}
      </div>
    </section>
  );
}
