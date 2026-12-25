// WebGL2 drawing for a validated frame. It draws what the compositor returned and
// decides nothing about placement or hits. Desktop and XR share it; each supplies views.
import type { Frame } from "../runtime/host.ts";
import type { RoomPlane } from "../runtime/room.ts";
import type { SurfaceId, VolumeId } from "../surfaces/registry.ts";
import type { Decoration, PlaneKind } from "../runtime/types.ts";
import { axes, opaqueFirst } from "./math.ts";

export type Mat4 = Float32Array;

/**
 * The headset's measured depth of the real world for one view, the user's hands included: a
 * layer of a 2D array texture holding window-space depth under `projection`. The far plane may
 * be infinite, so depth is converted through the matrix rather than through near and far.
 */
export interface SensedDepth {
  texture: WebGLTexture;
  layer: number;
  /** Column-major projection the depth was written with. */
  projection: Mat4;
}

export interface View {
  /** Column-major projection matrix. */
  projection: Mat4;
  /** Column-major world-to-eye matrix. */
  view: Mat4;
  viewport: { x: number; y: number; width: number; height: number };
  /** When present, real things hide content behind them in this view. */
  depth?: SensedDepth;
}

/**
 * How far behind a measured surface it is taken to be: a surface `d` metres away is treated as
 * `d * (1 + RELATIVE) + ABSOLUTE`. Sensed depth wobbles every frame, more so further away, and
 * panels stuck to a wall sit only 1 cm off it, so without this they would flicker behind it.
 * The values are the ones tuned on a Quest 3 in the webxr-fable-demo project.
 */
const DEPTH_BIAS_ABSOLUTE = 0.02;
const DEPTH_BIAS_RELATIVE = 0.03;
/**
 * How far, in pixels, around each pixel the sensed depth is checked. Content fades by the share of
 * checks it is behind, so a wider radius blurs a real thing's outline more and flickers less.
 */
const DEPTH_SOFT_RADIUS = 12;
/**
 * How far behind a measured surface content must be to vanish: `ABSOLUTE + RELATIVE * d` for
 * content `d` metres away. In between it fades, so sensor wobble shows as shading, not popping.
 */
const DEPTH_FADE_ABSOLUTE = 0.04;
const DEPTH_FADE_RELATIVE = 0.04;

export function multiply(a: Mat4, b: Mat4): Mat4 {
  const out = new Float32Array(16);
  for (let c = 0; c < 4; c++) {
    for (let r = 0; r < 4; r++) {
      let s = 0;
      for (let k = 0; k < 4; k++) s += a[k * 4 + r] * b[c * 4 + k];
      out[c * 4 + r] = s;
    }
  }
  return out;
}

export function perspective(fovY: number, aspect: number, near: number, far: number): Mat4 {
  const f = 1 / Math.tan(fovY / 2);
  const nf = 1 / (near - far);
  return new Float32Array([f / aspect, 0, 0, 0, 0, f, 0, 0, 0, 0, (far + near) * nf, -1, 0, 0, 2 * far * near * nf, 0]);
}

export const IDENTITY: Mat4 = new Float32Array([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]);

// Every content shader compares its own depth with the sensed depth and fades by `visibility()`.
// Passthrough is composited by the framebuffer's premultiplied alpha, so scaling colour and alpha
// together lets the real world show through.
/** Corner radius of outlined decorations, the width of their line and of a corner's L, in metres. */
const DECORATION_RADIUS = 0.025;
const DECORATION_STROKE = 0.005;
const DECORATION_CORNER_STROKE = 0.012;

