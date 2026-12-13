import { useEffect, useMemo, useRef, useState } from "react";
import { usePhone } from "../../hooks/useMediaQuery";
import NavCube from "./NavCube";
import { bedFrom, endOfLayer, filamentColours, layerAt, readLayers, type Bed } from "./meta";
import { clock, duration, readPath, sample, timeAt } from "./playback";
import { createGcodeStage, type ColourMode, type Follow, type GcodeStage } from "./stage";
import "./GcodeView.css";

const COLOUR_KEY = "foreman.gcode.colour";
const SPEEDS = [1, 2, 5, 10, 50, 100, 500];
const TICK_MS = 100;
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
  const path = useMemo(() => readPath(text ?? ""), [text]);
  const total = duration(path);
  // Seconds into the played-back print; null shows the whole file.
  const [time, setTime] = useState<number | null>(null);
  const [playing, setPlaying] = useState(false);
  const [speed, setSpeed] = useState(10);
  const [view, setView] = useState({ alpha: -Math.PI / 2, beta: Math.PI / 4 });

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
    setTime(null);
    setPlaying(false);
    createGcodeStage(host.current, text, {
      bed: bedFrom(text) ?? start.current.bed ?? { x: [0, 250], y: [0, 250] },
      filament: filamentColours(text),
      colour: start.current.colour,
      travels: start.current.travels,
      phone: window.matchMedia("(max-width: 759px)").matches,
      onProgress: (f) => !gone && setProgress(Math.round(f * 100)),
      onView: (alpha, beta) =>
        !gone && setView((v) => (Math.abs(v.alpha - alpha) + Math.abs(v.beta - beta) < 0.002 ? v : { alpha, beta })),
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

  useEffect(() => {
    if (!playing) return;
    let last = performance.now();
    const timer = window.setInterval(() => {
      const now = performance.now();
      const passed = ((now - last) / 1000) * speed;
      last = now;
      setTime((t) => Math.min(total, (t ?? 0) + passed));
    }, TICK_MS);
    return () => window.clearInterval(timer);
  }, [playing, speed, total]);
  useEffect(() => {
    if (playing && time !== null && time >= total) setPlaying(false);
  }, [playing, time, total]);

  const played = useMemo(() => (time === null ? null : sample(path, time)), [path, time]);
  const following = follow && !!live && time === null;
  const position = live?.position;
  const x = live?.xyz?.[0];
  const y = live?.xyz?.[1];
  const z = live?.xyz?.[2];
  useEffect(() => {
    if (!ready) return;
    const xyz: Follow["xyz"] = x === undefined || y === undefined || z === undefined ? null : [x, y, z];
    // Klipper reads a little ahead of the nozzle.
    const at = following && position !== undefined ? { position: Math.max(0, position - 350), xyz } : played;
    stage.current?.follow(at);
  }, [ready, following, played, position, x, y, z]);

  /** Play back from `t` seconds in; the whole file is drawn again from there. */
  const seek = (t: number) => {
    setFollow(false);
    setLayer(null);
    setTime(t);
  };
  const play = () => {
    if (playing) return setPlaying(false);
    seek(time === null || time >= total ? 0 : time);
    setPlaying(true);
  };
  const stop = () => {
    setPlaying(false);
    setTime(null);
  };

  const pickLayer = (n: number) => {
    // While playing back, the slider moves through the print instead of cutting it.
    if (time !== null) return seek(timeAt(path, endOfLayer(read, n, text?.length ?? 0)));
    const next = n >= layers.length ? null : n;
    setLayer(next);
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
  const shown = played ? Math.max(1, layerAt(read, played.position)) : (layer ?? layers.length);
  // Cut the view above the layer: the one picked, or the one being played back.
  const top = played ? layers[shown - 1] : layer === null ? undefined : layers[layer - 1];
  useEffect(() => {
    if (ready) stage.current?.setTop(top ?? null);
  }, [ready, top]);


  return (
    <div className={`gv${phone ? " gv--phone" : ""}`}>
      <div className="gv__stage">
        <div ref={host} className="gv__canvas" />
        {ready && !problem && <NavCube alpha={view.alpha} beta={view.beta} onLook={(n) => stage.current?.look(n)} />}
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
            Layer {shown} / {layers.length}
          </span>
          <input
            type="range"
            min={1}
            max={Math.max(1, layers.length)}
            value={Math.max(1, shown)}
            disabled={!ready || layers.length < 2}
            onChange={(e) => pickLayer(Number(e.target.value))}
            aria-label="Top layer shown"
          />
        </label>
        <div className="gv__transport" role="group" aria-label="Playback">
          <button type="button" className="ui-btn ui-btn--small" disabled={!ready || !total} onClick={play}>
            {playing ? "Pause" : "Play"}
          </button>
          <button type="button" className="ui-btn ui-btn--small" disabled={!ready || time === null} onClick={stop}>
            Stop
          </button>
          <input
            type="range"
            min={0}
            max={total || 1}
            step="any"
            value={time ?? total}
            disabled={!ready || !total}
            onChange={(e) => seek(Number(e.target.value))}
            aria-label="Playback position"
          />
          <span className="gv__clock">
            {clock(time ?? total)} / {clock(total)}
          </span>
          <select value={speed} onChange={(e) => setSpeed(Number(e.target.value))} aria-label="Playback speed">
            {SPEEDS.map((s) => (
              <option key={s} value={s}>
                {s}×
              </option>
            ))}
          </select>
        </div>
        <div className="gv__buttons">
          {live && (
            <button type="button" className="ui-btn ui-btn--small" aria-pressed={following} onClick={() => {
                stop();
                setFollow(!following);
              }}
            >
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
