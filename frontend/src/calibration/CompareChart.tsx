/** Several runs' power spectral density on one axis: drag to zoom, hover to read. */
import { useState } from "react";
import { valueAt, type Line } from "./compareLogic";
import { ticks } from "./resonanceLogic";
import { useWidth } from "./useWidth";

const PAD = { left: 56, right: 10, top: 12, bottom: 28 };
/** Log scale spans this many decades below the top. */
const DECADES = 4;

interface Props {
  lines: Line[];
  maxFreq: number;
  log: boolean;
  normalised: boolean;
  /** Numbers each run in the readout, matching the legend. */
  number: (id: number) => number;
}

const fmt = (v: number, normalised: boolean) => (normalised ? v.toFixed(3) : v.toExponential(2));

export default function CompareChart({ lines, maxFreq, log, normalised, number }: Props) {
  const [box, width] = useWidth<HTMLDivElement>();
  const height = width < 500 ? 280 : 380;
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
  const yTicks = log
    ? Array.from({ length: DECADES + 1 }, (_, i) => 10 ** (Math.floor(Math.log10(top)) - i)).filter((t) => t >= floor && t <= top)
    : ticks(top, 4);
  const step = ticks(hi - lo, width < 500 ? 4 : 8)[1] || 1;
  const xTicks: number[] = [];
  for (let t = Math.ceil(lo / step) * step; t <= hi; t += step) xTicks.push(t);

  const freqAt = (e: React.PointerEvent<SVGSVGElement>) => {
    const px = e.clientX - e.currentTarget.getBoundingClientRect().left;
    return Math.min(hi, Math.max(lo, lo + ((px - PAD.left) / plotW) * (hi - lo)));
  };

  return (
    <div className="res-chart" ref={box}>
      <div className="res-chart__tools">
        <span className="tl-muted">{zoom ? `${lo.toFixed(0)} to ${hi.toFixed(0)} Hz` : "Drag across the chart to zoom"}</span>
        {zoom && (
          <button type="button" className="res-btn" onClick={() => setZoom(null)}>
            Reset zoom
          </button>
        )}
      </div>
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
              {t === 0 ? "0" : normalised && !log ? t.toFixed(1) : t.toExponential(0)}
            </text>
          </g>
        ))}
        <g clipPath="url(#res-compare-clip)">
          {lines.map((l) => (
            <g key={`${l.id}-${l.label}`} className={`res-s${l.slot}${l.second ? " res-s--second" : ""}`}>
              <polyline
                className="res-path"
                points={l.freqs
                  .map((f, i) => [f, l.values[i]] as const)
                  .filter(([f]) => f >= lo - 2 && f <= hi + 2)
                  .map(([f, v]) => `${x(f).toFixed(1)},${y(v).toFixed(1)}`)
                  .join(" ")}
              />
              {l.peaks
                .filter((f) => f >= lo && f <= hi)
                .map((f) => (
                  <circle key={f} className="res-peak" cx={x(f)} cy={y(valueAt(l, f) ?? 0)} r={4} />
                ))}
            </g>
          ))}
          {drag && <rect className="res-drag" x={x(Math.min(...drag))} width={Math.abs(x(drag[1]) - x(drag[0]))} y={PAD.top} height={plotH} />}
          {hover != null && !drag && <line className="res-cursor" x1={x(hover)} x2={x(hover)} y1={PAD.top} y2={height - PAD.bottom} />}
        </g>
      </svg>
      <div className="res-readout" aria-live="off">
        <span className="res-readout__at">{hover != null ? `${hover.toFixed(1)} Hz` : "Hover to read the curves"}</span>
        {hover != null &&
          lines.map((l) => {
            const v = valueAt(l, hover);
            return (
              <span key={`${l.id}-${l.label}`} className={`res-readout__item res-s${l.slot}${l.second ? " res-s--second" : ""}`}>
                <span className="res-swatch" aria-hidden="true" />
                {number(l.id)}
                {lines.some((o) => o.second) ? ` ${l.label}` : ""}: <b>{v == null ? "–" : fmt(v, normalised)}</b>
              </span>
            );
          })}
      </div>
    </div>
  );
}
