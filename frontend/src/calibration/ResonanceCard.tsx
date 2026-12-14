/** Printer page: the latest resonance figures, with a way into the history. */
import { useCallback, useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { shaketuneApi, type ShakeTuneRun } from "../api/shaketune";
import { useEventStream } from "../hooks/useEventStream";
import { relTime, SectionLabel } from "../ui";
import { peakOf, similarityOf, trendPoints } from "./compareLogic";
import "./Resonance.css";

const TOPICS = ["shaketune"];
const ROWS = [
  { label: "Belt similarity", unit: "%", value: similarityOf },
  { label: "X peak", unit: "Hz", value: peakOf("shaper_x") },
  { label: "Y peak", unit: "Hz", value: peakOf("shaper_y") },
];

export default function ResonanceCard({ printerId }: { printerId: number }) {
  const [runs, setRuns] = useState<ShakeTuneRun[] | null>(null);
  // Listed in the overview: it has Shake&Tune, or runs from when it did.
  const load = useCallback(
    () =>
      void Promise.all([shaketuneApi.overview(), shaketuneApi.runs(printerId)]).then(
        ([o, r]) => setRuns(o.printers.some((p) => p.id === printerId) ? r : null),
        () => {},
      ),
    [printerId],
  );
  useEffect(load, [load]);
  useEventStream(load, TOPICS);

  if (!runs) return null;
  return (
    <section className="live-panel" aria-label="Resonance">
      <SectionLabel as="h2">Resonance</SectionLabel>
      <dl className="res-facts">
        {ROWS.map(({ label, unit, value }) => {
          const last = trendPoints(runs, value).pop();
          return (
            <div key={label} className="res-facts__row">
              <dt>{label}</dt>
              <dd>{last ? `${last.value.toFixed(1)} ${unit} · ${relTime(last.run.ran_at)}` : "not measured"}</dd>
            </div>
          );
        })}
      </dl>
      <Link className="res-link" to={`/tools?tab=cal&view=resonance&printer=${printerId}`}>
        Open history
      </Link>
    </section>
  );
}
