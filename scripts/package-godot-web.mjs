// Workers Static Assets caps individual files at 25 MiB. Keep the downloadable
// export intact and compress only the deployment copy of the engine and pack.
import { mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { gzipSync } from "node:zlib";

const source = "build/godot-web";
const output = "build/godot-site";
mkdirSync(output, { recursive: true });

// Use opaque .bin files so the static host doesn't need Content-Encoding rules.
// Scope this adapter to Godot's preloader, leaving window.fetch untouched.
async function fetchAsset(file) {
  if (file !== "index.wasm" && file !== "index.pck") return fetch(file);
  const response = await fetch(file + ".bin");
  if (!response.ok) return response;
  return new Response(response.body.pipeThrough(new DecompressionStream("gzip")), {
    headers: { "Content-Type": file.endsWith(".wasm") ? "application/wasm" : "application/octet-stream" },
  });
}

for (const file of readdirSync(source)) {
  let data = readFileSync(source + "/" + file);
  let name = file;
  if (file === "index.wasm" || file === "index.pck") {
    name += ".bin";
    data = gzipSync(data);
  } else if (file === "index.js") {
    const loader = data.toString();
    const hook = "return fetch(file).then(";
    if (loader.split(hook).length !== 2) throw new Error("Review the Godot preloader before packaging");
    data = Buffer.from(loader.replace(hook, () => "return (" + fetchAsset + ")(file).then("));
  }
  if (data.length > 25 * 1024 * 1024) throw new Error(name + " exceeds the Workers asset size limit");
  writeFileSync(output + "/" + name, data);
}
