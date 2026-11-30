/**
 * The bundled CaliStar diagrams carry their own labels: text (x1, y1, D1, the
 * Inner/Outer legend) and the arrows those labels belong to. The measure panel draws
 * its own chips, legend and dimension lines, so only the wall geometry is shown
 * (docs/08 "Labels and measurement guides"). Applied at render time: the bundled
 * files stay unmodified.
 */
export function wallsOnly(svg: string): string {
  return (
    svg
      .replace(/<text\b[^>]*?\/>/g, "")
      .replace(/<text\b[\s\S]*?<\/text>/g, "")
      // The annotation arrows are the paths that carry an arrow-head marker.
      .replace(/<path\b[^>]*?\/>/g, (p) => (/marker-start\s*:\s*url/.test(p) ? "" : p))
  );
}

export const svgDataUrl = (svg: string): string => `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
