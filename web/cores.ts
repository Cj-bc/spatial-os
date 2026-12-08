// Fetches and compiles each component's core modules once per page. A module compiled
// for one instance is reused for every later instance, so adding an app or swapping the
// compositor costs neither a request nor a compile from the second time on. Nothing is
// loaded before it is first used.
import type { CoreLoader } from "../host/runtime/host.ts";

export function cachedCoreLoader(base: string): CoreLoader {
  const compiled = new Map<string, Promise<WebAssembly.Module>>();
  return (component, path) => {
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
}
