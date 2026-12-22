// Serve only the exported static files. Chromium reports page logs on stderr,
// including errors from WebGL initialization and calls across JavaScriptBridge.
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createReadStream, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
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
  if (deployed && name === "web_guest.js") {
    res.write(readFileSync(join(dir, name)));
    return res.end(readFileSync(new URL("./webxr-handoff.js", import.meta.url)));
  }
  createReadStream(join(dir, name)).pipe(res);
});
server.listen(0, "127.0.0.1");
await once(server, "listening");
const profile = mkdtempSync(join(tmpdir(), "spatial-web-"));
const browser = spawn(process.env.CHROME_BIN || "google-chrome", [
  "--headless=new", "--enable-logging=stderr", "--use-angle=swiftshader",
  "--enable-unsafe-swiftshader", "--no-first-run", "--user-data-dir=" + profile,
  // Made-up weather keeps the weather apps off the network.
  "http://127.0.0.1:" + server.address().port + base + "?weather=clear",
], { windowsHide: true });
const pending = new Set(["counter", "clock", "color", "cube", "terrarium", "sky-window", "globe"]);
const checks = ["Spatial OS: OpenXR=false, apps=7"];
if (deployed) checks.push("WebXR red panel visibility [false,true,true,false,true,true]",
  "WebXR planes: walls=1, level=1 | planes=on, meshes=on (1)",
  "0 planes returned | planes=on, meshes=on (0) | peak planes=3, meshes=1",
  "WebXR soft boundaries true",
  "WebXR six fade levels true",
  "hand joints left_hand true", "WebXR pinch released",
  "hand joints left_hand false", "Spatial OS: WebXR ended");
let output = "";
const passed = () => !pending.size && checks.every(message => output.includes(message));
const timeout = setTimeout(() => browser.kill(), 60000);
try {
  browser.stderr.setEncoding("utf8");
  browser.stderr.on("data", chunk => {
    output += chunk;
    for (const app of pending) {
      if (output.includes("Spatial OS: " + app + " ready")) pending.delete(app);
    }
    if (!browser.killed && (output.includes("SCRIPT ERROR:") || passed())) browser.kill();
  });
  await once(browser, "exit");
  if (output.includes("SCRIPT ERROR:") || !passed()) {
    console.error(output.slice(-6000));
    throw new Error("Godot checks failed: " + [...pending, ...checks.filter(m => !output.includes(m))].join(", "));
  }
  console.log("Godot Web initialized all seven Wasm apps");
  if (deployed) console.log("WebXR stereo depth, missing depth, handoff and pinch passed");
} finally {
  clearTimeout(timeout);
  server.close();
  server.closeAllConnections();
  rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
