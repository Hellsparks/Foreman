/** Which files the slicer takes: STL and 3MF models, not sliced `.gcode.3mf`. */
export function isModelName(name: string): boolean {
  return /\.stl$/i.test(name) || (/\.3mf$/i.test(name) && !/\.gcode\.3mf$/i.test(name));
}

/** Face tools work on STL parts only (the server turns STL meshes itself). */
export function isStlName(name: string): boolean {
  return /\.stl$/i.test(name);
}
