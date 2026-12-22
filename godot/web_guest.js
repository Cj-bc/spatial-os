// The single-threaded Godot Web template cannot load the native Wasm extensions.
// Run the same four bundled core modules in the browser. The callback copies
// each view before returning to the guest, which may reuse or grow its memory.
const VOLUME_APPS = ["cube", "clock", "terrarium", "sky-window", "globe"];
const TIMED_APPS = ["clock", "terrarium", "sky-window", "globe"];
const WEATHER_APPS = ["terrarium", "sky-window", "globe"];

// spatial:system/weather for the browser, shared by every guest on the page. It works like
// host/runtime/weather.ts: places rounded to 0.1°, Open-Meteo fetched in the background,
// guests answered at once from the cache. ?weather= and ?location= override, as on the
// TS page; otherwise the browser is asked where it is.
const Weather = (() => {
  const CONDITIONS = ["clear", "partly-cloudy", "cloudy", "fog", "drizzle", "rain", "snow", "thunderstorm"];
  const SAMPLES = {
    "clear": [24, 0.05, 0], "partly-cloudy": [19, 0.45, 0], "cloudy": [15, 0.95, 0], "fog": [9, 1, 0],
    "drizzle": [13, 0.9, 0.4], "rain": [17, 1, 3.5], "snow": [-2, 1, 1.5], "thunderstorm": [22, 1, 9],
  };
  const round = (lat, lon) => [
    Math.min(90, Math.max(-90, Math.round(lat * 10) / 10)) + 0,
    ((((Math.round(lon * 10) / 10 + 180) % 360) + 360) % 360) - 180 + 0,
  ];
  const wmo = (code) =>
    code === 0 ? "clear" : code <= 2 ? "partly-cloudy" : code === 3 ? "cloudy"
    : code === 45 || code === 48 ? "fog" : code >= 51 && code <= 57 ? "drizzle"
    : (code >= 61 && code <= 67) || (code >= 80 && code <= 82) ? "rain"
    : (code >= 71 && code <= 77) || code === 85 || code === 86 ? "snow"
    : code >= 95 ? "thunderstorm" : "cloudy";
  let started = false, demo = "", here = null;
  const cache = new Map();
  function start(settings) {
    if (started) return;
    started = true;
    const params = new URLSearchParams(location.search);
    demo = params.get("weather") ?? settings.demo ?? "";
    if (!CONDITIONS.includes(demo)) demo = "";
    const [lat, lon] = (params.get("location") ?? "").split(",").map(Number);
    if (params.has("location") && Number.isFinite(lat) && Number.isFinite(lon)) here = round(lat, lon);
    else if (settings.here) here = round(...settings.here);
    else if (demo) here = round(35.68, 139.69);
    else if ("geolocation" in navigator) {
      navigator.geolocation.getCurrentPosition(
        (p) => here = round(p.coords.latitude, p.coords.longitude),
        (e) => console.warn("no location for the weather apps:", e.message),
        { enableHighAccuracy: false, maximumAge: 30 * 60 * 1000, timeout: 60_000 },
      );
    }
  }
  const value = (o) => ({ ...o, condition: CONDITIONS.indexOf(o.condition) });
  function sample(lat, lon) {
    const [t, cloud, rain] = SAMPLES[demo];
    const wobble = Math.round(Math.sin(lat * 12.9898 + lon * 78.233) * 4);
    return value({
      condition: demo, temperature: t + wobble - Math.round(Math.abs(lat) / 15), cloud, rain,
      wind: 3, direction: 270, day: true, offset: Math.round(lon / 15) * 3600,
    });
  }
  async function fetchPlace(lat, lon) {
    const q = new URLSearchParams({
      latitude: String(lat), longitude: String(lon),
      current: "temperature_2m,weather_code,cloud_cover,precipitation,wind_speed_10m,wind_direction_10m,is_day",
      wind_speed_unit: "ms", timezone: "auto",
    });
    const res = await fetch(`https://api.open-meteo.com/v1/forecast?${q}`, { credentials: "omit", referrerPolicy: "no-referrer" });
    if (!res.ok) throw new Error(`weather service answered ${res.status}`);
    const body = await res.json();
    const c = body.current;
    const v = value({
      condition: wmo(Number(c.weather_code)), temperature: Number(c.temperature_2m),
      cloud: Math.min(1, Math.max(0, Number(c.cloud_cover) / 100)), rain: Math.max(0, Number(c.precipitation)),
      wind: Math.max(0, Number(c.wind_speed_10m)), direction: Number(c.wind_direction_10m),
      day: Number(c.is_day) === 1, offset: Math.round(Number(body.utc_offset_seconds)),
    });
    if (![v.temperature, v.cloud, v.rain, v.wind, v.direction, v.offset].every(Number.isFinite)) {
      throw new Error("weather service gave invalid conditions");
    }
    return v;
  }
  function at(lat, lon) {
    if (!Number.isFinite(lat) || !Number.isFinite(lon)) return null;
    [lat, lon] = round(lat, lon);
    const key = `${lat},${lon}`;
    let e = cache.get(key);
    if (!e) {
      if (cache.size >= 32) return null;
      e = { value: null, at: -Infinity, busy: false };
      cache.set(key, e);
    }
    if (demo) e.value ??= sample(lat, lon);
    else if (!e.busy && performance.now() - e.at >= (e.value ? 600_000 : 60_000)) {
      e.busy = true;
      fetchPlace(lat, lon).then(
        (v) => e.value = v,
        (err) => console.warn("weather fetch failed", key, err),
      ).finally(() => (e.busy = false, e.at = performance.now()));
    }
    return e.value;
  }
  return { start, at, here: () => here };
})();