const OCCLUSION = `
precision highp sampler2DArray;
uniform sampler2DArray sensedDepth;
uniform bool occluded;
uniform float layer;
uniform vec4 viewport;
// The z coefficients (elements 10 and 14) of the projection the depth was written with, and of
// the one content is drawn with. They turn window depth into metres, finite far or not.
uniform vec2 sensed;
uniform vec2 drawn;
float meters(float window, vec2 z) {
  return z.y / min(window * 2.0 - 1.0 + z.x, -1e-6);
}
// 1 where content is in front of the real thing at this offset, 0 where it is well behind.
float tap(vec2 offset, float content, float fade) {
  vec2 uv = (gl_FragCoord.xy + offset - viewport.xy) / viewport.zw;
  float w = texture(sensedDepth, vec3(uv, layer)).r;
  // Zero means no measurement. Taken at face value it would put a real thing at the near plane.
  if (w <= 0.0) return 1.0;
  float real = meters(w, sensed) * (1.0 + ${DEPTH_BIAS_RELATIVE.toFixed(4)}) + ${DEPTH_BIAS_ABSOLUTE.toFixed(4)};
  return clamp((real - content) / fade + 1.0, 0.0, 1.0);
}
// The average of the comparisons, not of the depths: averaging depths at an outline would make up
// a distance between the hand and the wall behind it that nothing is at.
float visibility() {
  if (!occluded) return 1.0;
  float content = meters(gl_FragCoord.z, drawn);
  float fade = ${DEPTH_FADE_ABSOLUTE.toFixed(4)} + ${DEPTH_FADE_RELATIVE.toFixed(4)} * content;
  const float r = ${DEPTH_SOFT_RADIUS.toFixed(1)};
  const float d = r * 0.7071;
  const float h = r * 0.5;
  float sum = tap(vec2(0.0), content, fade) * 2.0;
  sum += tap(vec2(r, 0.0), content, fade) + tap(vec2(-r, 0.0), content, fade);
  sum += tap(vec2(0.0, r), content, fade) + tap(vec2(0.0, -r), content, fade);
  sum += tap(vec2(d, d), content, fade) + tap(vec2(-d, d), content, fade);
  sum += tap(vec2(d, -d), content, fade) + tap(vec2(-d, -d), content, fade);
  sum += tap(vec2(h, 0.0), content, fade) + tap(vec2(-h, 0.0), content, fade);
  sum += tap(vec2(0.0, h), content, fade) + tap(vec2(0.0, -h), content, fade);
  return sum / 14.0;
}
vec4 occlude(vec4 color) {
  float v = visibility();
  if (v < 0.004) discard;
  return color * v;
}`;

const QUAD_VS = `#version 300 es
in vec2 corner;
uniform mat4 viewProj;
uniform vec3 center;
uniform vec3 right;
uniform vec3 up;
uniform vec2 size;
out vec2 uv;
void main() {
  uv = vec2(corner.x + 0.5, 0.5 - corner.y);
  gl_Position = viewProj * vec4(center + right * (corner.x * size.x) + up * (corner.y * size.y), 1.0);
}`;

const QUAD_FS = `#version 300 es
precision highp float;
${OCCLUSION}
in vec2 uv;
uniform sampler2D surface;
out vec4 color;
void main() { color = occlude(texture(surface, uv)); }`;

// A volume's mesh, scaled, turned by its placement's quaternion and moved to its center, lit
// by one fixed light from above so its faces read as solid. The scale is the same along every
// axis, so the normals only need turning. A zero normal stays zero and marks a vertex unlit.
const MESH_VS = `#version 300 es
in vec3 position;
in vec3 normal;
in vec4 color;
uniform mat4 viewProj;
uniform vec3 center;
uniform vec4 orientation;
uniform float scale;
out vec3 vNormal;
out vec4 vColor;
vec3 turn(vec3 v) {
  vec3 u = orientation.xyz;
  return v + 2.0 * cross(u, cross(u, v) + orientation.w * v);
}
void main() {
  vNormal = turn(normal);
  vColor = color;
  gl_Position = viewProj * vec4(center + turn(position * scale), 1.0);
}`;

