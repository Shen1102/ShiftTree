// Run with `pnpm test`. T1–T5 of the animated zoom round (feature 2.2).
import { DURATION_MS, ease, exitRects, KIND_FILE, KIND_MORE, type LayoutLike, startRects } from "./morph.js";

let failed = 0;
function check(name: string, ok: boolean, detail = "") {
  if (ok) console.log(`ok   ${name}`);
  else {
    failed++;
    console.log(`FAIL ${name} ${detail}`);
  }
}
const NO = 0xffffffff;
const rect = (a: Float32Array, i: number) => Array.from(a.subarray(i * 4, i * 4 + 4));
const same = (a: number[], b: number[]) => a.every((v, i) => Math.abs(v - b[i]) < 1e-3);

type Tile = { rect: number[]; id: number; kind: number; parent: number };
type Box = { rect: number[]; id: number; parent: number };
function layout(tiles: Tile[], boxes: Box[]): LayoutLike {
  return {
    tileCount: tiles.length,
    rects: new Float32Array(tiles.flatMap((t) => t.rect)),
    ids: new Uint32Array(tiles.map((t) => t.id)),
    kinds: new Uint8Array(tiles.map((t) => t.kind)),
    parents: new Uint32Array(tiles.map((t) => t.parent)),
    folderCount: boxes.length,
    folderRects: new Float32Array(boxes.flatMap((b) => b.rect)),
    folderIds: new Uint32Array(boxes.map((b) => b.id)),
    folderParents: new Uint32Array(boxes.map((b) => b.parent)),
  };
}

// The old view: root 1 (100×100) holding folder 2 (left half: file 20 and a
// "smaller items" tile for folder 3) and file 10 (right half).
const before = layout(
  [
    { rect: [0, 0, 50, 60], id: 20, kind: KIND_FILE, parent: 1 },
    { rect: [0, 60, 50, 40], id: 2, kind: KIND_MORE, parent: 1 },
    { rect: [50, 0, 50, 100], id: 10, kind: KIND_FILE, parent: 0 },
  ],
  [
    { rect: [0, 0, 100, 100], id: 1, parent: NO },
    { rect: [0, 0, 50, 100], id: 2, parent: 0 },
  ],
);
// Zoomed into folder 2 (now the whole 100×100 view): file 20 on top, and folder 3's
// file 30 (hidden before, inside the smaller-items tile), plus a new file 40 in 2.
const zoomed = layout(
  [
    { rect: [0, 0, 100, 60], id: 20, kind: KIND_FILE, parent: 0 },
    { rect: [0, 60, 100, 20], id: 30, kind: KIND_FILE, parent: 1 },
    { rect: [0, 80, 100, 20], id: 40, kind: KIND_FILE, parent: 0 },
  ],
  [
    { rect: [0, 0, 100, 100], id: 2, parent: NO },
    { rect: [0, 60, 100, 20], id: 3, parent: 0 },
  ],
);

// T1
const z = startRects(before, zoomed);
check("a tile in both layouts starts at its old rectangle", same(rect(z.from, 0), [0, 0, 50, 60]), `${rect(z.from, 0)}`);
check("a matched tile does not fade in", z.fade[0] === 0);

// T2: file 40 is new; its folder 2 was a box at (0, 0, 50, 100): same relative spot.
check("zooming in: a new tile starts inside the zoomed folder's old box", same(rect(z.from, 2), [0, 80, 50, 20]), `${rect(z.from, 2)}`);
check("…and does not fade in", z.fade[2] === 0);

