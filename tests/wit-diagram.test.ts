// The diagram in docs/ is regenerated on every merge to main, so a pull request must leave
// scripts/wit-diagram.ts able to draw it: every interface described, every allowlist matching
// the WIT. Whether the committed SVG is current is not checked here; CI rewrites it.
import { assert, assertEquals, assertThrows } from "@std/assert";
import { parseWit, renderSvg, resolve, WIT_PATH } from "../scripts/wit-diagram.ts";
import { COMPONENTS } from "../scripts/components.ts";

const wit = await Deno.readTextFile(WIT_PATH);

Deno.test("the WIT parses into its worlds and interfaces", () => {
  const pkg = parseWit(wit);
  assertEquals(pkg.name, "spatial:system@0.1.0");
  assertEquals(resolve(pkg, "timed-app", "imports").map((i) => i.name), ["surfaces", "clock"]);
  assertEquals(resolve(pkg, "timed-app", "exports"), [{ name: "application", from: "app" }, { name: "ticker" }]);
  assertEquals(resolve(pkg, "timed-volume-app", "imports").map((i) => i.name), ["surfaces", "clock", "volumes"]);
  assertEquals(resolve(pkg, "room-app", "imports").map((i) => i.name), ["surfaces", "volumes", "room"]);
  assertEquals(resolve(pkg, "compositor-component", "imports"), []);
  const frame = pkg.interfaces.get("compositor")!.funcs.find((f) => f.name === "frame")!;
  assertEquals(frame.params, ["surfaces", "volumes", "events", "planes", "context"]);
  assertEquals(frame.result, "frame-result");
  assertEquals(pkg.interfaces.get("surfaces")!.resources[0].methods.map((m) => m.name), ["constructor", "update"]);
});

Deno.test("the diagram draws every world and component", () => {
  const svg = renderSvg(parseWit(wit));
  for (const world of ["app", "timed-app", "volume-app", "timed-volume-app", "room-app", "compositor-component"]) {
    assert(svg.includes(`world ${world}<`));
  }
  for (const { name } of COMPONENTS) assert(svg.includes(name), name);
});

Deno.test("an interface without a note stops the diagram", () => {
  const extra = wit + "\ninterface gps { where: func() -> u32; }\nworld located-app { include app; import gps; }\n";
  assertThrows(() => renderSvg(parseWit(extra)), Error, "add a note for interface 'gps'");
});
