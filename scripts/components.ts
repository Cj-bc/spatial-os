// The components this repo builds and the imports each world may have. Kept apart from
// build.ts so that scripts which only read it (scripts/wit-diagram.ts) do not load jco.

export type World = "app" | "timed-app" | "volume-app" | "timed-volume-app" | "weather-volume-app" | "compositor";

/** Imports each world may have. Anything else fails the build. */
export const ALLOWED_IMPORTS: Record<World, readonly string[]> = {
  app: ["spatial:system/surfaces"],
  "timed-app": ["spatial:system/surfaces", "spatial:system/clock"],
  "volume-app": ["spatial:system/surfaces", "spatial:system/volumes"],
  "timed-volume-app": ["spatial:system/surfaces", "spatial:system/clock", "spatial:system/volumes"],
  "weather-volume-app": [
    "spatial:system/surfaces",
    "spatial:system/clock",
    "spatial:system/volumes",
    "spatial:system/weather",
  ],
  compositor: [],
};

export interface Spec {
  name: string;
  crate: string;
  world: World;
  features?: string[];
}

export const COMPONENTS: Spec[] = [
  { name: "counter", crate: "counter", world: "app" },
  { name: "color", crate: "color", world: "app" },
  { name: "clock", crate: "clock", world: "timed-volume-app" },
  { name: "cube", crate: "cube", world: "volume-app" },
  { name: "terrarium", crate: "terrarium", world: "weather-volume-app" },
  { name: "sky-window", crate: "sky-window", world: "weather-volume-app" },
  { name: "globe", crate: "globe", world: "weather-volume-app" },
  { name: "compositor", crate: "compositor", world: "compositor" },
  { name: "compositor-vertical", crate: "compositor", world: "compositor", features: ["vertical"] },
  { name: "compositor-mobile", crate: "compositor-mobile", world: "compositor" },
];
