/** Settings → Printers: how many Shake&Tune runs keep their raw recording. */
import { useEffect, useState } from "react";
import { shaketuneApi } from "../api/shaketune";
import "../pages/Tools.css";
import "./Resonance.css";

export default function ResonanceSettings() {
  const [keep, setKeep] = useState<number | null>(null);
  const [status, setStatus] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    void shaketuneApi.overview().then(
      // Only offered once there is a Shake&Tune printer to keep data from.
      (o) => live && o.printers.length > 0 && setKeep(o.keep_raw_runs),
      () => {},
    );
    return () => {
      live = false;
    };
  }, []);

  const save = async (value: string) => {
    const next = Number(value);
    if (!value.trim() || !Number.isInteger(next) || next < 0 || next === keep) return;
    try {
      await shaketuneApi.saveSettings({ keep_raw_runs: next });
      setKeep(next);
      setStatus("Saved.");
    } catch (e) {
      setStatus(e instanceof Error ? e.message : String(e));
    }
  };

  if (keep == null) return null;
  return (
    <section className="res-block res-setting" aria-label="Resonance data">
      <h3 className="tl-kicker">Resonance data</h3>
      <label className="res-keep">
        Keep raw recordings for the newest
        <input
          className="tl-input"
          type="number"
          min={0}
          defaultValue={keep}
          onBlur={(e) => void save(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && void save(e.currentTarget.value)}
        />
        Shake&amp;Tune runs per printer
      </label>
      <p className="tl-muted res-small">Recordings are large. Graphs, curves and notes are always kept.</p>
      {status && (
        <p className="res-small" role="status">
          {status}
        </p>
      )}
    </section>
  );
}
