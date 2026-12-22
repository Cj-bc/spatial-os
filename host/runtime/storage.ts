// Host side of the `spatial:system/storage` interface. Only `stored-timed-volume-app`
// instances get it. Each app's data is kept apart by the app's name, which the host chose
// at launch, so an app cannot name another app's data. Copies of the same app share it.

export const STORAGE_LIMITS = {
  /** Bytes of UTF-8 in a key. */
  maxKeyBytes: 64,
  maxValueBytes: 64 * 1024,
  maxKeysPerApp: 32,
  /** Keys and values together, for one app. */
  maxBytesPerApp: 256 * 1024,
} as const;

/**
 * Where saved data lives between runs. The host keeps a copy in memory, so `load` is
 * called once per app name and `save` on every change. A `save` that fails leaves the
 * data in memory for this run; the app is not told.
 */
export interface StorageBackend {
  /** Everything saved for `app`. */
  load(app: string): Map<string, Uint8Array>;
  /** Saves `value` under `key` for `app`, or forgets the key when `value` is undefined. */
  save(app: string, key: string, value: Uint8Array | undefined): void;
}

/** Keeps data for as long as the object lives. Tests read and seed `data` directly. */
export class MemoryStorage implements StorageBackend {
  readonly data = new Map<string, Map<string, Uint8Array>>();
  load(app: string) {
    return new Map(this.data.get(app));
  }
  save(app: string, key: string, value: Uint8Array | undefined) {
    let kept = this.data.get(app);
    if (!kept) this.data.set(app, kept = new Map());
    if (value) kept.set(key, value.slice());
    else kept.delete(key);
  }
}

/** The subset of the DOM's `Storage` the browser backend uses. */
export interface WebStorage {
  readonly length: number;
  key(index: number): string | null;
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

/**
 * Saves in the browser's `localStorage`, one entry per key, named after the app and the
 * key and holding the value in base64. Entries that do not decode are skipped.
 */
export class WebStorageBackend implements StorageBackend {
  constructor(readonly store: WebStorage, readonly prefix = "spatial-os:storage:") {}

  #entry(app: string, key: string) {
    // The app's name comes from the page's own catalog, so it holds no ':'; the key may.
    return `${this.prefix}${app}:${key}`;
  }

  load(app: string) {
    const found = new Map<string, Uint8Array>();
    const start = `${this.prefix}${app}:`;
    try {
      for (let i = 0; i < this.store.length; i++) {
        const entry = this.store.key(i);
        if (!entry?.startsWith(start)) continue;
        const text = this.store.getItem(entry);
        if (text === null) continue;
        try {
          found.set(entry.slice(start.length), Uint8Array.from(atob(text), (c) => c.charCodeAt(0)));
        } catch {
          // Not base64: written by something else. Leave it alone.
        }
      }
    } catch (e) {
      console.warn("saved app data could not be read", e);
    }
    return found;
  }

  save(app: string, key: string, value: Uint8Array | undefined) {
    try {
      if (value) this.store.setItem(this.#entry(app, key), toBase64(value));
      else this.store.removeItem(this.#entry(app, key));
    } catch (e) {
      // Storage can be off or full. The data stays in memory for this run.
      console.warn(`${app} could not save ${key}`, e);
    }
  }
}

/** Base64 of `bytes`, built in chunks so a large value does not overflow the call stack. */
function toBase64(bytes: Uint8Array): string {
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x2000) text += String.fromCharCode(...bytes.subarray(i, i + 0x2000));
  return btoa(text);
}

export class StorageError extends Error {
  override name = "StorageError";
}

const utf8 = new TextEncoder();

/**
 * Every app's saved data, in memory, in front of a backend. One per host, so copies of an
 * app see each other's saves at once.
 */
export class AppData {
  readonly #loaded = new Map<string, Map<string, Uint8Array>>();
  constructor(readonly backend: StorageBackend) {}

  #of(app: string) {
    let data = this.#loaded.get(app);
    if (!data) {
      data = new Map();
      // Data saved under limits that have since shrunk is dropped rather than trusted.
      for (const [key, value] of this.backend.load(app)) {
        if (validKey(key) && value.byteLength <= STORAGE_LIMITS.maxValueBytes) data.set(key, value);
      }
      this.#loaded.set(app, data);
    }
    return data;
  }

  get(app: string, key: string): Uint8Array | undefined {
    return this.#of(app).get(key)?.slice();
  }

  set(app: string, key: string, value: Uint8Array) {
    const data = this.#of(app);
    if (!data.has(key) && data.size >= STORAGE_LIMITS.maxKeysPerApp) throw new StorageError("too many keys");
    let total = keyBytes(key) + value.byteLength;
    for (const [k, v] of data) if (k !== key) total += keyBytes(k) + v.byteLength;
    if (total > STORAGE_LIMITS.maxBytesPerApp) throw new StorageError("app data over its limit");
    // Copy: the guest's view aliases its linear memory, which it may reuse.
    const kept = value.slice();
    data.set(key, kept);
    this.backend.save(app, key, kept);
  }

  delete(app: string, key: string) {
    if (this.#of(app).delete(key)) this.backend.save(app, key, undefined);
  }
}

const keyBytes = (key: string) => utf8.encode(key).byteLength;
const validKey = (key: unknown): key is string =>
  typeof key === "string" && key.length > 0 && keyBytes(key) <= STORAGE_LIMITS.maxKeyBytes;

/**
 * Builds the import object for one instance of `app`. A rejected call throws, which
 * terminates the app.
 */
export function bindStorage(data: AppData, app: string) {
  const checkKey = (key: unknown): string => {
    if (!validKey(key)) throw new StorageError(`a key must be 1–${STORAGE_LIMITS.maxKeyBytes} bytes`);
    return key;
  };
  return {
    get(key: string): Uint8Array | undefined {
      return data.get(app, checkKey(key));
    },
    set(key: string, value: Uint8Array) {
      checkKey(key);
      if (!(value instanceof Uint8Array)) throw new StorageError("a value must be bytes");
      if (value.byteLength > STORAGE_LIMITS.maxValueBytes) throw new StorageError("value too large");
      data.set(app, key, value);
    },
    delete(key: string) {
      data.delete(app, checkKey(key));
    },
  };
}
