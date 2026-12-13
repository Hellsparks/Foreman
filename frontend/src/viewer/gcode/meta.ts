/** What the G-code view reads from the file itself: layers, filament colours, bed. */

export interface Bed {
  x: [number, number];
  y: [number, number];
}

/** The slicer writes its settings at the start (Orca, Bambu) or the end (Prusa). */
function settings(text: string, keys: string[]): string | null {
  const parts = [text.slice(0, 100_000), text.slice(-200_000)];
  for (const key of keys) {
    const line = new RegExp(`^; *${key} *= *(.*)$`, "m");
    for (const part of parts) {
      const value = line.exec(part)?.[1]?.trim();
      if (value) return value;
    }
  }
  return null;
}

export function filamentColours(text: string): string[] {
  // PrusaSlicer may write `extruder_colour = "";""` and the real ones as filament_colour.
  for (const key of ["extruder_colour", "filament_colour"]) {
    const colours = (settings(text, [key]) ?? "")
      .split(/[;,]/)
      .map((c) => c.replace(/"/g, "").trim().slice(0, 7))
      .filter((c) => /^#[0-9a-f]{6}$/i.test(c));
    if (colours.length) return colours;
  }
  return [];
}

export function bedFrom(text: string): Bed | null {
  const value = settings(text, ["printable_area", "bed_shape"]);
  const points = (value ?? "").split(",").map((p) => p.split("x").map(Number));
  if (points.length < 3 || points.some((p) => p.length !== 2 || !p.every(Number.isFinite))) return null;
  const span = (i: number): [number, number] => [Math.min(...points.map((p) => p[i])), Math.max(...points.map((p) => p[i]))];
  return { x: span(0), y: span(1) };
}

export interface Layers {
  /** The Z heights something is printed at, ascending: the steps of the layer slider. */
  heights: number[];
  /** Where in the file printing moves to another height, in file order. */
  marks: { at: number; z: number }[];
}

export function readLayers(text: string): Layers {
  const marks: Layers["marks"] = [];
  let relative = false;
  let z = 0;
  let start = 0;
  while (start < text.length) {
    let end = text.indexOf("\n", start);
    if (end < 0) end = text.length;
    if (text[start] === "G") {
      const line = text.slice(start, end).split(";")[0];
      if (/^G9[01]\b/.test(line)) {
        relative = line[2] === "1";
      } else if (/^G[0-3] /.test(line)) {
        const move = / Z(-?[\d.]+)/.exec(line);
        if (move) z = relative ? z + Number(move[1]) : Number(move[1]);
        if (/ E[\d.]*[1-9]/.test(line) && / [XY]/.test(line)) {
          const height = Math.round(z * 1000) / 1000;
          if (height > 0 && marks[marks.length - 1]?.z !== height) marks.push({ at: start, z: height });
        }
      }
    }
    start = end + 1;
  }
  return { heights: [...new Set(marks.map((m) => m.z))].sort((a, b) => a - b), marks };
}

/**
 * The 1-based layer being printed once the file is read up to byte `position`;
 * 0 before the first. Read from the file, so heating and Z hops don't count.
 */
export function layerAt({ heights, marks }: Layers, position: number): number {
  let low = 0;
  let high = marks.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (marks[mid].at <= position) low = mid + 1;
    else high = mid;
  }
  return low === 0 ? 0 : heights.indexOf(marks[low - 1].z) + 1;
}

/** The byte position where layer `n` (1-based) is done; `size` if it is the last. */
export function endOfLayer({ heights, marks }: Layers, n: number, size: number): number {
  const first = marks.findIndex((m) => m.z === heights[n - 1]);
  if (first < 0) return size;
  return marks.slice(first + 1).find((m) => m.z !== heights[n - 1])?.at ?? size;
}
