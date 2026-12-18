/** Reads the binary toolpath the Rust side writes (see README.md). No copying: the
 * record blocks are views into the buffer, ready for WebGL. */

export const RECORD_BYTES = 40;
export const KIND_TRAVEL = 0x10;

export interface Header {
  version: number;
  record_bytes: number;
  /** Records in each block: extrusion lines, extrusion arcs, travels. */
  lines: number;
  arcs: number;
  travels: number;
  file_size: number;
  /** G2/G3 lines in the file. */
  arc_lines: number;
  /** Box around every extrusion, in mm. */
  min: [number, number, number];
  max: [number, number, number];
  /** Slowest and fastest extrusion, mm/s. */
  feed_range: [number, number];
  tools: number;
  /** Filament colours from the slicer's settings, `#rrggbb`, by tool. */
  tool_colours: string[];
  /** Feature names by number (the low four bits of a record's kind). */
  features: string[];
  /** Heights with extrusions on them, lowest first. */
  layers: number[];
}

export interface Toolpath {
  header: Header;
  lines: Uint8Array;
  arcs: Uint8Array;
  travels: Uint8Array;
}

export function decode(buffer: ArrayBuffer): Toolpath {
  const view = new DataView(buffer);
  const magic = String.fromCharCode(...new Uint8Array(buffer, 0, 4));
  if (magic !== "GGPU") throw new Error("not a gcode-gpu toolpath");
  const version = view.getUint32(4, true);
  if (version !== 1) throw new Error(`toolpath version ${version} is not supported`);
  const length = view.getUint32(8, true);
  const header = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, 12, length))) as Header;
  let at = Math.ceil((12 + length) / 8) * 8;
  const block = (count: number) => {
    const bytes = new Uint8Array(buffer, at, count * RECORD_BYTES);
    at += count * RECORD_BYTES;
    return bytes;
  };
  const lines = block(header.lines);
  const arcs = block(header.arcs);
  const travels = block(header.travels);
  return { header, lines, arcs, travels };
}
