/**
 * "Which spool is in this AMS slot?": confirm the one that fits, pick another, or
 * (a Bambu spool the AMS read for the first time) create it. Nothing is assigned
 * without a tap.
 */
import { useEffect, useMemo, useState } from "react";
import { amsApi, type AmsAsk, type AmsQuestion } from "../api/ams";
import { spools } from "../api/spools";
import Button from "../ui/Button";
import FilamentPicker, { FilamentSwatch } from "../ui/FilamentPicker";
import { spoolPickOptions } from "./attentionLogic";

interface Props {
  printerId: number;
  slot: number;
  ask: AmsAsk;
  /** The answer was saved (drop the item). */
  onDone: () => void;
  /** Open the New spool panel for this slot. */
  onCreate: () => void;
}

export default function AmsRow({ printerId, slot, ask, onDone, onCreate }: Props) {
  const [q, setQ] = useState<AmsQuestion | null>(null);
  const [spool, setSpool] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    amsApi
      .question(printerId, slot)
      .then(setQ)
      .catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)));
  }, [printerId, slot]);
  const options = useMemo(() => spoolPickOptions((q?.spools ?? []).map((s) => ({ spool: s, loaded: [] }))), [q]);
  const suggestion = ask === "confirm" ? (q?.suggestion ?? null) : null;

  const assign = async (id: number) => {
    setBusy(true);
    setError("");
    try {
      await amsApi.assign(printerId, slot, id);
      onDone();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  const colour = q?.tray?.color;
  const seen = [q?.identity.name ?? q?.tray?.material ?? "No type set", colour ? `#${colour}` : null].filter(Boolean).join(" · ");

  if (ask === "remain") {
    const held = q?.assigned;
    const percent = q?.tray?.remaining;
    const weight = q?.identity.weight_g;
    const grams = percent != null && weight != null ? Math.round((percent / 100) * weight) : null;
    const sync = async () => {
      if (!held || grams == null) return;
      setBusy(true);
      setError("");
      try {
        await spools.reweigh(held.id, grams);
        onDone();
      } catch (e) {
        setError(e instanceof Error ? e.message : String(e));
      } finally {
        setBusy(false);
      }
    };
    return (
      <div className="attn-rate" role="group" aria-label="Sync the amount left" style={{ flexWrap: "wrap" }}>
        <Button variant="primary" disabled={busy || !held || grams == null} onClick={() => void sync()}>
          {held && grams != null ? `Set #${held.id} to ${grams} g` : "Sync"}
        </Button>
        {error && <span className="attn-error" role="alert">{error}</span>}
      </div>
    );
  }

  return (
    <div className="attn-rate" role="group" aria-label="Which spool is in the slot?" style={{ flexWrap: "wrap" }}>
      {q && (
        <span className="attn-rate__label" style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
          {colour && <FilamentSwatch colours={[colour]} />}
          Printer says {seen}
        </span>
      )}
      {suggestion && (
        <Button variant="primary" disabled={busy} onClick={() => void assign(suggestion.id)}>
          Yes, #{suggestion.id} {suggestion.name}
        </Button>
      )}
      <div style={{ minWidth: 220, flex: "1 1 220px" }}>
        <FilamentPicker
          options={options}
          value={spool}
          onChange={setSpool}
          label="Spool in the slot"
          placeholder={q == null ? "Loading spools…" : suggestion ? "Or another spool" : "Pick the spool"}
          disabled={q == null}
        />
      </div>
      <Button variant={suggestion ? "secondary" : "primary"} disabled={busy || spool == null} onClick={() => spool != null && void assign(spool)}>
        Assign
      </Button>
      {ask === "new_spool" && (
        <Button variant="secondary" disabled={q == null} onClick={onCreate}>
          Create spool…
        </Button>
      )}
      {error && <span className="attn-error" role="alert">{error}</span>}
    </div>
  );
}
