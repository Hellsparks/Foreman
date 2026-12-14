/**
 * One spool: what is left, its weight, where it is and its notes. Fields are
 * edited where they are shown; the colour belongs to the filament and is only
 * read here.
 */
import { useState, type ReactNode } from "react";
import { colourKind, grams, leftFraction, leftLabel, LOW_GRAMS, materialLabel, type SpoolRow } from "../api/spools";
import { Menu } from "../ui/Popover";
import SpoolSwatch from "./SpoolSwatch";

export interface SpoolChange {
  location?: string;
  lot_nr?: string;
  comment?: string;
  price?: number;
}

interface Props {
  row: SpoolRow;
  /** Every location in use, to move the spool to. */
  locations: string[];
  onClose: () => void;
  onLoad: () => void;
  onEditFilament: () => void;
  onChange: (change: SpoolChange) => Promise<void>;
  /** The owner weighed it: grams of filament now on the spool. */
  onReweigh: (grams: number) => Promise<void>;
  onClone: (n: number) => Promise<void>;
  onArchive: (archived: boolean) => Promise<void>;
}

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** A value that turns into an input when tapped; Enter or Save keeps it. */
function EditFact({
  label,
  value,
  shown,
  inputMode,
  onSave,
}: {
  label: string;
  value: string;
  shown?: string;
  inputMode?: "decimal";
  onSave: (v: string) => Promise<void>;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const save = async () => {
    if (draft == null) return;
    if (draft !== value) await onSave(draft);
    setDraft(null);
  };
  return (
    <div className="si__fact">
      <dt>{label}</dt>
      <dd>
        {draft == null ? (
          <button type="button" className="si__tap" aria-label={`Edit ${label.toLowerCase()}`} onClick={() => setDraft(value)}>
            <span>{shown ?? (value || "—")}</span>
            <span aria-hidden="true">✎</span>
          </button>
        ) : (
          <form
            className="si__edit"
            onSubmit={(e) => {
              e.preventDefault();
              void save().catch(() => {});
            }}
          >
            <input
              autoFocus
              className="fil-input"
              aria-label={label}
              inputMode={inputMode}
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={(e) => {
                if (e.key !== "Escape") return;
                e.stopPropagation();
                setDraft(null);
              }}
            />
            <button type="submit" className="fil-btn fil-btn--small">
              Save
            </button>
            <button type="button" className="fil-btn fil-btn--small" aria-label="Cancel" onClick={() => setDraft(null)}>
              ✕
            </button>
          </form>
        )}
      </dd>
    </div>
  );
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="si__fact">
      <dt>{label}</dt>
      <dd>{children}</dd>
    </div>
  );
}

