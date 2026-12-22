// Draws docs/wit-interfaces.svg: which capabilities (imports) each world is granted, which
// entry points (exports) the host calls on it, and which components are built for it.
//
//   deno task diagram           rewrite the SVG
//   deno task diagram --check   exit 1 if the SVG is out of date
//
// Everything comes from wit/system.wit, scripts/components.ts and the registry's limits, except
// the one-line notes in INTERFACE_NOTES, which say which host module serves an import or when
// the host calls an export. An interface without a note fails the script, so a new interface
// cannot reach the diagram undescribed. CI regenerates the SVG on every merge to main.
import { ALLOWED_IMPORTS, COMPONENTS, type World as BuildWorld } from "./components.ts";
import { SURFACE_LIMITS, VOLUME_LIMITS } from "../host/surfaces/registry.ts";
import { STORAGE_LIMITS } from "../host/runtime/storage.ts";

export const WIT_PATH = "wit/system.wit";
export const SVG_PATH = "docs/wit-interfaces.svg";

// ---------------------------------------------------------------------------------------------
// WIT parsing. Only what the diagram needs: interfaces with their functions and resources, and
// worlds with their imports, exports and includes. Types are skipped.

export interface Func {
  name: string;
  params: string[];
  result?: string;
}
export interface Resource {
  name: string;
  methods: Func[];
}
export interface Interface {
  name: string;
  doc: string;
  funcs: Func[];
  resources: Resource[];
}
export interface World {
  name: string;
  doc: string;
  imports: string[];
  exports: string[];
  includes: string[];
}
export interface Package {
  name: string;
  interfaces: Map<string, Interface>;
  worlds: Map<string, World>;
}

type Token = { kind: "doc" | "word" | "punct"; text: string };

function tokenize(src: string): Token[] {
  const tokens: Token[] = [];
  let i = 0;
  while (i < src.length) {
    const c = src[i];
    if (/\s/.test(c)) {
      i++;
    } else if (src.startsWith("///", i)) {
      const end = src.indexOf("\n", i);
      const stop = end < 0 ? src.length : end;
      tokens.push({ kind: "doc", text: src.slice(i + 3, stop).trim() });
      i = stop;
    } else if (src.startsWith("//", i)) {
      const end = src.indexOf("\n", i);
      i = end < 0 ? src.length : end;
    } else if (src.startsWith("/*", i)) {
      const end = src.indexOf("*/", i + 2);
      if (end < 0) throw new Error("unterminated block comment");
      i = end + 2;
    } else if (src.startsWith("->", i)) {
      tokens.push({ kind: "punct", text: "->" });
      i += 2;
    } else if (/[A-Za-z0-9_%@.\-]/.test(c)) {
      // Package names (spatial:system@0.1.0) and paths (types.{...}) are split on `:` and `{`
      // by the punctuation branch, so a word here never spans them.
      let j = i;
      while (j < src.length && /[A-Za-z0-9_%\-]/.test(src[j])) j++;
      if (j === i) j = i + 1;
      tokens.push({ kind: c === "." || c === "@" ? "punct" : "word", text: src.slice(i, j) });
      i = j;
    } else {
      tokens.push({ kind: "punct", text: c });
      i++;
    }
  }
  return tokens;
}

class Parser {
  private pos = 0;
  constructor(private readonly tokens: Token[]) {}

  get done() {
    return this.pos >= this.tokens.length;
  }
  peek(ahead = 0): Token | undefined {
    return this.tokens[this.pos + ahead];
  }
  next(): Token {
    const t = this.tokens[this.pos++];
    if (!t) throw new Error("unexpected end of WIT");
    return t;
  }
  expect(text: string) {
    const t = this.next();
    if (t.text !== text) throw new Error(`expected '${text}', got '${t.text}'`);
  }
  word(): string {
    const t = this.next();
    if (t.kind !== "word") throw new Error(`expected a name, got '${t.text}'`);
    return t.text.replace(/^%/, "");
  }
  /** Collects the doc comment lines in front of the next item. */
  docs(): string {
    const lines: string[] = [];
    while (this.peek()?.kind === "doc") lines.push(this.next().text);
    return lines.join(" ");
  }
  /** Skips to just past the `;` or the balanced `{...}` that ends the current item. */
  skipItem() {
    let depth = 0;
    while (!this.done) {
      const t = this.next();
      if (t.text === "{") depth++;
      else if (t.text === "}") {
        if (--depth === 0) return;
      } else if (t.text === ";" && depth === 0) return;
    }
  }
}

