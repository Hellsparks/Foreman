/**
 * Geometry of the bundled CaliStar diagrams (public/calistar/meas_pts_{m}.svg), in each
 * file's viewBox units. Derived once from the SVG paths, not placed by hand; the tests
 * re-check it against those files.
 *
 * `CHIPS`: centre of each distance's chip, in empty space next to the face it names and
 * clear of every wall and every other chip. One chip per distance, on the upper/right copy
 * (yi5 of the 5-point star sits at the lower end: its upper cell is shared with xi5).
 *
 * There is one diagram per point count, so star sizes with the same m share a table.
 */

/** Diagram width in CSS px that chip sizes (and the layout) are designed around. */
export const REF_WIDTH = 520;
/** Chip box at REF_WIDTH; it scales with the diagram, so spacing holds at any width. */
export const CHIP_PX = { w: 24, h: 16 } as const;

export const VIEWBOX: Record<number, readonly [number, number]> = {
  2: [139.17381, 139.17381],
  3: [139.17381, 139.17381],
  4: [139.17381, 139.17381],
  5: [166.46927, 166.28166],
};

// prettier-ignore
export const CHIPS: Record<number, Record<string, readonly [number, number]>> = {
  2: { d10: [119.97, 27.97], d20: [19.21, 28.67], xi0: [123.45, 60.68], xi1: [93.94, 60.68], xo0: [135.44, 78.08], xo1: [105.63, 78.08], yi0: [82.25, 17.81], yi1: [82.11, 47.46], yo0: [60.26, 5.01], yo1: [60.26, 35.21] },
  3: { d10: [120.94, 28.39], d11: [108.04, 44.18], d20: [16.00, 31.31], d21: [31.26, 43.93], xi0: [124.42, 65.41], xi1: [104.52, 65.30], xi2: [84.48, 65.30], xo0: [135.44, 83.37], xo1: [115.65, 81.83], xo2: [95.75, 81.97], yi0: [80.16, 16.84], yi1: [79.89, 36.88], yi2: [79.89, 56.92], yo0: [55.53, 4.59], yo1: [57.28, 24.63], yo2: [57.14, 44.67] },
  4: { d10: [119.97, 27.97], d11: [116.67, 47.52], d12: [98.45, 49.75], d20: [19.21, 28.67], d21: [22.86, 47.52], d22: [41.08, 49.75], xi0: [123.73, 65.78], xi1: [109.25, 65.78], xi2: [94.50, 65.78], xi3: [79.75, 65.78], xo0: [134.58, 77.80], xo1: [119.97, 77.80], xo2: [105.22, 77.80], xo3: [90.46, 77.80], yi0: [75.01, 18.09], yi1: [75.01, 32.85], yi2: [74.88, 47.60], yi3: [75.57, 60.76], yo0: [61.38, 6.12], yo1: [61.63, 20.46], yo2: [61.63, 35.77], yo3: [61.63, 50.10] },
  5: { d10: [143.83, 31.59], d11: [140.91, 49.79], d12: [130.27, 60.60], d13: [103.05, 54.33], d20: [23.14, 31.59], d21: [25.29, 49.79], d22: [35.94, 60.60], d23: [63.16, 54.33], xi0: [149.90, 78.82], xi1: [135.17, 78.82], xi2: [120.19, 78.82], xi3: [105.62, 78.82], xi4: [90.72, 78.82], xo0: [162.22, 90.79], xo1: [148.16, 90.79], xo2: [133.51, 90.79], xo3: [118.69, 90.62], xo4: [104.04, 90.79], yi0: [88.89, 16.63], yi1: [88.89, 31.43], yi2: [88.89, 46.23], yi3: [88.89, 60.86], yi4: [90.73, 90.79], yo0: [74.91, 4.49], yo1: [75.41, 19.29], yo2: [75.41, 33.59], yo3: [75.41, 48.89], yo4: [75.41, 63.35] },
};
