/** The layers of a toolpath, for the layer slider and "printing layer N". */

export interface Bed {
  x: [number, number];
  y: [number, number];
}

export interface Layers {
  /** The Z heights something is printed at, ascending: the steps of the layer slider. */
  heights: number[];
  /** Where in the file printing moves to another height, in file order. */
  marks: { at: number; z: number }[];
}

/**
 * From the toolpath header's `marks` (byte offset, height, byte offset, height, …).
 * Heights are rounded to 1 µm so the marks and the slider's steps compare equal.
 */
export function layersOf(flat: number[]): Layers {
  const marks: Layers["marks"] = [];
  for (let i = 0; i + 1 < flat.length; i += 2) {
    const z = Math.round(flat[i + 1] * 1000) / 1000;
    if (z > 0 && marks[marks.length - 1]?.z !== z) marks.push({ at: flat[i], z });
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