// The see-through triangles of a mesh go after the opaque ones, each kept in order, so
// GDScript never walks the indices. Returns the reordered indices as bytes and how many
// indices come first.
function clearLast(indexBytes, rgba) {
  const src = new Uint32Array(indexBytes.buffer.slice(indexBytes.byteOffset, indexBytes.byteOffset + indexBytes.byteLength));
  const out = new Uint32Array(src.length);
  const clear = [];
  let n = 0;
  for (let t = 0; t + 2 < src.length; t += 3) {
    const [a, b, c] = [src[t], src[t + 1], src[t + 2]];
    if (rgba[a * 4 + 3] === 255 && rgba[b * 4 + 3] === 255 && rgba[c * 4 + 3] === 255) {
      out[n++] = a; out[n++] = b; out[n++] = c;
    } else clear.push(a, b, c);
  }
  out.set(clear, n);
  return [new Uint8Array(out.buffer), n];
}

window.SpatialWebGuest = class {
  constructor(app, base64, send, weatherSettings = "{}") {
    const module = new WebAssembly.Module(Uint8Array.from(atob(base64), c => c.charCodeAt(0)));
    const bytes = (ptr, count, stride = 1) =>
      new Uint8Array(this.exports.memory.buffer, ptr, count * stride);
    const imports = {};
    if (VOLUME_APPS.includes(app)) {
      imports["spatial:system/volumes@0.1.0"] = {
        "[constructor]volume": (x, y, z) => {
          send("volume", x, y, z);
          return 1;
        },
        "[resource-drop]volume": id => send("drop", id),
        "[method]volume.update": (_, p, pn, n, nn, c, cn, i, ni) => {
          const [order, split] = clearLast(bytes(i, ni, 4), bytes(c, cn));
          send("mesh", bytes(p, pn, 4), bytes(n, nn, 4), bytes(c, cn), order, split);
        },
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
    if (TIMED_APPS.includes(app)) {
      imports["spatial:system/clock@0.1.0"] = {
        now: ptr => {
          const view = new DataView(this.exports.memory.buffer);
          view.setBigInt64(ptr, BigInt(Math.floor(Date.now() / 1000)), true);
          view.setUint32(ptr + 8, 0, true);
        },
        "utc-offset": seconds => -60 * new Date(Number(seconds) * 1000).getTimezoneOffset(),
      };
    }
    if (WEATHER_APPS.includes(app)) {
      Weather.start(JSON.parse(weatherSettings));
      // option<coordinates> and option<conditions>, laid out as wit-bindgen expects.
      imports["spatial:system/weather@0.1.0"] = {
        here: ptr => {
          const view = new DataView(this.exports.memory.buffer);
          const h = Weather.here();
          for (let i = 0; i < 12; i += 4) view.setUint32(ptr + i, 0, true);
          if (h) {
            view.setUint8(ptr, 1);
            view.setFloat32(ptr + 4, h[0], true);
            view.setFloat32(ptr + 8, h[1], true);
          }
        },
        at: (lat, lon, ptr) => {
          const view = new DataView(this.exports.memory.buffer);
          const w = Weather.at(lat, lon);
          for (let i = 0; i < 36; i += 4) view.setUint32(ptr + i, 0, true);
          if (w) {
            view.setUint8(ptr, 1);
            view.setUint8(ptr + 4, w.condition);
            view.setFloat32(ptr + 8, w.temperature, true);
            view.setFloat32(ptr + 12, w.cloud, true);
            view.setFloat32(ptr + 16, w.rain, true);
            view.setFloat32(ptr + 20, w.wind, true);
            view.setFloat32(ptr + 24, w.direction, true);
            view.setUint8(ptr + 28, w.day ? 1 : 0);
            view.setInt32(ptr + 32, w.offset, true);
          }
        },
      };
    }
    this.exports = new WebAssembly.Instance(module, imports).exports;
  }

  invoke(name, args) {
    this.exports[name](...JSON.parse(args));
  }
};
