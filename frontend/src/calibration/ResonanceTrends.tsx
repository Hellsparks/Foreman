/** One printer's results, run by run: bars with their dates, and where a service fell between them. */
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { shaketuneApi, type ShakeTuneTrends } from "../api/shaketune";
import { peakOf, recommendations, recommendedOf, similarityOf, trendPoints, type Point } from "./compareLogic";
import { useWidth } from "./useWidth";

const H = 150;
const PAD = { top: 18, bottom: 32 };
/** Each run's room: two bars and their figures, never narrower. */
const SLOT = 80;
const BAR = 30;

const PANELS = [
  { title: "Shaper X", unit: "Hz", value: peakOf("shaper_x"), second: recommendedOf("shaper_x") },
  { title: "Shaper Y", unit: "Hz", value: peakOf("shaper_y"), second: recommendedOf("shaper_y") },
  { title: "Belt similarity", unit: "%", value: similarityOf, second: null },
];

const day = (t: number) => new Date(t).toLocaleDateString(undefined, { day: "numeric", month: "short" });
const time = (t: number) => new Date(t).toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });

interface PanelProps {
  title: string;
  unit: string;
  points: Point[];
  /** The recommended shaper's frequency, run by run. */
  second: Point[];
  services: ShakeTuneTrends["services"];
  onOpen: (id: number) => void;
}

function Panel({ title, unit, points, second, services, onOpen }: PanelProps) {
  const [box, width] = useWidth<HTMLDivElement>(320);
  const scroller = useRef<HTMLDivElement>(null);
  // Bars start at zero; a percentage has its whole scale.
  const high = unit === "%" ? 100 : Math.max(...points.map((p) => p.value), ...second.map((p) => p.value)) || 1;
  const slot = Math.max(SLOT, Math.min(140, (width - 2) / points.length));
  const total = Math.max(width - 2, slot * points.length);
  const base = H - PAD.bottom;
  const height = (v: number) => (v / high) * (base - PAD.top);
  const last = points[points.length - 1];
  const lastSecond = second[second.length - 1];

  // With more runs than fit, the newest are in view.
  useLayoutEffect(() => {
    if (scroller.current) scroller.current.scrollLeft = scroller.current.scrollWidth;
  }, [points.length, total]);

  const bar = (value: number, x: number, style: string) => (
    <>
      <rect className={style} x={x} y={base - height(value)} width={BAR} height={height(value)} />
      <text className="res-bar__value" x={x + BAR / 2} y={base - height(value) - 4} textAnchor="middle">
        {value.toFixed(1)}
      </text>
    </>
  );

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
      <div className="res-trend__scroll" ref={scroller}>
        <svg width={total} height={H} aria-label={`${title} by run`}>
          <line className="res-grid" x1={0} x2={total} y1={base} y2={base} />
          {points.map((p, i) => {
            const paired = second.find((s) => s.run.id === p.run.id);
            const shaper = paired && recommendations(p.run)[0]?.shaper;
            const sameDay = points.some((q) => q !== p && day(q.at) === day(p.at));
            const mid = i * slot + slot / 2;
            const what = [`${day(p.at)} ${time(p.at)}: ${p.value.toFixed(1)} ${unit}`, paired && `${shaper} at ${paired.value.toFixed(1)} Hz`, ...p.run.tags]
              .filter(Boolean)
              .join(", ");
            return (
              <g
                key={p.run.id}
                className="res-bar"
                role="button"
                tabIndex={0}
                aria-label={`Show run, ${what}`}
                onClick={() => onOpen(p.run.id)}
                onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), onOpen(p.run.id))}
              >
                <title>{what}</title>
                <rect className="res-bar__hit" x={i * slot} y={0} width={slot} height={H} />
                {paired ? (
                  <>
                    {bar(p.value, mid - BAR - 2, "res-bar__main")}
                    {bar(paired.value, mid + 2, "res-bar__second")}
                  </>
                ) : (
                  bar(p.value, mid - BAR / 2, "res-bar__main")
                )}
                <text className={p.run.tags.length ? "res-tick res-bar__tagged" : "res-tick"} x={mid} y={base + 14} textAnchor="middle">
                  {sameDay ? time(p.at) : day(p.at)}
                </text>
                <text className="res-tick" x={mid} y={base + 27} textAnchor="middle">
                  {[sameDay ? day(p.at) : "", shaper ?? ""].filter(Boolean).join(" · ")}
                </text>
              </g>
            );
          })}
          {services.map((s) => {
            const t = Date.parse(s.done_at);
            const next = points.findIndex((p) => p.at > t);
            if (next < 1) return null;
            return (
              <g key={`${s.done_at}${s.task_name}`} className="res-service">
                <title>{`${s.task_name}, ${day(t)}`}</title>
                <line x1={next * slot} x2={next * slot} y1={PAD.top} y2={base} />
                <rect x={next * slot - 4} y={2} width={8} height={8} />
              </g>
            );
          })}
        </svg>
      </div>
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

  return (
    <section className="res-block" aria-label="Over time">
      <div className="res-trends">
        {panels.map((p) => (
          <Panel key={p.title} title={p.title} unit={p.unit} points={p.points} second={p.second} services={data.services} onOpen={onOpen} />
        ))}
      </div>
      <p className="res-trends__key tl-muted res-small">
        <span className="res-key__bar res-key__bar--main" aria-hidden="true" /> Main peak
        <span className="res-key__bar res-key__bar--second" aria-hidden="true" /> Recommended shaper
        {data.services.length > 0 && <span>Dashed line: a service task between runs.</span>}
      </p>
    </section>
  );
}
