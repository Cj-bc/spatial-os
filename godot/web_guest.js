// The single-threaded Godot Web template cannot load the native Wasm extensions.
// Run the same four bundled core modules in the browser. The callback copies
// each view before returning to the guest, which may reuse or grow its memory.
window.SpatialWebGuest = class {
  constructor(app, base64, send) {
    const module = new WebAssembly.Module(Uint8Array.from(atob(base64), c => c.charCodeAt(0)));
    const bytes = (ptr, count, stride = 1) =>
      new Uint8Array(this.exports.memory.buffer, ptr, count * stride);
    const imports = {};
    if (app === "cube" || app === "clock") {
      imports["spatial:system/volumes@0.1.0"] = {
        "[constructor]volume": (x, y, z) => {
          send("volume", x, y, z);
          return 1;
        },
        "[resource-drop]volume": id => send("drop", id),
        "[method]volume.update": (_, p, pn, n, nn, c, cn, i, ni) =>
          send("mesh", bytes(p, pn, 4), bytes(n, nn, 4), bytes(c, cn), bytes(i, ni, 4)),
        "[method]volume.set-collider": (_, p, pn, i, ni) =>
          send("collider", bytes(p, pn, 4), bytes(i, ni, 4)),
      };
    } else {
      imports["spatial:system/surfaces@0.1.0"] = {
        "[constructor]window": (w, h) => {
          send("window", w, h);
          return 1;
        },
        "[resource-drop]window": id => send("drop", id),
        "[method]window.update": (_, ptr, count) => send("pixels", bytes(ptr, count)),
      };
    }
    if (app === "clock") {
      imports["spatial:system/clock@0.1.0"] = {
        now: ptr => {
          const view = new DataView(this.exports.memory.buffer);
          view.setBigInt64(ptr, BigInt(Math.floor(Date.now() / 1000)), true);
          view.setUint32(ptr + 8, 0, true);
        },
        "utc-offset": seconds => -60 * new Date(Number(seconds) * 1000).getTimezoneOffset(),
      };
    }
    this.exports = new WebAssembly.Instance(module, imports).exports;
  }

  invoke(name, args) {
    this.exports[name](...JSON.parse(args));
  }
};
