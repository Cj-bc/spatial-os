// Serve only the exported static files. Chromium reports page logs on stderr,
// including errors from WebGL initialization and calls across JavaScriptBridge.
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createReadStream, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";

const deployed = process.argv.includes("--site");
const dir = deployed ? "build/godot-site" : "build/godot-web";
const base = deployed ? "/godot/" : "/";
const files = new Set(readdirSync(dir));
const types = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
  ".png": "image/png",
};
const server = createServer((req, res) => {
  const path = new URL(req.url, "http://localhost").pathname;
  if (!path.startsWith(base)) return res.writeHead(404).end();
  const name = path.slice(base.length) || "index.html";
  if (!files.has(name)) return res.writeHead(404).end();
  res.setHeader("Content-Type", types[extname(name)] ?? "application/octet-stream");
  createReadStream(join(dir, name)).pipe(res);
});
server.listen(0, "127.0.0.1");
await once(server, "listening");
const profile = mkdtempSync(join(tmpdir(), "spatial-web-"));
const browser = spawn(process.env.CHROME_BIN || "google-chrome", [
  "--headless=new", "--enable-logging=stderr", "--use-angle=swiftshader",
  "--enable-unsafe-swiftshader", "--no-first-run", "--user-data-dir=" + profile,
  "http://127.0.0.1:" + server.address().port + base,
], { windowsHide: true });
const pending = new Set(["counter", "clock", "color", "cube"]);
let output = "";
const timeout = setTimeout(() => browser.kill(), 60000);
try {
  browser.stderr.setEncoding("utf8");
  browser.stderr.on("data", chunk => {
    output += chunk;
    for (const app of pending) {
      if (output.includes("Spatial OS: " + app + " ready")) pending.delete(app);
    }
    if (!browser.killed && (output.includes("SCRIPT ERROR:") ||
        (!pending.size && output.includes("Spatial OS: OpenXR=false, apps=4")))) browser.kill();
  });
  await once(browser, "exit");
  if (pending.size || output.includes("SCRIPT ERROR:") || !output.includes("Spatial OS: OpenXR=false, apps=4")) {
    console.error(output.slice(-6000));
    throw new Error("Godot startup failed. Pending apps: " + [...pending].join(", "));
  }
  console.log("Godot Web initialized all four Wasm apps");
} finally {
  clearTimeout(timeout);
  server.close();
  server.closeAllConnections();
  rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
