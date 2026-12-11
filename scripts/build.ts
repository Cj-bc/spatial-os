// Builds every component, enforces each world's import allowlist, transpiles with jco,
// and bundles the web page into dist/. Run inside the dev container: `deno task build`.
import { transpile } from "@bytecodealliance/jco-transpile";

type World = "app" | "timed-app" | "volume-app" | "volume-opener-app" | "compositor";

/** Imports each world may have. Anything else fails the build. */
export const ALLOWED_IMPORTS: Record<World, readonly string[]> = {
  app: ["spatial:system/surfaces"],
  "timed-app": ["spatial:system/surfaces", "spatial:system/clock"],
  "volume-app": ["spatial:system/surfaces", "spatial:system/volumes"],
  // Opening files adds an export, not an import: the app is handed bytes, never a path.
  "volume-opener-app": ["spatial:system/surfaces", "spatial:system/volumes"],
  compositor: [],
};

interface Spec {
  name: string;
  crate: string;
  world: World;
  features?: string[];
}

export const COMPONENTS: Spec[] = [
  { name: "counter", crate: "counter", world: "app" },
  { name: "color", crate: "color", world: "app" },
  { name: "clock", crate: "clock", world: "timed-app" },
  { name: "cube", crate: "cube", world: "volume-app" },
  { name: "model-viewer", crate: "model-viewer", world: "volume-opener-app" },
  { name: "compositor", crate: "compositor", world: "compositor" },
  { name: "compositor-vertical", crate: "compositor", world: "compositor", features: ["vertical"] },
  { name: "compositor-mobile", crate: "compositor-mobile", world: "compositor" },
];

/** Returns the imports outside the world's allowlist. */
export function unexpectedImports(world: World, imports: readonly string[]): string[] {
  return imports.filter((i) => !ALLOWED_IMPORTS[world].includes(i));
}

async function run(cmd: string, ...args: string[]) {
  const { code } = await new Deno.Command(cmd, { args, stdout: "inherit", stderr: "inherit" }).output();
  if (code !== 0) throw new Error(`${cmd} ${args.join(" ")} exited with ${code}`);
}

export async function buildComponent(spec: Spec, outDir: string): Promise<string> {
  const features = spec.features?.length ? ["--features", spec.features.join(",")] : [];
  await run("cargo", "build", "--release", "--target", "wasm32-unknown-unknown", "-p", spec.crate, ...features);
  // Cargo names the library after the crate with hyphens turned into underscores.
  const core = `target/wasm32-unknown-unknown/release/${spec.crate.replaceAll("-", "_")}.wasm`;
  const component = `${outDir}/${spec.name}.wasm`;
  await run("wasm-tools", "component", "new", core, "-o", component);
  await run("wasm-tools", "validate", component);
  return component;
}

export async function transpileComponent(spec: Spec, component: string, genDir: string) {
  const { files, imports } = await transpile(component, {
    name: spec.name,
    instantiation: "async",
    outDir: `${genDir}/${spec.name}`,
    emitTypescriptDeclarations: true,
    nodejsCompat: false,
  });
  for (const [path, bytes] of Object.entries(files)) {
    await Deno.mkdir(path.slice(0, path.lastIndexOf("/")), { recursive: true });
    await Deno.writeFile(path, bytes);
  }
  return unexpectedImports(spec.world, imports);
}

/** Writes the page to dist/: bundled host code, index.html, and every component's core modules. */
async function bundle() {
  await Deno.remove("dist", { recursive: true }).catch(() => {});
  await run("deno", "bundle", "--platform", "browser", "--sourcemap=linked", "-o", "dist/main.js", "web/main.ts");
  await Deno.copyFile("web/index.html", "dist/index.html");
  for (const { name } of COMPONENTS) {
    await Deno.mkdir(`dist/gen/${name}`, { recursive: true });
    for await (const f of Deno.readDir(`web/gen/${name}`)) {
      if (f.name.endsWith(".wasm")) await Deno.copyFile(`web/gen/${name}/${f.name}`, `dist/gen/${name}/${f.name}`);
    }
  }
}

/** Misbehaving components for negative tests. `rogue` must fail the allowlist. */
const FIXTURES: (Spec & { rejected: boolean })[] = [
  { name: "rogue", crate: "fixtures", world: "app", features: ["rogue"], rejected: true },
  { name: "liar", crate: "fixtures", world: "app", features: ["liar"], rejected: false },
];

if (import.meta.main) {
  const componentsDir = "build/components";
  await Deno.mkdir(componentsDir, { recursive: true });
  for (const dir of ["web/gen", "tests/gen"]) await Deno.remove(dir, { recursive: true }).catch(() => {});

  for (const spec of COMPONENTS) {
    const bad = await transpileComponent(spec, await buildComponent(spec, componentsDir), "web/gen");
    if (bad.length) throw new Error(`${spec.name} imports outside the ${spec.world} allowlist: ${bad.join(", ")}`);
  }
  // Fixtures go to tests/gen and never into the page. The allowlist check must catch rogue.
  for (const spec of FIXTURES) {
    const bad = await transpileComponent(spec, await buildComponent(spec, componentsDir), "tests/gen");
    if (bad.length > 0 !== spec.rejected) throw new Error(`allowlist verdict for ${spec.name} was wrong: [${bad}]`);
  }
  await bundle();
  console.log("built", COMPONENTS.map((c) => c.name).join(", "));
}
