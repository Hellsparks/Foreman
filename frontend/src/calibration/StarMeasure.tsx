/**
 * Calistar measure panel (docs/08 "Measure interaction"). The star diagram is the input
 * surface: every distance is a focusable target on it; picking one opens its readings in
 * a fixed slot right under the diagram (outer and inner together). State shows in place:
 * ○ empty, ✓ measured, red = over 3 % off the nominal. "Next unmeasured" walks the gaps.
 * A plain list view is the keyboard/overview fallback; on a phone the diagram is a small
 * sticky overview and the slot steps through the distances.
 * The chips are the only labels on the drawing: the SVG's own text and arrows are
 * stripped at render (calistarSvg.ts) and the legend is drawn in markup.
 *
 * UI only — readings go back through `onCell`; the maths stays in calistarMath.ts.
 */
import { useEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent } from "react";
import { usePhone } from "../hooks/useMediaQuery";
import { ROW_KINDS, rowCount, type Readings, type RowKind } from "./calistarMath";
import {
  allPoints,
  KIND_LABEL,
  nextUnmeasured,
  OFF_LIMIT,
  partnerOf,
  posOf,
  type Pt,
  ptInfo,
  type PtInfo,
  ptKey,
  ptLabel,
  ptName,
} from "./calistarPoints";
import { CHIP_PX, REF_WIDTH, VIEWBOX } from "./calistarGeometry";
import { svgDataUrl, wallsOnly } from "./calistarSvg";
import { dimensionLines } from "./calistarDims";

const GLYPH = { empty: "○", done: "✓", off: "!" } as const;

function signed(v: number, d: number): string {
  return `${v >= 0 ? "+" : "−"}${Math.abs(v).toFixed(d)}`;
}

/** "+0.12 mm · +0.10 %" or "" when there is nothing yet. */
function diffText(info: PtInfo): string {
  if (!Number.isFinite(info.mean)) return "";
  return `${signed(info.diff, 2)} mm · ${signed((info.diff / info.nominal) * 100, 2)} %`;
}

function stateText(info: PtInfo): string {
  if (info.state === "empty") return "not measured";
  const base = `${info.n} reading${info.n === 1 ? "" : "s"}, ${diffText(info)}`;
  return info.state === "off" ? `${base}, over ${OFF_LIMIT * 100} % off: check it` : base;
}

const inputId = (p: Pt, j: number) => `cs-in-${ptKey(p)}-${j}`;

/**
 * Where to measure, for the active location only: a line between the two faces the caliper
 * touches (outer pair blue, inner pair red), jaw ticks at each face, nominal on the line.
 */
function DimensionOverlay({ m, width, pts, active }: { m: number; width: number; pts: Pt[]; active: Pt }) {
  const vb = VIEWBOX[m];
  if (!vb) return null;
  // Drawing units per CSS px at the design width.
  const px = vb[0] / REF_WIDTH;
  return (
    <svg className="cs-dims" viewBox={`0 0 ${vb[0]} ${vb[1]}`} aria-hidden="true" focusable="false">
      {dimensionLines(m, width, pts, active).map((d) => (
        <g key={d.key} className="cs-dim" data-side={d.side} data-focus={d.focus || undefined}>
          {[d.line, ...d.ticks].map((l, j) => (
            <line key={j} x1={l[0]} y1={l[1]} x2={l[2]} y2={l[3]} strokeWidth={(d.focus ? 2.5 : 1.25) * px} />
          ))}
          {/* A plate under the nominal so the line doesn't strike through it. */}
          <rect x={d.label[0] - (d.text.length * 3.5 + 3) * px} y={d.label[1] - 8 * px} width={(d.text.length * 7 + 6) * px} height={16 * px} />
          <text x={d.label[0]} y={d.label[1]} fontSize={11 * px} textAnchor="middle" dominantBaseline="central">
            {d.text}
          </text>
        </g>
      ))}
    </svg>
  );
}

