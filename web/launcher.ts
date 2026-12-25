/// <reference lib="dom" />
// The page's side panel: lists the running apps with a button to close each, adds apps
// from the ones built into the page, and replaces the compositor. It only calls the
// host's lifecycle methods; the host applies them at the start of the next frame.
import type {
  AppModule,
  CompositorModule,
  Host,
  RoomAppModule,
  TimedAppModule,
  TimedVolumeAppModule,
  VolumeAppModule,
} from "../host/runtime/host.ts";
import type { OwnerId } from "../host/surfaces/registry.ts";

/** An app the page can start, with the world it is built for and so the imports it gets. */
export type CatalogApp =
  & { /** Whether one starts with the page. */ atStart: boolean }
  & (
    | { world: "app"; module: AppModule }
    | { world: "timed-app"; module: TimedAppModule }
    | { world: "volume-app"; module: VolumeAppModule }
    | { world: "timed-volume-app"; module: TimedVolumeAppModule }
    | { world: "room-app"; module: RoomAppModule }
  );

/** Starts one copy of `app` with the imports of its world. */
export function launchFrom(host: Host, name: string, app: CatalogApp): Promise<OwnerId> {
  switch (app.world) {
    case "app":
      return host.launch(name, app.module);
    case "timed-app":
      return host.launch(name, app.module, "timed-app");
    case "volume-app":
      return host.launch(name, app.module, "volume-app");
    case "timed-volume-app":
      return host.launch(name, app.module, "timed-volume-app");
    case "room-app":
      return host.launch(name, app.module, "room-app");
  }
}

export interface Catalog {
  apps: Record<string, CatalogApp>;
  compositors: Record<string, CompositorModule>;
  /** The compositor the page starts with when the URL names none. */
  defaultCompositor: string;
}

export interface LauncherElements {
  compositor: HTMLSelectElement;
  apps: HTMLUListElement;
  catalog: HTMLSelectElement;
  add: HTMLButtonElement;
}

/** Fills the panel and keeps it in step with the host. Returns the redraw for `onChange`. */
export function startLauncher(
  host: Host,
  catalog: Catalog,
  ui: LauncherElements,
  log: (msg: string) => void,
): () => void {
  const option = (name: string) => Object.assign(document.createElement("option"), { value: name, textContent: name });
  ui.catalog.replaceChildren(...Object.keys(catalog.apps).map(option));
  ui.compositor.replaceChildren(...Object.keys(catalog.compositors).map(option));

  ui.add.onclick = async () => {
    const name = ui.catalog.value;
    ui.add.disabled = true;
    try {
      await launchFrom(host, name, catalog.apps[name]);
    } catch (e) {
      log(`${name} failed to start: ${e}`);
    } finally {
      ui.add.disabled = false;
    }
  };

  ui.compositor.onchange = async () => {
    const name = ui.compositor.value;
    ui.compositor.disabled = true;
    try {
      await host.replaceCompositor(name, catalog.compositors[name]);
    } catch (e) {
      log(`${name} failed to start: ${e}`);
      ui.compositor.disabled = false;
      ui.compositor.value = host.compositorName;
    }
    // On success the select is enabled again by the redraw once the swap has happened.
  };

  const redraw = () => {
    ui.compositor.value = host.compositorName;
    ui.compositor.disabled = false;
    const url = new URL(location.href);
    if (host.compositorName === catalog.defaultCompositor) url.searchParams.delete("compositor");
    else url.searchParams.set("compositor", host.compositorName.replace(/^compositor-/, ""));
    history.replaceState(null, "", url);

    const apps = host.apps();
    ui.apps.replaceChildren(
      ...apps.map((app) => {
        const close = Object.assign(document.createElement("button"), {
          textContent: "×",
          title: `Close ${app.name}`,
        });
        close.setAttribute("aria-label", `Close ${app.name} #${app.owner}`);
        close.onclick = () => {
          close.disabled = true;
          host.terminate(app.owner);
        };
        const li = document.createElement("li");
        li.append(`${app.name} #${app.owner}`, close);
        return li;
      }),
    );
    if (apps.length === 0) {
      ui.apps.append(Object.assign(document.createElement("li"), { className: "empty", textContent: "No apps" }));
    }
  };
  redraw();
  return redraw;
}
