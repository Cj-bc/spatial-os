// Host side of the `spatial:system/clock` interface. Only `timed-app` instances get it.

/** Where the host reads the time. Tests pass a fake one. */
export interface HostClock {
  /** Milliseconds since the Unix epoch, like `Date.now()`. */
  now(): number;
  /** Local offset from UTC at `ms`, in seconds east of UTC. */
  utcOffset(ms: number): number;
}

export const systemClock: HostClock = {
  now: () => Date.now(),
  // getTimezoneOffset is in minutes west of UTC.
  utcOffset: (ms) => -new Date(ms).getTimezoneOffset() * 60,
};

/** The WIT `datetime` record as jco lowers it: s64 becomes bigint. */
export interface Datetime {
  seconds: bigint;
  nanoseconds: number;
}

/** The largest time a JS Date can hold, in seconds either side of the epoch. */
const MAX_DATE_SECONDS = 8_640_000_000_000n;
/** Real offsets lie within ±14 h. Anything wider is a broken host clock. */
const MAX_OFFSET_SECONDS = 18 * 3600;

export class ClockError extends Error {
  override name = "ClockError";
}

/** Seconds of the current time. Apps only get whole seconds; see the README. */
export function currentSecond(clock: HostClock): number {
  return Math.floor(clock.now() / 1000);
}

/** Builds the import object for one instance. A rejected call throws, which terminates the app. */
export function bindClock(clock: HostClock) {
  return {
    now(): Datetime {
      return { seconds: BigInt(currentSecond(clock)), nanoseconds: 0 };
    },
    utcOffset(when: Datetime): number {
      const s = when.seconds;
      if (typeof s !== "bigint" || s > MAX_DATE_SECONDS || s < -MAX_DATE_SECONDS) {
        throw new ClockError("time out of range");
      }
      const offset = clock.utcOffset(Number(s) * 1000);
      if (!Number.isInteger(offset) || Math.abs(offset) > MAX_OFFSET_SECONDS) {
        throw new ClockError("host clock gave an invalid offset");
      }
      return offset;
    },
  };
}