/** The m-point diagram with only its wall geometry, as an image URL; null while loading. */
function useWalls(m: number): string | null {
  const [url, setUrl] = useState<{ m: number; src: string } | null>(null);
  useEffect(() => {
    let live = true;
    fetch(`/calistar/meas_pts_${m}.svg`)
      .then((r) => (r.ok ? r.text() : Promise.reject(new Error(`${r.status}`))))
      .then((t) => live && setUrl({ m, src: svgDataUrl(wallsOnly(t)) }))
      // Without the drawing the chips and inputs still work.
      .catch(() => live && setUrl(null));
    return () => {
      live = false;
    };
  }, [m]);
  return url?.m === m ? url.src : null;
}

export default function StarMeasure({
  m,
  width,
  readings,
  onCell,
  caliperErr,
  onCaliperErr,
  onClear,
}: {
  m: number;
  width: number;
  readings: Readings;
  onCell: (kind: RowKind, i: number, j: number, v: string) => void;
  caliperErr: string;
  onCaliperErr: (v: string) => void;
  onClear: () => void;
}) {
  const phone = usePhone();
  const [view, setView] = useState<"diagram" | "list">("diagram");
  const [active, setActive] = useState<Pt>({ kind: "xo", i: 0 });
  const walls = useWalls(m);
  const pendingFocus = useRef<string | null>(null);
  // Bumped on every focus request so the effect runs even when `active` didn't change.
  const [focusTick, setFocusTick] = useState(0);

  const pts = useMemo(() => allPoints(m), [m]);
  // A smaller star has fewer points: keep the active one valid.
  useEffect(() => {
    if (active.i >= rowCount(active.kind, m)) setActive({ kind: "xo", i: 0 });
  }, [m, active]);

  // Focus requests wait for the slot/list to render the target input.
  useEffect(() => {
    const id = pendingFocus.current;
    if (!id) return;
    pendingFocus.current = null;
    const el = document.getElementById(id);
    el?.focus({ preventScroll: true });
    el?.scrollIntoView({ block: "nearest" });
  }, [focusTick]);

  const infos = useMemo(() => {
    const out = new Map<string, PtInfo>();
    for (const p of pts) out.set(ptKey(p), ptInfo(readings, width, m, p));
    return out;
  }, [pts, readings, width, m]);
  const info = (p: Pt) => infos.get(ptKey(p)) ?? ptInfo(readings, width, m, p);

  const measured = pts.filter((p) => info(p).state !== "empty").length;
  const offCount = pts.filter((p) => info(p).state === "off").length;
  const next = nextUnmeasured(readings, width, m, active);

  /** Select a distance and put the cursor in its first empty reading. */
  const go = (p: Pt) => {
    setActive(p);
    const row = readings[p.kind]?.[p.i] ?? [];
    const j = Math.max(0, row.findIndex((c) => c.trim() === ""));
    pendingFocus.current = inputId(p, j);
    setFocusTick((t) => t + 1);
  };
  const goNext = () => {
    if (next) go(next);
  };
  const step = (d: number) => {
    const i = pts.findIndex((p) => p.kind === active.kind && p.i === active.i);
    go(pts[(i + d + pts.length) % pts.length]);
  };

  const onInputKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") {
      e.preventDefault();
      goNext();
    }
  };

  const isActive = (p: Pt) => p.kind === active.kind && p.i === active.i;
  const pair = partnerOf(active);
  /** The slot shows a location: outer first, then its inner partner. */
  const slotPts: Pt[] = pair ? (active.kind.endsWith("o") ? [active, pair] : [pair, active]) : [active];

  const readingRow = (p: Pt, opts: { label: string; showNominal?: boolean }) => {
    const inf = info(p);
    const row = readings[p.kind]?.[p.i] ?? ["", "", ""];
    return (
      <div
        key={ptKey(p)}
        className="cs-rrow"
        data-state={inf.state}
        data-active={isActive(p) || undefined}
        onFocus={() => !isActive(p) && setActive(p)}
      >
        <span className="cs-rrow__name">
          <span className={`cs-glyph cs-glyph--${inf.state}`} aria-hidden="true">
            {GLYPH[inf.state]}
          </span>
          <span className="tl-mono tl-small">{opts.label}</span>
        </span>
        {opts.showNominal && <span className="tl-mono tl-small tl-muted">{inf.nominal.toFixed(1)}</span>}
        {row.map((c, j) => (
          <input
            key={j}
            id={inputId(p, j)}
            className="tl-input tl-mono cs-rin"
            inputMode="decimal"
            aria-label={`${ptLabel(p)} reading ${j + 1}, nominal ${inf.nominal.toFixed(1)} mm`}
            aria-invalid={inf.state === "off" || undefined}
            placeholder="—"
            value={c}
            onChange={(e) => onCell(p.kind, p.i, j, e.target.value)}
            onKeyDown={onInputKey}
          />
        ))}
        <span className={`tl-mono tl-small cs-diff cs-diff--${inf.state}`}>
          {inf.state === "off" ? `${diffText(inf)} · check` : diffText(inf)}
        </span>
      </div>
    );
  };

  const activeInfo = info(active);
  const slot = (
    <div className="cs-slot" role="group" aria-label={`Readings for ${ptName(active)}`}>
      <div className="cs-slot__head">
        <b className="tl-mono">{ptName(active)}</b>
        <span className="tl-small tl-muted">
          nominal <span className="tl-mono">{activeInfo.nominal.toFixed(1)} mm</span>
          {pair ? " · outer + inner (the inner cancels flow error)" : " · diagonal, outer only"}
        </span>
      </div>
      <div className="cs-rhead tl-small tl-muted" aria-hidden="true">
        <span />
        <span>Caliper readings, mm (one is enough)</span>
        <span>vs nominal</span>
      </div>
      {slotPts.map((p) => readingRow(p, { label: pair ? (p.kind.endsWith("o") ? "Outer" : "Inner") : ptName(p) }))}
    </div>
  );

  const stepper = (
    <div className="tl-row cs-step">
      <button type="button" className="tl-btn tl-btn--small" onClick={() => step(-1)} aria-label="Previous distance">
        ‹ Prev
      </button>
      <span className="tl-small tl-muted tl-mono">
        {pts.findIndex((p) => isActive(p)) + 1} / {pts.length}
      </span>
      <button type="button" className="tl-btn tl-btn--small" onClick={() => step(1)} aria-label="Next distance">
        Next ›
      </button>
    </div>
  );

  const vb = VIEWBOX[m] ?? [1, 1];
  const starStyle = {
    aspectRatio: `${vb[0]} / ${vb[1]}`,
    "--cs-chip-w": CHIP_PX.w / REF_WIDTH,
    "--cs-chip-h": CHIP_PX.h / REF_WIDTH,
  } as CSSProperties;

  const diagram = (
    <div className="cs-star" data-small={phone || undefined} style={starStyle}>
      {walls && <img className="cs-star__img" src={walls} alt="" />}
      <DimensionOverlay m={m} width={width} pts={slotPts} active={active} />
      {pts.map((p) => {
        const pos = posOf(m, p);
        if (!pos) return null;
        const inf = info(p);
        return (
          <button
            key={ptKey(p)}
            type="button"
            className="cs-pt"
            data-state={inf.state}
            data-inner={p.kind.endsWith("i") || undefined}
            aria-current={isActive(p) || undefined}
            aria-label={`${ptLabel(p)}, nominal ${inf.nominal.toFixed(1)} mm, ${stateText(inf)}`}
            title={`${ptLabel(p)} · ${inf.nominal.toFixed(1)} mm — click to enter readings`}
            style={{ left: `${pos.x}%`, top: `${pos.y}%` }}
            tabIndex={phone ? -1 : 0}
            onFocus={() => setActive(p)}
            onClick={() => go(p)}
          >
            {phone ? null : (
              <>
                <span>{ptName(p)}</span>
                <span className="cs-pt__g" aria-hidden="true">
                  {GLYPH[inf.state]}
                </span>
              </>
            )}
          </button>
        );
      })}
    </div>
  );

  const legend = (
    <ul className="cs-legend tl-small tl-muted" aria-label="Diagram legend">
      <li>
        <span className="cs-key cs-key--outer" aria-hidden="true" /> Outer (solid chip)
      </li>
      <li>
        <span className="cs-key cs-key--inner" aria-hidden="true" /> Inner (dashed chip)
      </li>
    </ul>
  );

  const list = (
    <div className="cs-list" role="group" aria-label="All distances">
      {ROW_KINDS.map(({ kind }) => (
        <div key={kind} className="cs-list__group">
          <b className="tl-small">{KIND_LABEL[kind]}</b>
          <div className="cs-rhead cs-rhead--nom tl-small tl-muted" aria-hidden="true">
            <span />
            <span>nominal</span>
            <span>readings, mm</span>
            <span>vs nominal</span>
          </div>
          {Array.from({ length: rowCount(kind, m) }, (_, i) => readingRow({ kind, i }, { label: ptName({ kind, i }), showNominal: true }))}
        </div>
      ))}
    </div>
  );

  const showList = view === "list";

  /** Every distance at a glance, under the slot: pick one to measure it. */
  const overview = (
    <div className="cs-pts" role="group" aria-label="All distances">
      {pts.map((p) => {
        const inf = info(p);
        return (
          <button
            key={ptKey(p)}
            type="button"
            className="cs-prow"
            data-state={inf.state}
            aria-current={isActive(p) || undefined}
            aria-label={`${ptLabel(p)}, ${stateText(inf)}`}
            onClick={() => go(p)}
          >
            <span className={`cs-glyph cs-glyph--${inf.state}`} aria-hidden="true">
              {GLYPH[inf.state]}
            </span>
            <span>{ptLabel(p)}</span>
            <span className="cs-prow__v">{Number.isFinite(inf.diff) ? `${signed(inf.diff, 2)}` : "—"}</span>
          </button>
        );
      })}
    </div>
  );

  return (
    <section className="tl-sec cs-measure" data-view={view} aria-labelledby="cs-measure-h">
      <div className="cs-mhead">
        <h2 className="tl-h2" id="cs-measure-h">
          Measure
        </h2>
        <span className="tl-small tl-muted" role="status">
          <span className="tl-mono">
            {measured}/{pts.length}
          </span>{" "}
          measured
          {offCount > 0 && <span className="cs-offcount"> · {offCount} over 3 % off</span>}
        </span>
        <span className="cs-mhead__end">
          <button type="button" className="tl-btn tl-btn--small" disabled={!next} onClick={goNext}>
            {next ? `Next unmeasured: ${ptLabel(next)}` : "All measured"}
          </button>
          <span className="cs-seg" role="group" aria-label="Measure view">
            <button type="button" className="cs-seg__b" aria-pressed={!showList} onClick={() => setView("diagram")}>
              Diagram
            </button>
            <button type="button" className="cs-seg__b" aria-pressed={showList} onClick={() => setView("list")}>
              List
            </button>
          </span>
          <label className="cs-cal tl-small">
            Caliper error, mm
            <input className="tl-input tl-mono cs-rin" inputMode="decimal" value={caliperErr} onChange={(e) => onCaliperErr(e.target.value)} />
          </label>
          {measured > 0 && (
            <button type="button" className="tl-btn tl-btn--small" onClick={onClear}>
              Clear all
            </button>
          )}
        </span>
      </div>
      {!phone && (
        <p className="tl-small tl-muted cs-hint">
          Click a distance; Enter jumps to the next empty one. One reading is enough.{" "}
          <span aria-hidden="true">○ empty · ✓ measured · </span>
          <span className="cs-offword">red</span> = over 3 % off.
        </p>
      )}

      <div className="cs-mbody">
        <div className="cs-stage">
          {diagram}
          {legend}
        </div>
        <div className="cs-side">
          {showList ? (
            list
          ) : (
            <>
              {slot}
              {phone ? stepper : overview}
            </>
          )}
        </div>
      </div>
    </section>
  );
}
