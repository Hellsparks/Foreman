/**
 * Playing a file through: where the nozzle is after so many seconds of moves. The
 * moves come from the toolpath (`timeline` in gcode-gpu): timed by length and feed,
 * without acceleration or heating, so it runs a little faster than a printer.
 */

export interface Path {
  /** Seconds of moving done when each move ends. */
  time: Float64Array;
  /** A byte position past each move's line start: read this far, the move is done. */
  end: Float64Array;
  /** Where each move ends: x, y, z. */
  xyz: Float32Array;
}

export interface Sample {
  position: number;
  xyz: [number, number, number];
}

export const duration = (path: Path) => (path.time.length ? path.time[path.time.length - 1] : 0);

/** The first index whose value is at least `value`; the length if none is. */
function search(values: Float64Array, value: number): number {
  let low = 0;
  let high = values.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (values[mid] < value) low = mid + 1;
    else high = mid;
  }
  return low;
}

/** The nozzle `t` seconds in; the file is read as far as the last finished move. */
export function sample(path: Path, t: number): Sample | null {
  const n = path.time.length;
  if (!n) return null;
  const i = Math.min(search(path.time, t), n - 1);
  const to = (axis: number) => path.xyz[i * 3 + axis];
  const from = (axis: number) => (i ? path.xyz[(i - 1) * 3 + axis] : to(axis));
  const begun = i ? path.time[i - 1] : 0;
  const part = path.time[i] > begun ? Math.min(1, Math.max(0, (t - begun) / (path.time[i] - begun))) : 1;
  const mix = (axis: number) => from(axis) + (to(axis) - from(axis)) * part;
  const read = part >= 1 ? i : i - 1;
  return { position: read >= 0 ? path.end[read] : 0, xyz: [mix(0), mix(1), mix(2)] };
}

/** The seconds in when the file has been read up to byte `position`. */
export function timeAt(path: Path, position: number): number {
  const i = search(path.end, position + 1) - 1;
  return i >= 0 ? path.time[i] : 0;
}

export function clock(seconds: number): string {
  const s = Math.round(seconds);
  const two = (v: number) => String(v).padStart(2, "0");
  const h = Math.floor(s / 3600);
  const rest = `${two(Math.floor(s / 60) % 60)}:${two(s % 60)}`;
  return h ? `${h}:${rest}` : rest;
}
