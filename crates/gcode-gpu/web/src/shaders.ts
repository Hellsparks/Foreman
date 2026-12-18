/** The GPU side. Every move is one instance; the vertex shader builds its bead (a
 * flattened tube) where it stands, following the true arc for G2/G3. */

/** Per-instance attributes, read straight from the 40-byte records. */
const INSTANCE = /* glsl */ `
layout(location = 1) in vec3 aP0;
layout(location = 2) in vec3 aP1;
layout(location = 3) in float aSweep;
layout(location = 4) in uint aFilePos;
layout(location = 5) in uvec2 aWidthHeight;
layout(location = 6) in uint aFeed;
layout(location = 7) in uvec2 aToolKind;

uniform mat4 uViewProj;
uniform vec2 uZRange;    // draw moves whose top is in [x, y]
uniform uint uProgress;  // moves starting before this byte are printed
uniform int uPass;       // 0: printed, solid; 1: not printed yet, ghost

bool hidden() {
  float top = max(aP0.z, aP1.z);
  bool printed = aFilePos < uProgress;
  return (uPass == 0) != printed || top > uZRange.y || top < uZRange.x;
}
`;

export const TUBE_VERTEX = /* glsl */ `#version 300 es
precision highp float;
precision highp int;
layout(location = 0) in vec2 aMesh;  // x: ring along the move, y: corner of the bead
${INSTANCE}
uniform float uRings;      // rings in this mesh, minus one
uniform float uTolerance;  // largest gap allowed between a drawn arc and the true one, mm
uniform int uMode;         // 0 feature, 1 tool, 2 speed
uniform vec3 uFeatureColours[16];
uniform vec3 uToolColours[16];
uniform vec2 uFeedRange;

out vec3 vNormal;
out vec3 vColour;

vec3 ramp(float t) {
  // blue, cyan, green, yellow, red
  return clamp(vec3(1.5 - abs(4.0 * t - 4.0), 1.5 - abs(4.0 * t - 2.0), 1.5 - abs(4.0 * t)), 0.0, 1.0);
}

void main() {
  if (hidden()) {
    gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
    return;
  }
  float w = max(float(aWidthHeight.x) * 0.001, 0.05);
  float h = max(float(aWidthHeight.y) * 0.001, 0.05);
  vec3 pos;
  vec3 tangent;
  if (aSweep == 0.0) {
    float t = aMesh.x / uRings;
    vec3 d = aP1 - aP0;
    float len = length(d);
    tangent = len > 1e-6 ? d / len : vec3(1.0, 0.0, 0.0);
    // Run half a width past each end so neighbouring beads close up at corners.
    pos = mix(aP0, aP1, t) + tangent * (t * 2.0 - 1.0) * w * 0.5;
  } else {
    vec2 chord = aP1.xy - aP0.xy;
    float d = max(length(chord), 1e-6);
    float halfSweep = aSweep * 0.5;
    float r = d / (2.0 * abs(sin(halfSweep)));
    vec2 left = vec2(-chord.y, chord.x) / d;
    vec2 centre = (aP0.xy + aP1.xy) * 0.5 + left * (d * 0.5) / tan(halfSweep);
    float a0 = atan(aP0.y - centre.y, aP0.x - centre.x);
    // Just as many pieces as keep within the tolerance; the spare rings fold onto the end.
    float step = 2.0 * acos(clamp(1.0 - uTolerance / r, -1.0, 1.0));
    float pieces = clamp(ceil(abs(aSweep) / max(step, 1e-4)), 1.0, uRings);
    float t = min(aMesh.x / pieces, 1.0);
    float a = a0 + aSweep * t;
    pos = vec3(centre + r * vec2(cos(a), sin(a)), mix(aP0.z, aP1.z, t));
    tangent = vec3(-sin(a), cos(a), 0.0) * sign(aSweep);
  }
  vec3 up = vec3(0.0, 0.0, 1.0);
  vec3 side = cross(tangent, up);
  side = length(side) > 1e-4 ? normalize(side) : vec3(1.0, 0.0, 0.0);
  // The bead is a flat diamond (its corners interpolate to a rounded look), its top
  // at the nozzle height.
  float angle = aMesh.y * 1.5707963;
  vec2 cs = vec2(cos(angle), sin(angle));
  vec3 world = pos + side * cs.x * w * 0.5 + up * (cs.y - 1.0) * h * 0.5;
  vNormal = normalize(side * cs.x / w + up * cs.y / h);

  uint kind = aToolKind.y & 15u;
  if (uMode == 1) {
    vColour = uToolColours[min(aToolKind.x, 15u)];
  } else if (uMode == 2) {
    float span = max(uFeedRange.y - uFeedRange.x, 1.0);
    vColour = ramp(clamp((float(aFeed) - uFeedRange.x) / span, 0.0, 1.0));
  } else {
    vColour = uFeatureColours[kind];
  }
  gl_Position = uViewProj * vec4(world, 1.0);
}
`;

export const TUBE_FRAGMENT = /* glsl */ `#version 300 es
precision highp float;
precision highp int;
in vec3 vNormal;
in vec3 vColour;
uniform vec3 uLight;   // towards the light
uniform float uAlpha;
uniform vec3 uGhost;   // what not-yet-printed moves fade to
uniform int uPass;
out vec4 outColour;
void main() {
  vec3 n = normalize(vNormal);
  float diffuse = abs(dot(n, uLight));
  float lit = 0.38 + 0.52 * diffuse + 0.1 * max(n.z, 0.0);
  vec3 colour = uPass == 1 ? mix(vColour, uGhost, 0.6) : vColour;
  outColour = vec4(colour * lit, uAlpha);
}
`;

export const TRAVEL_VERTEX = /* glsl */ `#version 300 es
precision highp float;
precision highp int;
layout(location = 0) in vec2 aMesh;
${INSTANCE}
void main() {
  if (hidden()) {
    gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
    return;
  }
  gl_Position = uViewProj * vec4(mix(aP0, aP1, aMesh.x), 1.0);
}
`;

export const FLAT_VERTEX = /* glsl */ `#version 300 es
precision highp float;
layout(location = 0) in vec3 aPos;
uniform mat4 uViewProj;
void main() { gl_Position = uViewProj * vec4(aPos, 1.0); }
`;

export const FLAT_FRAGMENT = /* glsl */ `#version 300 es
precision highp float;
precision highp int;
uniform vec4 uColour;
out vec4 outColour;
void main() { outColour = uColour; }
`;
