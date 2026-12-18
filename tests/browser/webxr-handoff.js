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
  const frame = {
    getViewerPose: () => ({ transform, views: [view, view] }),
    getPose: space => ({ transform: space }),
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
  window.XRWebGLLayer = class {
    getViewport() { return { x: 0, y: 0, width: 320, height: 320 }; }
  };
  Object.defineProperty(navigator, "xr", { value: {
    isSessionSupported: async mode => mode === "immersive-vr",
    async requestSession(mode, options) {
      if (!options.optionalFeatures.includes("hand-tracking")) throw Error("Hand tracking not requested");
      const session = new EventTarget();
      const emit = (type, props) => session.dispatchEvent(Object.assign(new Event(type), props));
      session.updateRenderState = () => {};
      session.requestReferenceSpace = async () => new EventTarget();
      session.end = async () => {};
      session.visibilityState = "visible";
      let ticks = 0;
      session.requestAnimationFrame = callback => requestAnimationFrame(time => {
        callback(time, frame);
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