/** Reads `( name: type, ... ) [-> type]` and stops before the closing `;`. */
function parseSignature(p: Parser): Pick<Func, "params" | "result"> {
  p.expect("(");
  const params: string[] = [];
  let depth = 0;
  let expectName = true;
  for (;;) {
    const t = p.next();
    if (t.text === ")" && depth === 0) break;
    if (t.text === "<" || t.text === "(") depth++;
    else if (t.text === ">" || t.text === ")") depth--;
    else if (t.text === "," && depth === 0) expectName = true;
    else if (expectName && t.kind === "word") {
      params.push(t.text.replace(/^%/, ""));
      expectName = false;
    }
  }
  let result: string | undefined;
  if (p.peek()?.text === "->") {
    p.next();
    const parts: string[] = [];
    while (p.peek()?.text !== ";") parts.push(p.next().text);
    result = parts.join("").replaceAll(",", ", ");
  }
  return { params, result };
}

function parseInterface(p: Parser, doc: string): Interface {
  const iface: Interface = { name: p.word(), doc, funcs: [], resources: [] };
  p.expect("{");
  for (;;) {
    p.docs();
    const t = p.peek();
    if (!t) throw new Error(`interface ${iface.name} is not closed`);
    if (t.text === "}") {
      p.next();
      return iface;
    }
    if (t.text === "resource") {
      p.next();
      const res: Resource = { name: p.word(), methods: [] };
      if (p.peek()?.text === ";") {
        p.next();
      } else {
        p.expect("{");
        for (;;) {
          p.docs();
          const m = p.next();
          if (m.text === "}") break;
          if (m.text === "constructor") {
            res.methods.push({ name: "constructor", ...parseSignature(p) });
          } else {
            p.expect(":");
            if (p.peek()?.text === "static") p.next();
            p.expect("func");
            res.methods.push({ name: m.text, ...parseSignature(p) });
          }
          p.expect(";");
        }
      }
      iface.resources.push(res);
    } else if (t.kind === "word" && p.peek(1)?.text === ":") {
      const name = p.word();
      p.expect(":");
      p.expect("func");
      iface.funcs.push({ name, ...parseSignature(p) });
      p.expect(";");
    } else {
      // use, record, enum, variant, flags, type
      p.skipItem();
    }
  }
}

function parseWorld(p: Parser, doc: string): World {
  const world: World = { name: p.word(), doc, imports: [], exports: [], includes: [] };
  p.expect("{");
  for (;;) {
    p.docs();
    const t = p.next();
    if (t.text === "}") return world;
    if (t.text === "import" || t.text === "export" || t.text === "include") {
      const name = p.word();
      if (p.peek()?.text !== ";") throw new Error(`world ${world.name}: only plain '${t.text} name;' is supported`);
      p.next();
      ({ import: world.imports, export: world.exports, include: world.includes })[t.text].push(name);
    } else {
      throw new Error(`world ${world.name}: unsupported item '${t.text}'`);
    }
  }
}

export function parseWit(src: string): Package {
  const p = new Parser(tokenize(src));
  const pkg: Package = { name: "", interfaces: new Map(), worlds: new Map() };
  while (!p.done) {
    const doc = p.docs();
    if (p.done) break;
    const t = p.next();
    if (t.text === "package") {
      const parts: string[] = [];
      while (p.peek()?.text !== ";") parts.push(p.next().text);
      p.next();
      pkg.name = parts.join("");
    } else if (t.text === "interface") {
      const iface = parseInterface(p, doc);
      pkg.interfaces.set(iface.name, iface);
    } else if (t.text === "world") {
      const world = parseWorld(p, doc);
      pkg.worlds.set(world.name, world);
    } else {
      throw new Error(`unsupported top-level item '${t.text}'`);
    }
  }
  return pkg;
}

/** A world's imports or exports with its includes expanded, each marked with where it came from. */
export function resolve(pkg: Package, world: string, side: "imports" | "exports"): { name: string; from?: string }[] {
  const w = pkg.worlds.get(world);
  if (!w) throw new Error(`unknown world ${world}`);
  const own: { name: string; from?: string }[] = w[side].map((name) => ({ name }));
  const inherited: { name: string; from?: string }[] = [];
  for (const inc of w.includes) {
    for (const item of resolve(pkg, inc, side)) {
      if (![...inherited, ...own].some((o) => o.name === item.name)) {
        inherited.push({ name: item.name, from: item.from ?? inc });
      }
    }
  }
  return [...inherited, ...own];
}

