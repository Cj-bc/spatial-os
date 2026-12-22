// Host side of the `spatial:system/weather` interface. Only `weather-volume-app` instances
// get it. Apps never reach the network: they name a place, the host looks its weather up
// in the background and answers from what it holds. Places are rounded to 0.1 degrees
// before anything is asked or sent, here included, so neither an app nor the weather
// service learns more than the town.

export interface Coordinates {
  latitude: number;
  longitude: number;
}

/** The WIT `condition` enum as jco lowers it. */
export const CONDITIONS = [
  "clear",
  "partly-cloudy",
  "cloudy",
  "fog",
  "drizzle",
  "rain",
  "snow",
  "thunderstorm",
] as const;
export type Condition = typeof CONDITIONS[number];

/** The WIT `conditions` record as jco lowers it. */
export interface Conditions {
  condition: Condition;
  temperature: number;
  cloudCover: number;
  precipitation: number;
  windSpeed: number;
  windDirection: number;
  isDay: boolean;
  utcOffset: number;
}

/** Where the host gets the user's location and the weather from. Tests pass fake ones. */
export interface WeatherSource {
  /** Where the user is, as precisely as known, or undefined while unknown. */
  here(): Coordinates | undefined;
  /** The weather at `place`, which is already rounded. */
  fetch(place: Coordinates): Promise<Conditions>;
}

export const WEATHER_LIMITS = {
  /** Distinct places one app may ask about. More are answered with none. */
  maxPlacesPerApp: 32,
  /** How long fetched weather is kept before it is fetched again, in ms. */
  refreshMs: 10 * 60 * 1000,
  /** How long to wait before trying a place again after a failed fetch, in ms. */
  retryMs: 60 * 1000,
} as const;

export class WeatherError extends Error {
  override name = "WeatherError";
}

/** Rounds to 0.1 degrees and wraps the longitude into [-180, 180). */
export function roundPlace(p: Coordinates): Coordinates {
  const lat = Math.round(Math.max(-90, Math.min(90, p.latitude)) * 10) / 10;
  const lon = Math.round((((p.longitude + 180) % 360 + 360) % 360 - 180) * 10) / 10;
  // Normalize -0 so the cache key is the same.
  return { latitude: lat + 0, longitude: lon + 0 };
}

interface Entry {
  value?: Conditions;
  fetchedAt: number;
  pending: boolean;
}

/** One cache of weather by rounded place, shared by every app. */
export class WeatherService {
  readonly #source: WeatherSource;
  readonly #now: () => number;
  readonly #entries = new Map<string, Entry>();

  constructor(source: WeatherSource, now: () => number = Date.now) {
    this.#source = source;
    this.#now = now;
  }

  here(): Coordinates | undefined {
    const p = this.#source.here();
    return p && Number.isFinite(p.latitude) && Number.isFinite(p.longitude) ? roundPlace(p) : undefined;
  }

  /** What is held for `place`, starting a fetch if there is nothing or it is old. */
  at(place: Coordinates): Conditions | undefined {
    const key = `${place.latitude},${place.longitude}`;
    let entry = this.#entries.get(key);
    const now = this.#now();
    if (!entry) {
      entry = { fetchedAt: -Infinity, pending: false };
      this.#entries.set(key, entry);
    }
    const wait = entry.value ? WEATHER_LIMITS.refreshMs : WEATHER_LIMITS.retryMs;
    if (!entry.pending && now - entry.fetchedAt >= wait) {
      entry.pending = true;
      const e = entry;
      this.#source.fetch(place).then(checkConditions).then(
        (value) => {
          e.value = value;
          e.fetchedAt = this.#now();
          e.pending = false;
        },
        (err) => {
          console.warn("weather fetch failed", key, err);
          e.fetchedAt = this.#now();
          e.pending = false;
        },
      );
    }
    return entry.value;
  }
}

/** Rejects weather a source should never give, so an app only sees sane values. */
function checkConditions(c: Conditions): Conditions {
  const finite = [c.temperature, c.cloudCover, c.precipitation, c.windSpeed, c.windDirection].every(Number.isFinite);
  if (!finite || !CONDITIONS.includes(c.condition) || !Number.isInteger(c.utcOffset)) {
    throw new WeatherError("weather source gave invalid conditions");
  }
  return {
    ...c,
    cloudCover: Math.max(0, Math.min(1, c.cloudCover)),
    precipitation: Math.max(0, c.precipitation),
    windSpeed: Math.max(0, c.windSpeed),
    utcOffset: Math.max(-18 * 3600, Math.min(18 * 3600, c.utcOffset)),
  };
}