const MESH_FS = `#version 300 es
precision highp float;
${OCCLUSION}
in vec3 vNormal;
in vec4 vColor;
out vec4 color;
void main() {
  // Unlit vertices glow in their own color whichever way they face.
  float light = dot(vNormal, vNormal) < 1e-12
    ? 1.0
    : 0.4 + 0.6 * max(dot(normalize(vNormal), normalize(vec3(0.3, 1.0, 0.5))), 0.0);
  // Premultiplied, as the see-through pass blends it and passthrough composites it.
  color = occlude(vec4(vColor.rgb * light * vColor.a, vColor.a));
}`;

const LINE_VS = `#version 300 es
in vec3 position;
uniform mat4 viewProj;
void main() {
  gl_Position = viewProj * vec4(position, 1.0);
  gl_PointSize = 10.0;
}`;

const LINE_FS = `#version 300 es
precision highp float;
${OCCLUSION}
uniform vec4 tint;
out vec4 color;
void main() { color = occlude(tint); }`;

// A decoration: a rectangle the compositor asks for, drawn by its style. Sizes are in metres
// so lines keep their width on any panel. Colours leave premultiplied, as the blend expects.
// The design follows the window frames of Meta Horizon OS: a thin outline with rounded
// corners that shows only while a hand or ray comes near, and a heavier L at a corner that
// resizes. A volume's plate is filled with a faint mottle so the eye reads it as a surface.
const DECORATION_VS = `#version 300 es
in vec2 corner;
uniform mat4 viewProj;
uniform vec3 center;
uniform vec3 right;
uniform vec3 up;
uniform vec2 size;
out vec2 local;
void main() {
  local = corner * size;
  gl_Position = viewProj * vec4(center + right * local.x + up * local.y, 1.0);
}`;

const DECORATION_FS = `#version 300 es
precision highp float;
${OCCLUSION}
in vec2 local;
uniform vec2 size;
uniform vec3 tint;
uniform float opacity;
// 0 solid, 1 outline, 2 mottled, 3 corner, as STYLE_CODES below.
uniform int style;
out vec4 color;
const float RADIUS = ${DECORATION_RADIUS.toFixed(4)};
const float STROKE = ${DECORATION_STROKE.toFixed(4)};
const float CORNER_STROKE = ${DECORATION_CORNER_STROKE.toFixed(4)};
// Signed distance to a box of half size b with corners rounded by r: negative inside.
float box(vec2 p, vec2 b, float r) {
  vec2 q = abs(p) - b + r;
  return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}
// 1 within w inside the edge d = 0, smoothed over a pixel on both sides.
float band(float d, float w) {
  float aa = max(fwidth(d), 1e-5);
  return smoothstep(-w - aa, -w, d) * (1.0 - smoothstep(-aa, 0.0, d));
}
float hash(vec2 p) {
  return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453);
}
float noise(vec2 p) {
  vec2 i = floor(p);
  vec2 f = fract(p);
  vec2 u = f * f * (3.0 - 2.0 * f);
  return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), u.x), mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0)), u.x), u.y);
}
// Blotches a few centimetres across, in the plate's own metres so they stay put as it moves.
float mottle(vec2 p) {
  p *= 18.0;
  return 0.55 * noise(p) + 0.3 * noise(p * 2.1 + 3.7) + 0.15 * noise(p * 4.3 + 9.1);
}
void main() {
  vec2 half_ = size * 0.5;
  float r = min(RADIUS, min(half_.x, half_.y));
  float a = 1.0;
  if (style == 1 || style == 2) {
    float d = box(local, half_, r);
    a = band(d, STROKE);
    if (style == 2) {
      float aa = max(fwidth(d), 1e-5);
      float inside = 1.0 - smoothstep(-aa, 0.0, d);
      float fill = inside * mix(0.06, 0.32, smoothstep(0.3, 0.75, mottle(local)));
      a = max(a, fill);
    }
  } else if (style == 3) {
    // The top-right corner of a box twice as large, with this square in its corner, so
    // the L meets the outline it marks.
    float d = box(local + half_, size, r);
    a = band(d, CORNER_STROKE);
  }
  a *= opacity;
  if (a < 0.004) discard;
  color = occlude(vec4(tint * a, a));
}`;

