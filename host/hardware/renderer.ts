// WebGL2 drawing for a validated frame. It draws what the compositor returned and
// decides nothing about placement or hits. Desktop and XR share it; each supplies views.
import type { Frame } from "../runtime/host.ts";
import type { SurfaceId, VolumeId } from "../surfaces/registry.ts";
import { axes, corners, LOOP } from "./math.ts";
import type { Sphere } from "./occlusion.ts";

export type Mat4 = Float32Array;

/**
 * The headset's measured depth of the real room for one view: a layer of a 2D array texture
 * holding window-space depth for a GL projection with these near and far planes.
 */
export interface RoomDepth {
  texture: WebGLTexture;
  layer: number;
  near: number;
  far: number;
}

export interface View {
  /** Column-major projection matrix. */
  projection: Mat4;
  /** Column-major world-to-eye matrix. */
  view: Mat4;
  viewport: { x: number; y: number; width: number; height: number };
  /** When present, the real room hides content behind it in this view. */
  room?: RoomDepth;
}

/**
 * How far behind the measured room surface it is taken to be, in metres. Panels stuck to a
 * wall sit 1 cm off it, and the sensor's depth is noisier than that, so without this they
 * would flicker in and out behind the wall.
 */
const ROOM_TOLERANCE = 0.04;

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
precision mediump float;
in vec2 uv;
uniform sampler2D surface;
out vec4 color;
void main() { color = texture(surface, uv); }`;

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
precision mediump float;
in vec3 vNormal;
in vec4 vColor;
out vec4 color;
void main() {
  vec3 n = normalize(vNormal);
  float light = 0.4 + 0.6 * max(dot(n, normalize(vec3(0.3, 1.0, 0.5))), 0.0);
  color = vec4(vColor.rgb * light, vColor.a);
}`;

const LINE_VS = `#version 300 es
in vec3 position;
uniform mat4 viewProj;
void main() {
  gl_Position = viewProj * vec4(position, 1.0);
  gl_PointSize = 10.0;
}`;

const LINE_FS = `#version 300 es
precision mediump float;
uniform vec4 tint;
out vec4 color;
void main() { color = tint; }`;

// Occluders write depth only, so content behind them fails the depth test and the camera
// feed shows through. Neither draws any colour.
const ROOM_VS = `#version 300 es
void main() {
  // One triangle that covers the viewport: (-1,-1), (3,-1), (-1,3).
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}`;

const ROOM_FS = `#version 300 es
precision highp float;
precision highp sampler2DArray;
uniform sampler2DArray depth;
uniform float layer;
uniform vec4 viewport;
uniform float near;
uniform float far;
uniform float tolerance;
out vec4 color;
void main() {
  vec2 uv = (gl_FragCoord.xy - viewport.xy) / viewport.zw;
  float w = texture(depth, vec3(uv, layer)).r;
  // Zero means no measurement (or a texture that cannot be sampled). Taken at face value it would
  // put the room at the near plane and hide everything, so leave such a pixel unoccluded.
  if (w <= 0.0) discard;
  // Window depth to metres, pushed back, and back to window depth.
  float d = near * far / (far - w * (far - near)) + tolerance;
  gl_FragDepth = far * (1.0 - near / d) / (far - near);
  color = vec4(0.0);
}`;

const SPHERE_VS = `#version 300 es
in vec3 position;
in vec4 sphere;
uniform mat4 viewProj;
void main() { gl_Position = viewProj * vec4(sphere.xyz + position * sphere.w, 1.0); }`;

const SPHERE_FS = `#version 300 es
precision mediump float;
out vec4 color;
void main() { color = vec4(0.0); }`;

/**
 * Triangles of a twice-subdivided octahedron, as flat x y z triples, grown so its flat faces
 * lie outside the unit sphere rather than cutting into it.
 */
