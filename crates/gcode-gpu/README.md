# gcode-gpu

A G-code viewer built the way games draw: the file is read once, in Rust, into
compact binary move records, and the browser uploads those as they are to the GPU.
Each move is one instance of a small bead mesh, and the vertex shader builds the
bead in place. G2/G3 arcs stay one record each, and the shader draws them along the
true circle, with just enough pieces to stay within a set tolerance (0.005 mm by
default). What is printed, the height cut, the ghost and the colour mode are
uniforms, so moving a slider costs nothing.

It has two halves:

- `src/` (Rust): `parse(&[u8]) -> Toolpath` and `encode(&Toolpath) -> Vec<u8>`.
  No dependencies.
- `web/src/` (TypeScript, WebGL2): `decode(ArrayBuffer)` and `GcodeViewer`.
  No dependencies.

`demo/` is a dead simple test app. `src/bin/demo.rs` is its server: it serves the
page and turns an uploaded file into the binary format.

## Try it

```bash
bash scripts/gcode-gpu-demo.sh serve
```

Then open http://127.0.0.1:9300 and drop a `.gcode` file on it.

```bash
bash scripts/gcode-gpu-demo.sh check a.gcode b.gcode
```

`check` runs a headless browser that prints timings as JSON and saves screenshots
in `.dev-logs/gcode-gpu/`.

```bash
bash scripts/gcode-gpu-demo.sh bench a.gcode
```

`bench` times the Rust parse only.

Without bash:

```bash
cargo build --release --manifest-path crates/gcode-gpu/Cargo.toml
```

```bash
frontend/node_modules/.bin/vite build crates/gcode-gpu/demo
```

The demo server binary then serves the built page.

## The binary format (version 1)

All numbers are little-endian.

| Bytes | What |
|---|---|
| 0–3 | `GGPU` |
| 4–7 | version, u32 (1) |
| 8–11 | header length in bytes, u32 |
| 12– | header, UTF-8 JSON (fields in `web/src/format.ts`) |
| … | zero padding to a multiple of 8 |
| … | records: `lines` extrusion lines, then `arcs` extrusion arcs, then `travels` travels |

Each record is 40 bytes:

| Offset | Type | What |
|---|---|---|
| 0 | f32 × 3 | start X, Y, Z (mm; Z is the nozzle height) |
| 12 | f32 × 3 | end X, Y, Z |
| 24 | f32 | sweep: radians around the arc's centre, + counter-clockwise, 0 for straight. At most a quarter turn (longer arcs are split), so the centre follows from start, end and sweep |
| 28 | u32 | byte offset of the move's line in the file (printed once a printer reads past it) |
| 32 | u16 | width, µm |
| 34 | u16 | layer height, µm |
| 36 | u16 | feed, mm/s |
| 38 | u8 | tool |
| 39 | u8 | low 4 bits: feature (header `features`), 0x10: travel |

The parser reads G0–G3 (I/J and R arcs, helical Z), G20/G21, G28, G90/G91, G92,
M82/M83 and `T<n>`. It also reads the feature, width and height comments of Orca,
Bambu Studio, PrusaSlicer, SuperSlicer and Cura, plus `filament_colour` and
`filament_diameter`. When a file has no width comments, the width comes from the
extruded volume.
