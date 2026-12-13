/**
 * New spool flow (task 4.2). Reference: docs/ui-ref/Filament.dc.html lines 443–554.
 *
 * One search box: your own filaments first, then the public catalogues ("start from
 * catalogue"); create one inline when neither has it. Then the spool fields and
 * how many.
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { amsApi, confirmWriteOf, type AmsQuestion } from "../api/ams";
import { bambuSpool, sameFilament } from "./amsSpool";
import ConfirmWrite from "./ConfirmWrite";
import {
  draftFromHit,
  draftToForm,
  emptyDraft,
  filamentApi,
  materialFull,
  parseNumber,
  type CreatedSpools,
  type ExternalHit,
  type FilamentDraft,
  type FilamentRow,
  type MaterialCatalogue,
  type VendorRow,
} from "../api/filaments";
import { draftReady, FilamentSections } from "./FilamentForm";
import { ColourSwatch } from "./SpoolSwatch";
import CatalogueHits from "./CatalogueHits";

const MAX_QTY = 50;

function label(f: FilamentRow): string {
  return [f.vendor, f.name].filter(Boolean).join(" ");
}

export default function NewSpoolPanel({
  catalogue,
  vendors,
  filaments,
  locations,
  preset,
  presetQty,
  ams,
  onClose,
  onCreated,
  onLoad,
}: {
  catalogue: MaterialCatalogue | null;
  vendors: VendorRow[];
  filaments: FilamentRow[];
  locations: string[];
  /** Start with this filament picked ("Save + add spool of it"). */
  preset?: FilamentRow | null;
  /** Start with this many spools (shopping list "Bought → add N"). */
  presetQty?: number;
  /** The Bambu spool in this AMS slot: prefill from it, then put the new spool there. */
  ams?: { printer: number; slot: number } | null;
  onClose: () => void;
  onCreated: (c: CreatedSpools) => void;
  /** "Load onto a printer…" after creating. */
  onLoad: (spoolId: number) => void;
}) {
  const [fq, setFq] = useState(preset ? label(preset) : "");
  const [comboOpen, setComboOpen] = useState(!preset);
  const [picked, setPicked] = useState<FilamentRow | null>(preset ?? null);
  const [creating, setCreating] = useState(false);
  const [from, setFrom] = useState<string | null>(null); // catalogue entry the new filament came from
  const [draft, setDraft] = useState<FilamentDraft>(() => emptyDraft(catalogue?.materials[0]));
  const [weight, setWeight] = useState(String(preset?.weight ?? 1000));
  const [empty, setEmpty] = useState<string | null>(null); // null = follow the default
  const [price, setPrice] = useState<string | null>(null);
  const [location, setLocation] = useState("");
  const [lot, setLot] = useState("");
  const [qty, setQty] = useState(Math.min(MAX_QTY, Math.max(1, presetQty ?? 1)));
  const [busy, setBusy] = useState(false);
  const [ask, setAsk] = useState<{ id: number; question: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<CreatedSpools | null>(null);

  // What the AMS read off the spool's tag fills the form (once, when both are here).
  const [seen, setSeen] = useState<AmsQuestion | null>(null);
  const filled = useRef(false);
  useEffect(() => {
    if (!ams) return;
    amsApi
      .question(ams.printer, ams.slot)
      .then(setSeen)
      .catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)));
  }, [ams?.printer, ams?.slot]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!seen || !catalogue || filled.current) return;
    filled.current = true;
    const spool = bambuSpool(seen, catalogue);
    const known = filaments.find((f) => sameFilament(f, spool.draft));
    if (known) pick(known);
    else {
      setCreating(true);
      setPicked(null);
      setComboOpen(false);
      setFq(spool.draft.name);
      setDraft(spool.draft);
    }
    setWeight(String(spool.weight));
    // pick() only sets state; the form is filled once.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [seen, catalogue]);

  const hits = useMemo(() => {
    const words = fq.toLowerCase().split(/\s+/).filter(Boolean);
    return filaments
        .filter((f) => {
          const hay = [f.vendor, f.name, f.material, ...f.modifiers, ...f.colours].filter(Boolean).join(" ").toLowerCase();
          return words.every((w) => hay.includes(w.replace(/^#/, "")));
        })
        .slice(0, 6);
  }, [filaments, fq]);
  const exact = filaments.some(
    (f) => f.name.toLowerCase() === fq.trim().toLowerCase() || label(f).toLowerCase() === fq.trim().toLowerCase(),
  );
  const canCreate = fq.trim() !== "" && !exact && !creating;

  // Defaults the spool fields follow until the user changes them.
  const draftVendor = vendors.find((v) => v.name.toLowerCase() === draft.vendor.trim().toLowerCase());
  const defEmpty = creating ? draftVendor?.empty_spool_weight ?? null : picked?.spool_weight ?? null;
  const defEmptyFrom = creating ? draftVendor?.name : picked?.vendor;
  const defPrice = creating ? parseNumber(draft.price) : picked?.price ?? null;
  const emptyVal = empty ?? (defEmpty != null ? String(defEmpty) : "");
  const priceVal = price ?? (defPrice != null ? String(defPrice) : "");

  const pick = (f: FilamentRow) => {
    setPicked(f);
    setCreating(false);
    setFq(label(f));
    setComboOpen(false);
    setEmpty(null);
    setPrice(null);
    if (f.weight != null) setWeight(String(f.weight));
  };
  // A catalogue entry: the filament you already have, else a new one filled from it.
  const pickHit = (h: ExternalHit) => {
    const owned = filaments.find((f) => f.id === h.filament_id);
    if (owned) {
      pick(owned);
      return;
    }
    const next = draftFromHit(h, catalogue);
    setCreating(true);
    setPicked(null);
    setComboOpen(false);
    setFq(h.name);
    setDraft(next);
    setFrom(h.id);
    setWeight(String(h.weight));
    setEmpty(h.spool_weight != null ? String(h.spool_weight) : null);
    setPrice(null);
  };
  const startCreate = () => {
    setFrom(null);
    setCreating(true);
    setPicked(null);
    setComboOpen(false);
    setDraft({ ...emptyDraft(catalogue?.materials[0]), name: fq.trim() });
    setEmpty(null);
    setPrice(null);
  };

  const weightNum = parseNumber(weight);
  const filamentOk = creating ? draftReady(draft) : picked != null;
  const ready = filamentOk && weightNum != null && weightNum > 0 && qty >= 1 && qty <= MAX_QTY;

  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const res = await filamentApi.createSpools({
        filament_id: creating ? null : picked?.id ?? null,
        new_filament: creating ? draftToForm(draft, vendors) : null,
        initial_weight: weightNum,
        spool_weight: parseNumber(emptyVal),
        location: location.trim() || null,
        lot_nr: lot.trim() || null,
        price: parseNumber(priceVal),
        comment: null,
        quantity: qty,
      });
      setDone(res);
      onCreated(res);
      if (ams && res.spools[0]) await assignToSlot(res.spools[0].id);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  // Opened from an AMS question: the new spool goes into that slot. A colour that
  // differs from the printer's is asked about before it is written there.
  const assignToSlot = async (id: number, confirmed = false) => {
    if (!ams) return;
    setAsk(null);
    try {
      await amsApi.assign(ams.printer, ams.slot, id, confirmed);
    } catch (e) {
      const question = confirmWriteOf(e);
      if (question) setAsk({ id, question });
      else setError(e instanceof Error ? e.message : String(e));
    }
  };

  const reset = () => {
    setAsk(null);
    setDone(null);
    setQty(1);
    setLot("");
  };

  const head = (
    <div className="spool-insp__head">
      <div style={{ flex: 1, minWidth: 0 }}>
        <div className="fil-eyebrow">New spool</div>
        <h2 className="spool-insp__name">
          {done ? label(done.filament) : creating ? draft.name.trim() || "New filament" : picked ? label(picked) : "Add a spool"}
        </h2>
      </div>
      <button type="button" className="fil-close" aria-label="Close" onClick={onClose}>
        ✕
      </button>
    </div>
  );

  if (done) {
    const ids = done.spools.map((s) => `#${s.id}`).join(", ");
    return (
      <div className="spool-insp">
        {head}
        <p className="fil-note fil-note--ok" role="status">
          ✓ Added {done.spools.length} spool{done.spools.length === 1 ? "" : "s"} ({ids}) of {label(done.filament)}
          {done.filament_created ? " — new filament saved" : ""}.
        </p>
        {ask && (
          <ConfirmWrite
            question={ask.question}
            busy={busy}
            onConfirm={() => void assignToSlot(ask.id, true)}
            onCancel={() => setAsk(null)}
          />
        )}
        {error && (
          <p className="fil-note fil-note--bad" role="alert">
            {error}
          </p>
        )}
        <p className="fil-muted">What next?</p>
        <div className="spool-insp__actions">
          {done.spools[0] && (
            <button type="button" className="fil-btn fil-btn--primary" onClick={() => onLoad(done.spools[0].id)}>
              Load onto a printer…
            </button>
          )}
          <button type="button" className="fil-btn" onClick={reset}>
            Add more of it
          </button>
          <button type="button" className="fil-btn" style={{ gridColumn: "1 / -1" }} onClick={onClose}>
            Done
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="spool-insp">
      {head}
      <div className="ns-combo">
        <label className="fil-field">
          <span className="fil-field__label">Filament</span>
          <input
            className="fil-input"
            role="combobox"
            aria-expanded={comboOpen}
            aria-controls="ns-filament-list"
            value={fq}
            onChange={(e) => {
              setFq(e.target.value);
              setComboOpen(true);
              if (picked) setPicked(null);
            }}
            onFocus={() => setComboOpen(true)}
            placeholder="Search your filaments: vendor, name, material…"
          />
        </label>
        {comboOpen && (
          <div role="listbox" id="ns-filament-list" aria-label="Filaments" className="ns-list">
            {hits.map((f) => (
              <button key={f.id} type="button" role="option" aria-selected={picked?.id === f.id} className="ns-opt" onClick={() => pick(f)}>
                <ColourSwatch colours={f.colours} kind={f.colour_kind} size={20} />
                <span className="ns-opt__name">
                  {label(f)}
                  <span className="fil-sub"> · {materialFull(f.material ?? "", f.modifiers)}</span>
                </span>
                <span className="fil-sub">
                  {f.spool_count} spool{f.spool_count === 1 ? "" : "s"}
                </span>
              </button>
            ))}
            {hits.length === 0 && <span className="fil-sub ns-empty">No filament matches “{fq.trim()}”.</span>}
            {canCreate && (
              <button type="button" role="option" aria-selected={false} className="ns-opt ns-opt--create" onClick={startCreate}>
                + Create “{fq.trim()}”
              </button>
            )}
          </div>
        )}
        {/* Not yet one of yours: the same words search the catalogues. */}
        {comboOpen && <CatalogueHits query={fq} onPick={pickHit} />}
        {comboOpen && fq.trim() === "" && <span className="fil-sub">Type a vendor or material to search the public catalogues too.</span>}
      </div>

      {creating && (
        <div className="ns-new">
          <div className="fil-eyebrow">New filament · saved with the spool</div>
          <FilamentSections
            key={from ?? "manual"}
            folded={from != null}
            draft={draft}
            setDraft={setDraft}
            catalogue={catalogue}
            vendors={vendors}
            filaments={filaments}
            onOpenDuplicate={pick}
          />
        </div>
      )}

      {(picked || creating) && (
        <section aria-label="Spool" className="spool-insp__box ns-spool">
          <div className="ff-row">
            <label className="fil-field">
              <span className="fil-field__label">Net weight g</span>
              <input className="fil-input" type="number" min="1" value={weight} onChange={(e) => setWeight(e.target.value)} />
            </label>
            <label className="fil-field">
              <span className="fil-field__label">Empty spool g</span>
              <input className="fil-input" type="number" min="0" value={emptyVal} onChange={(e) => setEmpty(e.target.value)} placeholder="unknown" />
            </label>
          </div>
          <span className="fil-sub">
            {empty == null && defEmpty != null && defEmptyFrom
              ? `Empty spool weight comes from ${defEmptyFrom} (${defEmpty} g). Change it if this spool differs.`
              : "The scale uses the empty spool weight to work out how much filament is left."}
          </span>
          <div className="ff-row">
            <label className="fil-field">
              <span className="fil-field__label">Price per spool</span>
              <input className="fil-input" inputMode="decimal" value={priceVal} onChange={(e) => setPrice(e.target.value)} />
            </label>
            <label className="fil-field">
              <span className="fil-field__label">Location</span>
              <input className="fil-input" list="ns-locations" value={location} onChange={(e) => setLocation(e.target.value)} placeholder="Shelf A1" />
              <datalist id="ns-locations">
                {locations.map((l) => (
                  <option key={l} value={l} />
                ))}
              </datalist>
            </label>
          </div>
          <label className="fil-field">
            <span className="fil-field__label">Lot number</span>
            <input className="fil-input" value={lot} onChange={(e) => setLot(e.target.value)} placeholder="optional" />
          </label>
          <div className="ns-qty">
            <span className="fil-field__label">How many spools</span>
            <div className="ns-qty__ctl">
              <button type="button" className="fil-btn fil-btn--small" aria-label="Fewer" disabled={qty <= 1} onClick={() => setQty(qty - 1)}>
                −
              </button>
              <output aria-live="polite" className="ns-qty__n">
                {qty}
              </output>
              <button type="button" className="fil-btn fil-btn--small" aria-label="More" disabled={qty >= MAX_QTY} onClick={() => setQty(qty + 1)}>
                +
              </button>
            </div>
          </div>
        </section>
      )}

      {error && (
        <p className="fil-note fil-note--bad" role="alert">
          {error}
        </p>
      )}
      <div style={{ flex: 1 }} />
      <div className="load-panel__foot ff-foot">
        <button type="button" className="fil-btn fil-btn--primary" disabled={!ready || busy} onClick={() => void save()}>
          {busy ? "Saving…" : `Add ${qty} spool${qty === 1 ? "" : "s"}`}
        </button>
        <button type="button" className="fil-btn" onClick={onClose}>
          Cancel
        </button>
      </div>
    </div>
  );
}