export default function SpoolInspector({ row, locations, onClose, onLoad, onEditFilament, onChange, onReweigh, onClone, onArchive }: Props) {
  const s = row.spool;
  const [error, setError] = useState<string | null>(null);
  const [confirmArchive, setConfirmArchive] = useState(false);
  const [cloneN, setCloneN] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [weighed, setWeighed] = useState("");
  const [newPlace, setNewPlace] = useState<string | null>(null);

  const weighedGrams = weighed.trim() === "" ? NaN : Number(weighed);
  const weighedOk = Number.isFinite(weighedGrams) && weighedGrams >= 0;

  /** Runs an action, showing what went wrong; the error is passed on. */
  const run = async (action: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(message(e));
      throw e;
    } finally {
      setBusy(false);
    }
  };
  const attempt = (action: () => Promise<void>) => void run(action).catch(() => {});

  const reweigh = () => {
    if (!weighedOk) return;
    attempt(async () => {
      await onReweigh(weighedGrams);
      setWeighed("");
    });
  };
  const moveTo = (location: string) =>
    run(async () => {
      await onChange({ location });
      setNewPlace(null);
    });
  const savePrice = (v: string) =>
    run(async () => {
      const price = Number(v.replace(",", "."));
      if (v.trim() === "") return;
      if (!Number.isFinite(price) || price < 0) throw new Error("Price must be a number, 0 or more.");
      await onChange({ price });
    });

  const isLow = s.remaining_weight != null && s.remaining_weight < LOW_GRAMS;
  const colours = s.multi_color_hexes.length > 1 ? s.multi_color_hexes.map((h) => `#${h}`).join(" ") : s.color_hex ? `#${s.color_hex}` : "no colour";
  const onPrinter = row.loaded.map((l) => `${l.printer_name} ${l.label}`).join(", ");
  const places = [...new Set([...locations, ...(s.location ? [s.location] : [])])].sort((a, b) => a.localeCompare(b));
  const tick = (on: boolean) => (on ? " ✓" : "");

  return (
    <div className="spool-insp si">
      <div className="spool-insp__head si__head">
        <SpoolSwatch spool={s} size={44} />
        <div className="si__title">
          <h2 className="spool-insp__name">{s.name}</h2>
          <div className="fil-sub">
            #{s.id} · {s.vendor ?? "No vendor"} · {materialLabel(s)}
          </div>
        </div>
        <Menu
          label="Spool actions"
          items={[
            { label: "Edit filament", onSelect: onEditFilament },
            { label: "Clone…", onSelect: () => setCloneN(1) },
            s.archived ? { label: "Unarchive", onSelect: () => attempt(() => onArchive(false)) } : { label: "Archive…", onSelect: () => setConfirmArchive(true) },
          ]}
          trigger={(t) => (
            <button {...t} type="button" className="fil-close" aria-label="More spool actions">
              ⋯
            </button>
          )}
        />
        <button type="button" className="fil-close" aria-label="Close inspector" onClick={onClose}>
          ✕
        </button>
      </div>

      <div>
        <div className="fil-bar fil-bar--big" aria-hidden="true">
          <div className={`fil-bar__fill${isLow ? " fil-bar__fill--low" : ""}`} style={{ width: `${Math.round(leftFraction(s) * 100)}%` }} />
        </div>
        <div className="spool-insp__split">
          <span className={isLow ? "fil-left--low" : undefined}>{leftLabel(s)} left</span>
          <span className="fil-sub">used {grams(s.used_weight)}</span>
          <span className="fil-sub">of {grams(s.initial_weight)}</span>
        </div>
      </div>

      <button type="button" className="fil-btn fil-btn--primary" onClick={onLoad}>
        Load onto…
      </button>

      {confirmArchive && !s.archived && (
        <div className="spool-insp__clone" role="group" aria-label="Archive spool">
          <span className="fil-sub">
            Archive #{s.id}?{onPrinter ? ` It stays loaded on ${onPrinter} until you unload it.` : ""}
          </span>
          <button
            type="button"
            className="fil-btn fil-btn--small"
            disabled={busy}
            onClick={() =>
              attempt(async () => {
                await onArchive(true);
                setConfirmArchive(false);
              })
            }
          >
            Archive
          </button>
          <button type="button" className="fil-btn fil-btn--small" onClick={() => setConfirmArchive(false)}>
            Cancel
          </button>
        </div>
      )}
      {cloneN != null && (
        <div className="spool-insp__clone" role="group" aria-label="Clone spool">
          <span className="fil-sub">Full copies:</span>
          <div className="ns-qty__ctl">
            <button type="button" className="fil-btn fil-btn--small" aria-label="Fewer" disabled={cloneN <= 1} onClick={() => setCloneN(cloneN - 1)}>
              −
            </button>
            <output className="ns-qty__n">{cloneN}</output>
            <button type="button" className="fil-btn fil-btn--small" aria-label="More" disabled={cloneN >= 50} onClick={() => setCloneN(cloneN + 1)}>
              +
            </button>
          </div>
          <button
            type="button"
            className="fil-btn fil-btn--small"
            disabled={busy}
            onClick={() =>
              attempt(async () => {
                await onClone(cloneN);
                setCloneN(null);
              })
            }
          >
            Clone {cloneN}×
          </button>
          <button type="button" className="fil-btn fil-btn--small" onClick={() => setCloneN(null)}>
            Cancel
          </button>
        </div>
      )}
      {error && <p className="fil-note fil-note--bad" role="alert">{error}</p>}

      <section aria-label="Weight" className="spool-insp__box">
        <h3>Weight</h3>
        <div className="si__weigh">
          <input
            className="fil-input"
            type="number"
            inputMode="decimal"
            min={0}
            step="any"
            aria-label="Filament left, in grams"
            placeholder="g left"
            value={weighed}
            onChange={(e) => setWeighed(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && reweigh()}
          />
          <button type="button" className="fil-btn" disabled={busy || !weighedOk} onClick={reweigh}>
            Save
          </button>
          {/* No scale is supported yet; "Use scale" replaces this hint with devices. */}
          <span className="fil-sub">no scale</span>
        </div>
      </section>

      <dl className="si__facts">
        <Fact label="Location">
          {newPlace == null ? (
            <Menu
              label="Move spool to"
              items={[
                ...places.map((p) => ({ key: p, label: `${p}${tick(p === s.location)}`, onSelect: () => void moveTo(p).catch(() => {}) })),
                { key: "-none", label: `No location${tick(!s.location)}`, onSelect: () => void moveTo("").catch(() => {}) },
                { key: "-new", label: "New location…", onSelect: () => setNewPlace("") },
              ]}
              trigger={(t) => (
                <button {...t} type="button" className="si__tap" aria-label="Change location">
                  <span>
                    {onPrinter ? `On ${onPrinter}` : s.location || "—"}
                    {onPrinter && s.location ? <small className="fil-sub"> · {s.location}</small> : null}
                  </span>
                  <span aria-hidden="true">▾</span>
                </button>
              )}
            />
          ) : (
            <form
              className="si__edit"
              onSubmit={(e) => {
                e.preventDefault();
                if (newPlace.trim()) void moveTo(newPlace.trim()).catch(() => {});
              }}
            >
              <input autoFocus className="fil-input" aria-label="New location" placeholder="Shelf A1" value={newPlace} onChange={(e) => setNewPlace(e.target.value)} />
              <button type="submit" className="fil-btn fil-btn--small" disabled={busy || !newPlace.trim()}>
                Move
              </button>
              <button type="button" className="fil-btn fil-btn--small" aria-label="Cancel" onClick={() => setNewPlace(null)}>
                ✕
              </button>
            </form>
          )}
        </Fact>
        <EditFact label="Comment" value={s.comment ?? ""} onSave={(comment) => run(() => onChange({ comment }))} />
        <EditFact label="Lot" value={s.lot_nr ?? ""} onSave={(lot_nr) => run(() => onChange({ lot_nr }))} />
        <EditFact label="Price" value={s.price != null ? String(s.price) : ""} shown={s.price != null ? s.price.toFixed(2) : "—"} inputMode="decimal" onSave={savePrice} />
        <Fact label="Colour">
          <SpoolSwatch spool={s} size={16} /> {colourKind(s)} · {colours}
        </Fact>
        <Fact label="Diameter">{s.diameter} mm</Fact>
        <Fact label="Nozzle / bed">
          {s.extruder_temp ?? "—"} / {s.bed_temp ?? "—"} °C
        </Fact>
        <Fact label="Last used">{s.last_used ? new Date(s.last_used).toLocaleString() : "Never"}</Fact>
        {row.loaded[0]?.usage_label && <Fact label="Use">{row.loaded[0].usage_label}</Fact>}
        <Fact label="Abrasive">{s.abrasive ? "Yes" : "No"}</Fact>
      </dl>
    </div>
  );
}
