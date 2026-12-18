import { useEffect, useMemo, useRef, useState } from "react";
import { decode, timeline, type Toolpath } from "gcode-gpu";
import { getBytesWithHeaders } from "../../api/client";
import { usePhone } from "../../hooks/useMediaQuery";
import Range from "../../ui/Range";
import Select from "../../ui/Select";
import NavCube from "./NavCube";
import { endOfLayer, layerAt, layersOf, type Bed, type Layers } from "./meta";
import { clock, duration, sample, timeAt, type Path } from "./playback";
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
  /** Where the file's toolpath is (a `…/toolpath` endpoint); null while that isn't known. */
  url: string | null;
  /** A problem finding the file, shown instead of the view. */
  error?: string;
  /** Used when the file names no bed of its own. */
  bed?: Bed | null;
  /** Given for a running print: the view can follow it. */
  live?: Follow | null;
  /** A Library 3MF's sliced plates, once its toolpath is in. */
  onPlates?: (plates: number[]) => void;
}

interface Loaded {
  url: string;
  toolpath: Toolpath;
  layers: Layers;
  path: Path;
}

const NO_LAYERS: Layers = { heights: [], marks: [] };
const NO_PATH: Path = { time: new Float64Array(), end: new Float64Array(), xyz: new Float32Array() };

/** The G-code drawn layer by layer, with its controls. Fills its parent. */
export default function GcodeView({ url, error: findError, bed, live, onPlates }: Props) {
  const phone = usePhone();
  const host = useRef<HTMLDivElement>(null);
  const stage = useRef<GcodeStage | null>(null);
  const [loaded, setLoaded] = useState<Loaded | null>(null);
  const [loadError, setLoadError] = useState("");
  const [ready, setReady] = useState(false);
  const [error, setError] = useState("");
  const [layer, setLayer] = useState<number | null>(null);
  const [travels, setTravels] = useState(false);
  const [follow, setFollow] = useState(true);
  const [colour, setColour] = useState<ColourMode>(() => (localStorage.getItem(COLOUR_KEY) as ColourMode) || "feature");
  const current = loaded && loaded.url === url ? loaded : null;
  const toolpath = current?.toolpath ?? null;
  const read = current?.layers ?? NO_LAYERS;
  const layers = read.heights;
  const path = current?.path ?? NO_PATH;
  const size = toolpath?.header.file_size ?? 0;
  const total = duration(path);

  const platesRef = useRef(onPlates);
  platesRef.current = onPlates;
  useEffect(() => {
    if (!url) return;
    const abort = new AbortController();
    setLoadError("");
    getBytesWithHeaders(url, abort.signal)
      .then(({ bytes, headers }) => {
        const toolpath = decode(bytes);
        platesRef.current?.((headers.get("x-plates") ?? "").split(",").filter(Boolean).map(Number));
        setLoaded({ url, toolpath, layers: layersOf(toolpath.header.marks), path: timeline(toolpath) });
      })
      .catch((e: unknown) => {
        if (!abort.signal.aborted) setLoadError(e instanceof Error ? e.message : String(e));
      });
    return () => abort.abort();
  }, [url]);
  // Seconds into the played-back print; null shows the whole file.
  const [time, setTime] = useState<number | null>(null);
  const [playing, setPlaying] = useState(false);
  const [speed, setSpeed] = useState(10);
  const [view, setView] = useState({ alpha: -Math.PI / 2, beta: Math.PI / 4 });

  // What a new stage starts with; later changes go to the stage itself.
  const start = useRef({ colour, travels, bed });
  start.current = { colour, travels, bed };

  useEffect(() => {
    // Not ready between files, so the next stage gets the view's state again.
    if (!toolpath || !host.current) return setReady(false);
    let gone = false;
    setReady(false);
    setError("");
    setLayer(null);
    setTime(null);
    setPlaying(false);
    try {
      stage.current = createGcodeStage(host.current, toolpath, {
        bed: start.current.bed ?? null,
        colour: start.current.colour,
        travels: start.current.travels,
        onView: (alpha, beta) =>
          !gone && setView((v) => (Math.abs(v.alpha - alpha) + Math.abs(v.beta - beta) < 0.002 ? v : { alpha, beta })),
      });
      setReady(true);
    } catch (e) {
      console.error(e);
      setError("The G-code could not be drawn. This needs a browser with WebGL2.");
    }
    return () => {
      gone = true;
      stage.current?.dispose();
      stage.current = null;
    };
  }, [toolpath]);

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
    if (time !== null) return seek(timeAt(path, endOfLayer(read, n, size)));
    const next = n >= layers.length ? null : n;
    setLayer(next);
  };

  const pickColour = (mode: ColourMode) => {
    setColour(mode);
    localStorage.setItem(COLOUR_KEY, mode);
    stage.current?.setColour(mode);
  };

  const problem = findError || loadError || error;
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
        {ready && current && !problem && <NavCube alpha={view.alpha} beta={view.beta} onLook={(n) => stage.current?.look(n)} />}
        {problem ? (
          <p className="gv__note" role="alert">
            {problem}
          </p>
        ) : !ready || !current ? (
          <p className="gv__note" role="status">
            {toolpath ? "Drawing…" : "Loading G-code…"}
          </p>
        ) : null}
      </div>
      <div className="gv__controls">
        <label className="gv__layer">
          <span>
            Layer {shown} / {layers.length}
          </span>
          <Range
            min={1}
            max={Math.max(1, layers.length)}
            value={Math.max(1, shown)}
            disabled={!ready || layers.length < 2}
            onChange={pickLayer}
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
          <Range
            min={0}
            max={total || 1}
            step="any"
            value={time ?? total}
            disabled={!ready || !total}
            onChange={seek}
            aria-label="Playback position"
          />
          <span className="gv__clock">
            {clock(time ?? total)} / {clock(total)}
          </span>
          <Select
            size="sm"
            value={speed}
            onChange={setSpeed}
            aria-label="Playback speed"
            options={SPEEDS.map((s) => ({ value: s, label: `${s}×` }))}
          />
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
