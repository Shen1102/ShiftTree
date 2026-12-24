// Animated zoom (feature 2.2): where each tile of a new layout starts, matched by id
// to the layout on screen before it, and where the old tiles go as they fade out.

export const KIND_FILE = 0;
export const KIND_MORE = 1;
const NO_PARENT = 0xffffffff;

/** How long a zoom or size switch takes. */
export const DURATION_MS = 250;
/** Showing what changed: how long the old map stands still, and then moves to the new one. */
export const REPLAY_HOLD_MS = 900;
export const REPLAY_MS = 1800;

/** The parts of a decoded layout (treemap.ts MapData) the animation needs. */
export interface LayoutLike {
  tileCount: number;
  rects: Float32Array;
  ids: Uint32Array;
  kinds: Uint8Array;
  /** Index of the folder box each tile sits in. */
  parents: Uint32Array;
  folderCount: number;
  folderRects: Float32Array;
  folderIds: Uint32Array;
  folderParents: Uint32Array;
}

/** An id → index table in typed arrays (open addressing); much faster than a Map here. */
class IdTable {
  private keys: Uint32Array;
  private vals: Int32Array;
  private mask: number;
  constructor(n: number) {
    let cap = 16;
    while (cap < n * 2) cap *= 2;
    this.keys = new Uint32Array(cap);
    this.vals = new Int32Array(cap).fill(-1);
    this.mask = cap - 1;
  }
  private slot(id: number): number {
    let h = Math.imul(id ^ (id >>> 16), 0x45d9f3b) & this.mask;
    while (this.vals[h] !== -1 && this.keys[h] !== id) h = (h + 1) & this.mask;
    return h;
  }
  set(id: number, v: number) {
    const h = this.slot(id);
    this.keys[h] = id;
    this.vals[h] = v;
  }
  /** The index, or -1. */
  get(id: number): number {
    return this.vals[this.slot(id)];
  }
}

/** Ease-out cubic: fast at first, settling gently; clamped to 0–1. */
export function ease(t: number): number {
  const c = Math.min(1, Math.max(0, t));
  return 1 - (1 - c) ** 3;
}

/** Copies one rectangle; a `subarray` per tile would create an object each time. */
function copyRect(rs: Float32Array, ri: number, out: Float32Array, o: number) {
  out[o] = rs[ri];
  out[o + 1] = rs[ri + 1];
  out[o + 2] = rs[ri + 2];
  out[o + 3] = rs[ri + 3];
}

/** Writes into `out[o..o+4]` rectangle `r` (at `ri` in `rs`) moved from box `a` to box `b`. */
function remap(rs: Float32Array, ri: number, a: Float32Array, ai: number, b: Float32Array, bi: number, out: Float32Array, o: number) {
  const ax = a[ai], ay = a[ai + 1], aw = a[ai + 2] || 1, ah = a[ai + 3] || 1;
  const sx = b[bi + 2] / aw;
  const sy = b[bi + 3] / ah;
  out[o] = b[bi] + (rs[ri] - ax) * sx;
  out[o + 1] = b[bi + 1] + (rs[ri + 1] - ay) * sy;
  out[o + 2] = rs[ri + 2] * sx;
  out[o + 3] = rs[ri + 3] * sy;
}

/**
 * Where each tile of `next` starts: its old rectangle when the same item was drawn;
 * otherwise its spot inside the nearest folder (or smaller-items tile) that was; and
 * where it lands, fading in (`fade` 1), when nothing it belongs to was on screen.
 */
export function startRects(prev: LayoutLike, next: LayoutLike): { from: Float32Array; fade: Uint8Array } {
  const files = new IdTable(prev.tileCount);
  const more = new IdTable(prev.tileCount);
  for (let i = 0; i < prev.tileCount; i++) (prev.kinds[i] === KIND_MORE ? more : files).set(prev.ids[i], i);
  const boxes = new IdTable(prev.folderCount);
  for (let f = 0; f < prev.folderCount; f++) boxes.set(prev.folderIds[f], f);

  const from = new Float32Array(next.tileCount * 4);
  const fade = new Uint8Array(next.tileCount);
  // Per new folder box: where it maps to in the old layout (-1 unknown yet, -2 nowhere).
  const via = new Int32Array(next.folderCount).fill(-1);
  const viaMore = new Uint8Array(next.folderCount);
  const viaIndex = new Int32Array(next.folderCount);
  const resolve = (f: number): number => {
    const chain: number[] = [];
    let cur = f;
    let found = -2;
    while (cur !== NO_PARENT && cur < next.folderCount) {
      if (via[cur] !== -1) {
        found = via[cur] === -2 ? -2 : cur;
        break;
      }
      const id = next.folderIds[cur];
      const box = boxes.get(id);
      const m = box < 0 ? more.get(id) : -1;
      if (box >= 0 || m >= 0) {
        via[cur] = cur;
        viaMore[cur] = box < 0 ? 1 : 0;
        viaIndex[cur] = box >= 0 ? box : m;
        found = cur;
        break;
      }
      chain.push(cur);
      cur = next.folderParents[cur];
    }
    for (const c of chain) via[c] = found === -2 ? -2 : via[found];
    return found === -2 ? -2 : via[found];
  };

  for (let i = 0; i < next.tileCount; i++) {
    const o = i * 4;
    const id = next.ids[i];
    const old = next.kinds[i] === KIND_MORE ? more.get(id) : files.get(id);
    if (old >= 0) {
      copyRect(prev.rects, old * 4, from, o);
      continue;
    }
    const anchor = resolve(next.parents[i]);
    if (anchor < 0) {
      copyRect(next.rects, o, from, o);
      fade[i] = 1;
      continue;
    }
    const target = viaMore[anchor] ? prev.rects : prev.folderRects;
    remap(next.rects, o, next.folderRects, anchor * 4, target, viaIndex[anchor] * 4, from, o);
  }
  return { from, fade };
}

/**
 * Where the old tiles go while they fade out: with the camera, when the view zoomed
 * into a folder that was on screen or out to one holding the old view; null when the
 * view's folder stayed the same (a size switch).
 */
export function exitRects(prev: LayoutLike, next: LayoutLike): Float32Array | null {
  if (prev.folderCount === 0 || next.folderCount === 0) return null;
  const oldRoot = prev.folderIds[0];
  const newRoot = next.folderIds[0];
  if (oldRoot === newRoot) return null;
  let a: Float32Array, ai: number, b: Float32Array, bi: number;
  const inOld = Array.prototype.indexOf.call(prev.folderIds, newRoot) as number;
  const inNew = Array.prototype.indexOf.call(next.folderIds, oldRoot) as number;
  if (inOld > 0) {
    // Zooming in: the folder's old box grows to the whole view.
    [a, ai, b, bi] = [prev.folderRects, inOld * 4, next.folderRects, 0];
  } else if (inNew > 0) {
    // Zooming out: the old view shrinks into its box in the new layout.
    [a, ai, b, bi] = [prev.folderRects, 0, next.folderRects, inNew * 4];
  } else return null;
  const out = new Float32Array(prev.tileCount * 4);
  for (let i = 0; i < prev.tileCount; i++) remap(prev.rects, i * 4, a, ai, b, bi, out, i * 4);
  return out;
}
