// The single-threaded Godot Web template cannot load the native Wasm extension.
// Run the same core modules in the browser, with the same imports as Wasmi
// (godot/guest.gd). Each import calls `send` with its name and arguments; the
// callback copies each view before returning to the guest, which may reuse or
// grow its memory. JavaScriptBridge drops a callback's return value, so the
// GDScript side leaves its answer in `result`, or a refusal in `failure`.
window.SpatialWebGuest = class {
  constructor(base64, interfaces, send) {
    this.problem = "";
    this.result = 0;
    this.failure = "";
    const bytes = (ptr, count, stride = 1) =>
      new Uint8Array(this.exports.memory.buffer, ptr, count * stride);
    const call = (...args) => {
      this.result = 0;
      this.failure = "";
      send(...args);
      if (this.failure) throw new Error(`${args[0]}: ${this.failure}`);
      return this.result;
    };
    const granted = JSON.parse(interfaces);
    const imports = {};
    if (granted.includes("surfaces")) {
      imports["spatial:system/surfaces@0.1.0"] = {
        "[constructor]window": (w, h) => call("window_new", w, h),
        "[resource-drop]window": handle => { call("window_drop", handle); },
        "[method]window.update": (handle, ptr, count) => { call("window_update", handle, bytes(ptr, count)); },
      };
    }
    if (granted.includes("volumes")) {
      imports["spatial:system/volumes@0.1.0"] = {
        "[constructor]volume": (x, y, z) => call("volume_new", x, y, z),
        "[resource-drop]volume": handle => { call("volume_drop", handle); },
        "[method]volume.update": (handle, p, pn, n, nn, c, cn, i, ni) => {
          call("volume_update", handle, bytes(p, pn, 4), bytes(n, nn, 4), bytes(c, cn), bytes(i, ni, 4));
        },
        "[method]volume.set-collider": (handle, p, pn, i, ni) => {
          call("volume_set_collider", handle, bytes(p, pn, 4), bytes(i, ni, 4));
        },
      };
    }
    if (granted.includes("clock")) {
      imports["spatial:system/clock@0.1.0"] = {
        now: ptr => {
          const seconds = call("clock_now");
          // datetime { seconds: s64, nanoseconds: u32 }; apps get whole seconds.
          const view = new DataView(this.exports.memory.buffer);
          view.setBigInt64(ptr, BigInt(seconds), true);
          view.setUint32(ptr + 8, 0, true);
        },
        "utc-offset": (seconds, nanoseconds) => call("clock_utc_offset", Number(seconds), nanoseconds),
      };
    }
    try {
      const module = new WebAssembly.Module(Uint8Array.from(atob(base64), c => c.charCodeAt(0)));
      this.exports = new WebAssembly.Instance(module, imports).exports;
    } catch (e) {
      this.problem = String(e);
    }
  }

  has(name) {
    return typeof this.exports?.[name] === "function";
  }

  /** Calls an export. Returns the trap, or an empty string. */
  invoke(name, args) {
    try {
      this.exports[name](...JSON.parse(args));
      return "";
    } catch (e) {
      return `${name}: ${e}`;
    }
  }
};
