// The weather interface: rounding, caching, limits, the Open-Meteo mapping, and the
// three weather apps running on the real host with made-up weather. Run `deno task build` first.
import { assert, assertEquals, assertNotEquals, assertRejects, assertThrows } from "@std/assert";
import type { HostClock } from "../host/runtime/clock.ts";
import {
  type CompositorModule,
  Host,
  type TimedVolumeAppModule,
  type WeatherVolumeAppModule,
} from "../host/runtime/host.ts";
import {
  bindWeather,
  conditionFromWmo,
  type Conditions,
  type Coordinates,
  fetchOpenMeteo,
  roundPlace,
  sampleConditions,
  sampleSource,
  WEATHER_LIMITS,
  WeatherError,
  WeatherService,
  type WeatherSource,
} from "../host/runtime/weather.ts";

const load = async (name: string, path: string) => WebAssembly.compile(await Deno.readFile(`web/gen/${name}/${path}`));
const mod = async <T>(name: string) => (await import(`../web/gen/${name}/${name}.js`)) as T;
const tick = () => new Promise((r) => setTimeout(r, 0));

/** A source that counts its fetches and answers each with the sample weather. */
function countingSource(here?: Coordinates): WeatherSource & { asked: Coordinates[]; fail: boolean } {
  return {
    asked: [],
    fail: false,
    here: () => here,
    fetch(place) {
      this.asked.push(place);
      return this.fail ? Promise.reject(new Error("offline")) : Promise.resolve(sampleConditions("rain", place));
    },
  };
}

Deno.test("places are rounded to a tenth of a degree, longitudes wrapped", () => {
  assertEquals(roundPlace({ latitude: 35.6812, longitude: 139.7671 }), { latitude: 35.7, longitude: 139.8 });
  assertEquals(roundPlace({ latitude: 95, longitude: 181 }), { latitude: 90, longitude: -179 });
  assertEquals(roundPlace({ latitude: -0.01, longitude: -0.01 }), { latitude: 0, longitude: 0 });
});

Deno.test("here is rounded before an app sees it", () => {
  const w = bindWeather(new WeatherService(sampleSource("clear", { latitude: 35.68123, longitude: 139.76712 })));
  assertEquals(w.here(), { latitude: 35.7, longitude: 139.8 });
  assertEquals(bindWeather(new WeatherService(sampleSource("clear"))).here(), undefined);
});

Deno.test("weather is fetched once, answered from the cache, and refreshed later", async () => {
  let now = 0;
  const source = countingSource();
  const service = new WeatherService(source, () => now);
  const w = bindWeather(service);
  const place = { latitude: 51.5072, longitude: -0.1276 };
  assertEquals(w.at(place), undefined, "nothing until the fetch lands");
  await tick();
  const first = w.at(place);
  assertEquals(first?.condition, "rain");
  assertEquals(source.asked, [{ latitude: 51.5, longitude: -0.1 }], "only the rounded place is sent");
  now += WEATHER_LIMITS.refreshMs - 1;
  w.at(place);
  assertEquals(source.asked.length, 1);
  now += 1;
  assertEquals(w.at(place), first, "the old weather is kept while the new is fetched");
  assertEquals(source.asked.length, 2);
});

Deno.test("a failed fetch is retried after a minute, not every tick", async () => {
  let now = 0;
  const source = countingSource();
  source.fail = true;
  const w = bindWeather(new WeatherService(source, () => now));
  const place = { latitude: 1, longitude: 2 };
  w.at(place);
  await tick();
  w.at(place);
  assertEquals(source.asked.length, 1);
  now += WEATHER_LIMITS.retryMs;
  source.fail = false;
  w.at(place);
  await tick();
  assertEquals(w.at(place)?.condition, "rain");
});

Deno.test("an app may ask about only so many places", () => {
  const w = bindWeather(new WeatherService(countingSource()));
  for (let i = 0; i < WEATHER_LIMITS.maxPlacesPerApp; i++) w.at({ latitude: i, longitude: 0 });
  const source = countingSource();
  const limited = bindWeather(new WeatherService(source));
  for (let i = 0; i <= WEATHER_LIMITS.maxPlacesPerApp; i++) limited.at({ latitude: i, longitude: 0 });
  assertEquals(source.asked.length, WEATHER_LIMITS.maxPlacesPerApp);
  // A place already asked about still works.
  limited.at({ latitude: 0, longitude: 0 });
  assertThrows(() => limited.at({ latitude: NaN, longitude: 0 }), WeatherError);
});

