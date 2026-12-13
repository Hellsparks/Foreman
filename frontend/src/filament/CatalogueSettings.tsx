/**
 * Settings → Filament → "Filament catalogues": which public databases "Start from
 * catalogue" searches. Spoolman's own API always serves SpoolmanDB.
 */
import { useEffect, useState } from "react";
import { filamentApi, type CatalogueSources } from "../api/filaments";
import Checkbox from "../ui/Checkbox";
import { ExternalLink } from "../ui";

const SOURCES: { key: keyof CatalogueSources; name: string; url: string; credit: string }[] = [
  { key: "spoolmandb", name: "SpoolmanDB", url: "https://github.com/Donkie/SpoolmanDB", credit: "Spoolman's filament list (MIT)." },
  {
    key: "ofd",
    name: "Open Filament Database",
    url: "https://openfilamentdatabase.org",
    credit: "Community database kept by SimplyPrint (MIT).",
  },
];

export default function CatalogueSettings() {
  const [sources, setSources] = useState<CatalogueSources | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    filamentApi
      .sources()
      .then(setSources)
      .catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)));
  }, []);

  const set = async (next: CatalogueSources) => {
    setBusy(true);
    setError("");
    try {
      setSources(await filamentApi.setSources(next));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section aria-labelledby="catalogues-heading" style={{ marginTop: "var(--fw-space-5)" }}>
      <h3 id="catalogues-heading" style={{ margin: "0 0 var(--fw-space-2)", fontSize: 15 }}>Filament catalogues</h3>
      <p style={{ margin: "0 0 var(--fw-space-3)", fontSize: 13, color: "var(--fw-muted)" }}>
        Searched when you add a filament or spool. A copy of each is built in and refreshed in the background. The
        Spoolman API keeps serving SpoolmanDB to other tools either way.
      </p>
      {sources &&
        SOURCES.map((s) => (
          <div key={s.key} style={{ display: "flex", alignItems: "center", gap: "var(--fw-space-3)", flexWrap: "wrap" }}>
            <Checkbox checked={sources[s.key]} disabled={busy} onChange={(v) => void set({ ...sources, [s.key]: v })}>
              <b style={{ fontSize: 13 }}>{s.name}</b>
            </Checkbox>
            <span style={{ fontSize: 13, color: "var(--fw-muted)" }}>
              {s.credit} <ExternalLink href={s.url} label={`Open ${s.name}`} />
            </span>
          </div>
        ))}
      {error && <p className="auth__hint auth__hint--warn" role="alert">⚠ {error}</p>}
    </section>
  );
}
