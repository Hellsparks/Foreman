/**
 * Printer page → Spools tab (task 4.1, plan 09 phase E: fill the page).
 *
 * Slot cards on top (pick the slot to load into), the shared FilterBar, then
 * the spools that can go into that slot as a board with one column per
 * material, filling the rest of the page; each column scrolls on its own.
 * By default only materials this printer can print are shown. A bar at the
 * bottom holds the picked spool, its guard warnings, the override and
 * Load / Unload.
 *
 * Fleet and the Filament page keep the inspector LoadSpoolPanel.
 */
import { useCallback, useEffect, useMemo, useState } from "react";
import { useEventStream } from "../hooks/useEventStream";
import {
  grams,
  materialLabel,
  SPOOL_TOPICS,
  spools,
  whereLabel,
  type LoadCandidate,
  type LoadedSlot,
} from "../api/spools";
import { matches, slotLine, tagOf } from "./loadLogic";
import SpoolSwatch from "./SpoolSwatch";
import "./filament.css";
import EmptyState from "../ui/EmptyState";
import FilterBar from "../ui/FilterBar";

const NO_LOCATION = "\u0000none";

type Column = {
  material: string;
  cands: LoadCandidate[];
  /** Every spool here is blocked on material: the printer can't print it. */
  cantPrint: boolean;
  /** A material warning every spool here shares (e.g. needs an enclosure). */
  note: string | null;
};

function materialKey(c: LoadCandidate): string {
  return (c.spool.material ?? "").trim().toUpperCase() || "Unknown";
}

function buildColumns(cands: LoadCandidate[]): Column[] {
  const by = new Map<string, LoadCandidate[]>();
  for (const c of cands) {
    const k = materialKey(c);
    by.set(k, [...(by.get(k) ?? []), c]);
  }
  const cols = [...by.entries()].map(([material, cs]): Column => {
    const matWarn = (c: LoadCandidate) => c.warnings.filter((w) => w.code === "material");
    const cantPrint = cs.every((c) => matWarn(c).some((w) => w.severity === "block"));
    const shared = cs.every((c) => matWarn(c).length > 0) ? matWarn(cs[0])[0]?.reason ?? null : null;
    return { material, cands: cs, cantPrint, note: shared };
  });
  return cols.sort(
    (a, b) => Number(a.cantPrint) - Number(b.cantPrint) || b.cands.length - a.cands.length || a.material.localeCompare(b.material),
  );
}

function slotPct(s: LoadedSlot): number {
  const sp = s.spool;
  return sp?.remaining_weight != null && sp.initial_weight
    ? Math.round((sp.remaining_weight / sp.initial_weight) * 100)
    : s.tray?.remaining ?? 0;
}

