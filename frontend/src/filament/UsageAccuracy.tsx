/**
 * Settings → Filament → "How exact is the weight" (doc 11): the error margins Foreman
 * uses when it counts filament, and when a spool's range earns a "reweigh" suggestion.
 */
import { useEffect, useState } from "react";
import { percentText, shareOf, usageApi, type UsageSettings } from "../api/usage";
import Button from "../ui/Button";

const FIELDS: { key: keyof UsageSettings; label: string; hint: string; unit: "%" | "g" }[] = [
  { key: "slicer_error", label: "Slicer estimate error", hint: "A finished print used its estimate, give or take this much.", unit: "%" },
  { key: "progress_error", label: "Progress error", hint: "A cancelled or failed print stopped within this many points of the progress the printer reported.", unit: "%" },
  { key: "stream_error", label: "Stream measurement error", hint: "Filament Foreman counts while it streams the G-code.", unit: "%" },
  { key: "wide_grams", label: "Suggest a reweigh when the range is wider than", hint: "Grams.", unit: "g" },
  { key: "wide_fraction", label: "…or wider than this share of what is left", hint: "Either one is enough.", unit: "%" },
];

const input = { width: 90 } as const;

function toText(s: UsageSettings, key: keyof UsageSettings, unit: "%" | "g"): string {
  return unit === "%" ? percentText(s[key]) : String(s[key]);
}

function fromText(text: string, unit: "%" | "g"): number | null {
  if (unit === "%") return shareOf(text);
  const n = Number(text);
  return text.trim() !== "" && Number.isFinite(n) && n >= 0 ? n : null;
}

export default function UsageAccuracy() {
  const [saved, setSaved] = useState<UsageSettings | null>(null);
  const [text, setText] = useState<Partial<Record<keyof UsageSettings, string>>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [note, setNote] = useState("");

  useEffect(() => {
    usageApi
      .settings()
      .then((s) => {
        setSaved(s);
        setText(Object.fromEntries(FIELDS.map((f) => [f.key, toText(s, f.key, f.unit)])));
      })
      .catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)));
  }, []);

  if (!saved) {
    return error ? <p className="auth__hint auth__hint--warn" role="alert">⚠ {error}</p> : null;
  }

  const parsed = Object.fromEntries(FIELDS.map((f) => [f.key, fromText(text[f.key] ?? "", f.unit)])) as Record<keyof UsageSettings, number | null>;
  const valid = FIELDS.every((f) => parsed[f.key] != null);
  const dirty = FIELDS.some((f) => parsed[f.key] !== saved[f.key]);

  const save = async () => {
    if (!valid) return;
    setBusy(true);
    setError("");
    setNote("");
    try {
      const s = await usageApi.setSettings(parsed as UsageSettings);
      setSaved(s);
      setText(Object.fromEntries(FIELDS.map((f) => [f.key, toText(s, f.key, f.unit)])));
      setNote("Saved. New prints use these margins.");
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section aria-labelledby="usage-heading" style={{ marginTop: "var(--fw-space-5)" }}>
      <h3 id="usage-heading" style={{ margin: "0 0 var(--fw-space-2)", fontSize: 15 }}>How exact is the weight</h3>
      <p style={{ margin: "0 0 var(--fw-space-3)", fontSize: 13, color: "var(--fw-muted)" }}>
        When Foreman counts the filament itself it knows how much to trust each figure. These margins make the range
        shown next to a spool. A reweigh makes it exact again.
      </p>
      <div style={{ display: "flex", flexDirection: "column", gap: "var(--fw-space-3)" }}>
        {FIELDS.map((f) => (
          <label key={f.key} style={{ display: "flex", alignItems: "center", gap: "var(--fw-space-3)", flexWrap: "wrap" }}>
            <input
              type="number"
              min={0}
              step="any"
              inputMode="decimal"
              aria-label={f.label}
              className="fil-input"
              style={input}
              value={text[f.key] ?? ""}
              onChange={(e) => setText({ ...text, [f.key]: e.target.value })}
            />
            <span>{f.unit}</span>
            <span style={{ display: "flex", flexDirection: "column" }}>
              <b style={{ fontSize: 13 }}>{f.label}</b>
              <span style={{ fontSize: 13, color: "var(--fw-muted)" }}>{f.hint}</span>
            </span>
          </label>
        ))}
      </div>
      <div style={{ marginTop: "var(--fw-space-3)" }}>
        <Button variant="primary" disabled={busy || !valid || !dirty} onClick={() => void save()}>
          Save
        </Button>
      </div>
      {!valid && <p className="auth__hint auth__hint--warn" role="alert">⚠ Percentages go from 0 to 100; grams from 0 up.</p>}
      {note && <p className="auth__hint auth__hint--ok" role="status">✓ {note}</p>}
      {error && <p className="auth__hint auth__hint--warn" role="alert">⚠ {error}</p>}
    </section>
  );
}
