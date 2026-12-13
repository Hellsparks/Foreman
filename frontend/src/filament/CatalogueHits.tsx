/**
 * SpoolmanDB search results ("Start from catalogue"), for the filament form and
 * the new spool flow. Reference: docs/ui-ref/Filament.dc.html lines 268–285.
 *
 * One row per filament. A row sold in several ways (NFC, spool size, diameter)
 * opens to pick which one.
 */
import { useEffect, useState } from "react";
import { filamentApi, materialFull, type ExternalGroup, type ExternalHit } from "../api/filaments";
import { ColourSwatch } from "./SpoolSwatch";
import { ExternalLink } from "../ui";

/** Wait this long after the last keystroke before searching. */
const PAUSE_MS = 150;
const MIN_QUERY = 2;

interface Found {
  query: string;
  sources: string[];
  total: number;
  items: ExternalGroup[];
}

const grams = (g: number) => (g >= 1000 ? `${g / 1000} kg` : `${g} g`);
const distinct = (values: string[]) => [...new Set(values)];

const OFD = "Open Filament Database";
/** Short enough for a result row. */
const shortName = (source: string) => (source === OFD ? "OFD" : source);

/** Material, diameters and spool sizes of everything in the row. */
export function groupDetail(g: ExternalGroup): string {
  const [first] = g.variants;
  return [
    materialFull(first.material, first.modifiers),
    distinct(g.variants.map((h) => `${h.diameter} mm`)).join(" / "),
    distinct([...g.variants].sort((a, b) => a.weight - b.weight).map((h) => grams(h.weight))).join(" / "),
  ].join(" · ");
}

/** What a variant can differ in, in the order it is named. */
const FIELDS: ((h: ExternalHit) => string)[] = [
  (h) => h.tag ?? "No tag",
  (h) => `${h.diameter} mm`,
  (h) => grams(h.weight),
  (h) => (h.spool_weight != null ? `empty spool ${h.spool_weight} g` : "empty spool unknown"),
  (h) => (h.spool_type ? `${h.spool_type} spool` : "spool type unknown"),
  (h) => (h.extruder_temp != null ? `nozzle ${h.extruder_temp} °C` : "no nozzle temperature"),
  (h) => (h.bed_temp != null ? `bed ${h.bed_temp} °C` : "no bed temperature"),
  (h) => `${h.density} g/cm³`,
  (h) => shortName(h.source),
];

/** One label per variant (the source too, when a row has both): the net weight, and every field that differs within the row. */
export function variantLabels(variants: ExternalHit[]): string[] {
  const used = FIELDS.filter((f, i) => i === 2 || distinct(variants.map(f)).length > 1);
  return variants.map((h) => used.map((f) => f(h)).join(" · "));
}

export default function CatalogueHits({ query, onPick }: { query: string; onPick: (h: ExternalHit) => void }) {
  const q = query.trim();
  const [found, setFound] = useState<Found | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [open, setOpen] = useState<string | null>(null);

  useEffect(() => {
    setError(null);
    if (q.length < MIN_QUERY) return;
    let stale = false;
    const timer = setTimeout(() => {
      filamentApi
        .external(q)
        .then((r) => !stale && setFound({ query: q, ...r }))
        .catch((e: unknown) => !stale && setError(e instanceof Error ? e.message : String(e)));
    }, PAUSE_MS);
    return () => {
      stale = true;
      clearTimeout(timer);
    };
  }, [q]);

  if (q.length < MIN_QUERY) return null;
  if (error) {
    return (
      <p className="fil-note fil-note--bad" role="alert">
        Catalogue search failed: {error}
      </p>
    );
  }
  if (!found) return <span className="fil-sub">Searching the catalogue…</span>;

  const more = async () => {
    setBusy(true);
    try {
      const r = await filamentApi.external(found.query, found.items.length);
      // A newer search may have replaced the list meanwhile.
      setFound((now) => (now && now.query === found.query ? { ...now, items: [...now.items, ...r.items] } : now));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="cat-hits">
      <span className="fil-eyebrow" aria-live="polite">
        {found.sources.length === 0
          ? "The catalogues are switched off (Settings → Filament)"
          : found.total === 0
            ? `Nothing in ${found.sources.join(" or ")} matches “${found.query}”`
            : `${found.sources.map(shortName).join(" + ")} · ${found.total} match${found.total === 1 ? "" : "es"}`}
      </span>
      {found.items.length > 0 && (
        <ul className="ns-list cat-list" aria-label="Catalogue results">
          {found.items.map((g) => {
            const [first] = g.variants;
            const several = g.variants.length > 1;
            const expanded = several && open === g.id;
            const labels = expanded ? variantLabels(g.variants) : [];
            return (
              <li key={g.id}>
                <button
                  type="button"
                  className="ns-opt cat-opt"
                  aria-expanded={several ? expanded : undefined}
                  onClick={() => (several ? setOpen(expanded ? null : g.id) : onPick(first))}
                >
                  <ColourSwatch colours={first.colours.map((c) => `#${c}`)} kind={first.colour_kind} size={24} />
                  <span className="ns-opt__name">
                    <b>
                      {first.vendor} {g.name}
                    </b>
                    <span className="fil-sub">{groupDetail(g)}</span>
                    <span className="cat-src">{g.sources.map(shortName).join(" + ")}</span>
                  </span>
                  <span className="cat-marks">
                    {g.variants.some((h) => h.filament_id != null) && <span className="cat-owned">owned</span>}
                    {several && (
                      <span className="cat-count">
                        {g.variants.length} variants <span aria-hidden="true">{expanded ? "▴" : "▾"}</span>
                      </span>
                    )}
                  </span>
                </button>
                {expanded && (
                  <ul className="cat-variants" aria-label={`Variants of ${first.vendor} ${g.name}`}>
                    {g.variants.map((h, i) => (
                      <li key={h.id}>
                        <button type="button" className="ns-opt cat-variant" onClick={() => onPick(h)}>
                          <span className="ns-opt__name">{labels[i]}</span>
                          {h.filament_id != null && <span className="cat-owned">owned</span>}
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {found.items.length < found.total && (
        <button type="button" className="fil-btn fil-btn--small cat-more" disabled={busy} onClick={() => void more()}>
          {busy ? "Loading…" : "Show more"}
        </button>
      )}
      {found.sources.includes(OFD) && (
        // The credit the database asks for.
        <span className="fil-sub">
          Includes filament data from <ExternalLink href="https://openfilamentdatabase.org">{OFD}</ExternalLink>
        </span>
      )}
    </div>
  );
}