export default function PrinterSpoolsTab({ printerId }: { printerId: number }) {
  const [slots, setSlots] = useState<LoadedSlot[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [target, setTarget] = useState<number | null>(null);
  const [cands, setCands] = useState<LoadCandidate[] | null>(null);
  const [rev, setRev] = useState(0);
  const [q, setQ] = useState("");
  const [scope, setScope] = useState<"fits" | "all">("fits");
  const [hideInUse, setHideInUse] = useState(false);
  const [loc, setLoc] = useState("");
  const [pick, setPick] = useState<number | null>(null);
  const [override, setOverride] = useState(false);
  const [reason, setReason] = useState("");
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setSlots(await spools.slots(printerId));
      setError(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, [printerId]);
  useEffect(() => void load(), [load]);
  const onEvent = useCallback(
    (ev: { type: string; [k: string]: unknown }) => {
      if (ev.printer_id === printerId) {
        void load();
        setRev((r) => r + 1);
      }
    },
    [load, printerId],
  );
  useEventStream(onEvent, SPOOL_TOPICS);

  const writable = (slots ?? []).filter((s) => s.writable);
  useEffect(() => {
    if (target == null && writable.length) setTarget(writable[0].tool);
  }, [target, writable]);
  const slot = (slots ?? []).find((s) => s.tool === target && s.writable) ?? null;

  useEffect(() => {
    if (target == null) return;
    let live = true;
    spools
      .candidates(printerId, target)
      .then((c) => live && setCands(c))
      .catch((e) => live && setError(e instanceof Error ? e.message : String(e)));
    return () => {
      live = false;
    };
  }, [printerId, target, rev]);

  const locations = useMemo(
    () => [...new Set((cands ?? []).map((c) => c.spool.location?.trim()).filter((l): l is string => !!l))].sort(),
    [cands],
  );
  const filtered = useMemo(
    () =>
      (cands ?? []).filter(
        (c) =>
          matches(c, q) &&
          !(hideInUse && c.loaded.length > 0) &&
          (loc === "" || (loc === NO_LOCATION ? !c.spool.location?.trim() : c.spool.location === loc)),
      ),
    [cands, q, hideInUse, loc],
  );
  const allCols = useMemo(() => buildColumns(filtered), [filtered]);
  const cols = scope === "fits" ? allCols.filter((c) => !c.cantPrint) : allCols;
  const hiddenCols = allCols.length - cols.length;
  const shownCount = cols.reduce((n, c) => n + c.cands.length, 0);

  const picked = (cands ?? []).find((c) => c.spool.id === pick) ?? null;
  const blocked = !!picked?.blocked;
  const canLoad = !!slot && !!picked && !busy && (!blocked || (override && reason.trim().length > 0));

  const choose = (id: number | null) => {
    setPick(id);
    setOverride(false);
    setReason("");
    setDone(null);
  };
  const chooseSlot = (tool: number) => {
    setTarget(tool);
    setCands(null);
    choose(null);
  };

  const run = async (f: () => Promise<string>) => {
    setBusy(true);
    setError(null);
    try {
      const msg = await f();
      choose(null);
      setDone(msg);
      await load();
      setRev((r) => r + 1);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  const doLoad = () =>
    run(async () => {
      if (!slot || !picked) return "";
      const r = await spools.load(printerId, slot.tool, picked.spool.id, blocked ? reason.trim() : undefined);
      const moved = r.unloaded_from.length
        ? ` Unloaded from ${r.unloaded_from.map((u) => `${u.printer_name} ${u.label}`).join(", ")}.`
        : "";
      return `Loaded #${picked.spool.id} ${picked.spool.name} into ${slot.label}.${moved}`;
    });
  const doUnload = () =>
    run(async () => {
      if (!slot) return "";
      await spools.unload(printerId, slot.tool);
      return `Unloaded ${slot.label}.`;
    });

  if (slots == null) return <EmptyState>Loading slots…</EmptyState>;
  if (slots.length === 0) return <EmptyState>This printer reports no filament slots.</EmptyState>;

  return (
    <div className="pspools" role="tabpanel" aria-label="Spools">
      <div role="radiogroup" aria-label="Slot to load" className="pspools__slots">
        {slots.map((s) => (
          <button
            key={s.tool}
            type="button"
            role="radio"
            aria-checked={s.tool === target}
            disabled={!s.writable}
            className="pslot"
            onClick={() => chooseSlot(s.tool)}
          >
            <span className="pslot__row">
              <span className="pslot__slot">{s.label}</span>
              <SpoolSwatch spool={s.spool} hex={s.tray?.color} size={22} />
              <b className="pslot__name">{slotLine(s)}</b>
            </span>
            <span className="pslot__sub">
              {s.spool
                ? `${grams(s.spool.remaining_weight)} of ${grams(s.spool.initial_weight)} left · ${materialLabel(s.spool)}`
                : s.tray
                  ? `Reported by the printer${s.tray.remaining != null ? ` · ${s.tray.remaining}% left` : ""}`
                  : s.writable
                    ? "Empty: pick a spool below"
                    : "Nothing reported"}
            </span>
            <span className="fil-bar" aria-hidden="true" style={{ height: 4, width: "100%" }}>
              <span className="fil-bar__fill" style={{ display: "block", width: `${slotPct(s)}%` }} />
            </span>
          </button>
        ))}
      </div>

      {error && <p className="fil-note fil-note--bad" role="alert">{error}</p>}

      {!writable.length ? (
        <p className="fil-note fil-note--info">{slots[0]?.read_only_reason ?? "Foreman can't change this printer's spools."}</p>
      ) : (
        <>
          <FilterBar
            label="Spool filters"
            search={{ value: q, onChange: setQ, label: "Search spools", placeholder: "#id, name, colour, vendor, location…" }}
            filters={[
              {
                kind: "chips",
                key: "scope",
                label: "Materials",
                options: [
                  ["fits", "Prints here"],
                  ["all", "All materials"],
                ],
                value: scope,
                onChange: (v) => setScope(v as "fits" | "all"),
              },
              { kind: "toggle", key: "inuse", label: "Hide spools in use", pressed: hideInUse, onChange: setHideInUse },
              {
                kind: "select",
                key: "loc",
                label: "Location",
                value: loc,
                onChange: setLoc,
                options: [["", "All locations"], ...locations.map((l): [string, string] => [l, l]), [NO_LOCATION, "No location"]],
              },
            ]}
            onClear={() => {
              setQ("");
              setScope("fits");
              setHideInUse(false);
              setLoc("");
            }}
            count={
              cands == null
                ? "Checking spools…"
                : `${shownCount} shown${hiddenCols ? ` · ${hiddenCols} material${hiddenCols > 1 ? "s" : ""} this printer can't print hidden` : ""}`
            }
          />

          {cands == null ? null : cols.length === 0 ? (
            <EmptyState>{cands.length ? "No spool matches these filters." : "No other spools in Spoolman."}</EmptyState>
          ) : (
            <div role="radiogroup" aria-label={`Spools for ${slot?.label ?? "this slot"}`} className="pspools__board">
              {cols.map((col) => (
                <section
                  key={col.material}
                  className={`pspools__col${col.cantPrint ? " pspools__col--off" : ""}`}
                  aria-label={`${col.material}, ${col.cands.length} spools`}
                >
                  <header className="pspools__colhead">
                    <span className="pspools__colname">{col.material}</span>
                    <span className="fil-muted">{col.cands.length}</span>
                    {col.cantPrint ? (
                      <span className="fil-tag fil-tag--bad" title={col.note ?? undefined}>✖ Can't print</span>
                    ) : col.note ? (
                      <span className="fil-tag fil-tag--warn" title={col.note}>⚠ Check</span>
                    ) : null}
                  </header>
                  <div className="pspools__colbody">
                    {col.cands.map((c) => {
                      const on = c.spool.id === pick;
                      const t = tagOf(c.warnings);
                      return (
                        <button
                          key={c.spool.id}
                          type="button"
                          role="radio"
                          aria-checked={on}
                          className={`load-cand${on ? " load-cand--on" : ""}`}
                          onClick={() => choose(on ? null : c.spool.id)}
                        >
                          <span className="load-cand__row">
                            <SpoolSwatch spool={c.spool} size={22} />
                            <b className="load-cand__name">
                              #{c.spool.id} {c.spool.name}
                            </b>
                            <span className={`fil-tag fil-tag--${t.tone}`}>{t.text}</span>
                          </span>
                          <span className="load-cand__sub">
                            {materialLabel(c.spool)} · {grams(c.spool.remaining_weight)} · {whereLabel(c.spool, c.loaded)}
                            {c.spool.vendor ? ` · ${c.spool.vendor}` : ""}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </section>
              ))}
            </div>
          )}

          <div className="pspools__bar" aria-live="polite">
            <div className="pspools__barmain">
              {picked && slot ? (
                <>
                  <span className="pspools__barline">
                    <SpoolSwatch spool={picked.spool} size={22} />
                    <b>
                      #{picked.spool.id} {picked.spool.name}
                    </b>
                    <span className="fil-muted">→ {slot.label}</span>
                  </span>
                  {picked.warnings.map((w, i) => (
                    <span key={i} className={`load-cand__why load-cand__why--${w.severity}`}>
                      {w.reason}
                    </span>
                  ))}
                  {blocked && (
                    <div className="load-override">
                      <label className="load-override__check">
                        <input type="checkbox" checked={override} onChange={(e) => setOverride(e.target.checked)} />
                        <span>Load anyway. I know why the guard blocks this.</span>
                      </label>
                      {override && (
                        <label className="fil-field">
                          <span className="fil-field__label">Reason (saved in the audit log)</span>
                          <input
                            className="fil-input"
                            value={reason}
                            onChange={(e) => setReason(e.target.value)}
                            placeholder="e.g. hardened nozzle fitted today"
                          />
                        </label>
                      )}
                    </div>
                  )}
                </>
              ) : done ? (
                <span className="fil-note fil-note--ok" role="status">{done}</span>
              ) : (
                <span className="fil-muted">
                  {slot ? `Pick a spool to load into ${slot.label}.` : "Pick a slot."}
                </span>
              )}
            </div>
            <div className="pspools__baractions">
              {slot?.spool_id != null && !picked && (
                <button type="button" className="fil-btn" onClick={() => void doUnload()} disabled={busy}>
                  Unload {slot.label}
                </button>
              )}
              {picked && (
                <button type="button" className="fil-btn" onClick={() => choose(null)} disabled={busy}>
                  Clear
                </button>
              )}
              <button type="button" className="fil-btn fil-btn--primary" disabled={!canLoad} onClick={() => void doLoad()}>
                {busy ? "Working…" : picked && slot ? `Load #${picked.spool.id} into ${slot.label}` : "Load"}
              </button>
            </div>
          </div>
        </>
      )}
    </div>
  );
}