function unitSphere(): Float32Array {
  const unit = (v: number[]) => {
    const l = Math.hypot(v[0], v[1], v[2]);
    return v.map((x) => x / l);
  };
  const mid = (a: number[], b: number[]) => unit([a[0] + b[0], a[1] + b[1], a[2] + b[2]]);
  let triangles: number[][][] = [];
  for (const x of [1, -1]) {
    for (const y of [1, -1]) {
      for (const z of [1, -1]) triangles.push([[x, 0, 0], [0, y, 0], [0, 0, z]]);
    }
  }
  for (let level = 0; level < 2; level++) {
    triangles = triangles.flatMap(([a, b, c]) => {
      const [ab, bc, ca] = [mid(a, b), mid(b, c), mid(c, a)];
      return [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]];
    });
  }
  // The nearest any face comes to the centre is the distance to its plane.
  let inner = 1;
  for (const [a, b, c] of triangles) {
    const u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    const v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    const n = unit([u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]);
    inner = Math.min(inner, Math.abs(n[0] * a[0] + n[1] * a[1] + n[2] * a[2]));
  }
  return new Float32Array(triangles.flat(2).map((x) => x / inner));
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
  #room: WebGLProgram;
  #roomVao: WebGLVertexArrayObject;
  #sphere: WebGLProgram;
  #sphereVao: WebGLVertexArrayObject;
  #sphereBuffer: WebGLBuffer;
  #sphereVertices: number;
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

    this.#room = program(gl, ROOM_VS, ROOM_FS);
    this.#roomVao = gl.createVertexArray()!;

    // One unit sphere mesh, drawn once per hand sphere with that sphere's centre and radius.
    this.#sphere = program(gl, SPHERE_VS, SPHERE_FS);
    this.#sphereVao = gl.createVertexArray()!;
    gl.bindVertexArray(this.#sphereVao);
    const mesh = unitSphere();
    this.#sphereVertices = mesh.length / 3;
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, mesh, gl.STATIC_DRAW);
    const vertex = gl.getAttribLocation(this.#sphere, "position");
    gl.enableVertexAttribArray(vertex);
    gl.vertexAttribPointer(vertex, 3, gl.FLOAT, false, 0, 0);
    this.#sphereBuffer = gl.createBuffer()!;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.#sphereBuffer);
    const sphere = gl.getAttribLocation(this.#sphere, "sphere");
    gl.enableVertexAttribArray(sphere);
    gl.vertexAttribPointer(sphere, 4, gl.FLOAT, false, 0, 0);
    gl.vertexAttribDivisor(sphere, 1);
    gl.bindVertexArray(null);
  }

  /** Writes the depth of the real room and the user's hands, without colour, so content behind them is not drawn. */
  #occlude(v: View, viewProj: Mat4, hands: number) {
    const gl = this.#gl;
    gl.colorMask(false, false, false, false);
    if (v.room) {
      const p = this.#room;
      gl.useProgram(p);
      gl.bindVertexArray(this.#roomVao);
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, v.room.texture);
      gl.uniform1f(gl.getUniformLocation(p, "layer"), v.room.layer);
      const { x, y, width, height } = v.viewport;
      gl.uniform4f(gl.getUniformLocation(p, "viewport"), x, y, width, height);
      gl.uniform1f(gl.getUniformLocation(p, "near"), v.room.near);
      gl.uniform1f(gl.getUniformLocation(p, "far"), v.room.far);
      gl.uniform1f(gl.getUniformLocation(p, "tolerance"), ROOM_TOLERANCE);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      // The texture is the browser's and only valid this frame; do not keep it bound.
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, null);
    }
    if (hands > 0) {
      gl.useProgram(this.#sphere);
      gl.bindVertexArray(this.#sphereVao);
      gl.uniformMatrix4fv(gl.getUniformLocation(this.#sphere, "viewProj"), false, viewProj);
      gl.drawArraysInstanced(gl.TRIANGLES, 0, this.#sphereVertices, hands);
    }
    gl.colorMask(true, true, true, true);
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
   * through. Content behind any of `hands` is hidden, as is content behind a view's `room`.
   */
  draw(
    frame: Frame,
    views: View[],
    framebuffer: WebGLFramebuffer | null,
    passthrough = false,
    hands: readonly Sphere[] = [],
  ) {
    const gl = this.#gl;
    this.#sync(frame);
    this.#syncMeshes(frame);
    if (hands.length > 0) {
      gl.bindBuffer(gl.ARRAY_BUFFER, this.#sphereBuffer);
      gl.bufferData(
        gl.ARRAY_BUFFER,
        new Float32Array(hands.flatMap((s) => [s.center.x, s.center.y, s.center.z, s.radius])),
        gl.STREAM_DRAW,
      );
    }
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

    for (const v of views) {
      gl.viewport(v.viewport.x, v.viewport.y, v.viewport.width, v.viewport.height);
      const viewProj = multiply(v.projection, v.view);
      this.#occlude(v, viewProj, hands.length);

      // Volumes are opaque and depth-tested, so they can go first in any order.
      gl.useProgram(this.#mesh);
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
    }
    gl.bindVertexArray(null);
  }
}
