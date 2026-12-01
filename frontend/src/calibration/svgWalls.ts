/**
 * Test helper: the straight edges of a diagram's wall geometry (every drawn path outside
 * <defs> without an arrow marker), in viewBox units, curves flattened. Handles the path
 * commands and transforms those Inkscape files use.
 */
import { wallsOnly } from "./calistarSvg";

type M = [number, number, number, number, number, number];
type P = [number, number];
const I: M = [1, 0, 0, 1, 0, 0];

const mul = (a: M, b: M): M => [
  a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1],
  a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3],
  a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5],
];

function transform(text: string): M {
  let m = I;
  for (const [, fn, args] of text.matchAll(/(\w+)\(([^)]*)\)/g)) {
    const v = args.trim().split(/[ ,]+/).map(Number);
    if (fn === "translate") m = mul(m, [1, 0, 0, 1, v[0], v[1] ?? 0]);
    else if (fn === "matrix") m = mul(m, v as M);
    else if (fn === "rotate") {
      const a = (v[0] * Math.PI) / 180, [cx, cy] = [v[1] ?? 0, v[2] ?? 0];
      m = mul(mul(mul(m, [1, 0, 0, 1, cx, cy]), [Math.cos(a), Math.sin(a), -Math.sin(a), Math.cos(a), 0, 0]), [1, 0, 0, 1, -cx, -cy]);
    }
    else throw new Error(`unhandled transform ${fn}`);
  }
  return m;
}

function flatten(d: string): P[][] {
  const tok = d.match(/[A-Za-z]|-?(?:\d+\.?\d*|\.\d+)(?:e-?\d+)?/g) ?? [];
  const out: P[][] = [];
  let i = 0, cmd = "", cur: P = [0, 0], start: P = [0, 0], poly: P[] = [], last: P | null = null;
  const n = () => Number(tok[i++]);
  while (i < tok.length) {
    if (/^[A-Za-z]$/.test(tok[i])) cmd = tok[i++];
    const c = cmd.toUpperCase();
    const rel = cmd !== c;
    const pt = (): P => {
      const x = n(), y = n();
      return rel ? [x + cur[0], y + cur[1]] : [x, y];
    };
    if (c === "C" || c === "S" || c === "Q") {
      let p1: P, p2: P, p3: P;
      if (c === "C") [p1, p2, p3] = [pt(), pt(), pt()];
      else if (c === "S") {
        p1 = last ? [2 * cur[0] - last[0], 2 * cur[1] - last[1]] : cur;
        [p2, p3] = [pt(), pt()];
      } else {
        const q = pt();
        p3 = pt();
        p1 = [cur[0] + (2 / 3) * (q[0] - cur[0]), cur[1] + (2 / 3) * (q[1] - cur[1])];
        p2 = [p3[0] + (2 / 3) * (q[0] - p3[0]), p3[1] + (2 / 3) * (q[1] - p3[1])];
      }
      for (let k = 1; k <= 24; k++) {
        const t = k / 24, s = 1 - t;
        const at = (j: 0 | 1) => s ** 3 * cur[j] + 3 * s * s * t * p1[j] + 3 * s * t * t * p2[j] + t ** 3 * p3[j];
        poly.push([at(0), at(1)]);
      }
      cur = p3;
      last = p2;
      continue;
    }
    last = null;
    if (c === "M") {
      if (poly.length > 1) out.push(poly);
      cur = start = pt();
      poly = [cur];
      cmd = rel ? "l" : "L";
    } else if (c === "L") poly.push((cur = pt()));
    else if (c === "H") {
      const x = n();
      poly.push((cur = [rel ? x + cur[0] : x, cur[1]]));
    } else if (c === "V") {
      const y = n();
      poly.push((cur = [cur[0], rel ? y + cur[1] : y]));
    } else if (c === "Z") {
      poly.push((cur = start));
      out.push(poly);
      poly = [cur];
    } else throw new Error(`unhandled path command ${cmd}`);
  }
  if (poly.length > 1) out.push(poly);
  return out;
}

export function wallEdges(svg: string): [number, number, number, number][] {
  const body = wallsOnly(svg).replace(/<defs\b[\s\S]*?<\/defs>/, "");
  const edges: [number, number, number, number][] = [];
  const stack: M[] = [I];
  for (const [tag, close, name, selfClosed] of body.matchAll(/<(\/?)(g|path)\b[^>]*?(\/?)>/g)) {
    if (close) {
      if (name === "g") stack.pop();
      continue;
    }
    const m = mul(stack[stack.length - 1], transform(/\stransform="([^"]*)"/.exec(tag)?.[1] ?? ""));
    if (name === "g") {
      if (!selfClosed) stack.push(m);
      continue;
    }
    for (const poly of flatten(/\sd="([^"]*)"/.exec(tag)![1])) {
      const q = poly.map(([x, y]): P => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]);
      for (let k = 1; k < q.length; k++) edges.push([...q[k - 1], ...q[k]]);
    }
  }
  return edges;
}
