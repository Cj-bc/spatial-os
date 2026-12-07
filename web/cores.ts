// Fetches and compiles each component's core modules once per page. A module compiled
// for one instance is reused for every later instance, so adding an app or swapping the
// compositor after the first time costs neither a request nor a compile.
import type { CoreLoader } from "../host/runtime/host.ts";

export function cachedCoreLoader(base: string): CoreLoader & { preload(cores: Record<string, string[]>): void } {
  const compiled = new Map<string, Promise<WebAssembly.Module>>();
  const load = (component: string, path: string) => {
    const key = `${component}/${path}`;
    let module = compiled.get(key);
    if (!module) {
      module = WebAssembly.compileStreaming(fetch(`${base}/${key}`));
      compiled.set(key, module);
      // A failed load is not kept, so the next try fetches again.
      module.catch(() => compiled.delete(key));
    }
    return module;
  };
  return Object.assign(load, {
    /** Starts loading modules ahead of their first use. Failures surface on that use. */
    preload(cores: Record<string, string[]>) {
      for (const [component, paths] of Object.entries(cores)) {
        for (const path of paths) load(component, path).catch(() => {});
      }
    },
  });
}
