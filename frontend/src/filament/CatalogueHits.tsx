/**
 * SpoolmanDB search results ("Start from catalogue"), for the filament form and
 * the new spool flow. Reference: docs/ui-ref/Filament.dc.html lines 268–285.
 */
import { useEffect, useState } from "react";
import { filamentApi, materialFull, type ExternalHit } from "../api/filaments";
import { ColourSwatch } from "./SpoolSwatch";

/** Wait this long after the last keystroke before searching. */
const PAUSE_MS = 150;
const MIN_QUERY = 2;

interface Found {
  query: string;
  source: string;
  total: number;
  items: ExternalHit[];
}

export function hitDetail(h: ExternalHit): string {
  const size = h.weight >= 1000 ? `${h.weight / 1000} kg` : `${h.weight} g`;
  return [materialFull(h.material, h.modifiers), `${h.diameter} mm`, size].join(" · ");
}

export default function CatalogueHits({ query, onPick }: { query: string; onPick: (h: ExternalHit) => void }) {
  const q = query.trim();
  const [found, setFound] = useState<Found | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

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
        {found.total === 0 ? `Nothing in ${found.source} matches “${found.query}”` : `${found.source} · ${found.total} match${found.total === 1 ? "" : "es"}`}
      </span>
      {found.items.length > 0 && (
        <ul className="ns-list cat-list" aria-label={`${found.source} results`}>
          {found.items.map((h) => (
            <li key={h.id}>
              <button type="button" className="ns-opt cat-opt" onClick={() => onPick(h)}>
                <ColourSwatch colours={h.colours.map((c) => `#${c}`)} kind={h.colour_kind} size={24} />
                <span className="ns-opt__name">
                  <b>
                    {h.vendor} {h.name}
                  </b>
                  <span className="fil-sub">{hitDetail(h)}</span>
                </span>
                {h.filament_id != null && <span className="cat-owned">owned</span>}
              </button>
            </li>
          ))}
        </ul>
      )}
      {found.items.length < found.total && (
        <button type="button" className="fil-btn fil-btn--small cat-more" disabled={busy} onClick={() => void more()}>
          {busy ? "Loading…" : "Show more"}
        </button>
      )}
    </div>
  );
}
