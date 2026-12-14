/**
 * Locations tab: one card per storage location and per printer, with the spools
 * in it as colour swatches. Rename, move and delete are in each card's "⋯".
 */
import { useState, type FormEvent, type ReactNode } from "react";
import { inventoryApi, kg, type Locations } from "../api/inventory";
import { spools, type LoadedSlot, type SpoolRow } from "../api/spools";
import { EmptyState, FilterBar } from "../ui";
import { Menu } from "../ui/Popover";
import SpoolSwatch from "./SpoolSwatch";

/** Spools-tab location filter value for "no location". */
export const NO_LOCATION = "\u0000none";

/** Swatches on a card before "+N". */
const SHOWN = 8;

interface Props {
  data: Locations | null;
  /** Unarchived and archived rows; archived ones are not shown. */
  rows: SpoolRow[];
  /** Every printer slot, loaded or not. */
  slots: LoadedSlot[];
  /** The "Add location" form is open. */
  adding: boolean;
  onAddDone: () => void;
  onOpenSpool: (id: number) => void;
  /** Show the Spools tab filtered to this location (or NO_LOCATION). */
  onShow: (loc: string) => void;
  onChanged: (msg: string) => void;
}

const plural = (n: number) => `${n} spool${n === 1 ? "" : "s"}`;
const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** One line with a field or a choice and its two buttons. */
function CardForm({ submit, disabled, onSubmit, onCancel, children }: { submit: string; disabled: boolean; onSubmit: () => void; onCancel: () => void; children: ReactNode }) {
  return (
    <form
      className="loc-form"
      onSubmit={(e: FormEvent) => {
        e.preventDefault();
        if (!disabled) onSubmit();
      }}
    >
      {children}
      <button type="submit" className="fil-btn fil-btn--small" disabled={disabled}>
        {submit}
      </button>
      <button type="button" className="fil-btn fil-btn--small" onClick={onCancel}>
        Cancel
      </button>
    </form>
  );
}

