// Rasterizes Natural Earth land polygons into the globe's land mask: one bit per degree
// cell, 360 columns from 180°W eastwards by 180 rows from 90°N southwards, row by row,
// most significant bit first. The input is `land-50m.json` from the world-atlas npm
// package (ISC licence; the shapes are Natural Earth's, in the public domain).
//
//   deno run --allow-read --allow-write scripts/land-mask.ts path/to/land-50m.json
//
// It writes components/apps/globe/land.bin.

interface Topology {
  transform: { scale: [number, number]; translate: [number, number] };
  arcs: [number, number][][];
  objects: { land: { geometries: { type: string; arcs: number[][] | number[][][] }[] } };
}

type Ring = [number, number][];

/** Decodes the delta-encoded, quantized arcs into longitude and latitude. */
function decodeArcs(t: Topology): Ring[] {
  const [sx, sy] = t.transform.scale;
  const [tx, ty] = t.transform.translate;
  return t.arcs.map((arc) => {
    let x = 0, y = 0;
    return arc.map(([dx, dy]) => {
      x += dx;
      y += dy;
      return [x * sx + tx, y * sy + ty] as [number, number];
    });
  });
}

/**
 * Joins a ring's arcs. A negative index ~i is arc i reversed. Longitudes are unwrapped so
 * that a ring crossing the antimeridian stays in one piece; one that goes all the way
 * round, as Antarctica's does, is closed over the pole it surrounds.
 */
function ring(arcs: Ring[], indices: number[]): Ring {
  const out: Ring = [];
  for (const i of indices) {
    const a = i < 0 ? [...arcs[~i]].reverse() : arcs[i];
    out.push(...(out.length ? a.slice(1) : a));
  }
  for (let i = 1; i < out.length; i++) {
    const d = out[i][0] - out[i - 1][0];
    if (Math.abs(d) > 180) out[i] = [out[i][0] - 360 * Math.sign(d), out[i][1]];
  }
  const shift = out[out.length - 1][0] - out[0][0];
  if (Math.abs(shift) > 180) {
    const pole = out.reduce((s, p) => s + p[1], 0) < 0 ? -90 : 90;
    out.push([out[out.length - 1][0], pole], [out[0][0], pole]);
  }
  return out;
}

/**
 * Where the rings' edges cross the parallel at `lat`, sorted west to east. A point on
 * that parallel is inside an odd number of rings, so on land, if an odd number of them
 * lie to its west. Holes are rings too.
 */
function crossings(rings: Ring[], lat: number): number[] {
  const xs: number[] = [];
  for (const r of rings) {
    for (let i = 0, j = r.length - 1; i < r.length; j = i++) {
      const [xi, yi] = r[i], [xj, yj] = r[j];
      if (yi > lat !== yj > lat) xs.push((xj - xi) * (lat - yi) / (yj - yi) + xi);
    }
  }
  return xs.sort((a, b) => a - b);
}

function inside(xs: number[], lon: number): boolean {
  let n = 0;
  while (n < xs.length && xs[n] < lon) n++;
  return n % 2 === 1;
}

if (import.meta.main) {
  const t: Topology = JSON.parse(await Deno.readTextFile(Deno.args[0]));
  const arcs = decodeArcs(t);
  const rings: Ring[] = [];
  for (const g of t.objects.land.geometries) {
    const polygons = (g.type === "Polygon" ? [g.arcs] : g.arcs) as number[][][];
    for (const p of polygons) for (const r of p) rings.push(ring(arcs, r));
  }
  const bits = new Uint8Array(360 * 180 / 8);
  let land = 0;
  for (let row = 0; row < 180; row++) {
    const xs = crossings(rings, 89.5 - row);
    for (let col = 0; col < 360; col++) {
      const lon = col - 179.5;
      if ([-360, 0, 360].some((k) => inside(xs, lon + k))) {
        const k = row * 360 + col;
        bits[k >> 3] |= 0x80 >> (k & 7);
        land++;
      }
    }
  }
  await Deno.writeFile("components/apps/globe/land.bin", bits);
  console.log(`land.bin: ${land} of ${360 * 180} cells are land`);
}
