/** Playing a file through: where the nozzle is after so many seconds of moves. */

export interface Path {
  /** Seconds of moving done when each move ends. */
  time: Float64Array;
  /** Byte position in the file just past each move's line. */
  end: Float64Array;
  /** Where each move ends: x, y, z. */
  xyz: Float32Array;
}

export interface Sample {
  position: number;
  xyz: [number, number, number];
}

/**
 * Every G0–G3 move, timed by its distance and feed rate. Acceleration and heating
 * are left out, so it runs a little faster than a printer; an arc counts as its chord.
 */
export function readPath(text: string): Path {
  const time: number[] = [];
  const end: number[] = [];
  const xyz: number[] = [];
  const at = [0, 0, 0];
  let relative = false;
  let feed = 3000; // mm/min until the file says
  let elapsed = 0;
  let start = 0;
  while (start < text.length) {
    let stop = text.indexOf("\n", start);
    if (stop < 0) stop = text.length;
    if (text[start] === "G") {
      const line = text.slice(start, stop).split(";")[0];
      if (/^G9[01]\b/.test(line)) {
        relative = line[2] === "1";
      } else if (/^G[0-3] /.test(line)) {
        let square = 0;
        let moves = false;
        for (let axis = 0; axis < 3; axis++) {
          const word = [/ X(-?[\d.]+)/, / Y(-?[\d.]+)/, / Z(-?[\d.]+)/][axis].exec(line);
          if (!word) continue;
          const to = relative ? at[axis] + Number(word[1]) : Number(word[1]);
          square += (to - at[axis]) ** 2;
          at[axis] = to;
          moves = true;
        }
        const f = / F([\d.]+)/.exec(line);
        if (f && Number(f[1]) > 0) feed = Number(f[1]);
        if (moves) {
          elapsed += Math.sqrt(square) / (feed / 60);
          time.push(elapsed);
          end.push(stop + 1);
          xyz.push(at[0], at[1], at[2]);
        }
      }
    }
    start = stop + 1;
  }
  return { time: Float64Array.from(time), end: Float64Array.from(end), xyz: Float32Array.from(xyz) };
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