export default function LocationsTab({ data, rows, slots, adding, onAddDone, onOpenSpool, onShow, onChanged }: Props) {
  const [q, setQ] = useState("");
  const [edit, setEdit] = useState<{ card: string; kind: "rename" | "move"; to: string } | null>(null);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!data) return <p className="fil-placeholder">Loading locations…</p>;

  const run = async (action: () => Promise<string>) => {
    setBusy(true);
    setError(null);
    try {
      const done = await action();
      setEdit(null);
      onChanged(done);
    } catch (e) {
      setError(message(e));
    } finally {
      setBusy(false);
    }
  };

  const here = rows.filter((r) => !r.spool.archived);
  const inPlace = (loc: string) => here.filter((r) => (loc === NO_LOCATION ? !r.spool.location?.trim() : r.spool.location === loc));
  const names = data.locations.map((l) => l.name);

  const move = (from: string, to: string) =>
    run(async () => {
      const moving = inPlace(from);
      const location = to === NO_LOCATION ? "" : to;
      for (const r of moving) {
        await spools.edit(r.spool.id, { location, lot_nr: null, comment: null, price: null, archived: null });
      }
      return `Moved ${plural(moving.length)} to ${location || "no location"}`;
    });
  const add = () =>
    run(async () => {
      const made = await inventoryApi.addLocation(name);
      setName("");
      onAddDone();
      return `Added ${made.name}`;
    });
  const rename = (from: string, to: string) =>
    run(async () => {
      const r = await inventoryApi.renameLocation(from, to);
      return `Renamed ${from} → ${r.name} · ${plural(r.spools_moved)} moved`;
    });
  const remove = (loc: string) =>
    run(async () => {
      await inventoryApi.deleteLocation(loc);
      return `Deleted ${loc}`;
    });

  const needle = q.trim().toLowerCase();
  const matches = (title: string, list: SpoolRow[]) =>
    !needle || [title, ...list.flatMap((r) => [`#${r.spool.id}`, r.spool.name, r.spool.material, r.spool.vendor])].join(" ").toLowerCase().includes(needle);

  const places = [
    ...data.locations.map((l) => ({ key: l.name, title: l.name, grams: l.grams, list: inPlace(l.name) })),
    ...(data.unplaced > 0
      ? [{ key: NO_LOCATION, title: "No location", grams: inPlace(NO_LOCATION).reduce((a, r) => a + (r.spool.remaining_weight ?? 0), 0), list: inPlace(NO_LOCATION) }]
      : []),
  ].filter((p) => matches(p.title, p.list));

  const byPrinter = new Map<number, LoadedSlot[]>();
  for (const s of slots) byPrinter.set(s.printer_id, [...(byPrinter.get(s.printer_id) ?? []), s]);
  const printers = [...byPrinter.values()].filter((list) =>
    matches(
      list[0].printer_name,
      here.filter((r) => list.some((s) => s.spool_id === r.spool.id)),
    ),
  );

  return (
    <>
      <FilterBar
        label="Location filters"
        search={{ value: q, onChange: setQ, label: "Search locations", placeholder: "Location or spool…" }}
        filters={[]}
        count={`${data.locations.length} location${data.locations.length === 1 ? "" : "s"}`}
      />
      {error && (
        <p className="fil-note fil-note--bad" role="alert">
          {error}
        </p>
      )}
      <div className="loc-grid">
        {adding && (
          <section className="loc-card" aria-label="New location">
            <CardForm submit="Add" disabled={busy || !name.trim()} onSubmit={() => void add()} onCancel={onAddDone}>
              <input autoFocus className="fil-input" aria-label="Location name" placeholder="Shelf A1" maxLength={64} value={name} onChange={(e) => setName(e.target.value)} />
            </CardForm>
          </section>
        )}

        {places.map((p) => {
          const real = p.key !== NO_LOCATION;
          const merging = edit?.kind === "rename" && edit.to.trim() !== p.key && names.includes(edit.to.trim());
          const targets = [...names.filter((n) => n !== p.key), ...(real ? [NO_LOCATION] : [])];
          return (
            <section key={p.key} className="loc-card" aria-label={p.title}>
              <div className="loc-card__head">
                <button type="button" className="loc-card__name" disabled={!p.list.length} onClick={() => onShow(p.key)}>
                  {p.title}
                </button>
                <span className="loc-card__sum">
                  {plural(p.list.length)}
                  {p.list.length ? ` · ${kg(p.grams)}` : ""}
                </span>
                <Menu
                  label={`${p.title} actions`}
                  items={[
                    ...(real ? [{ label: "Rename", onSelect: () => setEdit({ card: p.key, kind: "rename", to: p.key }) }] : []),
                    { label: "Move all spools…", disabled: !p.list.length || !targets.length, onSelect: () => setEdit({ card: p.key, kind: "move", to: targets[0] }) },
                    ...(real ? [{ label: p.list.length ? "Delete (move the spools first)" : "Delete", danger: true, disabled: p.list.length > 0, onSelect: () => void remove(p.key) }] : []),
                  ]}
                  trigger={(t) => (
                    <button {...t} type="button" className="fil-close" aria-label={`Actions for ${p.title}`}>
                      ⋯
                    </button>
                  )}
                />
              </div>
              {edit?.card === p.key && edit.kind === "rename" && (
                <>
                  <CardForm
                    submit={merging ? "Merge" : "Save"}
                    disabled={busy || !edit.to.trim() || edit.to.trim() === p.key}
                    onSubmit={() => void rename(p.key, edit.to)}
                    onCancel={() => setEdit(null)}
                  >
                    <input autoFocus className="fil-input" aria-label={`New name for ${p.title}`} maxLength={64} value={edit.to} onChange={(e) => setEdit({ ...edit, to: e.target.value })} />
                  </CardForm>
                  {merging && <span className="fil-sub">{edit.to.trim()} already exists: the spools end up together.</span>}
                </>
              )}
              {edit?.card === p.key && edit.kind === "move" && (
                <CardForm submit="Move" disabled={busy} onSubmit={() => void move(p.key, edit.to)} onCancel={() => setEdit(null)}>
                  <select className="fil-input" aria-label={`Move spools from ${p.title} to`} value={edit.to} onChange={(e) => setEdit({ ...edit, to: e.target.value })}>
                    {targets.map((n) => (
                      <option key={n} value={n}>
                        {n === NO_LOCATION ? "No location" : n}
                      </option>
                    ))}
                  </select>
                </CardForm>
              )}
              {p.list.length > 0 && (
                <div className="loc-card__spools">
                  {p.list.slice(0, SHOWN).map((r) => (
                    <button key={r.spool.id} type="button" className="loc-sw" aria-label={`Spool #${r.spool.id} ${r.spool.name}`} title={`#${r.spool.id} ${r.spool.name}`} onClick={() => onOpenSpool(r.spool.id)}>
                      <SpoolSwatch spool={r.spool} size={32} />
                    </button>
                  ))}
                  {p.list.length > SHOWN && (
                    <button type="button" className="loc-sw loc-sw--more" aria-label={`All ${p.list.length} spools in ${p.title}`} onClick={() => onShow(p.key)}>
                      +{p.list.length - SHOWN}
                    </button>
                  )}
                </div>
              )}
            </section>
          );
        })}

        {printers.map((list) => (
          <section key={`printer-${list[0].printer_id}`} className="loc-card" aria-label={list[0].printer_name}>
            <div className="loc-card__head">
              <span className="loc-card__name">{list[0].printer_name}</span>
              <span className="loc-card__sum">
                Printer · {list.filter((s) => s.spool_id != null).length}/{list.length} loaded
              </span>
            </div>
            <ul className="loc-slots">
              {list.map((s) => (
                <li key={s.tool}>
                  <button type="button" className="loc-slot" disabled={s.spool_id == null} onClick={() => s.spool_id != null && onOpenSpool(s.spool_id)}>
                    {s.spool ? <SpoolSwatch spool={s.spool} size={24} /> : <span className="loc-slot__empty" aria-hidden="true" />}
                    <span className="loc-slot__label">{s.label}</span>
                    <span className="loc-slot__name">{s.spool ? `#${s.spool.id} ${s.spool.name}` : "Empty"}</span>
                  </button>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
      {!adding && places.length === 0 && printers.length === 0 && (
        <EmptyState>{needle ? "Nothing matches." : "No locations yet. Add one, or set one on a spool."}</EmptyState>
      )}
    </>
  );
}