/** The texture unit the sensed depth is bound to, apart from unit 0 where panels' surfaces go. */
const SENSED_DEPTH_UNIT = 1;

const STYLE_CODES: Record<Decoration["style"], number> = { "solid": 0, "outline": 1, "mottled": 2, "corner": 3 };

const DECORATION_TINTS: Record<Decoration["kind"], readonly [number, number, number]> = {
  // Light, so a thin line reads against a dark room and against passthrough alike.
  "handle": [0.86, 0.88, 0.93],
  "handle-active": [1.0, 0.85, 0.2],
  "snap-guide": [0.3, 0.8, 1.0],
  "backdrop": [0.13, 0.14, 0.18],
  "indicator": [0.93, 0.94, 0.97],
  "indicator-dim": [0.42, 0.45, 0.52],
};

/** The colours of a made-up room's surfaces. */
const ROOM_TINTS: Record<PlaneKind, readonly [number, number, number]> = {
  "wall": [0.17, 0.18, 0.22],
  "floor": [0.12, 0.13, 0.15],
  "ceiling": [0.2, 0.21, 0.25],
  "other": [0.34, 0.25, 0.18],
};

/** What a frame is drawn on. */
export interface Setting {
  /** Clear to transparent, so the headset's camera feed shows behind the content. */
  passthrough?: boolean;
  /** Surfaces to draw behind the content, for a backend whose room is made up. */
  room?: readonly RoomPlane[];
}

function program(gl: WebGL2RenderingContext, vs: string, fs: string) {
  const p = gl.createProgram()!;
  for (const [type, src] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]] as const) {
    const s = gl.createShader(type)!;
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? "shader");
    gl.attachShader(p, s);
  }
  gl.linkProgram(p);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) ?? "link");
  return p;
}

export class Renderer {
  #gl: WebGL2RenderingContext;
  #quad: WebGLProgram;
  #line: WebGLProgram;
  #quadVao: WebGLVertexArrayObject;
  #decorationVao: WebGLVertexArrayObject;
  #lineVao: WebGLVertexArrayObject;
  #lineBuffer: WebGLBuffer;
  #mesh: WebGLProgram;
  #decoration: WebGLProgram;
  #textures = new Map<SurfaceId, { texture: WebGLTexture; version: number }>();
  /**
   * Each volume's buffers. Its indices hold the opaque triangles first, `opaque` indices of
   * them, then the see-through ones, up to `count`.
   */
  #meshes = new Map<
    VolumeId,
    { vao: WebGLVertexArrayObject; buffers: WebGLBuffer[]; count: number; opaque: number; version: number }
  >();

