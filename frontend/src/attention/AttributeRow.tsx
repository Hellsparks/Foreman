/**
 * "Which spool did this use, and roughly how much?": the answer to a print Foreman
 * did not send. The shared FilamentPicker picks the spool; the grams are a rough figure.
 */
import { useEffect, useMemo, useState } from "react";
import { spools, type SpoolRow } from "../api/spools";
import { usageApi } from "../api/usage";
import Button from "../ui/Button";
import FilamentPicker from "../ui/FilamentPicker";
import { spoolPickOptions } from "./attentionLogic";

interface Props {
  jobId: number;
  /** The answer was saved (drop the item). */
  onDone: () => void;
}

export default function AttributeRow({ jobId, onDone }: Props) {
  const [rows, setRows] = useState<SpoolRow[] | null>(null);
  const [spool, setSpool] = useState<number | null>(null);
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    spools
      .list()
      .then(setRows)
      .catch((e: unknown) => setError(e instanceof Error ? e.message : String(e)));
  }, []);
  const options = useMemo(() => spoolPickOptions(rows ?? []), [rows]);
  const g = text.trim() === "" ? NaN : Number(text);
  const ready = spool != null && Number.isFinite(g) && g >= 0;

  const save = async () => {
    if (!ready || spool == null) return;
    setBusy(true);
    setError("");
    try {
      await usageApi.attribute(jobId, spool, g);
      onDone();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="attn-rate" role="group" aria-label="Which spool did it use?" style={{ flexWrap: "wrap" }}>
      <div style={{ minWidth: 240, flex: "1 1 240px" }}>
        <FilamentPicker
          options={options}
          value={spool}
          onChange={setSpool}
          label="Spool it used"
          placeholder={rows == null ? "Loading spools…" : "Pick the spool"}
          disabled={rows == null}
        />
      </div>
      <input
        type="number"
        min={0}
        step="any"
        inputMode="decimal"
        className="fil-input"
        aria-label="Roughly how many grams"
        placeholder="≈ g"
        value={text}
        onChange={(e) => setText(e.target.value)}
        style={{ width: 90 }}
      />
      <Button variant="primary" disabled={busy || !ready} onClick={() => void save()}>
        Deduct
      </Button>
      {error && <span className="attn-error" role="alert">{error}</span>}
    </div>
  );
}
