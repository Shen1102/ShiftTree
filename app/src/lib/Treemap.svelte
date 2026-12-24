<script lang="ts">
  // The treemap of one folder: tiles drawn by WebGL2, labels and outlines on a 2D
  // canvas above, hover tooltip, click to select, double-click to zoom in.
  import { onMount, untrack } from "svelte";
  import * as api from "./api";
  import { formatAgo, formatBytes, type SizeMode, type TypeFilter } from "./api";
  import LookMenu from "./LookMenu.svelte";
  import MapTip from "./MapTip.svelte";
  import { tipFor, type Tip } from "./tips";
  import { decode, KIND_MORE, KIND_UNKNOWN, Renderer, tileAt, type MapData } from "./treemap";
  import { MIN_OUTLINE_SIDE, outlineFolder } from "./outline";
  import { animating, look, palette, SHADINGS } from "./look.svelte";
  import { DURATION_MS, ease, exitRects, REPLAY_HOLD_MS, REPLAY_MS, startRects } from "./morph";

  interface Props {
    rootId: number;
    rootSize: number;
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
    /** Set to show the folder as the scan saved at `since` had it, then move to now. */
    replay?: { since: number; version: number } | null;
    /** The replay ended, or could not be shown (with why). */
    onreplayed?: (problem: string) => void;
  }

  let { rootId, rootSize, mode, version, selected, filter, rule = null, onselect, onzoom, replay = null, onreplayed }: Props = $props();

  let box: HTMLDivElement;
  let gl: HTMLCanvasElement;
  let overlay: HTMLCanvasElement;
  let renderer: Renderer | null = null;
  let data: MapData | null = null;
  let width = $state(0);
  let height = $state(0);
  let failed = $state("");
  let drawn = $state(false);
  let loadingMap = $state(false);
  let hover = -1;
  let tip = $state<({ x: number; y: number } & Tip) | null>(null);
  let request = 0;

  onMount(() => {
    try {
      renderer = new Renderer(gl);
    } catch (e) {
      failed = String(e instanceof Error ? e.message : e);
    }
    let timer: ReturnType<typeof setTimeout> | undefined;
    const ro = new ResizeObserver(([entry]) => {
      clearTimeout(timer);
      // Redraw at once, then lay out again once resizing settles.
      const r = entry.contentRect;
      timer = setTimeout(() => {
        width = Math.floor(r.width);
        height = Math.floor(r.height);
      }, 150);
    });
    ro.observe(box);
    const r = box.getBoundingClientRect();
    width = Math.floor(r.width);
    height = Math.floor(r.height);
    return () => {
      ro.disconnect();
      clearTimeout(timer);
      cancelAnimationFrame(frame);
      if (replay) endReplay();
    };
  });

  // Lay out again when the folder, size kind, scan, filter or view size changes.
  $effect(() => {
    const [id, by, w, h, f, r] = [rootId, mode, width, height, filter, rule];
    void version;
    if (!renderer || w < 4 || h < 4) return;
    const mine = ++request;
    loadingMap = true;
    api
      .treemap(id, by, w, h, f ? { ...f } : null, r)
      .then((buf) => {
        if (mine !== request) return;
        endReplay();
        const prev = data;
        const next = decode(buf, w, h);
        // Zooming and the size switch move the tiles; resizing, a new scan or a filter don't.
        const key = { id, by, w, h, f, version };
        const moved = shown && prev && (shown.id !== id || shown.by !== by) && shown.w === w && shown.h === h && shown.version === version;
        shown = key;
        data = next;
        drawn = true;
        hover = -1;
        tip = null;
        if (moved && prev && animating()) {
          const { from, fade } = startRects(prev, next);
          renderer?.setData(next, from, fade, exitRects(prev, next));
          animate();
        } else {
          stopAnimation();
          renderer?.setData(next);
          paint();
        }
      })
      .catch((e) => (failed = String(e)))
      .finally(() => {
        if (mine === request) loadingMap = false;
      });
  });

  // Re-outline when the selection changes; repaint when the look changes.
  $effect(() => {
    void selected;
    void look.shading;
    void look.colours;
    void look.hatch;
    paint();
  });

  // Showing what changed since a saved scan: its layout stands still for a moment, then
  // its tiles move to where they are now.
  let then = $state("");
  let hold: ReturnType<typeof setTimeout> | undefined;

  $effect(() => {
    if (replay) untrack(() => void play(replay));
  });

  async function play({ since, version }: { since: number; version: number }) {
    const mine = request;
    const [w, h] = [width, height];
    const f = filter ? { ...filter } : null;
    try {
      const buf = await api.treemapBefore(version, since, rootId, mode, w, h, f);
      if (!replay) return;
      // Zoomed, resized or scanned again meanwhile.
      if (mine !== request || !data || loadingMap) return endReplay();
      stopAnimation();
      const now = data;
      const old = decode(buf, w, h);
      then = formatAgo(since);
      data = old;
      hover = -1;
      tip = null;
      renderer?.setData(old);
      paint();
      hold = setTimeout(() => {
        data = now;
        if (!animating()) return endReplay();
        const { from, fade } = startRects(old, now);
        // What is gone fades where it was.
        renderer?.setData(now, from, fade, old.rects);
        animate(REPLAY_MS);
      }, REPLAY_HOLD_MS);
      current = now;
    } catch (e) {
      endReplay(String(e));
    }
  }

  /** The layout of now, while an old one is on screen. */
  let current: MapData | null = null;

  /** Back to the map as it is now, at once. */
  function endReplay(problem = "") {
    clearTimeout(hold);
    if (current) {
      data = current;
      current = null;
      then = "";
      renderer?.setData(data);
      stopAnimation();
      paint();
    }
    if (replay) onreplayed?.(problem);
  }

  // What the layout on screen was made for, to tell a zoom from a resize.
  let shown: { id: number; by: SizeMode; w: number; h: number; f: unknown; version: unknown } | null = null;
  let frame = 0;
  let started = 0;
  /** Animation progress 0–1 while tiles move; 1 otherwise. */
  let progress = 1;

  function animate(duration = DURATION_MS) {
    cancelAnimationFrame(frame);
    started = performance.now();
    progress = 0;
    const step = (now: number) => {
      const raw = (now - started) / duration;
      progress = raw >= 1 ? 1 : ease(raw);
      paint();
      if (progress < 1) frame = requestAnimationFrame(step);
      else if (current) endReplay();
    };
    frame = requestAnimationFrame(step);
  }

  /** Jumps to the end of a running animation. */
  function stopAnimation() {
    cancelAnimationFrame(frame);
    if (progress < 1) {
      progress = 1;
      paint();
    }
  }

  const rect = (a: Float32Array, i: number): [number, number, number, number] => [a[i * 4], a[i * 4 + 1], a[i * 4 + 2], a[i * 4 + 3]];

  function paint() {
    if (!renderer || !data) return;
    const dpr = window.devicePixelRatio || 1;
    if (progress < 1) {
      // Mid-move: no labels or outlines until the tiles settle.
      renderer.draw(width, height, dpr, null, palette(), SHADINGS[look.shading], progress, look.hatch);
      overlay.getContext("2d")?.clearRect(0, 0, overlay.width, overlay.height);
      return;
    }
    // Outline the hovered item's folder, or the nearest folder above it big enough to see.
    const parent = hover >= 0 ? outlineFolder(data.folderRects, data.folderParents, data.parents[hover], MIN_OUTLINE_SIDE) : -1;
    // Dim everything outside that folder (unless that is the whole view).
    const focus = parent > 0 ? rect(data.folderRects, parent) : null;
    renderer.draw(width, height, dpr, focus, palette(), SHADINGS[look.shading], 1, look.hatch);
    drawOverlay(dpr, parent);
  }

  function drawOverlay(dpr: number, parent: number) {
    if (!data) return;
    overlay.width = Math.round(width * dpr);
    overlay.height = Math.round(height * dpr);
    const ctx = overlay.getContext("2d");
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.font = "11px 'Segoe UI Variable Text', 'Segoe UI', sans-serif";
    ctx.textBaseline = "top";
    for (const { tile, name } of data.labels) {
      const [x, y, w, h] = rect(data.rects, tile);
      ctx.save();
      ctx.beginPath();
      ctx.rect(x + 3, y + 2, w - 6, h - 4);
      ctx.clip();
      ctx.shadowColor = "rgba(0,0,0,0.85)";
      ctx.shadowBlur = 2;
      ctx.fillStyle = "#fff";
      ctx.fillText(name, x + 4, y + 3);
      if (h >= 28) {
        ctx.fillStyle = "rgba(255,255,255,0.8)";
        ctx.fillText(formatBytes(data.sizes[tile]), x + 4, y + 16);
      }
      ctx.restore();
    }
    if (parent > 0) {
      const [x, y, w, h] = rect(data.folderRects, parent);
      ctx.strokeStyle = "#ffd54a";
      ctx.lineWidth = 2;
      ctx.strokeRect(x + 1, y + 1, w - 2, h - 2);
    }
    if (hover >= 0) {
      const [x, y, w, h] = rect(data.rects, hover);
      ctx.strokeStyle = "#fff";
      ctx.lineWidth = 1;
      ctx.strokeRect(x + 0.5, y + 0.5, w - 1, h - 1);
    }
    if (selected != null) {
      let r: [number, number, number, number] | null = null;
      const t = data.ids.findIndex((id, i) => id === selected && data!.kinds[i] !== KIND_MORE);
      if (t >= 0) r = rect(data.rects, t);
      else {
        const f = data.folderIds.indexOf(selected);
        if (f > 0) r = rect(data.folderRects, f);
      }
      if (r) {
        ctx.strokeStyle = "#60cdff";
        ctx.lineWidth = 2;
        ctx.setLineDash([5, 3]);
        ctx.strokeRect(r[0] + 1, r[1] + 1, r[2] - 2, r[3] - 2);
        ctx.setLineDash([]);
      }
    }
  }

  async function onmove(e: MouseEvent) {
    if (!data || progress < 1 || current) return;
    const b = box.getBoundingClientRect();
    const x = e.clientX - b.left;
    const y = e.clientY - b.top;
    const i = tileAt(data, x, y);
    const pos = { x: Math.min(x + 14, width - 300), y: y + 18 > height - 90 ? y - 90 : y + 18 };
    if (i === hover) {
      if (tip) tip = { ...tip, ...pos };
      return;
    }
    hover = i;
    paint();
    if (i < 0) {
      tip = null;
      return;
    }
    const folder = data.parents[i] > 0 ? data.folderIds[data.parents[i]] : null;
    const t = await tipFor({ id: data.ids[i], size: data.sizes[i], more: data.kinds[i] === KIND_MORE ? data.counts[i] : 0, unknown: data.kinds[i] === KIND_UNKNOWN, group: data.groups[i], folder }, rootSize);
    if (hover === i && t) tip = { ...pos, ...t };
  }

  function onleave() {
    hover = -1;
    tip = null;
    paint();
  }

  function onclick() {
    if (current) return endReplay();
    if (progress < 1) return stopAnimation();
    if (!data || hover < 0) return;
    onselect(data.ids[hover]);
  }

  /** The folder to zoom into for tile `i`: its own folder, or the one it stands in for. */
  function zoomTarget(i: number): number | null {
    if (!data || i < 0) return null;
    const folder = data.kinds[i] === KIND_MORE ? data.ids[i] : data.folderIds[data.parents[i]];
    return folder === rootId ? null : folder;
  }

  function ondblclick() {
    const f = zoomTarget(hover);
    if (f != null) onzoom(f);
  }

  // Keyboard: Enter zooms into the selected item's folder (select items in the list).
  function onkeydown(e: KeyboardEvent) {
    if (current) return;
    if (e.key !== "Enter" || !data || selected == null) return;
    const i = data.ids.findIndex((id, t) => id === selected && data!.kinds[t] !== KIND_MORE);
    const f = i >= 0 ? zoomTarget(i) : data.folderIds.indexOf(selected) > 0 ? selected : null;
    if (f != null) onzoom(f);
  }