Deno.test("bad weather from a source never reaches an app", async () => {
  const source: WeatherSource = {
    here: () => undefined,
    fetch: () => Promise.resolve({ ...sampleConditions("clear", { latitude: 0, longitude: 0 }), temperature: NaN }),
  };
  const w = bindWeather(new WeatherService(source));
  w.at({ latitude: 0, longitude: 0 });
  await tick();
  assertEquals(w.at({ latitude: 0, longitude: 0 }), undefined);
});

Deno.test("WMO codes map onto the conditions", () => {
  const cases: [number, Conditions["condition"]][] = [
    [0, "clear"],
    [2, "partly-cloudy"],
    [3, "cloudy"],
    [45, "fog"],
    [53, "drizzle"],
    [63, "rain"],
    [81, "rain"],
    [73, "snow"],
    [86, "snow"],
    [95, "thunderstorm"],
  ];
  for (const [code, condition] of cases) assertEquals(conditionFromWmo(code), condition, String(code));
});

Deno.test("Open-Meteo's answer is read in the interface's units", async () => {
  let url = "";
  const get = ((u: string) => {
    url = u;
    return Promise.resolve(
      new Response(JSON.stringify({
        utc_offset_seconds: 32400,
        current: {
          temperature_2m: 6.4,
          weather_code: 61,
          cloud_cover: 88,
          precipitation: 0.6,
          wind_speed_10m: 4.2,
          wind_direction_10m: 320,
          is_day: 0,
        },
      })),
    );
  }) as unknown as typeof fetch;
  const c = await fetchOpenMeteo({ latitude: 35.7, longitude: 139.8 }, get);
  assertEquals(c, {
    condition: "rain",
    temperature: 6.4,
    cloudCover: 0.88,
    precipitation: 0.6,
    windSpeed: 4.2,
    windDirection: 320,
    isDay: false,
    utcOffset: 32400,
  });
  assert(url.includes("latitude=35.7") && url.includes("wind_speed_unit=ms"));
  const down = (() => Promise.resolve(new Response("", { status: 503 }))) as unknown as typeof fetch;
  await assertRejects(() => fetchOpenMeteo({ latitude: 0, longitude: 0 }, down), WeatherError);
});

const DEC_21_NOON_JST = 1_797_822_000_000;
const clock: HostClock = { now: () => DEC_21_NOON_JST, utcOffset: () => 9 * 3600 };

async function bootWeather(source: WeatherSource) {
  const faults: string[] = [];
  const host = await Host.create(
    "compositor",
    await mod<CompositorModule>("compositor"),
    load,
    { onFault: (who, e) => faults.push(`${who}: ${e}`) },
    clock,
    new WeatherService(source, clock.now),
  );
  return { host, faults };
}

for (const app of ["terrarium", "sky-window", "globe"]) {
  Deno.test(`${app} draws, and redraws once the weather arrives`, async () => {
    const source = countingSource({ latitude: 35.68, longitude: 139.69 });
    const { host, faults } = await bootWeather(source);
    const owner = await host.launch(app, await mod<WeatherVolumeAppModule>(app), "weather-volume-app");
    host.frame([]);
    const volume = host.registry.volumesOwnedBy(owner)[0];
    assert(volume.mesh.positions.length > 3000, "something is drawn before any weather");
    assert(volume.collider, "it can be pointed at");
    const before = volume.mesh.colors;
    assert(source.asked.length > 0, "it asked for weather");
    await tick();
    (clock as { now: () => number }).now = () => DEC_21_NOON_JST + 1000;
    host.frame([]);
    assertNotEquals(host.registry.volumesOwnedBy(owner)[0].mesh.colors, before);
    assertEquals(faults, []);
    (clock as { now: () => number }).now = () => DEC_21_NOON_JST;
  });
}

Deno.test("the weather interface is granted only to weather-volume-app launches", async () => {
  const { host } = await bootWeather(countingSource());
  const terrarium = await mod<TimedVolumeAppModule>("terrarium");
  await assertRejects(
    () => host.launch("terrarium", terrarium, "timed-volume-app"),
    TypeError,
    "spatial:system/weather",
  );
  host.frame([]);
  assertEquals(host.registry.volumes(), []);
});
