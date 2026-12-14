/** One printer's figures over time, under the chart: services as vertical lines. */
import { useEffect, useState } from "react";
import { shaketuneApi, type ShakeTuneTrends } from "../api/shaketune";
import { peakOf, recommendedOf, similarityOf, trendPoints, type Point } from "./compareLogic";
import { useWidth } from "./useWidth";

const H = 92;
const PAD = { left: 40, right: 12, top: 10, bottom: 16 };

const PANELS = [
  { title: "Shaper X", unit: "Hz", value: peakOf("shaper_x"), second: recommendedOf("shaper_x") },
  { title: "Shaper Y", unit: "Hz", value: peakOf("shaper_y"), second: recommendedOf("shaper_y") },
  { title: "Belt similarity", unit: "%", value: similarityOf, second: null },
];

const day = (t: number) => new Date(t).toLocaleDateString(undefined, { day: "numeric", month: "short" });

interface PanelProps {
  title: string;
  unit: string;
  points: Point[];
  /** The recommended shaper's frequency, run by run. */
  second: Point[];
  span: [number, number];
  services: ShakeTuneTrends["services"];
  onOpen: (id: number) => void;
}

function Panel({ title, unit, points, second, span, services, onOpen }: PanelProps) {
  const [box, width] = useWidth<HTMLDivElement>(320);
  const values = [...points, ...second].map((p) => p.value);
  const margin = Math.max(1, (Math.max(...values) - Math.min(...values)) * 0.2);
  // A percentage never leaves 0 to 100.
  const [low, high] = [Math.max(0, Math.min(...values) - margin), Math.min(unit === "%" ? 100 : Infinity, Math.max(...values) + margin)];
  const x = (t: number) => PAD.left + (span[1] > span[0] ? (t - span[0]) / (span[1] - span[0]) : 0.5) * (width - PAD.left - PAD.right);
  const y = (v: number) => H - PAD.bottom - ((v - low) / (high - low)) * (H - PAD.top - PAD.bottom);
  const path = (list: Point[]) => list.map((p) => `${x(p.at).toFixed(1)},${y(p.value).toFixed(1)}`).join(" ");
  const last = points[points.length - 1];
  const lastSecond = second[second.length - 1];

  return (
    <figure className="res-trend" ref={box}>
      <figcaption>
        <span className="tl-kicker">{second.length ? `${title}: peak and shaper` : title}</span>
        <b>
          {last.value.toFixed(1)} {unit}
          {lastSecond && (
            <span className="tl-muted">
              {" "}
              / {lastSecond.value.toFixed(1)} {unit}
            </span>
          )}
        </b>
      </figcaption>
      <svg width={width} height={H} aria-label={`${title} over time`}>
        {[low, high].map((v) => (
          <g key={v}>
            <line className="res-grid" x1={PAD.left} x2={width - PAD.right} y1={y(v)} y2={y(v)} />
            <text className="res-tick" x={PAD.left - 6} y={y(v) + 4} textAnchor="end">
              {v.toFixed(0)}
            </text>
          </g>
        ))}
        <text className="res-tick" x={PAD.left} y={H - 3}>
          {day(span[0])}
        </text>
        <text className="res-tick" x={width - PAD.right} y={H - 3} textAnchor="end">
          {span[1] > span[0] ? day(span[1]) : ""}
        </text>
        {services.map((s) => {
          const t = Date.parse(s.done_at);
          if (!(t >= span[0] && t <= span[1])) return null;
          return (
            <g key={`${s.done_at}${s.task_name}`} className="res-service">
              <title>{`${s.task_name}, ${day(t)}`}</title>
              <line x1={x(t)} x2={x(t)} y1={PAD.top} y2={H - PAD.bottom} />
              <rect x={x(t) - 4} y={1} width={8} height={8} />
            </g>
          );
        })}
        <polyline className="res-trend__line" points={path(points)} />
        <polyline className="res-trend__line res-trend__line--second" points={path(second)} />
        {second.map((p) => (
          <rect key={p.run.id} className="res-dot__second" x={x(p.at) - 3} y={y(p.value) - 3} width={6} height={6}>
            <title>{`${day(p.at)}: shaper ${p.value.toFixed(1)} Hz`}</title>
          </rect>
        ))}
        {points.map((p) => {
          const what = `${day(p.at)}: ${p.value.toFixed(1)} ${unit}${p.run.tags.length ? `, ${p.run.tags.join(", ")}` : ""}`;
          return (
            <g
              key={p.run.id}
              className="res-dot"
              role="button"
              tabIndex={0}
              aria-label={`Show run, ${what}`}
              onClick={() => onOpen(p.run.id)}
              onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), onOpen(p.run.id))}
            >
              <title>{what}</title>
              <circle className="res-dot__hit" cx={x(p.at)} cy={y(p.value)} r={12} />
              <circle className="res-dot__mark" cx={x(p.at)} cy={y(p.value)} r={4} />
              {p.run.tags.length > 0 && <circle className="res-dot__tag" cx={x(p.at)} cy={y(p.value)} r={8} />}
            </g>
          );
        })}
      </svg>
    </figure>
  );
}

export default function ResonanceTrends({ printerId, version, onOpen }: { printerId: number; version: unknown; onOpen: (id: number) => void }) {
  const [data, setData] = useState<ShakeTuneTrends | null>(null);
  useEffect(() => {
    let live = true;
    setData((d) => (d?.runs[0]?.printer_id === printerId ? d : null));
    void shaketuneApi.trends(printerId).then((t) => live && setData(t), () => {});
    return () => {
      live = false;
    };
  }, [printerId, version]);

  if (!data) return null;
  const panels = PANELS.map((p) => ({
    ...p,
    points: trendPoints(data.runs, p.value),
    second: p.second ? trendPoints(data.runs, p.second) : [],
  })).filter((p) => p.points.length > 0);
  if (!panels.length) return null;
  const times = panels.flatMap((p) => p.points.map((q) => q.at));
  const span: [number, number] = [Math.min(...times), Math.max(...times)];

  return (
    <section className="res-block" aria-label="Over time">
      <div className="res-trends">
        {panels.map((p) => (
          <Panel key={p.title} title={p.title} unit={p.unit} points={p.points} second={p.second} span={span} services={data.services} onOpen={onOpen} />
        ))}
      </div>
      <p className="tl-muted res-small">Solid: main peak. Dashed: recommended shaper. Squares on the top edge are service tasks.</p>
    </section>
  );
}
