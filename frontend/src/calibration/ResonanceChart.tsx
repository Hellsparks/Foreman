/** Power spectral density of one run: a line per axis or belt, with a hover readout. */
import { useEffect, useRef, useState } from "react";
import type { ShakeTuneCurves } from "../api/types/ShakeTuneCurves";
import { nearest, ticks } from "./resonanceLogic";

const H = 280;
const PAD = { left: 52, right: 8, top: 16, bottom: 28 };

export default function ResonanceChart({ curves }: { curves: ShakeTuneCurves }) {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(640);
  const [hover, setHover] = useState<number | null>(null);
  const [hidden, setHidden] = useState<string[]>([]);
  useEffect(() => {
    const el = box.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const watch = new ResizeObserver(([entry]) => setWidth(Math.max(280, entry.contentRect.width)));
    watch.observe(el);
    return () => watch.disconnect();
  }, []);

  const { freqs } = curves;
  const shown = curves.series.filter((s) => !hidden.includes(s.label));
  const maxF = freqs[freqs.length - 1] ?? 1;
  const maxP = Math.max(0, ...shown.flatMap((s) => s.psd)) || 1;
  const x = (f: number) => PAD.left + (f / maxF) * (width - PAD.left - PAD.right);
  const y = (p: number) => H - PAD.bottom - (p / (maxP * 1.05)) * (H - PAD.top - PAD.bottom);
  const at = hover == null ? null : nearest(freqs, hover);

  return (
    <div className="res-chart" ref={box}>
      <div className="res-legend">
        {curves.series.map((s, i) => (
          <button
            key={s.label}
            type="button"
            className={`res-legend__item res-line--${i}`}
            aria-pressed={!hidden.includes(s.label)}
            onClick={() => setHidden((h) => (h.includes(s.label) ? h.filter((l) => l !== s.label) : [...h, s.label]))}
          >
            <span className="res-legend__swatch" aria-hidden="true" />
            {s.label}
            {at != null && !hidden.includes(s.label) && <span className="res-legend__v">{s.psd[at].toExponential(2)}</span>}
          </button>
        ))}
        <span className="res-legend__at">{at != null ? `${freqs[at].toFixed(1)} Hz` : ""}</span>
      </div>
      <svg
        width={width}
        height={H}
        role="img"
        aria-label={`Power spectral density, ${curves.series.map((s) => s.label).join(", ")}, 0 to ${maxF.toFixed(0)} Hz`}
        onPointerMove={(e) => {
          const px = e.clientX - e.currentTarget.getBoundingClientRect().left;
          const f = ((px - PAD.left) / (width - PAD.left - PAD.right)) * maxF;
          setHover(f >= 0 && f <= maxF ? f : null);
        }}
        onPointerLeave={() => setHover(null)}
      >
        {ticks(maxF, width < 500 ? 4 : 8).map((t) => (
          <g key={`f${t}`}>
            <line className="res-grid" x1={x(t)} x2={x(t)} y1={PAD.top} y2={H - PAD.bottom} />
            <text className="res-tick" x={x(t)} y={H - 10} textAnchor="middle">
              {t}
            </text>
          </g>
        ))}
        {ticks(maxP, 4).map((t) => (
          <g key={`p${t}`}>
            <line className="res-grid" x1={PAD.left} x2={width - PAD.right} y1={y(t)} y2={y(t)} />
            <text className="res-tick" x={PAD.left - 6} y={y(t) + 4} textAnchor="end">
              {t === 0 ? "0" : t.toExponential(0)}
            </text>
          </g>
        ))}
        {curves.series.map((s, i) =>
          hidden.includes(s.label) ? null : (
            <g key={s.label} className={`res-line--${i}`}>
              <polyline className="res-path" points={s.psd.map((p, k) => `${x(freqs[k]).toFixed(1)},${y(p).toFixed(1)}`).join(" ")} />
              {s.peaks.map((f) => (
                <g key={f}>
                  <circle className="res-peak" cx={x(f)} cy={y(s.psd[nearest(freqs, f)])} r={3} />
                  <text className="res-tick" x={x(f)} y={y(s.psd[nearest(freqs, f)]) - 7} textAnchor="middle">
                    {f.toFixed(0)}
                  </text>
                </g>
              ))}
            </g>
          ),
        )}
        {at != null && <line className="res-cursor" x1={x(freqs[at])} x2={x(freqs[at])} y1={PAD.top} y2={H - PAD.bottom} />}
      </svg>
    </div>
  );
}