// ---------------------------------------------------------------------------------------------
// What the WIT cannot say: who serves each import and when the host calls each export.

/** scripts/components.ts calls the compositor world by a shorter name. */
const BUILD_WORLD: Record<BuildWorld, string> = {
  app: "app",
  "timed-app": "timed-app",
  "volume-app": "volume-app",
  "timed-volume-app": "timed-volume-app",
  "stored-timed-volume-app": "stored-timed-volume-app",
  compositor: "compositor-component",
};

const s = SURFACE_LIMITS;
const v = VOLUME_LIMITS;
const st = STORAGE_LIMITS;
export const INTERFACE_NOTES: Record<string, string[]> = {
  surfaces: [
    "served by host/surfaces/registry.ts",
    `${s.maxSurfacesPerOwner} per component, ${s.maxSurfaces} in total`,
    `1–${s.maxDimension} px a side, exactly w×h×4 bytes`,
    "a handle works only in its own instance",
  ],
  volumes: [
    "served by host/surfaces/registry.ts",
    `${v.maxVolumesPerOwner} per component, ${v.maxVolumes} in total, ≤${v.maxSize} m a side`,
    "every vertex inside the box",
    `≤${v.maxVertices} vertices, collider ≤${v.maxColliderTriangles} triangles`,
  ],
  clock: [
    "served by host/runtime/clock.ts",
    "now() is truncated to whole seconds",
    "utc-offset reveals the user's time zone",
  ],
  storage: [
    "served by host/runtime/storage.ts",
    "kept apart by app name; localStorage in a browser",
    `${st.maxKeysPerApp} keys, ${st.maxValueBytes / 1024} KiB a value, ${st.maxBytesPerApp / 1024} KiB an app`,
  ],
  application: [
    "called by host/runtime/host.ts",
    "init once at launch; on-pointer for each",
    "delivery the compositor routes to it",
  ],
  ticker: [
    "called by host/runtime/host.ts",
    "at the first frame of each new second,",
    "before the compositor runs",
  ],
  "volume-application": [
    "called by host/runtime/host.ts",
    "ray and collider hit, in volume coordinates;",
    "on-volume-support when what holds it changes",
  ],
  compositor: [
    "called by host/runtime/host.ts once a frame",
    "sees every surface's size, every volume's",
    "box and collider, and all input — never pixels",
    "host validates the result before drawing it",
  ],
};

// ---------------------------------------------------------------------------------------------
// Drawing.

const FONT = "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace";
const SANS = "-apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif";
/** Monospace advance as a fraction of the font size, slightly generous so boxes never clip. */
const CHAR = 0.62;

const COLORS = ["#2563eb", "#d97706", "#059669", "#db2777", "#7c3aed", "#0891b2", "#65a30d", "#dc2626"];

const esc = (t: string) => t.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");

interface Line {
  text: string;
  size?: number;
  weight?: number;
  color?: string;
  mono?: boolean;
  /** Extra space above the line. */
  gap?: number;
  /** Anchor name for an edge, at this line's vertical center. */
  anchor?: string;
  indent?: number;
}

interface Card {
  x: number;
  y: number;
  width: number;
  height: number;
  accent: string;
  lines: Line[];
  anchors: Map<string, number>;
}

const PAD = 14;
const lineHeight = (l: Line) => Math.round((l.size ?? 13) * 1.45);

function layoutCard(lines: Line[], width: number, accent: string): Card {
  let y = PAD;
  const anchors = new Map<string, number>();
  for (const l of lines) {
    y += l.gap ?? 0;
    if (l.anchor) anchors.set(l.anchor, y + lineHeight(l) / 2);
    y += lineHeight(l);
  }
  return { x: 0, y: 0, width, height: y + PAD - 4, accent, lines, anchors };
}

function cardWidth(lines: Line[], min: number) {
  let w = min;
  for (const l of lines) {
    const size = l.size ?? 13;
    w = Math.max(w, PAD * 2 + (l.indent ?? 0) + l.text.length * size * (l.mono === false ? 0.52 : CHAR));
  }
  return Math.ceil(w);
}