  constructor(gl: WebGL2RenderingContext) {
    this.#gl = gl;
    this.#quad = program(gl, QUAD_VS, QUAD_FS);
    this.#line = program(gl, LINE_VS, LINE_FS);
    this.#mesh = program(gl, MESH_VS, MESH_FS);
    this.#decoration = program(gl, DECORATION_VS, DECORATION_FS);

    // Panels and decorations are both a unit square's corners, scaled in the vertex shader.
    const square = gl.createBuffer()!;
    gl.bindBuffer(gl.ARRAY_BUFFER, square);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-0.5, -0.5, 0.5, -0.5, -0.5, 0.5, 0.5, 0.5]), gl.STATIC_DRAW);
    const squareVao = (p: WebGLProgram) => {
      const vao = gl.createVertexArray()!;
      gl.bindVertexArray(vao);
      gl.bindBuffer(gl.ARRAY_BUFFER, square);
      const corner = gl.getAttribLocation(p, "corner");
      gl.enableVertexAttribArray(corner);
      gl.vertexAttribPointer(corner, 2, gl.FLOAT, false, 0, 0);
      return vao;
    };
    this.#quadVao = squareVao(this.#quad);
    this.#decorationVao = squareVao(this.#decoration);

    this.#lineVao = gl.createVertexArray()!;
    gl.bindVertexArray(this.#lineVao);
    this.#lineBuffer = gl.createBuffer()!;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.#lineBuffer);
    const position = gl.getAttribLocation(this.#line, "position");
    gl.enableVertexAttribArray(position);
    gl.vertexAttribPointer(position, 3, gl.FLOAT, false, 0, 0);

    for (const p of [this.#quad, this.#mesh, this.#line, this.#decoration]) {
      gl.useProgram(p);
      gl.uniform1i(gl.getUniformLocation(p, "sensedDepth"), SENSED_DEPTH_UNIT);
    }
    gl.bindVertexArray(null);
  }

  /** Points the program in use at the view's sensed depth, or tells it there is none to fade by. */
  #occlusion(p: WebGLProgram, v: View) {
    const gl = this.#gl;
    gl.uniform1i(gl.getUniformLocation(p, "occluded"), v.depth ? 1 : 0);
    if (!v.depth) return;
    const { viewport, projection } = v;
    gl.uniform1f(gl.getUniformLocation(p, "layer"), v.depth.layer);
    gl.uniform4f(gl.getUniformLocation(p, "viewport"), viewport.x, viewport.y, viewport.width, viewport.height);
    gl.uniform2f(gl.getUniformLocation(p, "sensed"), v.depth.projection[10], v.depth.projection[14]);
    gl.uniform2f(gl.getUniformLocation(p, "drawn"), projection[10], projection[14]);
  }

  /** Draws the opaque or the see-through triangles of every volume in `frame`. */
  #drawVolumes(frame: Frame, v: View, viewProj: Mat4, part: "opaque" | "see-through") {
    const gl = this.#gl;
    gl.useProgram(this.#mesh);
    this.#occlusion(this.#mesh, v);
    gl.uniformMatrix4fv(gl.getUniformLocation(this.#mesh, "viewProj"), false, viewProj);
    for (const { volume, placement } of frame.volumes) {
      const entry = this.#meshes.get(volume.id)!;
      const [first, count] = part === "opaque" ? [0, entry.opaque] : [entry.opaque, entry.count - entry.opaque];
      if (count === 0) continue;
      const { center: c, orientation: q } = placement;
      gl.uniform3f(gl.getUniformLocation(this.#mesh, "center"), c.x, c.y, c.z);
      gl.uniform4f(gl.getUniformLocation(this.#mesh, "orientation"), q.x, q.y, q.z, q.w);
      gl.uniform1f(gl.getUniformLocation(this.#mesh, "scale"), placement.scale);
      gl.bindVertexArray(entry.vao);
      // Offsets are in bytes; indices are 32-bit.
      gl.drawElements(gl.TRIANGLES, count, gl.UNSIGNED_INT, first * 4);
    }
  }

  /** Uploads changed surfaces and drops textures for surfaces no longer drawn. */
  #sync(frame: Frame) {
    const gl = this.#gl;
    const live = new Set<SurfaceId>();
    for (const { surface } of frame.quads) {
      live.add(surface.id);
      let entry = this.#textures.get(surface.id);
      if (!entry) {
        const texture = gl.createTexture()!;
        gl.bindTexture(gl.TEXTURE_2D, texture);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
        entry = { texture, version: -1 };
        this.#textures.set(surface.id, entry);
      }
      if (entry.version !== surface.version) {
        gl.bindTexture(gl.TEXTURE_2D, entry.texture);
        gl.texImage2D(
          gl.TEXTURE_2D,
          0,
          gl.RGBA,
          surface.width,
          surface.height,
          0,
          gl.RGBA,
          gl.UNSIGNED_BYTE,
          surface.pixels,
        );
        entry.version = surface.version;
      }
    }
    for (const [id, { texture }] of this.#textures) {
      if (!live.has(id)) {
        gl.deleteTexture(texture);
        this.#textures.delete(id);
      }
    }
  }

  /** Uploads changed volume meshes and drops buffers for volumes no longer drawn. */
  #syncMeshes(frame: Frame) {
    const gl = this.#gl;
    const live = new Set<VolumeId>();
    for (const { volume } of frame.volumes) {
      live.add(volume.id);
      let entry = this.#meshes.get(volume.id);
      if (!entry) {
        const vao = gl.createVertexArray()!;
        gl.bindVertexArray(vao);
        const buffers = [gl.createBuffer()!, gl.createBuffer()!, gl.createBuffer()!, gl.createBuffer()!];
        const attributes: [string, number, number, boolean][] = [
          ["position", 3, gl.FLOAT, false],
          ["normal", 3, gl.FLOAT, false],
          ["color", 4, gl.UNSIGNED_BYTE, true],
        ];
        attributes.forEach(([name, size, type, normalized], i) => {
          const at = gl.getAttribLocation(this.#mesh, name);
          gl.bindBuffer(gl.ARRAY_BUFFER, buffers[i]);
          gl.enableVertexAttribArray(at);
          gl.vertexAttribPointer(at, size, type, normalized, 0, 0);
        });
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, buffers[3]);
        gl.bindVertexArray(null);
        entry = { vao, buffers, count: 0, opaque: 0, version: -1 };
        this.#meshes.set(volume.id, entry);
      }
      if (entry.version !== volume.version) {
        const { positions, normals, colors, indices } = volume.mesh;
        [positions, normals, colors].forEach((data, i) => {
          gl.bindBuffer(gl.ARRAY_BUFFER, entry.buffers[i]);
          gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
        });
        const { sorted, opaque } = opaqueFirst(indices, colors);
        // The element buffer belongs to the VAO, so bind that before replacing it.
        gl.bindVertexArray(entry.vao);
        gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, sorted, gl.STATIC_DRAW);
        gl.bindVertexArray(null);
        entry.count = sorted.length;
        entry.opaque = opaque;
        entry.version = volume.version;
      }
    }
    for (const [id, { vao, buffers }] of this.#meshes) {
      if (!live.has(id)) {
        gl.deleteVertexArray(vao);
        for (const b of buffers) gl.deleteBuffer(b);
        this.#meshes.delete(id);
      }
    }
  }

  /** Draws a rectangle with the decoration shader, which must be set up for the view. */
  #drawRectangle(
    { center, orientation, width, height }: Pick<Decoration, "center" | "orientation" | "width" | "height">,
    [r, g, b]: readonly [number, number, number],
    style: Decoration["style"],
    opacity: number,
  ) {
    const gl = this.#gl;
    const u = (name: string) => gl.getUniformLocation(this.#decoration, name);
    const { right, up } = axes(orientation);
    gl.uniform3f(u("center"), center.x, center.y, center.z);
    gl.uniform3f(u("right"), right.x, right.y, right.z);
    gl.uniform3f(u("up"), up.x, up.y, up.z);
    gl.uniform2f(u("size"), width, height);
    gl.uniform3f(u("tint"), r, g, b);
    gl.uniform1f(u("opacity"), opacity);
    gl.uniform1i(u("style"), STYLE_CODES[style]);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  /** Content behind a real thing in a view's sensed `depth` is hidden. */
  draw(
    frame: Frame,
    views: View[],
    framebuffer: WebGLFramebuffer | null,
    { passthrough = false, room = [] }: Setting = {},
  ) {
    const gl = this.#gl;
    this.#sync(frame);
    this.#syncMeshes(frame);
    gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer);
    if (passthrough) gl.clearColor(0, 0, 0, 0);
    else gl.clearColor(0.06, 0.07, 0.09, 1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);

    // Rays from origin to end, then a dot at each end.
    const lines: number[] = [];
    for (const c of frame.cursors) {
      lines.push(c.ray.origin.x, c.ray.origin.y, c.ray.origin.z, c.end.x, c.end.y, c.end.z);
    }
    const points = frame.cursors.map((c) => [c.end.x, c.end.y, c.end.z + 0.002]).flat();
    gl.bindBuffer(gl.ARRAY_BUFFER, this.#lineBuffer);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([...lines, ...points]), gl.STREAM_DRAW);

    for (const v of views) {
      gl.viewport(v.viewport.x, v.viewport.y, v.viewport.width, v.viewport.height);
      const viewProj = multiply(v.projection, v.view);
      gl.activeTexture(gl.TEXTURE0 + SENSED_DEPTH_UNIT);
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, v.depth?.texture ?? null);
      gl.activeTexture(gl.TEXTURE0);

      const useDecorations = () => {
        gl.useProgram(this.#decoration);
        this.#occlusion(this.#decoration, v);
        gl.uniformMatrix4fv(gl.getUniformLocation(this.#decoration, "viewProj"), false, viewProj);
        gl.bindVertexArray(this.#decorationVao);
      };
      if (room.length) {
        useDecorations();
        for (const plane of room) this.#drawRectangle(plane, ROOM_TINTS[plane.kind], "solid", 1);
      }

      // The opaque parts of volumes are depth-tested, so they can go first in any order.
      this.#drawVolumes(frame, v, viewProj, "opaque");

      gl.useProgram(this.#quad);
      this.#occlusion(this.#quad, v);
      gl.bindVertexArray(this.#quadVao);
      gl.uniformMatrix4fv(gl.getUniformLocation(this.#quad, "viewProj"), false, viewProj);
      for (const { surface, quad } of frame.quads) {
        gl.bindTexture(gl.TEXTURE_2D, this.#textures.get(surface.id)!.texture);
        gl.uniform3f(gl.getUniformLocation(this.#quad, "center"), quad.center.x, quad.center.y, quad.center.z);
        const { right, up } = axes(quad.orientation);
        gl.uniform3f(gl.getUniformLocation(this.#quad, "right"), right.x, right.y, right.z);
        gl.uniform3f(gl.getUniformLocation(this.#quad, "up"), up.x, up.y, up.z);
        gl.uniform2f(gl.getUniformLocation(this.#quad, "size"), quad.width, quad.height);
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      }

      // Decorations may be see-through: blended over what is behind them, in order, and
      // not hiding later ones from the depth test.
      useDecorations();
      gl.enable(gl.BLEND);
      gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
      gl.depthMask(false);
      for (const d of frame.decorations) this.#drawRectangle(d, DECORATION_TINTS[d.kind], d.style, d.opacity);
      gl.depthMask(true);
      gl.disable(gl.BLEND);

      gl.useProgram(this.#line);
      this.#occlusion(this.#line, v);
      gl.bindVertexArray(this.#lineVao);
      gl.uniformMatrix4fv(gl.getUniformLocation(this.#line, "viewProj"), false, viewProj);
      const tint = gl.getUniformLocation(this.#line, "tint");
      gl.uniform4f(tint, 0.9, 0.9, 1.0, 1);
      gl.drawArrays(gl.LINES, 0, lines.length / 3);
      frame.cursors.forEach((c, i) => {
        if (c.hit) gl.uniform4f(tint, 1.0, 0.85, 0.2, 1);
        else gl.uniform4f(tint, 0.5, 0.5, 0.6, 1);
        gl.drawArrays(gl.POINTS, lines.length / 3 + i, 1);
      });
      // See-through parts of volumes last, over everything they are in front of. They
      // write no depth, so they hide nothing drawn after them or behind them.
      gl.enable(gl.BLEND);
      gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
      gl.depthMask(false);
      this.#drawVolumes(frame, v, viewProj, "see-through");
      gl.depthMask(true);
      gl.disable(gl.BLEND);
    }
    // The sensed depth texture is the browser's and only valid this frame; do not keep it bound.
    gl.activeTexture(gl.TEXTURE0 + SENSED_DEPTH_UNIT);
    gl.bindTexture(gl.TEXTURE_2D_ARRAY, null);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindVertexArray(null);
  }
}
