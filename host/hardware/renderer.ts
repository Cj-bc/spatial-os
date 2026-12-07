// WebGL2 drawing for a validated frame. It draws what the compositor returned and
// decides nothing about placement or hits. Desktop and XR share it; each supplies views.
import type { Frame } from "../runtime/host.ts";
import type { SurfaceId } from "../surfaces/registry.ts";
import { axes, corners, LOOP } from "./math.ts";

export type Mat4 = Float32Array;

export interface View {
  /** Column-major projection matrix. */
  projection: Mat4;
  /** Column-major world-to-eye matrix. */
  view: Mat4;
  viewport: { x: number; y: number; width: number; height: number };
}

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
  #textures = new Map<SurfaceId, { texture: WebGLTexture; version: number }>();

  constructor(gl: WebGL2RenderingContext) {
    this.#gl = gl;
    this.#quad = program(gl, QUAD_VS, QUAD_FS);
    this.#line = program(gl, LINE_VS, LINE_FS);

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
    gl.bindVertexArray(null);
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

  /** With `passthrough`, the background is cleared to transparent so the camera feed shows through. */
  draw(frame: Frame, views: View[], framebuffer: WebGLFramebuffer | null, passthrough = false) {
    const gl = this.#gl;
    this.#sync(frame);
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
