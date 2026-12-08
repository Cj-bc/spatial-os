// WebGL2 drawing for a validated frame. It draws what the compositor returned and
// decides nothing about placement or hits. Desktop and XR share it; each supplies views.
import type { Frame } from "../runtime/host.ts";
import type { SurfaceId, VolumeId } from "../surfaces/registry.ts";
import { axes, corners, LOOP } from "./math.ts";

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
  /** Size of the depth image in texels, far coarser than the view on Quest (about 256x192). */
  width: number;
  height: number;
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
 * How far behind a measured surface content must be to vanish: `ABSOLUTE + RELATIVE * d` for
 * content `d` metres away. In between it fades, so sensor wobble shows as shading, not popping.
 */
const DEPTH_FADE_ABSOLUTE = 0.04;
const DEPTH_FADE_RELATIVE = 0.04;
/**
 * How much of the last frame's share of wall each outline keeps. Sensed depth at an outline flips
 * between hand and wall from one frame to the next, and keeping some history turns that into a
 * steady blend. More is steadier but trails a moving outline longer.
 */
const DEPTH_HISTORY = 0.0;
/** An outline whose near and far depths both moved by more than this share starts over instead of trailing. */
const DEPTH_HISTORY_RESET = 0.15;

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

// The z coefficients (elements 10 and 14) of a projection turn window depth into metres, finite
// far or not.
const METERS = `
float meters(float window, vec2 z) {
  return z.y / min(window * 2.0 - 1.0 + z.x, -1e-6);
}`;

// Each texel of the sensed depth becomes a summary of the 4x4 texels around it: the mean depth of
// the near cluster (within 15% of the nearest), of the far cluster (within 15% of the furthest),
// the overall mean, and how far that mean sits from near to far (the share of the block that is
// the far thing). Adapted from the MinMax soft occlusion of Meta's Immersive Web SDK. The summary
// is small, so it also keeps a history across frames, which a per-pixel test could not afford.
const MIN_MAX_VS = `#version 300 es
void main() {
  // One triangle that covers the viewport: (-1,-1), (3,-1), (-1,3).
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}`;

const MIN_MAX_FS = `#version 300 es
precision highp float;
precision highp sampler2DArray;
uniform sampler2DArray sensedDepth;
uniform int layer;
uniform vec2 sensed;
uniform sampler2D previous;
uniform bool fresh;
out vec4 summary;
${METERS}
void main() {
  ivec2 size = textureSize(sensedDepth, 0).xy;
  ivec2 base = ivec2(gl_FragCoord.xy) - 1;
  float d[16];
  float lo = 1e20, hi = 0.0, sum = 0.0, count = 0.0;
  for (int i = 0; i < 16; i++) {
    ivec2 p = clamp(base + ivec2(i % 4, i / 4), ivec2(0), size - 1);
    float w = texelFetch(sensedDepth, ivec3(p, layer), 0).r;
    // Zero means no measurement. Taken at face value it would put a real thing at the near plane.
    d[i] = w > 0.0 ? meters(w, sensed) : 0.0;
    if (d[i] > 0.0) { lo = min(lo, d[i]); hi = max(hi, d[i]); sum += d[i]; count += 1.0; }
  }
  // Nothing measured: put it far away, so content stays visible and filtering fades into it.
  if (count == 0.0) { summary = vec4(1000.0, 1000.0, 1000.0, 1.0); return; }
  float near = 0.0, nearCount = 0.0, far = 0.0, farCount = 0.0;
  for (int i = 0; i < 16; i++) {
    if (d[i] <= 0.0) continue;
    if (d[i] <= lo * 1.15) { near += d[i]; nearCount += 1.0; }
    if (d[i] >= hi * 0.85) { far += d[i]; farCount += 1.0; }
  }
  near /= nearCount;
  far /= farCount;
  float mean = sum / count;
  const float reset = ${DEPTH_HISTORY_RESET.toFixed(4)};
  // A block with one thing in it has no outline; its share is unused, so say "all far".
  bool outline = far - near > reset * near;
  summary = vec4(near, far, mean, outline ? (mean - near) / (far - near) : 1.0);
  if (fresh) return;
  vec4 was = texelFetch(previous, ivec2(gl_FragCoord.xy), 0);
  bool hadOutline = was.y - was.x > reset * was.x;
  const float keep = ${DEPTH_HISTORY.toFixed(4)};
  if (outline) {
    float wasShare;
    if (hadOutline) {
      // Something that moved nearer or further shifts both clusters; an outline wobbling across
      // the block shifts only one, and that is the flicker to smooth.
      if (abs(was.x - near) > reset * near && abs(was.y - far) > reset * far) return;
      wasShare = was.w;
    } else if (abs(was.z - near) <= reset * near) {
      // The outline wobbled onto a block that held only the near thing,
      wasShare = 0.0;
    } else if (abs(was.z - far) <= reset * far) {
      // or only the far thing.
      wasShare = 1.0;
    } else {
      return;
    }
    summary.w = mix(summary.w, wasShare, keep);
  } else if (hadOutline) {
    // The outline wobbled off the block, or left it. Keep its two depths, with the share easing
    // towards the one that is left, only until it has settled: kept longer, they would outlive
    // what they measured and leave content half hidden behind a hand that has gone.
    float target;
    if (abs(mean - was.x) <= reset * was.x) target = 0.0;
    else if (abs(mean - was.y) <= reset * was.y) target = 1.0;
    else return;
    float share = mix(target, was.w, keep);
    if (abs(share - target) > 0.02) summary = vec4(was.x, was.y, mean, share);
  }
}`;

