// Quest WebXR supplies window depth as one GPU texture array per frame.
// Seed Godot's reversed-Z buffer before opaque and translucent geometry so
// panels, hands, plates and XR Tools rays all use the same occlusion test.
window.SpatialDepth = (() => {
  const vertex = `#version 300 es
#extension GL_OVR_multiview2 : require
layout(num_views=2) in;
flat out highp int eye;
out highp vec2 uv;
void main() {
  eye = int(gl_ViewID_OVR);
  uv = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  gl_Position = vec4(uv * 2.0 - 1.0, 0.0, 1.0);
}`;
  const fragment = `#version 300 es
precision highp float;
flat in highp int eye;
in highp vec2 uv;
uniform highp sampler2DArray sensed;
uniform vec3 views[2];
uniform vec2 planes;
uniform bool flipY;
out vec4 color;
void main() {
  vec3 view = views[eye];
  if (view.z < 0.0) discard;
  vec2 st = vec2(uv.x, flipY ? 1.0 - uv.y : uv.y);
  float sampleZ = texture(sensed, vec3(st, view.z)).r;
  if (sampleZ <= 0.0 || sampleZ >= 1.0) discard;
  float meters = view.y / min(2.0 * sampleZ - 1.0 + view.x, -0.000001);
  // Match the TS host's tolerance for noisy surfaces and coplanar panels.
  meters = meters * 1.03 + 0.02;
  gl_FragDepth = clamp((planes.y / meters - 1.0) * planes.x / (planes.y - planes.x), 0.0, 1.0);
  color = vec4(0.0);
}`;

  let near, far, active, binding, pass, previousFrame;
  const views = new Float32Array(6);

  function createPass(gl) {
    const ext = gl.getExtension("OVR_multiview2");
    if (!ext) throw Error("Multiview unavailable");
    const program = gl.createProgram();
    for (const [type, source] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
      const shader = gl.createShader(type);
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
      gl.deleteShader(shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
      const message = gl.getProgramInfoLog(program);
      gl.deleteProgram(program);
      throw Error(message);
    }
    const uniform = name => gl.getUniformLocation(program, name);
    return { ext, program, views: uniform("views[0]"), planes: uniform("planes"), flip: uniform("flipY") };
  }

  async function request(mode, options) {
    if (mode !== "immersive-ar") return navigator.xr.requestSession(mode, options);
    const session = await navigator.xr.requestSession(mode, {
      ...options, depthSensing: { usagePreference: ["gpu-optimized"], dataFormatPreference: [] },
    });
    if (session.enabledFeatures?.includes("depth-sensing") && session.depthUsage === "gpu-optimized") {
      active = session;
      session.addEventListener("end", () => {
        if (active === session) active = binding = previousFrame = null;
      }, { once: true });
    } else {
      console.info("Spatial OS: AR without GPU depth");
    }
    return session;
  }

  function draw(xr, gl) {
    if (!active || xr.session !== active || !xr.frame || xr.frame === previousFrame ||
        xr.pose?.views.length !== 2 || xr.gl !== gl) return;
    try {
      binding ??= xr.gl_binding ?? new XRWebGLBinding(active, gl);
      pass ??= createPass(gl);
      if (!gl.getParameter(gl.DRAW_FRAMEBUFFER_BINDING) ||
          gl.getFramebufferAttachmentParameter(gl.DRAW_FRAMEBUFFER, gl.COLOR_ATTACHMENT0,
            pass.ext.FRAMEBUFFER_ATTACHMENT_TEXTURE_NUM_VIEWS_OVR) !== 2) return;
      previousFrame = xr.frame;
      let texture;
      for (let eye = 0; eye < 2; eye++) {
        const view = xr.pose.views[eye];
        const info = binding.getDepthInformation(view);
        views[eye * 3 + 2] = -1;
        if (!info || info.isValid === false || !info.texture) continue;
        if (info.textureType && info.textureType !== "texture-array") continue;
        if (texture && texture !== info.texture) continue;
        texture = info.texture;
        const z = info.projectionMatrix ?? view.projectionMatrix;
        views[eye * 3] = z[10];
        views[eye * 3 + 1] = z[14];
        views[eye * 3 + 2] = info.imageIndex ?? eye;
        if (!info.projectionMatrix && info.depthNear > 0 && info.depthFar > info.depthNear) {
          const n = info.depthNear, f = info.depthFar;
          views[eye * 3] = isFinite(f) ? -(f + n) / (f - n) : -1;
          views[eye * 3 + 1] = isFinite(f) ? -2 * n * f / (f - n) : -2 * n;
        }
      }
      // Godot flips Y when blitting its internal target to XRWebGLLayer,
      // but renders directly into projection layers without the flip.
      if (texture) render(gl, texture, xr.disable_webxr_layers);
    } catch (error) {
      // A temporarily unavailable frame must not disable future depth frames.
      if (error.name === "InvalidStateError") return;
      active = binding = previousFrame = null;
      console.warn("Spatial OS: GPU occlusion unavailable", error);
    }
  }

  function render(gl, texture, flip) {
    // Godot has enabled GEQUAL and depth writes at its depth/stencil clear.
    // Restore every state we touch, including the browser-owned depth texture.
    const program = gl.getParameter(gl.CURRENT_PROGRAM);
    const unit = gl.getParameter(gl.ACTIVE_TEXTURE);
    const mask = gl.getParameter(gl.COLOR_WRITEMASK);
    const cull = gl.isEnabled(gl.CULL_FACE);
    gl.activeTexture(gl.TEXTURE0);
    const old = gl.getParameter(gl.TEXTURE_BINDING_2D_ARRAY);
    const sampler = gl.getParameter(gl.SAMPLER_BINDING);
    try {
      gl.disable(gl.CULL_FACE);
      gl.colorMask(false, false, false, false);
      gl.useProgram(pass.program);
      gl.bindSampler(0, null);
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, texture);
      gl.uniform3fv(pass.views, views);
      gl.uniform2f(pass.planes, near, far);
      gl.uniform1i(pass.flip, flip);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    } finally {
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, old);
      gl.bindSampler(0, sampler);
      gl.activeTexture(unit);
      gl.useProgram(program);
      gl.colorMask(...mask);
      if (cull) gl.enable(gl.CULL_FACE);
    }
  }

  return { request, draw, configure(n, f) { near = n; far = f; } };
})();
