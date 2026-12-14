/** The checked runs' power spectral density on one axis: drag to zoom, hover to read. */
import { useEffect, useState } from "react";
import { valueAt, type Line } from "./compareLogic";
import { compact, ticks } from "./resonanceLogic";
import { useWidth } from "./useWidth";

const PAD = { left: 56, right: 10, top: 18, bottom: 28 };
/** Log scale spans this many decades below the top. */
const DECADES = 4;

interface Props {
  lines: Line[];
  maxFreq: number;
  log: boolean;
  normalised: boolean;
  peaks: boolean;
  /** Numbers each run in the readout, matching the legend. */
  number: (id: number) => number;
}

const lineClass = (l: Line) => `res-s${l.slot} res-l--${l.style}`;

/** Most of the window: the chart is what the page is about. */
function useChartHeight(narrow: boolean) {
  const measure = () => Math.round(Math.max(narrow ? 360 : 560, window.innerHeight * (narrow ? 0.5 : 0.65)));
  const [height, setHeight] = useState(measure);
  useEffect(() => {
    const resize = () => setHeight(measure());
    resize();
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  });
  return height;
}

export default function CompareChart({ lines, maxFreq, log, normalised, peaks, number }: Props) {
  const [box, width] = useWidth<HTMLDivElement>();
  const height = useChartHeight(width < 500);
  const [zoom, setZoom] = useState<[number, number] | null>(null);
  const [drag, setDrag] = useState<[number, number] | null>(null);
  const [hover, setHover] = useState<number | null>(null);

  const [lo, hi] = zoom ?? [0, maxFreq];
  const plotW = width - PAD.left - PAD.right;
  const plotH = height - PAD.top - PAD.bottom;
  let top = 0;
  for (const l of lines) l.freqs.forEach((f, i) => f >= lo && f <= hi && (top = Math.max(top, l.values[i])));
  top = top || 1;
  const floor = top / 10 ** DECADES;

  const x = (f: number) => PAD.left + ((f - lo) / (hi - lo || 1)) * plotW;
  const y = (p: number) => {
    const share = log ? Math.log10(Math.max(p, floor) / floor) / DECADES : p / (top * 1.05);
    return height - PAD.bottom - share * plotH;
  };
  // A line about every 40 px up and 50 px along; a log scale has 1, 2 and 5 of each decade.
  const yTicks = log
    ? Array.from({ length: DECADES + 1 }, (_, i) => 10 ** (Math.floor(Math.log10(top)) - i))
        .flatMap((d) => [5 * d, 2 * d, d])
        .filter((t) => t >= floor && t <= top * 1.05)
    : ticks(top * 1.05, Math.max(5, Math.floor(plotH / 40))).filter((t) => t <= top * 1.05);
  const step = ticks(hi - lo, Math.max(4, Math.floor(plotW / (width < 500 ? 40 : 48))))[1] || 1;
  const xTicks: number[] = [];
  for (let t = Math.ceil(lo / step) * step; t <= hi; t += step) xTicks.push(t);

  // One label per peak; a label that would sit on another one is left out.
  const labels: { px: number; py: number; text: string; line: Line }[] = [];
  if (peaks) {
    for (const l of lines) {
      for (const f of l.peaks) {
        if (f < lo || f > hi) continue;
        const [px, py] = [x(f), y(valueAt(l, f) ?? 0)];
        if (labels.some((o) => Math.abs(o.px - px) < 48 && Math.abs(o.py - py) < 14)) continue;
        labels.push({ px, py, text: `${f.toFixed(1)} Hz`, line: l });
      }
    }
  }

  const freqAt = (e: React.PointerEvent<SVGSVGElement>) => {
    const px = e.clientX - e.currentTarget.getBoundingClientRect().left;
    return Math.min(hi, Math.max(lo, lo + ((px - PAD.left) / plotW) * (hi - lo)));
  };

  return (
    <div className="res-chart" ref={box}>
      <svg
        width={width}
        height={height}
        role="img"
        aria-label={`Power spectral density of ${new Set(lines.map((l) => l.id)).size} runs, ${lo.toFixed(0)} to ${hi.toFixed(0)} Hz`}
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture?.(e.pointerId);
          const f = freqAt(e);
          setDrag([f, f]);
          setHover(f);
        }}
        onPointerMove={(e) => {
          const f = freqAt(e);
          setHover(f);
          setDrag((d) => (d ? [d[0], f] : d));
        }}
        onPointerUp={() => {
          if (drag) {
            const [a, b] = [Math.min(...drag), Math.max(...drag)];
            if (((b - a) / (hi - lo)) * plotW > 8) setZoom([a, b]);
          }
          setDrag(null);
        }}
        onPointerCancel={() => setDrag(null)}
        onPointerLeave={() => setHover(null)}
        onDoubleClick={() => setZoom(null)}
      >
        <defs>
          <clipPath id="res-compare-clip">
            <rect x={PAD.left} y={0} width={plotW} height={height - PAD.bottom} />
          </clipPath>
        </defs>
        {xTicks.map((t) => (
          <g key={`f${t}`}>
            <line className="res-grid" x1={x(t)} x2={x(t)} y1={PAD.top} y2={height - PAD.bottom} />
            <text className="res-tick" x={x(t)} y={height - 10} textAnchor="middle">
              {t.toFixed(step < 1 ? 1 : 0)}
            </text>
          </g>
        ))}
        {yTicks.map((t) => (
          <g key={`p${t}`}>
            <line className="res-grid" x1={PAD.left} x2={width - PAD.right} y1={y(t)} y2={y(t)} />
            <text className="res-tick" x={PAD.left - 6} y={y(t) + 4} textAnchor="end">
              {compact(t)}
            </text>
          </g>
        ))}
        <g clipPath="url(#res-compare-clip)">
          {lines.map((l) => (
            <g key={`${l.id}-${l.label}`} className={lineClass(l)}>
              <polyline
                className="res-path"
                points={l.freqs
                  .map((f, i) => [f, l.values[i]] as const)
                  .filter(([f]) => f >= lo - 2 && f <= hi + 2)
                  .map(([f, v]) => `${x(f).toFixed(1)},${y(v).toFixed(1)}`)
                  .join(" ")}
              />
            </g>
          ))}
          {drag && <rect className="res-drag" x={x(Math.min(...drag))} width={Math.abs(x(drag[1]) - x(drag[0]))} y={PAD.top} height={plotH} />}
          {hover != null && !drag && <line className="res-cursor" x1={x(hover)} x2={x(hover)} y1={PAD.top} y2={height - PAD.bottom} />}
        </g>
        {labels.map((p) => (
          <g key={`${p.line.id}-${p.line.label}-${p.text}`} className={lineClass(p.line)}>
            <circle className="res-peak" cx={p.px} cy={p.py} r={4} />
            <text className="res-peak__label" x={p.px} y={Math.max(11, p.py - 8)} textAnchor="middle">
              {p.text}
            </text>
          </g>
        ))}
      </svg>
      <div className="res-readout" aria-live="off">
        {hover == null ? (
          <span className="res-readout__at">{zoom ? "Hover to read the curves" : "Hover to read the curves, drag to zoom"}</span>
        ) : (
          <span className="res-readout__at">{hover.toFixed(1)} Hz</span>
        )}
        {hover != null &&
          lines.map((l) => {
            const v = valueAt(l, hover);
            return (
              <span key={`${l.id}-${l.label}`} className={`res-readout__item ${lineClass(l)}`}>
                <span className="res-swatch" aria-hidden="true" />
                {number(l.id)} {l.label}: <b>{v == null ? "–" : normalised ? v.toFixed(3) : compact(v)}</b>
              </span>
            );
          })}
        {zoom && (
          <button type="button" className="res-btn res-readout__reset" onClick={() => setZoom(null)}>
            Reset zoom ({lo.toFixed(0)} to {hi.toFixed(0)} Hz)
          </button>
        )}
      </div>
    </div>
  );
}