</script>

<!-- An application region: it takes the mouse and Enter itself (the list is the keyboard path). -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
  class="map"
  bind:this={box}
  role="application"
  tabindex="0"
  aria-label="Treemap of the current folder. Select an item in the list, then press Enter to zoom into its folder."
  onmousemove={onmove}
  {onkeydown}
  onmouseleave={onleave}
  {onclick}
  {ondblclick}
>
  <canvas class="gl" bind:this={gl} style:width={`${width}px`} style:height={`${height}px`}></canvas>
  <canvas class="overlay" bind:this={overlay} style:width={`${width}px`} style:height={`${height}px`}></canvas>
  {#if failed}<p class="failed">{failed}</p>{/if}
  {#if loadingMap && !drawn}<p class="failed">Drawing…</p>{/if}
  {#if then}<p class="then">From the scan {then} to now</p>{/if}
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

  canvas {
    position: absolute;
    inset: 0;
    display: block;
  }

  .overlay {
    pointer-events: none;
  }

  .then {
    position: absolute;
    top: var(--space-2);
    left: var(--space-2);
    margin: 0;
    padding: 2px var(--space-2);
    border-radius: var(--radius-md);
    background: rgba(0, 0, 0, 0.75);
    color: #fff;
    font-size: var(--text-sm);
    pointer-events: none;
  }

  .failed {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    margin: 0;
    color: #c5c5c5;
  }
</style>
