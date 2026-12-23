// Served only by the local smoke test. Exercise the exported Godot WebXR
// adapter, including reuse of a controller slot in a single change event.
(() => {
  const pose = (x, y, z) => ({
    matrix: new Float32Array([1,0,0,0, 0,1,0,0, 0,0,1,0, x,y,z,1]),
  });
  const transform = pose(0, 1.6, 0);
  const view = {
    transform,
    projectionMatrix: new Float32Array([1,0,0,0, 0,1,0,0, 0,0,-1.001,-1, 0,0,-0.1,0]),
  };
  const controller = {
    handedness: "left", targetRayMode: "tracked-pointer", targetRaySpace: pose(0, 1.6, -0.1),
  };
  const hand = { ...controller, hand: new Map(), targetRaySpace: pose(-0.34, 1.59, -0.1) };
  const eyes = [view, { ...view }];
  const polygon = [{ x: -1, z: -1 }, { x: 1, z: -1 }, { x: 1, z: 1 }, { x: -1, z: 1 }];
  const wall = { matrix: new Float32Array([1,0,0,0, 0,0,1,0, 0,-1,0,0, 0,1.6,-1.6,1]) };
  const frame = {
    detectedMeshes: new Set([{}]),
    detectedPlanes: new Set([
      { planeSpace: null, polygon },
      { planeSpace: wall, polygon, semanticLabel: "wall_face" },
      { planeSpace: pose(0, 0.8, -1), polygon, semanticLabel: "table" },
    ]),
    getViewerPose: () => ({ transform, views: eyes }),
    getPose(space) {
      if (space === null) throw new DOMException("Lost plane", "InvalidStateError");
      return { transform: space };
    },
    fillPoses(_, space, data) {
      for (let i = 0; i < 25; i++) data.set(pose(-0.34, 1.5 + i * 0.004, -0.2).matrix, i * 16);
      return true;
    },
    fillJointRadii(_, data) {
      data.fill(0.009);
      return true;
    },
  };
  WebGL2RenderingContext.prototype.makeXRCompatible = async () => {};
  window.XRMediaBinding = undefined;
  let gl, ticks = 0;
  window.XRWebGLLayer = class {
    constructor(session, context) { gl = context; }
    getViewport(eye) { return { x: eyes.indexOf(eye) * 320, y: 0, width: 320, height: 320 }; }
  };
  window.XRWebGLBinding = class {
    constructor() {
      const old = gl.getParameter(gl.TEXTURE_BINDING_2D_ARRAY);
      this.texture = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, this.texture);
      gl.texStorage3D(gl.TEXTURE_2D_ARRAY, 1, gl.R8, 8, 8, 3);
      gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
      // A nearby wall, a far wall, and a silhouette crossing the red panel.
      const data = new Uint8Array(192).fill(204, 0, 64).fill(250, 64);
      for (let i = 128; i < 192; i += 8) data.fill(204, i, i + 5);
      gl.texSubImage3D(gl.TEXTURE_2D_ARRAY, 0, 0, 0, 0, 8, 8, 3, gl.RED, gl.UNSIGNED_BYTE, data);
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, old);
    }
    getDepthInformation(eye) {
      if (ticks >= 40) {
        // Move the wall through the fade band at the red panel, 2.0145 m deep where it is sampled.
        const distances = [1.786, 1.811, 1.836, 1.861, 1.886, 1.911];
        const projection = view.projectionMatrix.slice();
        projection[14] = -0.401 * distances[Math.min(5, Math.floor((ticks - 40) / 2))];
        return { texture: this.texture, imageIndex: 0, textureType: "texture-array", projectionMatrix: projection };
      }
      if (ticks >= 30) {
        // Test spatial and distance falloff independently, one per eye.
        const projection = view.projectionMatrix.slice();
        if (eye === eyes[1]) projection[14] = -0.74833; // 1.866 m at sample 204/255
        return { texture: this.texture, imageIndex: eye === eyes[0] ? 2 : 0,
          textureType: "texture-array", projectionMatrix: projection };
      }
      if (ticks >= 20) return null;
      return { texture: this.texture, imageIndex: eyes.indexOf(eye) ^ Number(ticks >= 10),
        textureType: "texture-array", projectionMatrix: view.projectionMatrix };
    }
  };
  const pixels = [];
  const levels = [];
  function samplePanels() {
    const old = gl.getParameter(gl.READ_FRAMEBUFFER_BINDING);
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, null);
    const rgba = new Uint8Array(4);
    const red = [];
    for (const x of [195, 515]) {
      gl.readPixels(x, 177, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, rgba);
      red.push(rgba[0]);
      if (ticks < 30) pixels.push(rgba[0] > 150 && rgba[1] < 120);
    }
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, old);
    if (ticks >= 40) {
      levels.push(red[0]);
      if (levels.length === 6) {
        const ok = levels.every((value, i) => Math.abs(value - 230 * (i + 1) / 7) < 5);
        console.log("WebXR six fade levels", ok, JSON.stringify(levels));
      }
    } else if (ticks < 30) console.log("WebXR red panel visibility", JSON.stringify(pixels));
    else console.log("WebXR soft boundaries", red.every(v => v > 10 && v < 215), JSON.stringify(red));
  }
  Object.defineProperty(navigator, "xr", { value: {
    isSessionSupported: async mode => mode === "immersive-ar",
    async requestSession(mode, options) {
      if (!options.optionalFeatures.includes("hand-tracking")) throw Error("Hand tracking not requested");
      const session = new EventTarget();
      if (!options.optionalFeatures.includes("depth-sensing") ||
          options.depthSensing?.usagePreference[0] !== "gpu-optimized") throw Error("Missing depth options");
      for (const feature of ["plane-detection", "mesh-detection"]) {
        if (!options.requiredFeatures.includes(feature) || options.optionalFeatures.includes(feature)) {
          throw Error("AR must require " + feature);
        }
      }
      session.enabledFeatures = ["depth-sensing", "hand-tracking", "plane-detection", "mesh-detection"];
      session.depthUsage = "gpu-optimized";
      const emit = (type, props) => session.dispatchEvent(Object.assign(new Event(type), props));
      session.updateRenderState = () => {};
      session.requestReferenceSpace = async () => new EventTarget();
      session.end = async () => {};
      session.visibilityState = "visible";
      session.requestAnimationFrame = callback => requestAnimationFrame(time => {
        // Tracking can disappear just before the user exits the session.
        if (ticks === 52) {
          frame.detectedPlanes.clear();
          frame.detectedMeshes.clear();
        }
        callback(time, { ...frame });
        if ([8, 18, 28, 38, 41, 43, 45, 47, 49, 51].includes(ticks)) samplePanels();
        ticks++;
        if (ticks === 5) emit("inputsourceschange", { added: [controller], removed: [] });
        if (ticks === 15) emit("inputsourceschange", { added: [hand], removed: [controller] });
        if (ticks === 30) emit("selectstart", { frame, inputSource: hand });
        if (ticks === 40) emit("selectend", { frame, inputSource: hand });
        if (ticks === 45) emit("inputsourceschange", { added: [controller], removed: [hand] });
        if (ticks === 55) emit("end", {});
      });
      return session;
    },
  } });

  const invoke = SpatialWebGuest.prototype.invoke;
  SpatialWebGuest.prototype.invoke = function (name, args) {
    invoke.call(this, name, args);
    if (name.endsWith("#on-pointer") && JSON.parse(args)[1] === 2) console.log("WebXR pinch released");
  };
  // Wait for the engine to finish startup before clicking Enter VR.
  const log = console.log;
  console.log = function (...args) {
    log.apply(this, args);
    if (args.join(" ").includes("OpenXR=false, apps=4")) {
      const canvas = document.querySelector("canvas");
      const click = type => canvas.dispatchEvent(new MouseEvent(type, {
        bubbles: true, clientX: 72, clientY: 38, button: 0, buttons: type === "mousedown" ? 1 : 0,
      }));
      setTimeout(() => {
        click("mousemove");
        click("mousedown");
        setTimeout(() => click("mouseup"), 150);
      }, 1000);
    }
  };
})();