function drawCard(c: Card): string {
  const out: string[] = [];
  out.push(
    `<rect x="${c.x}" y="${c.y}" width="${c.width}" height="${c.height}" rx="10" fill="#ffffff" stroke="${c.accent}" stroke-width="1.5"/>`,
    `<rect x="${c.x}" y="${c.y}" width="6" height="${c.height}" rx="3" fill="${c.accent}"/>`,
  );
  let y = c.y + PAD;
  for (const l of c.lines) {
    y += l.gap ?? 0;
    const size = l.size ?? 13;
    const base = y + lineHeight(l) / 2 + size * 0.35;
    out.push(
      `<text x="${c.x + PAD + (l.indent ?? 0)}" y="${base.toFixed(1)}" font-family="${
        l.mono === false ? SANS : FONT
      }" font-size="${size}" font-weight="${l.weight ?? 400}" fill="${l.color ?? "#1f2937"}">${esc(l.text)}</text>`,
    );
    y += lineHeight(l);
  }
  return out.join("\n");
}

/** Splits text after ", " so that no piece is longer than max, if it can. */
function wrap(text: string, max: number): string[] {
  const parts = text.split(/(?<=, )/);
  const out: string[] = [];
  for (const part of parts) {
    if (out.length && out[out.length - 1].length + part.length <= max) out[out.length - 1] += part;
    else out.push(part);
  }
  return out.map((l) => l.trimEnd());
}

const WRAP = 38;

/** A function as one or more lines, continuation lines indented under the first. */
function funcLines(f: Func, indent = 0): Line[] {
  const sig = `${f.name}(${f.params.join(", ")})${f.result ? ` → ${f.result}` : ""}`;
  return wrap(sig, WRAP).map((text, i) => ({ text, indent: indent + (i ? (f.name.length + 1) * 13 * CHAR : 0) }));
}

function interfaceLines(iface: Interface, role: "import" | "export", notes: string[]): Line[] {
  const lines: Line[] = [
    { text: iface.name, size: 16, weight: 700, mono: true },
    {
      text: role === "import"
        ? "capability: the component calls the host"
        : "entry point: the host calls the component",
      size: 11,
      color: "#6b7280",
      mono: false,
    },
  ];
  const body: Line[] = [];
  for (const r of iface.resources) {
    body.push({ text: `resource ${r.name}`, weight: 600 });
    for (const m of r.methods) body.push(...funcLines(m, 16));
  }
  for (const f of iface.funcs) body.push(...funcLines(f));
  if (body.length) body[0].gap = 6;
  lines.push(...body);
  notes.forEach((n, i) => lines.push({ text: n, size: 11.5, color: "#4b5563", mono: false, gap: i === 0 ? 8 : 0 }));
  return lines;
}

function curve(x1: number, y1: number, x2: number, y2: number, color: string, dashed: boolean): string {
  const dx = Math.max(40, (x2 - x1) / 2);
  return `<path d="M${x1},${y1.toFixed(1)} C${x1 + dx},${y1.toFixed(1)} ${x2 - dx},${y2.toFixed(1)} ${x2},${
    y2.toFixed(1)
  }" fill="none" stroke="${color}" stroke-width="2"${dashed ? ' stroke-dasharray="5 4"' : ""} marker-end="url(#arrow-${
    color.slice(1)
  })"/>`;
}

/** Stacks cards top to bottom at x, centered in a column of the given height. */
function stack(cards: Card[], x: number, top: number, height: number, gap: number) {
  const used = cards.reduce((a, c) => a + c.height, 0) + gap * (cards.length - 1);
  let y = top + Math.max(0, (height - used) / 2);
  for (const c of cards) {
    c.x = x;
    c.y = Math.round(y);
    y += c.height + gap;
  }
}

const columnHeight = (cards: Card[], gap: number) => cards.reduce((a, c) => a + c.height, 0) + gap * (cards.length - 1);