/** Builds the import object for one instance. A rejected call throws, which terminates the app. */
export function bindWeather(service: WeatherService) {
  const asked = new Set<string>();
  return {
    here: (): Coordinates | undefined => service.here(),
    at(place: Coordinates): Conditions | undefined {
      if (!Number.isFinite(place?.latitude) || !Number.isFinite(place?.longitude)) {
        throw new WeatherError("place is not a pair of finite numbers");
      }
      const p = roundPlace(place);
      const key = `${p.latitude},${p.longitude}`;
      if (!asked.has(key)) {
        if (asked.size >= WEATHER_LIMITS.maxPlacesPerApp) return undefined;
        asked.add(key);
      }
      return service.at(p);
    },
  };
}

/** WMO weather interpretation codes, as Open-Meteo reports them. */
export function conditionFromWmo(code: number): Condition {
  if (code === 0) return "clear";
  if (code <= 2) return "partly-cloudy";
  if (code === 3) return "cloudy";
  if (code === 45 || code === 48) return "fog";
  if (code >= 51 && code <= 57) return "drizzle";
  if ((code >= 61 && code <= 67) || (code >= 80 && code <= 82)) return "rain";
  if ((code >= 71 && code <= 77) || code === 85 || code === 86) return "snow";
  if (code >= 95) return "thunderstorm";
  return "cloudy";
}

const OPEN_METEO = "https://api.open-meteo.com/v1/forecast";

/** The weather from Open-Meteo, which needs no key. Only the rounded place is sent. */
export async function fetchOpenMeteo(place: Coordinates, get: typeof fetch = fetch): Promise<Conditions> {
  const q = new URLSearchParams({
    latitude: String(place.latitude),
    longitude: String(place.longitude),
    current: "temperature_2m,weather_code,cloud_cover,precipitation,wind_speed_10m,wind_direction_10m,is_day",
    wind_speed_unit: "ms",
    timezone: "auto",
  });
  const res = await get(`${OPEN_METEO}?${q}`, { credentials: "omit", referrerPolicy: "no-referrer" });
  if (!res.ok) throw new WeatherError(`weather service answered ${res.status}`);
  const body = await res.json();
  const c = body.current;
  return {
    condition: conditionFromWmo(Number(c.weather_code)),
    temperature: Number(c.temperature_2m),
    cloudCover: Number(c.cloud_cover) / 100,
    precipitation: Number(c.precipitation),
    windSpeed: Number(c.wind_speed_10m),
    windDirection: Number(c.wind_direction_10m),
    isDay: Number(c.is_day) === 1,
    utcOffset: Math.round(Number(body.utc_offset_seconds)),
  };
}

/**
 * Made-up weather for previews and tests: `condition` everywhere, with temperatures that
 * differ a little from place to place, and the time zone guessed from the longitude.
 */
export function sampleConditions(condition: Condition, place: Coordinates): Conditions {
  const base: Record<Condition, [number, number, number]> = {
    "clear": [24, 0.05, 0],
    "partly-cloudy": [19, 0.45, 0],
    "cloudy": [15, 0.95, 0],
    "fog": [9, 1, 0],
    "drizzle": [13, 0.9, 0.4],
    "rain": [17, 1, 3.5],
    "snow": [-2, 1, 1.5],
    "thunderstorm": [22, 1, 9],
  };
  const [t, cloud, rain] = base[condition];
  const wobble = Math.round(Math.sin(place.latitude * 12.9898 + place.longitude * 78.233) * 4);
  return {
    condition,
    temperature: t + wobble - Math.round(Math.abs(place.latitude) / 15),
    cloudCover: cloud,
    precipitation: rain,
    windSpeed: 3,
    windDirection: 270,
    isDay: true,
    utcOffset: Math.round(place.longitude / 15) * 3600,
  };
}

/** A source that never touches the network. */
export function sampleSource(condition: Condition, here?: Coordinates): WeatherSource {
  return {
    here: () => here,
    fetch: (place) => Promise.resolve(sampleConditions(condition, place)),
  };
}
