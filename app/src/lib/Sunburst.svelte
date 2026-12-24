<script lang="ts">
  // The sunburst of one folder: the folder is the centre, each level below it a ring.
  // Click selects, double-click opens a folder, a click on the centre goes back up.
  import { onMount, untrack } from "svelte";
  import * as api from "./api";
  import { formatBytes, type SizeMode, type TypeFilter } from "./api";
  import LookMenu from "./LookMenu.svelte";
  import MapTip from "./MapTip.svelte";
  import { DURATION_MS, ease } from "./morph";
  import { animating, look, palette } from "./look.svelte";
  import { arcAt, CENTRE, decodeRings, fit, KIND_FOLDER, KIND_MORE, NO_PARENT, NOWHERE, ringMoves, shapes, type RingData, type Shapes } from "./rings";
  import { tipFor, type Tip } from "./tips";
  import { KIND_UNKNOWN } from "./treemap";

  interface Props {
    rootId: number;
    rootName: string;
    rootSize: number;
    /** The folder above the one in view, or null at the top. */
    parentId: number | null;
    mode: SizeMode;
    /** Changes whenever a new scan replaces the old one. */
    version: unknown;
    selected: number | null;
    /** Only files of this type are drawn in colour (the Types panel). */
    filter: TypeFilter | null;
    /** A Cleanup Rule's id: only its Suggestions are shown in colour. */
    rule?: string | null;
    onselect: (id: number) => void;
    onzoom: (folderId: number) => void;
  }

  let { rootId, rootName, rootSize, parentId, mode, version, selected, filter, rule = null, onselect, onzoom }: Props = $props();

  const TAU = Math.PI * 2;
  const BACK = "#1f1f1f";
  const FONT = "11px 'Segoe UI Variable Text', 'Segoe UI', sans-serif";

  let box: HTMLDivElement;
  /** Arcs and names; hovering only redraws the outlines on the canvas above. */
  let base: HTMLCanvasElement;
  let overlay: HTMLCanvasElement;
  let data: RingData | null = null;
  let resting: Shapes = new Float32Array();
  let width = $state(0);
  let height = $state(0);
  let failed = $state("");
  let drawn = $state(false);
  let empty = $state(false);
  let hover = $state(NOWHERE);
  let tip = $state<({ x: number; y: number } & Tip) | null>(null);
  let request = 0;
  let frame = 0;
  let moving = false;

  onMount(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const measure = () => {
      width = Math.floor(box.clientWidth);
      height = Math.floor(box.clientHeight);
    };
    const ro = new ResizeObserver(() => {
      clearTimeout(timer);
      timer = setTimeout(measure, 150);
    });
    ro.observe(box);
    measure();
    return () => {
      ro.disconnect();
      clearTimeout(timer);
      cancelAnimationFrame(frame);
      request++; // an answer still on its way has nowhere to go
    };
  });

  // What the arcs on screen were made for, to tell a zoom from a resize.
  let shown: { id: number; by: SizeMode; w: number; h: number; version: unknown } | null = null;

  // Lay out again when the folder, size kind, scan, filter or view size changes.
  $effect(() => {
    const [id, by, w, h, f, r] = [rootId, mode, width, height, filter, rule];
    const v = version;
    if (w < 4 || h < 4) return;
    const mine = ++request;
    api
      .sunburst(id, by, w, h, f ? { ...f } : null, r)
      .then((buf) => {
        if (mine !== request) return;
        const prev = data;
        const next = decodeRings(buf);
        const old = shown;
        const moved = prev && old && (old.id !== id || old.by !== by) && old.w === w && old.h === h && old.version === v;
        shown = { id, by, w, h, version: v };
        data = next;
        resting = shapes(next);
        hover = NOWHERE;
        tip = null;
        failed = "";
        drawn = true;
        empty = next.count === 0;
        cancelAnimationFrame(frame);
        moving = false;
        const moves = moved && animating() ? ringMoves(prev, old.id, next, id) : null;
        if (prev && moves) animate(prev, next, moves);
        else paint();
      })
      .catch((e) => mine === request && (failed = String(e)));
  });

  // Repaint when the look or the selection changes.
  $effect(() => {
    void look.colours;
    void look.hatch;
    void rootName;
    if (!moving) untrack(paint);
  });
  $effect(() => {
    void selected;
    if (!moving) untrack(outline);
  });

  function animate(prev: RingData, next: RingData, moves: { from: Shapes; exit: Shapes }) {
    const start = shapes(prev);
    const end = resting;
    const at = (a: Shapes, b: Shapes, t: number) => a.map((x, i) => x + (b[i] - x) * t);
    const began = performance.now();
    moving = true;
    overlay.getContext("2d")?.clearRect(0, 0, overlay.width, overlay.height);
    const step = (now: number) => {
      const t = ease((now - began) / DURATION_MS);
      if (t >= 1) {
        moving = false;
        return paint();
      }
      const ctx = clear(base);
      if (!ctx) return;
      ctx.globalAlpha = 1 - t;
      arcs(ctx, prev, at(start, moves.exit, t));
      ctx.globalAlpha = 1;
      arcs(ctx, next, at(moves.from, end, t));
      frame = requestAnimationFrame(step);
    };
    frame = requestAnimationFrame(step);
  }

  /** The canvas emptied and sized for the screen, with (0, 0) at the centre. */
  function clear(c: HTMLCanvasElement): CanvasRenderingContext2D | null {
    const ctx = c.getContext("2d");
    if (!ctx) return null;
    const dpr = window.devicePixelRatio || 1;
    const [w, h] = [Math.round(width * dpr), Math.round(height * dpr)];
    if (c.width !== w || c.height !== h) [c.width, c.height] = [w, h];
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, w, h);
    ctx.setTransform(dpr, 0, 0, dpr, (width / 2) * dpr, (height / 2) * dpr);
    return ctx;
  }

  function trace(ctx: CanvasRenderingContext2D, s: Shapes, i: number) {
    const [start, end, r0, r1] = [s[i * 4], s[i * 4 + 1], s[i * 4 + 2], s[i * 4 + 3]];
    const a = (start - 0.25) * TAU;
    const b = (end - 0.25) * TAU;
    ctx.beginPath();
    ctx.arc(0, 0, r1, a, b);
    if (r0 > 0) ctx.arc(0, 0, r0, b, a, true);
    else if (end - start < 0.9999) ctx.lineTo(0, 0);
    ctx.closePath();
  }

  const mix = (c: number[], to: number[], k: number) => c.map((x, i) => Math.round(x + (to[i] - x) * k));
  const rgb = (c: number[]) => `rgb(${c.join(",")})`;

  /** Fill per group for: a file, smaller items, a folder. */
  const fills = $derived(
    palette().map(({ color }) => {
      const n = parseInt(color.slice(1), 16);
      const c = [(n >> 16) & 255, (n >> 8) & 255, n & 255];
      return { file: rgb(c), more: rgb(mix(c, [80, 80, 80], 0.6)), folder: rgb(mix(c, [31, 31, 31], 0.28)) };
    }),
  );

  let stripes: CanvasPattern | null = null;
  function hatching(ctx: CanvasRenderingContext2D): CanvasPattern | null {
    if (stripes) return stripes;
    const tile = document.createElement("canvas");
    tile.width = tile.height = 7;
    const t = tile.getContext("2d");
    if (!t) return null;
    t.strokeStyle = "rgba(255,255,255,0.45)";
    t.lineWidth = 1.4;
    for (const x of [-7, 0, 7]) {
      t.moveTo(x, 7);
      t.lineTo(x + 7, 0);
    }
    t.stroke();
    return (stripes = ctx.createPattern(tile, "repeat"));
  }

  function arcs(ctx: CanvasRenderingContext2D, d: RingData, s: Shapes) {
    ctx.strokeStyle = BACK;
    for (let i = 0; i < d.count; i++) {
      const [r0, r1] = [s[i * 4 + 2], s[i * 4 + 3]];
      const long = (s[i * 4 + 1] - s[i * 4]) * TAU * r1;
      if (long < 0.2 || r1 - r0 < 0.2) continue;
      const fill = fills[d.groups[i]];
      trace(ctx, s, i);
      if (!(d.marks[i] & 1)) ctx.fillStyle = "#3d3d3d"; // filtered out
      else ctx.fillStyle = d.kinds[i] === KIND_MORE ? fill.more : d.kinds[i] === KIND_FOLDER ? fill.folder : fill.file;
      ctx.fill();
      if (look.hatch && d.marks[i] & 2) {
        ctx.fillStyle = hatching(ctx) ?? "transparent";
        ctx.fill();
      }
      ctx.lineWidth = Math.min(1, long / 6);
      ctx.stroke();
    }
  }

  const widths = new Map<string, number>();
  function measure(ctx: CanvasRenderingContext2D, s: string): number {
    let w = widths.get(s);
    if (w === undefined) widths.set(s, (w = ctx.measureText(s).width));
    return w;
  }

  /** Writes each name along its arc, always the right way up. */
  function names(ctx: CanvasRenderingContext2D, d: RingData) {
    if (d.width < 14) return;
    ctx.font = FONT;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillStyle = "#fff";
    ctx.strokeStyle = "rgba(0,0,0,0.55)";
    ctx.lineWidth = 2.5;
    ctx.lineJoin = "round";
    for (const [i, name] of d.names) {
      const r = d.hole + d.width * (d.ring[i] - 0.5);
      const text = fit(name, (d.ends[i] - d.starts[i]) * TAU * r - 8, (s) => measure(ctx, s));
      if (!text) continue;
      const middle = (d.starts[i] + d.ends[i]) / 2;
      const flip = middle > 0.25 && middle < 0.75;
      const letters = Array.from(text);
      const total = letters.reduce((n, c) => n + measure(ctx, c), 0);
      let along = -total / 2;
      for (const c of letters) {
        const w = measure(ctx, c);
        const turn = ((along + w / 2) / r) * (flip ? -1 : 1);
        ctx.save();
        ctx.rotate(middle * TAU + turn);
        ctx.translate(0, -r);
        if (flip) ctx.rotate(Math.PI);
        ctx.strokeText(c, 0, 0);
        ctx.fillText(c, 0, 0);
        ctx.restore();
        along += w;
      }
    }
  }

  function paint() {
    if (!data) return;
    const ctx = clear(base);
    if (!ctx) return;
    arcs(ctx, data, resting);
    names(ctx, data);
    if (data.count > 0) {
      ctx.font = FONT;
      ctx.textAlign = "center";
      ctx.textBaseline = "middle";
      ctx.fillStyle = "#fff";
      const room = data.hole * 1.7;
      ctx.fillText(fit(rootName, room, (s) => ctx.measureText(s).width), 0, -7);
      ctx.fillStyle = "#c8c8c8";
      ctx.fillText(formatBytes(rootSize), 0, 8);
    }
    outline();
  }

  function outline() {
    const ctx = overlay && clear(overlay);
    if (!ctx || !data) return;
    const d = data;
    const line = (i: number, colour: string, w: number, dash: number[] = []) => {
      trace(ctx, resting, i);
      ctx.strokeStyle = colour;
      ctx.lineWidth = w;
      ctx.setLineDash(dash);
      ctx.stroke();
    };
    if (hover === CENTRE && parentId != null) {
      ctx.beginPath();
      ctx.arc(0, 0, d.hole - 2, 0, TAU);
      ctx.strokeStyle = "#fff";
      ctx.stroke();
    }
    if (hover >= 0) {
      // The folders it is in, then the item itself.
      for (let p = d.parents[hover]; p !== NO_PARENT; p = d.parents[p]) line(p, "#ffd54a", 1.5);
      line(hover, "#fff", 1.5);
    }
    const s = selected == null ? -1 : find(selected);
    if (s >= 0) line(s, "#60cdff", 2, [5, 3]);
  }

  const find = (id: number) => data?.ids.findIndex((x, i) => x === id && data!.kinds[i] !== KIND_MORE) ?? -1;

  /** Where the mouse is in the view, and the arc there. */
  function under(e: MouseEvent, d: RingData) {
    const b = box.getBoundingClientRect();
    const [x, y] = [e.clientX - b.left, e.clientY - b.top];
    return { x, y, i: arcAt(d, x - width / 2, y - height / 2) };
  }

  async function onmove(e: MouseEvent) {
    if (!data || moving) return;
    const { x, y, i } = under(e, data);
    const pos = { x: Math.max(0, Math.min(x + 14, width - 300)), y: y + 18 > height - 90 ? y - 90 : y + 18 };
    if (i === hover) {
      if (tip) tip = { ...tip, ...pos };
      return;
    }
    hover = i;
    outline();
    if (i < 0) {
      tip = null;
      return;
    }
    const d = data;
    const folder = d.parents[i] === NO_PARENT ? null : d.ids[d.parents[i]];
    const t = await tipFor({ id: d.ids[i], size: d.sizes[i], more: d.kinds[i] === KIND_MORE ? d.counts[i] : 0, unknown: d.kinds[i] === KIND_UNKNOWN, group: d.groups[i], folder }, rootSize);
    if (data === d && hover === i && t) tip = { ...pos, ...t };
  }

  function onleave() {
    hover = NOWHERE;
    tip = null;
    if (!moving) outline();
  }

  // Clicks go by where they land, not by the hover: touch has none.
  function onclick(e: MouseEvent) {
    if (!data || moving) return;
    const { i } = under(e, data);
    if (i === CENTRE && parentId != null) onzoom(parentId);
    else if (i >= 0) onselect(data.ids[i]);
  }

  function ondblclick(e: MouseEvent) {
    if (data && !moving) open(under(e, data).i);
  }

  /** Opens arc `i`'s folder: itself, or the one a file or smaller items are in. */
  function open(i: number) {
    if (!data || i < 0) return;
    const inside = data.parents[i] === NO_PARENT ? rootId : data.ids[data.parents[i]];
    const folder = data.kinds[i] === KIND_FOLDER || data.kinds[i] === KIND_MORE ? data.ids[i] : inside;
    if (folder !== rootId) onzoom(folder);
  }

  // Keyboard: Enter opens the selected item's folder (select items in the list).
  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Enter" && selected != null) open(find(selected));
  }