// Every content shader compares its own depth with the summary and fades by `visibility()`.
// Passthrough is composited by the framebuffer's premultiplied alpha, so scaling colour and alpha
// together lets the real world show through.
const OCCLUSION = `
uniform sampler2D minMax;
uniform bool occluded;
uniform vec4 viewport;
uniform vec2 drawn;
${METERS}
float visibility() {
  if (!occluded) return 1.0;
  // Filtered, so the outline moves smoothly between the coarse depth texels.
  vec4 m = texture(minMax, (gl_FragCoord.xy - viewport.xy) / viewport.zw);
  float content = meters(gl_FragCoord.z, drawn);
  float fade = ${DEPTH_FADE_ABSOLUTE.toFixed(4)} + ${DEPTH_FADE_RELATIVE.toFixed(4)} * content;
  vec3 real = m.rgb * (1.0 + ${DEPTH_BIAS_RELATIVE.toFixed(4)}) + ${DEPTH_BIAS_ABSOLUTE.toFixed(4)};
  // 1 where content is in front of the near cluster, the far cluster and the mean, 0 well behind.
  vec3 a = clamp((real - content) / fade + 1.0, 0.0, 1.0);
  if (a.y - a.x <= 0.03) return a.z;
  // Content between a hand and the wall behind it: blend by the share of the block that is wall,
  // not by the mean depth, which at an outline is a distance nothing is at.
  return mix(a.x, a.y, m.a);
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

// A volume's mesh, turned by its placement's quaternion and moved to its center, lit by one
// fixed light from above so its faces read as solid.
const MESH_VS = `#version 300 es
in vec3 position;
in vec3 normal;
in vec4 color;
uniform mat4 viewProj;
uniform vec3 center;
uniform vec4 orientation;
out vec3 vNormal;
out vec4 vColor;
vec3 turn(vec3 v) {
  vec3 u = orientation.xyz;
  return v + 2.0 * cross(u, cross(u, v) + orientation.w * v);
}
void main() {
  vNormal = turn(normal);
  vColor = color;
  gl_Position = viewProj * vec4(center + turn(position), 1.0);
}`;

const MESH_FS = `#version 300 es
precision highp float;
${OCCLUSION}
in vec3 vNormal;
in vec4 vColor;
out vec4 color;
void main() {
  vec3 n = normalize(vNormal);
  float light = 0.4 + 0.6 * max(dot(n, normalize(vec3(0.3, 1.0, 0.5))), 0.0);
  color = occlude(vec4(vColor.rgb * light, vColor.a));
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

/** The texture unit for the sensed depth and its summary, apart from unit 0 where panels' surfaces go. */
const DEPTH_UNIT = 1;
/** The texture unit for the last frame's summary while the next one is made. */
const HISTORY_UNIT = 2;

/**
 * A view's summaries of its sensed depth, at the depth's resolution: this frame's is drawn from
 * the last frame's, so there are two that swap.
 */
interface MinMax {
  targets: { texture: WebGLTexture; framebuffer: WebGLFramebuffer }[];
  /** Index into `targets` of the latest summary. */
  latest: number;
  width: number;
  height: number;
  /** The `draw` call that last made a summary, to tell whether the latest one is the last frame's. */
  drawnAt: number;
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
  #lineVao: WebGLVertexArrayObject;
  #lineBuffer: WebGLBuffer;
  #mesh: WebGLProgram;
  #minMax: WebGLProgram;
  #triangleVao: WebGLVertexArrayObject;
  /** One per view index. Without float render targets there are none, and nothing is occluded. */
  #summaries: MinMax[] | undefined;
  #draws = 0;
  #textures = new Map<SurfaceId, { texture: WebGLTexture; version: number }>();
  #meshes = new Map<
    VolumeId,
    { vao: WebGLVertexArrayObject; buffers: WebGLBuffer[]; count: number; version: number }
  >();

  constructor(gl: WebGL2RenderingContext) {
    this.#gl = gl;
    this.#quad = program(gl, QUAD_VS, QUAD_FS);
    this.#line = program(gl, LINE_VS, LINE_FS);
    this.#mesh = program(gl, MESH_VS, MESH_FS);

    this.#quadVao = gl.createVertexArray()!;
    gl.bindVertexArray(this.#quadVao);
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-0.5, -0.5, 0.5, -0.5, -0.5, 0.5, 0.5, 0.5]), gl.STATIC_DRAW);
    const corner = gl.getAttribLocation(this.#quad, "corner");
    gl.enableVertexAttribArray(corner);
    gl.vertexAttribPointer(corner, 2, gl.FLOAT, false, 0, 0);

    this.#lineVao = gl.createVertexArray()!;
    gl.bindVertexArray(this.#lineVao);
    this.#lineBuffer = gl.createBuffer()!;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.#lineBuffer);
    const position = gl.getAttribLocation(this.#line, "position");
    gl.enableVertexAttribArray(position);
    gl.vertexAttribPointer(position, 3, gl.FLOAT, false, 0, 0);

    this.#minMax = program(gl, MIN_MAX_VS, MIN_MAX_FS);
    this.#triangleVao = gl.createVertexArray()!;
    // The summary is a float texture drawn into, which WebGL2 allows only with this extension.
    this.#summaries = gl.getExtension("EXT_color_buffer_float") ? [] : undefined;

    for (const p of [this.#quad, this.#mesh, this.#line]) {
      gl.useProgram(p);
      gl.uniform1i(gl.getUniformLocation(p, "minMax"), DEPTH_UNIT);
    }
    gl.useProgram(this.#minMax);
    gl.uniform1i(gl.getUniformLocation(this.#minMax, "sensedDepth"), DEPTH_UNIT);
    gl.uniform1i(gl.getUniformLocation(this.#minMax, "previous"), HISTORY_UNIT);
    gl.bindVertexArray(null);
  }

  /** Summarises the view's sensed depth, blended with its last summary, and returns the result. */
  #summarise(i: number, depth: SensedDepth): WebGLTexture | undefined {
    const gl = this.#gl;
    if (!this.#summaries) return undefined;
    let s = this.#summaries[i];
    if (!s) {
      const target = () => {
        const texture = gl.createTexture()!;
        gl.bindTexture(gl.TEXTURE_2D, texture);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
        return { texture, framebuffer: gl.createFramebuffer()! };
      };
      s = this.#summaries[i] = { targets: [target(), target()], latest: 0, width: 0, height: 0, drawnAt: -1 };
    }
    if (s.width !== depth.width || s.height !== depth.height) {
      for (const { texture, framebuffer } of s.targets) {
        gl.bindTexture(gl.TEXTURE_2D, texture);
        // Half floats filter in core WebGL2, which full floats do not; metres need no more precision.
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA16F, depth.width, depth.height, 0, gl.RGBA, gl.HALF_FLOAT, null);
        gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer);
        gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
      }
      s.width = depth.width;
      s.height = depth.height;
      s.drawnAt = -1;
    }
    const previous = s.targets[s.latest];
    s.latest ^= 1;
    const next = s.targets[s.latest];
    gl.bindFramebuffer(gl.FRAMEBUFFER, next.framebuffer);
    gl.viewport(0, 0, s.width, s.height);
    gl.useProgram(this.#minMax);
    gl.bindVertexArray(this.#triangleVao);
    gl.activeTexture(gl.TEXTURE0 + HISTORY_UNIT);
    gl.bindTexture(gl.TEXTURE_2D, previous.texture);
    gl.activeTexture(gl.TEXTURE0 + DEPTH_UNIT);
    gl.bindTexture(gl.TEXTURE_2D_ARRAY, depth.texture);
    gl.uniform1i(gl.getUniformLocation(this.#minMax, "layer"), depth.layer);
    gl.uniform2f(gl.getUniformLocation(this.#minMax, "sensed"), depth.projection[10], depth.projection[14]);
    // History older than the last frame, or from before a resize, describes a different view.
    gl.uniform1i(gl.getUniformLocation(this.#minMax, "fresh"), s.drawnAt === this.#draws - 1 ? 0 : 1);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    s.drawnAt = this.#draws;
    // The sensed depth texture is the browser's and only valid this frame; do not keep it bound.
    gl.bindTexture(gl.TEXTURE_2D_ARRAY, null);
    gl.activeTexture(gl.TEXTURE0 + HISTORY_UNIT);
    gl.bindTexture(gl.TEXTURE_2D, null);
    gl.activeTexture(gl.TEXTURE0);
    return next.texture;
  }

  /** Points the program in use at the view's depth summary, or tells it there is none to fade by. */
  #occlusion(p: WebGLProgram, v: View, summary: WebGLTexture | undefined) {
    const gl = this.#gl;
    gl.uniform1i(gl.getUniformLocation(p, "occluded"), summary ? 1 : 0);
    if (!summary) return;
    const { viewport, projection } = v;
    gl.uniform4f(gl.getUniformLocation(p, "viewport"), viewport.x, viewport.y, viewport.width, viewport.height);
    gl.uniform2f(gl.getUniformLocation(p, "drawn"), projection[10], projection[14]);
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
        entry = { vao, buffers, count: 0, version: -1 };
        this.#meshes.set(volume.id, entry);
      }
      if (entry.version !== volume.version) {
        const { positions, normals, colors, indices } = volume.mesh;
        [positions, normals, colors].forEach((data, i) => {
          gl.bindBuffer(gl.ARRAY_BUFFER, entry.buffers[i]);
          gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
        });
        // The element buffer belongs to the VAO, so bind that before replacing it.
        gl.bindVertexArray(entry.vao);
        gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, indices, gl.STATIC_DRAW);
        gl.bindVertexArray(null);
        entry.count = indices.length;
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

  /**
   * With `passthrough`, the background is cleared to transparent so the camera feed shows
   * through. Content behind a real thing in a view's sensed `depth` is hidden.
   */
  draw(frame: Frame, views: View[], framebuffer: WebGLFramebuffer | null, passthrough = false) {
    const gl = this.#gl;
    this.#sync(frame);
    this.#syncMeshes(frame);
    this.#draws++;
    const summaries = views.map((v, i) => v.depth && this.#summarise(i, v.depth));
    gl.bindFramebuffer(gl.FRAMEBUFFER, framebuffer);
    if (passthrough) gl.clearColor(0, 0, 0, 0);
    else gl.clearColor(0.06, 0.07, 0.09, 1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.enable(gl.DEPTH_TEST);

    // Rays from origin to end, then a dot at each end; the focused panel gets an outline.
    const lines: number[] = [];
    for (const c of frame.cursors) {
      lines.push(c.ray.origin.x, c.ray.origin.y, c.ray.origin.z, c.end.x, c.end.y, c.end.z);
    }
    const points = frame.cursors.map((c) => [c.end.x, c.end.y, c.end.z + 0.002]).flat();
    const outline: number[] = [];
    const focused = frame.quads.find((q) => q.surface === frame.focus)?.quad;
    if (focused) {
      const { center, orientation, width, height } = focused;
      // Outside the compositor's 4 cm frame, so the line does not fight it for depth.
      outline.push(...corners(center, orientation, width, height, LOOP, 0.055));
    }
    // Decorations are solid strips of four vertices each, after everything else in the buffer.
    const decorations = frame.decorations.flatMap((d) => corners(d.center, d.orientation, d.width, d.height));
    const decorationBase = (lines.length + points.length + outline.length) / 3;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.#lineBuffer);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([...lines, ...points, ...outline, ...decorations]), gl.STREAM_DRAW);

    views.forEach((v, i) => {
      const summary = summaries[i];
      gl.viewport(v.viewport.x, v.viewport.y, v.viewport.width, v.viewport.height);
      const viewProj = multiply(v.projection, v.view);
      gl.activeTexture(gl.TEXTURE0 + DEPTH_UNIT);
      gl.bindTexture(gl.TEXTURE_2D, summary ?? null);
      gl.activeTexture(gl.TEXTURE0);

      // Volumes are opaque and depth-tested, so they can go first in any order.
      gl.useProgram(this.#mesh);
      this.#occlusion(this.#mesh, v, summary);
      gl.uniformMatrix4fv(gl.getUniformLocation(this.#mesh, "viewProj"), false, viewProj);
      for (const { volume, placement } of frame.volumes) {
        const entry = this.#meshes.get(volume.id)!;
        if (entry.count === 0) continue;
        const { center: c, orientation: q } = placement;
        gl.uniform3f(gl.getUniformLocation(this.#mesh, "center"), c.x, c.y, c.z);
        gl.uniform4f(gl.getUniformLocation(this.#mesh, "orientation"), q.x, q.y, q.z, q.w);
        gl.bindVertexArray(entry.vao);
        gl.drawElements(gl.TRIANGLES, entry.count, gl.UNSIGNED_INT, 0);
      }

      gl.useProgram(this.#quad);
      this.#occlusion(this.#quad, v, summary);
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

      gl.useProgram(this.#line);
      this.#occlusion(this.#line, v, summary);
      gl.bindVertexArray(this.#lineVao);
      gl.uniformMatrix4fv(gl.getUniformLocation(this.#line, "viewProj"), false, viewProj);
      const tint = gl.getUniformLocation(this.#line, "tint");
      frame.decorations.forEach((d, i) => {
        if (d.kind === "handle-active") gl.uniform4f(tint, 1.0, 0.85, 0.2, 1);
        else if (d.kind === "snap-guide") gl.uniform4f(tint, 0.3, 0.8, 1.0, 1);
        else gl.uniform4f(tint, 0.25, 0.28, 0.36, 1);
        gl.drawArrays(gl.TRIANGLE_STRIP, decorationBase + i * 4, 4);
      });
      gl.uniform4f(tint, 0.9, 0.9, 1.0, 1);
      gl.drawArrays(gl.LINES, 0, lines.length / 3);
      frame.cursors.forEach((c, i) => {
        if (c.hit) gl.uniform4f(tint, 1.0, 0.85, 0.2, 1);
        else gl.uniform4f(tint, 0.5, 0.5, 0.6, 1);
        gl.drawArrays(gl.POINTS, lines.length / 3 + i, 1);
      });
      if (outline.length) {
        gl.uniform4f(tint, 1.0, 0.85, 0.2, 1);
        gl.drawArrays(gl.LINE_LOOP, (lines.length + points.length) / 3, 4);
      }
    });
    // Unbound, so the next frame's summary pass does not draw into a texture it is sampling.
    gl.activeTexture(gl.TEXTURE0 + DEPTH_UNIT);
    gl.bindTexture(gl.TEXTURE_2D, null);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindVertexArray(null);
  }
}