// T3: file 30's folder 3 had no box, but folder 2's smaller-items tile held it…
// folder 3 is not in the old layout at all, so it maps through folder 2's old box.
check("a tile whose folder was hidden grows from the nearest old box", same(rect(z.from, 1), [0, 60, 50, 20]), `${rect(z.from, 1)}`);
// …and one whose own folder was the smaller-items tile grows out of that tile.
const sizeSwitch = layout(
  [
    { rect: [0, 0, 50, 50], id: 20, kind: KIND_FILE, parent: 1 },
    { rect: [0, 50, 50, 50], id: 21, kind: KIND_FILE, parent: 1 },
    { rect: [50, 0, 50, 100], id: 10, kind: KIND_FILE, parent: 0 },
  ],
  [
    { rect: [0, 0, 100, 100], id: 1, parent: NO },
    { rect: [0, 0, 50, 100], id: 2, parent: 0 },
  ],
);
const beforeMore = layout(
  [
    { rect: [0, 0, 100, 100], id: 2, kind: KIND_MORE, parent: 0 },
  ],
  [{ rect: [0, 0, 100, 100], id: 1, parent: NO }],
);
const s = startRects(beforeMore, sizeSwitch);
// Folder 2's new box (0,0,50,100) maps onto its old smaller-items tile (0,0,100,100).
check("a tile grows out of the smaller-items tile its folder was", same(rect(s.from, 1), [0, 50, 100, 50]), `${rect(s.from, 1)}`);

// T4: zooming out to root 9 holding old root 1 and a new sibling 50.
const out = layout(
  [
    { rect: [0, 0, 30, 100], id: 10, kind: KIND_FILE, parent: 1 },
    { rect: [30, 0, 70, 100], id: 50, kind: KIND_FILE, parent: 0 },
  ],
  [
    { rect: [0, 0, 100, 100], id: 9, parent: NO },
    { rect: [0, 0, 30, 100], id: 1, parent: 0 },
  ],
);
const o = startRects(before, out);
check("zooming out: an old tile starts where it was", same(rect(o.from, 0), [50, 0, 50, 100]));
check("a tile with nothing to grow from starts where it lands", same(rect(o.from, 1), [30, 0, 70, 100]));
check("…and fades in", o.fade[1] === 1);

// The old tiles leave with the camera: zooming in, folder 2's old box fills the view.
const ex = exitRects(before, zoomed);
check("zooming in: old tiles move with the camera", ex != null && same(rect(ex, 2), [100, 0, 100, 100]), `${ex && rect(ex, 2)}`);
const exOut = exitRects(before, out);
check("zooming out: the old view shrinks into its new box", exOut != null && same(rect(exOut, 2), [15, 0, 15, 100]), `${exOut && rect(exOut, 2)}`);
check("a size switch has no camera move", exitRects(beforeMore, sizeSwitch) === null);

// T5: easing and speed.
check("ease starts at 0 and ends at 1", ease(0) === 0 && ease(1) === 1 && ease(-1) === 0 && ease(2) === 1);
let mono = true;
for (let t = 0; t < 1; t += 0.01) if (ease(t + 0.01) < ease(t)) mono = false;
check("ease never goes backwards", mono);
check("the animation takes 250 ms", DURATION_MS === 250);

const N = 250_000;
const big: Tile[] = [];
for (let i = 0; i < N; i++) big.push({ rect: [(i % 500) * 2, Math.floor(i / 500) * 2, 2, 2], id: 1000 + i, kind: KIND_FILE, parent: 0 });
const bigBefore = layout(big.filter((_, i) => i % 2 === 0), [{ rect: [0, 0, 1000, 1000], id: 1, parent: NO }]);
const bigAfter = layout(big, [{ rect: [0, 0, 1000, 1000], id: 1, parent: NO }]);
// The middle of five runs, so one slow moment on a busy PC doesn't fail it.
const times = Array.from({ length: 5 }, () => {
  const t0 = performance.now();
  startRects(bigBefore, bigAfter);
  return performance.now() - t0;
}).sort((a, b) => a - b);
const ms = times[2];
// GitHub's shared machines are slower than the PCs the limit is for.
const env = (globalThis as { process?: { env: Record<string, string | undefined> } }).process?.env;
const limit = env?.CI ? 120 : 30;
check(`start positions for 250,000 tiles take under ${limit} ms`, ms < limit, `${ms.toFixed(1)} ms`);

if (failed) {
  console.log(`${failed} failed`);
  throw new Error("morph tests failed");
}