export function renderSvg(pkg: Package): string {
  const worldNames = [...pkg.worlds.keys()];

  // Every world the build knows must be in the WIT, and its allowlist must match the WIT.
  for (const [buildWorld, witWorld] of Object.entries(BUILD_WORLD)) {
    if (!pkg.worlds.has(witWorld)) {
      throw new Error(`scripts/components.ts names world ${witWorld}, which is not in the WIT`);
    }
    const want = resolve(pkg, witWorld, "imports").map((i) => `${pkg.name.replace(/@.*/, "")}/${i.name}`).sort();
    const have = [...ALLOWED_IMPORTS[buildWorld as BuildWorld]].sort();
    if (want.join() !== have.join()) {
      throw new Error(`allowlist for ${buildWorld} (${have}) does not match world ${witWorld} in the WIT (${want})`);
    }
  }

  const importNames: string[] = [];
  const exportNames: string[] = [];
  for (const w of worldNames) {
    for (const i of resolve(pkg, w, "imports")) if (!importNames.includes(i.name)) importNames.push(i.name);
    for (const e of resolve(pkg, w, "exports")) if (!exportNames.includes(e.name)) exportNames.push(e.name);
  }
  for (const name of [...importNames, ...exportNames]) {
    if (!pkg.interfaces.has(name)) {
      throw new Error(`world uses interface ${name}, which is not defined in this package`);
    }
    if (!INTERFACE_NOTES[name]) {
      throw new Error(`add a note for interface '${name}' to INTERFACE_NOTES in ${import.meta.url}`);
    }
  }

  const color = new Map<string, string>();
  [...importNames, ...exportNames].forEach((n, i) => color.set(n, COLORS[i % COLORS.length]));

  const users = (witWorld: string) => COMPONENTS.filter((c) => BUILD_WORLD[c.world] === witWorld).map((c) => c.name);

  // Cards.
  const importLines = importNames.map((n) => interfaceLines(pkg.interfaces.get(n)!, "import", INTERFACE_NOTES[n]));
  const exportLines = exportNames.map((n) => interfaceLines(pkg.interfaces.get(n)!, "export", INTERFACE_NOTES[n]));
  const leftW = Math.max(...importLines.map((l) => cardWidth(l, 280)));
  const rightW = Math.max(...exportLines.map((l) => cardWidth(l, 300)));
  const imports = importLines.map((l, i) => layoutCard(l, leftW, color.get(importNames[i])!));
  const exports = exportLines.map((l, i) => layoutCard(l, rightW, color.get(exportNames[i])!));

  const worldLines = worldNames.map((name): Line[] => {
    const w = pkg.worlds.get(name)!;
    const lines: Line[] = [{ text: `world ${name}`, size: 16, weight: 700 }];
    if (w.doc) lines.push({ text: w.doc, size: 11.5, color: "#4b5563", mono: false });
    if (w.includes.length) lines.push({ text: `include ${w.includes.join(", ")}`, size: 11.5, color: "#6b7280" });
    const imp = resolve(pkg, name, "imports");
    const exp = resolve(pkg, name, "exports");
    lines.push({ text: "granted (imports)", size: 11, weight: 700, color: "#6b7280", mono: false, gap: 6 });
    if (imp.length === 0) lines.push({ text: "  nothing", color: "#9ca3af" });
    for (const i of imp) {
      lines.push({
        text: `◀ ${i.name}${i.from ? `  (from ${i.from})` : ""}`,
        anchor: `in:${i.name}`,
        color: color.get(i.name),
      });
    }
    lines.push({ text: "entry points (exports)", size: 11, weight: 700, color: "#6b7280", mono: false, gap: 6 });
    for (const e of exp) {
      lines.push({
        text: `${e.name}${e.from ? `  (from ${e.from})` : ""} ▶`,
        anchor: `out:${e.name}`,
        color: color.get(e.name),
      });
    }
    const u = users(name);
    wrap(`built for it: ${u.length ? u.join(", ") : "—"}`, 44).forEach((text, i) =>
      lines.push({ text, size: 12, weight: 600, mono: false, color: "#111827", gap: i ? 0 : 8, indent: i ? 12 : 0 })
    );
    return lines;
  });
  const midW = Math.max(...worldLines.map((l) => cardWidth(l, 300)));
  const worlds = worldLines.map((l) => layoutCard(l, midW, "#374151"));

  // Columns.
  const MARGIN = 28;
  const GUTTER = 96;
  const HEADER = 118;
  const GAP = 18;
  const xLeft = MARGIN;
  const xMid = xLeft + leftW + GUTTER;
  const xRight = xMid + midW + GUTTER;
  const width = xRight + rightW + MARGIN;
  const bodyH = Math.max(columnHeight(imports, GAP), columnHeight(worlds, GAP), columnHeight(exports, GAP));
  stack(imports, xLeft, HEADER, bodyH, GAP);
  stack(worlds, xMid, HEADER, bodyH, GAP);
  stack(exports, xRight, HEADER, bodyH, GAP);
  const footerY = HEADER + bodyH + 30;
  const height = footerY + 48;

  // Edges: import card → world row, world row → export card.
  const edges: string[] = [];
  worldNames.forEach((name, wi) => {
    const wc = worlds[wi];
    for (const i of resolve(pkg, name, "imports")) {
      const src = imports[importNames.indexOf(i.name)];
      const y2 = wc.y + wc.anchors.get(`in:${i.name}`)!;
      edges.push(curve(src.x + src.width, src.y + 24, wc.x - 4, y2, color.get(i.name)!, !!i.from));
    }
    for (const e of resolve(pkg, name, "exports")) {
      const dst = exports[exportNames.indexOf(e.name)];
      const y1 = wc.y + wc.anchors.get(`out:${e.name}`)!;
      edges.push(curve(wc.x + wc.width, y1, dst.x - 4, dst.y + 24, color.get(e.name)!, !!e.from));
    }
  });

  const markers = [...new Set(color.values())].map((c) =>
    `<marker id="arrow-${
      c.slice(1)
    }" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0,0 L10,5 L0,10 z" fill="${c}"/></marker>`
  );

  const colTitle = (x: number, w: number, title: string, sub: string) =>
    `<text x="${x + w / 2}" y="${
      HEADER - 30
    }" text-anchor="middle" font-family="${SANS}" font-size="15" font-weight="700" fill="#111827">${esc(title)}</text>
<text x="${x + w / 2}" y="${HEADER - 12}" text-anchor="middle" font-family="${SANS}" font-size="11.5" fill="#6b7280">${
      esc(sub)
    }</text>`;

  return `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">
<!-- Generated by scripts/wit-diagram.ts from ${WIT_PATH}. Do not edit by hand: run \`deno task diagram\`. -->
<defs>
${markers.join("\n")}
</defs>
<rect width="${width}" height="${height}" fill="#f8fafc"/>
<text x="${MARGIN}" y="38" font-family="${SANS}" font-size="22" font-weight="700" fill="#111827">${
    esc(pkg.name)
  } — what each component may do</text>
<text x="${MARGIN}" y="60" font-family="${SANS}" font-size="12.5" fill="#4b5563">A component gets only the imports of the world it is built for. The build rejects any other import, and the host gives each instance its own bindings. No WASI is provided.</text>
${colTitle(xLeft, leftW, "Host capabilities (imports)", "what a component may ask the host to do")}
${colTitle(xMid, midW, "Worlds (permission sets)", "solid: declared in the world · dashed: via include")}
${colTitle(xRight, rightW, "Entry points (exports)", "what the host calls on the component")}
${edges.join("\n")}
${[...imports, ...worlds, ...exports].map(drawCard).join("\n")}
<text x="${MARGIN}" y="${footerY}" font-family="${SANS}" font-size="12" fill="#4b5563">Limits come from host/surfaces/registry.ts. WIT is an interface, not a security boundary: every component shares the page's main thread, with no memory limits or execution budgets.</text>
<text x="${MARGIN}" y="${
    footerY + 20
  }" font-family="${SANS}" font-size="12" fill="#9ca3af">Generated from ${WIT_PATH} and scripts/components.ts by scripts/wit-diagram.ts. Regenerated by CI on every merge to main.</text>
</svg>
`;
}

if (import.meta.main) {
  const check = Deno.args.includes("--check");
  const svg = renderSvg(parseWit(await Deno.readTextFile(WIT_PATH)));
  const current = await Deno.readTextFile(SVG_PATH).catch(() => "");
  if (check) {
    if (current !== svg) {
      console.error(`${SVG_PATH} is out of date. Run \`deno task diagram\`.`);
      Deno.exit(1);
    }
    console.log(`${SVG_PATH} is up to date.`);
  } else if (current === svg) {
    console.log(`${SVG_PATH} is up to date.`);
  } else {
    await Deno.mkdir(SVG_PATH.slice(0, SVG_PATH.lastIndexOf("/")), { recursive: true });
    await Deno.writeTextFile(SVG_PATH, svg);
    console.log(`wrote ${SVG_PATH}`);
  }
}