</script>

<!-- An application region: it takes the mouse and Enter itself (the list is the keyboard path). -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
  class="map"
  class:up={hover === CENTRE && parentId != null}
  bind:this={box}
  role="application"
  tabindex="0"
  aria-label="Sunburst of the current folder. Select an item in the list, then press Enter to open its folder."
  title={hover === CENTRE && parentId != null ? "Up one folder" : undefined}
  onmousemove={onmove}
  {onkeydown}
  onmouseleave={onleave}
  {onclick}
  {ondblclick}
>
  <canvas bind:this={base} style:width={`${width}px`} style:height={`${height}px`}></canvas>
  <canvas bind:this={overlay} style:width={`${width}px`} style:height={`${height}px`}></canvas>
  {#if failed}<p class="note">{failed}</p>
  {:else if !drawn}<p class="note">Drawing…</p>
  {:else if empty}<p class="note">Nothing here takes up space</p>{/if}
  <LookMenu />
  {#if tip}<MapTip {...tip} />{/if}
</div>

<style>
  .map {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    border-radius: var(--radius-lg);
    border: 1px solid var(--border);
    background: #1f1f1f;
    cursor: default;
  }

  .up {
    cursor: pointer;
  }

  canvas {
    position: absolute;
    inset: 0;
    display: block;
  }

  .note {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    margin: 0;
    color: #c5c5c5;
  }
</style>
