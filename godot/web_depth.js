// Godot owns a placeholder array texture. At bind time the Web export
// substitutes the browser-owned array for this frame only, without copying
// depth to the CPU or modifying Godot's texture ownership table.
window.SpatialDepth = (() => {
  let active, binding, xr, handle, texture;
  const views = new Float32Array(7);

  async function request(mode, options, runtime) {
    xr = runtime;
    peakPlanes = peakMeshes = 0;
    planeCount = meshCount = null;
    if (mode !== "immersive-ar") return navigator.xr.requestSession(mode, options);
    const session = await navigator.xr.requestSession(mode, {
      ...options, depthSensing: { usagePreference: ["gpu-optimized"], dataFormatPreference: [] },
    });
    if (session.enabledFeatures?.includes("depth-sensing") && session.depthUsage === "gpu-optimized") {
      active = session;
      session.addEventListener("end", () => {
        if (active === session) active = binding = texture = null;
      }, { once: true });
    } else {
      console.info("Spatial OS: AR without GPU depth");
    }
    return session;
  }

  function update(id) {
    handle = id;
    texture = null;
    views[2] = views[5] = -1;
    if (!active || xr.session !== active || !xr.frame || xr.pose?.views.length !== 2) return null;
    try {
      binding ??= xr.gl_binding ?? new XRWebGLBinding(active, xr.gl);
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
      // The internal framebuffer is flipped when blitted to XRWebGLLayer.
      // Direct rendering into a projection layer already has the correct Y.
      views[6] = Number(xr.disable_webxr_layers);
      return texture ? views : null;
    } catch (error) {
      texture = null;
      if (error.name !== "InvalidStateError") {
        active = binding = null;
        console.warn("Spatial OS: GPU occlusion unavailable", error);
      }
      return null;
    }
  }

  function resolve(id, original) {
    return texture && xr.frame && id === handle ? texture : original;
  }

  let planeCount, meshCount, peakPlanes, peakMeshes;

  // Keep a session high-water mark even when tracking stops during exit.
  function sampleRoom() {
    if (!xr?.frame || !xr.space) return false;
    let planes, meshes;
    try {
      planes = xr.frame.detectedPlanes?.size;
    } catch (error) {
      planes = error.name;
    }
    try {
      meshes = xr.frame.detectedMeshes?.size;
    } catch (error) {
      meshes = error.name;
    }
    const changed = planes !== planeCount || meshes !== meshCount;
    planeCount = planes;
    meshCount = meshes;
    if (typeof planes === "number") peakPlanes = Math.max(peakPlanes, planes);
    if (typeof meshes === "number") peakMeshes = Math.max(peakMeshes, meshes);
    return changed;
  }

  function roomStatus() {
    const enabled = xr.session?.enabledFeatures;
    const state = name => !enabled ? "?" : enabled.includes(name) ? "on" : "off";
    return `planes=${state("plane-detection")}, meshes=${state("mesh-detection")} (${meshCount ?? "?"})` +
      ` | peak planes=${peakPlanes}, meshes=${peakMeshes}`;
  }

  let planeIssue = "";
  function planes() {
    if (!xr?.frame || !xr.space) return null;
    const result = [];
    planeIssue = "";
    try {
      const detected = xr.frame.detectedPlanes;
      if (!detected) {
        planeIssue = "unavailable (check browser permissions)";
        return result;
      }
      for (const plane of detected) {
        try {
          const pose = xr.frame.getPose(plane.planeSpace, xr.space);
          if (!pose || plane.polygon.length < 3) continue;
          let label = (plane.semanticLabel ?? "").toLowerCase();
          if (label === "wall_face") label = "wall";
          if (label === "other" || label === "unknown") label = "";
          result.push({ matrix: pose.transform.matrix, polygon: plane.polygon, label });
        } catch (error) {
          // A lost plane must not hide other valid anchors.
          planeIssue = error.name;
        }
      }
      if (result.length) planeIssue = "";
      else if (!planeIssue) planeIssue = detected.size ? "no tracked poses" : "0 planes returned";
    } catch (error) {
      planeIssue = error.name;
    }
    return result;
  }

  return { request, update, resolve, planes, sampleRoom, roomStatus, get planeIssue() { return planeIssue; } };
})();
