/// <reference lib="dom" />
// The page's side panel: lists the running apps with a button to close each, adds apps
// from the ones built into the page, and replaces the compositor. Apps that open files
// get an Open button, and a file dropped on the page goes to the newest app that opens
// its kind. It only calls the host's lifecycle methods; the host applies them at the
// start of the next frame.
import {
  type AppModule,
  type CompositorModule,
  extensionOf,
  type Host,
  type TimedAppModule,
  type VolumeAppModule,
  type VolumeOpenerAppModule,
} from "../host/runtime/host.ts";
import type { OwnerId } from "../host/surfaces/registry.ts";

/** An app the page can start, with the world it is built for and so the imports it gets. */
export type CatalogApp =
  | { world: "app"; module: AppModule }
  | { world: "timed-app"; module: TimedAppModule }
  | { world: "volume-app"; module: VolumeAppModule }
  | { world: "volume-opener-app"; module: VolumeOpenerAppModule };

/** Starts one copy of `app` with the imports of its world. */
export function launchFrom(host: Host, name: string, app: CatalogApp): Promise<OwnerId> {
  switch (app.world) {
    case "app":
      return host.launch(name, app.module);
    case "timed-app":
      return host.launch(name, app.module, "timed-app");
    case "volume-app":
      return host.launch(name, app.module, "volume-app");
    case "volume-opener-app":
      return host.launch(name, app.module, "volume-opener-app");
  }
}

/** Writes a message to the status line, for `lifetime` milliseconds if given. */
export type Log = (msg: string, lifetime?: number) => void;

/**
 * Reads each file and hands it to the app `owner`, or, without one, to the most recently
 * started app that opens files of its kind. Reports each result in the status line.
 */
export async function openFiles(host: Host, files: Iterable<File>, log: Log, owner?: OwnerId) {
  for (const file of files) {
    const ext = extensionOf(file.name);
    const app = owner === undefined
      ? host.apps().findLast((a) => a.accepts.includes(ext))
      : host.apps().find((a) => a.owner === owner);
    if (!app) {
      log(`No app here opens ${file.name}`, 4000);
      continue;
    }
    log(`Opening ${file.name}…`);
    try {
      await host.open(app.owner, file.name, new Uint8Array(await file.arrayBuffer()));
      log(`Opened ${file.name} in ${app.name} #${app.owner}`, 3000);
    } catch (e) {
      log(`${file.name}: ${e instanceof Error ? e.message : e}`, 6000);
    }
  }
}

/** Lets the user drop files anywhere on the page to open them. */
export function acceptDroppedFiles(host: Host, target: HTMLElement, log: Log) {
  target.addEventListener("dragover", (e) => {
    if (e.dataTransfer?.types.includes("Files")) {
      e.preventDefault();
      e.dataTransfer.dropEffect = "copy";
    }
  });
  target.addEventListener("drop", (e) => {
    if (!e.dataTransfer?.files.length) return;
    e.preventDefault();
    openFiles(host, [...e.dataTransfer.files], log);
  });
}

/** Asks the user for files the app opens, then opens them there. */
function pickFiles(host: Host, owner: OwnerId, accepts: readonly string[], log: Log) {
  const picker = Object.assign(document.createElement("input"), {
    type: "file",
    multiple: true,
    accept: accepts.map((e) => `.${e}`).join(","),
  });
  picker.onchange = () => openFiles(host, [...(picker.files ?? [])], log, owner);
  picker.click();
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
  log: Log,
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
        const actions = Object.assign(document.createElement("span"), { className: "actions" });
        if (app.accepts.length) {
          const open = Object.assign(document.createElement("button"), {
            textContent: "Open",
            title: `Open a file in ${app.name}: ${app.accepts.map((e) => `.${e}`).join(" ")}`,
          });
          open.onclick = () => pickFiles(host, app.owner, app.accepts, log);
          actions.append(open);
        }
        actions.append(close);
        const li = document.createElement("li");
        li.append(`${app.name} #${app.owner}`, actions);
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
