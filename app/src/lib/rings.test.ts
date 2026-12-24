// Run with `pnpm test`. The sunburst: decoding, hit-testing and zooming.
import { arcAt, ARC_BYTES, CENTRE, decodeRings, fit, KIND_FOLDER, KIND_MORE, NO_PARENT, NOWHERE, RINGS_HEADER_BYTES, ringMoves, shapes } from "./rings.js";

let failed = 0;
function check(name: string, ok: boolean, detail: unknown = "") {
  if (ok) console.log(`ok   ${name}`);
  else {
    failed++;
    console.log(`FAIL ${name} ${JSON.stringify(detail)}`);
  }
}

type A = { s: number; e: number; id: number; ring: number; parent?: number; kind?: number; name?: string };
/** Bytes as `encode_rings` writes them (crates/treemap/tests/rings.rs pins the same offsets). */
function bytes(arcs: A[], hole: number, width: number): ArrayBuffer {
  const text = new TextEncoder();
  const names = arcs.flatMap((a, i) => (a.name ? [{ i, b: text.encode(a.name) }] : []));
  const buf = new ArrayBuffer(RINGS_HEADER_BYTES + arcs.length * ARC_BYTES + names.reduce((n, x) => n + 6 + x.b.length, 0));
  const v = new DataView(buf);
  new Uint8Array(buf).set(text.encode("SSB1"));
  v.setUint32(4, arcs.length, true);
  v.setUint32(8, names.length, true);
  v.setUint32(12, Math.max(...arcs.map((a) => a.ring)), true);
  v.setFloat32(16, hole, true);
  v.setFloat32(20, width, true);
  arcs.forEach((a, i) => {
    const at = RINGS_HEADER_BYTES + i * ARC_BYTES;
    v.setFloat32(at, a.s, true);
    v.setFloat32(at + 4, a.e, true);
    v.setUint32(at + 8, a.id, true);
    v.setUint32(at + 12, a.parent ?? NO_PARENT, true);
    v.setUint32(at + 16, 7, true);
    v.setFloat32(at + 20, 1000, true);
    v.setUint8(at + 24, 4);
    v.setUint8(at + 25, a.ring);
    v.setUint8(at + 26, a.kind ?? 0);
    v.setUint8(at + 27, 3);
  });
  let at = RINGS_HEADER_BYTES + arcs.length * ARC_BYTES;
  for (const { i, b } of names) {
    v.setUint32(at, i, true);
    v.setUint16(at + 4, b.length, true);
    new Uint8Array(buf, at + 6).set(b);
    at += 6 + b.length;
  }
  return buf;
}

// Folder 2 (first half) holds file 20 (first quarter) and smaller items; file 3 is the rest.
const outer = decodeRings(
  bytes(
    [
      { s: 0, e: 0.5, id: 2, ring: 1, kind: KIND_FOLDER, name: "音乐" },
      { s: 0.5, e: 1, id: 3, ring: 1, name: "b.zip" },
      { s: 0, e: 0.25, id: 20, ring: 2, parent: 0 },
      { s: 0.25, e: 0.5, id: 2, ring: 2, parent: 0, kind: KIND_MORE },
    ],
    20,
    10,
  ),
);
// The same folder 2, opened.
const inner = decodeRings(
  bytes(
    [
      { s: 0, e: 0.5, id: 20, ring: 1 },
      { s: 0.5, e: 1, id: 2, ring: 1, kind: KIND_MORE },
    ],
    30,
    40,
  ),
);

check("arcs and names decode", outer.count === 4 && outer.rings === 2 && outer.names.get(0) === "音乐" && outer.names.get(1) === "b.zip", [...outer.names]);
check("fields decode", outer.counts[2] === 7 && outer.sizes[2] === 1000 && outer.groups[2] === 4 && outer.marks[2] === 3 && outer.parents[2] === 0);
check("rings are found", String(outer.first) === "0,2,4", outer.first);

check("the centre", arcAt(outer, 3, 3) === CENTRE);
check("up and right is the first arc", arcAt(outer, 18, -18) === 0, arcAt(outer, 18, -18));
check("left is the second half", arcAt(outer, -25, 0) === 1);
check("second ring, right side below the middle", arcAt(outer, 25, 25) === 3, arcAt(outer, 25, 25));
check("nothing outside a file", arcAt(outer, -35, 0) === NOWHERE);
check("nothing past the rings", arcAt(outer, 100, 0) === NOWHERE);

const near = (a: ArrayLike<number>, i: number, want: number[]) => want.every((w, k) => Math.abs(a[i * 4 + k] - w) < 1e-4);
const zoomIn = ringMoves(outer, 1, inner, 2);
check("zooming in starts where the items were", !!zoomIn && near(zoomIn.from, 0, [0, 0.25, 30, 40]) && near(zoomIn.from, 1, [0.25, 0.5, 30, 40]), zoomIn);
check("the opened folder becomes the centre", !!zoomIn && near(zoomIn.exit, 0, [0, 1, 0, 30]));
check("the rest closes up", !!zoomIn && zoomIn.exit[4] === 1 && zoomIn.exit[5] === 1);
check("what was in it lands on its new place", !!zoomIn && near(zoomIn.exit, 2, [...shapes(inner).subarray(0, 4)]));

const zoomOut = ringMoves(inner, 2, outer, 1);
check("zooming out is the way back", !!zoomOut && near(zoomOut.from, 0, [0, 1, 0, 30]) && near(zoomOut.from, 2, [0, 0.5, 30, 70]) && near(zoomOut.exit, 0, [0, 0.25, 30, 40]), zoomOut);

const sameRoot = ringMoves(outer, 1, outer, 1);
check("a size switch moves items to themselves", !!sameRoot && String(sameRoot.from) === String(shapes(outer)));
check("unrelated folders have no move", ringMoves(outer, 1, inner, 99) === null);

const ten = (s: string) => Array.from(s).length * 10;
check("a name that fits stays", fit("games", 50, ten) === "games");
check("a long name is cut", fit("programs", 60, ten) === "progr…", fit("programs", 60, ten));
check("no room for three letters gives nothing", fit("programs", 35, ten) === "");

if (failed) {
  console.log(`${failed} failed`);
  throw new Error("sunburst tests failed");
}
