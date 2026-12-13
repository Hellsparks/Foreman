import { useEffect, useMemo, useRef, useState } from "react";
import { usePhone } from "../../hooks/useMediaQuery";
import { bedFrom, filamentColours, layerAt, readLayers, type Bed } from "./meta";
import { createGcodeStage, type ColourMode, type Follow, type GcodeStage } from "./stage";
import "./GcodeView.css";

const COLOUR_KEY = "foreman.gcode.colour";
const COLOURS: [ColourMode, string][] = [
  ["feature", "Feature"],
  ["filament", "Filament"],
  ["speed", "Speed"],
];

interface Props {
  /** The G-code; null while it is being fetched. */
  text: string | null;
  error?: string;
  /** Used when the file names no bed of its own. */
  bed?: Bed | null;
  /** Given for a running print: the view can follow it. */
  live?: Follow | null;
}

/** The G-code drawn layer by layer, with its controls. Fills its parent. */
export default function GcodeView({ text, error: loadError, bed, live }: Props) {
  const phone = usePhone();
  const host = useRef<HTMLDivElement>(null);
  const stage = useRef<GcodeStage | null>(null);
  const [ready, setReady] = useState(false);
  const [progress, setProgress] = useState(0);
  const [error, setError] = useState("");
  const [layer, setLayer] = useState<number | null>(null);
  const [travels, setTravels] = useState(false);
  const [follow, setFollow] = useState(true);
  const [colour, setColour] = useState<ColourMode>(() => (localStorage.getItem(COLOUR_KEY) as ColourMode) || "feature");
  const read = useMemo(() => readLayers(text ?? ""), [text]);
  const layers = read.heights;

  // What a new stage starts with; later changes go to the stage itself.
  const start = useRef({ colour, travels, bed });
  start.current = { colour, travels, bed };

  useEffect(() => {
    if (text === null || !host.current) return;
    let gone = false;
    setReady(false);
    setProgress(0);
    setError("");
    setLayer(null);
    createGcodeStage(host.current, text, {
      bed: bedFrom(text) ?? start.current.bed ?? { x: [0, 250], y: [0, 250] },
      filament: filamentColours(text),
      colour: start.current.colour,
      travels: start.current.travels,
      phone: window.matchMedia("(max-width: 759px)").matches,
      onProgress: (f) => !gone && setProgress(Math.round(f * 100)),
    })
      .then((s) => {
        if (gone) return s.dispose();
        stage.current = s;
        setReady(true);
      })
      .catch((e: unknown) => {
        console.error(e);
        if (!gone) setError("The G-code could not be drawn. This needs a browser with WebGL.");
      });
    return () => {
      gone = true;
      stage.current?.dispose();
      stage.current = null;
    };
  }, [text]);

  const following = follow && !!live;
  const position = live?.position;
  const x = live?.xyz?.[0];
  const y = live?.xyz?.[1];
  const z = live?.xyz?.[2];
  useEffect(() => {
    if (!ready) return;
    const xyz: Follow["xyz"] = x === undefined || y === undefined || z === undefined ? null : [x, y, z];
    stage.current?.follow(following && position !== undefined ? { position, xyz } : null);
  }, [ready, following, position, x, y, z]);

  const pickLayer = (n: number) => {
    const next = n >= layers.length ? null : n;
    setLayer(next);
    stage.current?.setTop(next === null ? null : layers[next - 1]);
  };

  const pickColour = (mode: ColourMode) => {
    setColour(mode);
    localStorage.setItem(COLOUR_KEY, mode);
    if (!ready) return;
    setReady(false);
    setProgress(0);
    const s = stage.current;
    void s?.setColour(mode).then(() => stage.current === s && setReady(true));
  };

  const problem = loadError || error;
  const printing = live ? layerAt(read, live.position) : 0;

  return (
    <div className={`gv${phone ? " gv--phone" : ""}`}>
      <div className="gv__stage">
        <div ref={host} className="gv__canvas" />
        {problem ? (
          <p className="gv__note" role="alert">
            {problem}
          </p>
        ) : !ready ? (
          <p className="gv__note" role="status">
            {text === null ? "Loading G-code…" : `Drawing… ${progress}%`}
          </p>
        ) : null}
      </div>
      <div className="gv__controls">
        <label className="gv__layer">
          <span>
            Layer {layer ?? layers.length} / {layers.length}
          </span>
          <input
            type="range"
            min={1}
            max={Math.max(1, layers.length)}
            value={layer ?? Math.max(1, layers.length)}
            disabled={!ready || layers.length < 2}
            onChange={(e) => pickLayer(Number(e.target.value))}
            aria-label="Top layer shown"
          />
        </label>
        <div className="gv__buttons">
          {live && (
            <button type="button" className="ui-btn ui-btn--small" aria-pressed={follow} onClick={() => setFollow((v) => !v)}>
              Follow print
            </button>
          )}
          <div className="gv__group" role="group" aria-label="Colour by">
            {COLOURS.map(([mode, label]) => (
              <button key={mode} type="button" className="ui-btn ui-btn--small" aria-pressed={colour === mode} disabled={!ready} onClick={() => pickColour(mode)}>
                {label}
              </button>
            ))}
          </div>
          <button
            type="button"
            className="ui-btn ui-btn--small"
            aria-pressed={travels}
            disabled={!ready}
            onClick={() => {
              setTravels(!travels);
              stage.current?.setTravels(!travels);
            }}
          >
            Travels
          </button>
          <button type="button" className="ui-btn ui-btn--small" disabled={!ready} onClick={() => stage.current?.resetView()}>
            Reset view
          </button>
          {following && printing > 0 && (
            <span className="gv__now" role="status">
              Printing layer {printing}
            </span>
          )}
        </div>
      </div>
    </div>
  );
}
