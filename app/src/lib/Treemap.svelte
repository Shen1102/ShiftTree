<script lang="ts">
  // The treemap of one folder: tiles drawn by WebGL2, labels and outlines on a 2D
  // canvas above, hover tooltip, click to select, double-click to zoom in.
  import { onMount } from "svelte";
  import * as api from "./api";
  import { formatBytes, formatCount, UNKNOWN_HINT, type Described, type SizeMode, type TypeFilter } from "./api";
  import { decode, GROUPS, KIND_MORE, KIND_UNKNOWN, Renderer, tileAt, type MapData } from "./treemap";
  import { MIN_OUTLINE_SIDE, outlineFolder } from "./outline";
  import { animating, COLOURS, look, palette, SHADINGS, type Colours, type Shading } from "./look.svelte";
  import { DURATION_MS, ease, exitRects, startRects } from "./morph";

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
  }

  let { rootId, rootSize, mode, version, selected, filter, rule = null, onselect, onzoom }: Props = $props();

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
  let tip = $state<{ x: number; y: number; title: string; lines: string[]; warn: string } | null>(null);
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

  // What the layout on screen was made for, to tell a zoom from a resize.
  let shown: { id: number; by: SizeMode; w: number; h: number; f: unknown; version: unknown } | null = null;
  let frame = 0;
  let started = 0;
  /** Animation progress 0–1 while tiles move; 1 otherwise. */
  let progress = 1;

  function animate() {
    cancelAnimationFrame(frame);
    started = performance.now();
    progress = 0;
    const step = (now: number) => {
      const raw = (now - started) / DURATION_MS;
      progress = raw >= 1 ? 1 : ease(raw);
      paint();
      if (progress < 1) frame = requestAnimationFrame(step);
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

  let menuOpen = $state(false);
  function closeMenu(e: MouseEvent) {
    if (!(e.target as HTMLElement).closest(".look")) menuOpen = false;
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

  let described: { id: number; d: Described } | null = null;

  async function onmove(e: MouseEvent) {
    if (!data || progress < 1) return;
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
    const id = data.ids[i];
    const kind = data.kinds[i];
    const size = data.sizes[i];
    const pct = rootSize > 0 ? ((size / rootSize) * 100).toFixed(size / rootSize < 0.01 ? 2 : 1) : "0";
    if (!described || described.id !== id) {
      try {
        described = { id, d: await api.describe(id) };
      } catch {
        return;
      }
    }
    if (hover !== i) return; // moved on while waiting
    const d = described.d;
    if (kind === KIND_MORE) {
      tip = {
        ...pos,
        title: `${formatCount(data.counts[i])} smaller items`,
        lines: [`in ${d.path}`, `${formatBytes(size)} · ${pct}% of view`],
        warn: "",
      };
    } else {
      const lines = [d.path, `${formatBytes(size)} · ${pct}% of view · ${GROUPS[data.groups[i]].name}`];
      if (kind === KIND_UNKNOWN) lines.push(UNKNOWN_HINT);
      tip = { ...pos, title: d.row.name, lines, warn: "" };
    }
    // Folders above it that were not fully read.
    const f = data.parents[i];
    if (f > 0) {
      try {
        const up = await api.describe(data.folderIds[f]);
        if (hover === i && tip && up.row.incomplete) tip = { ...tip, warn: "⚠ Some folders here couldn't be read: sizes may be larger" };
      } catch {
        /* the tooltip is still useful without it */
      }
    }
  }

  function onleave() {
    hover = -1;
    tip = null;
    paint();
  }

  function onclick() {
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
    if (e.key !== "Enter" || !data || selected == null) return;
    const i = data.ids.findIndex((id, t) => id === selected && data!.kinds[t] !== KIND_MORE);
    const f = i >= 0 ? zoomTarget(i) : data.folderIds.indexOf(selected) > 0 ? selected : null;
    if (f != null) onzoom(f);
  }
</script>

<svelte:window onclick={closeMenu} onkeydown={(e) => e.key === "Escape" && (menuOpen = false)} />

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
  <div class="look" role="presentation" onclick={(e) => e.stopPropagation()} ondblclick={(e) => e.stopPropagation()} onmousemove={(e) => e.stopPropagation()}>
    <button class="lookbtn" aria-label="Treemap look" aria-expanded={menuOpen} title="Shading and colours" onclick={() => (menuOpen = !menuOpen)}>
      <svg viewBox="0 0 16 16"><path d="M3.5 8h.01M8 8h.01M12.5 8h.01" stroke-width="2.4" /></svg>
    </button>
    {#if menuOpen}
      <div class="lookmenu" role="dialog" aria-label="Treemap look">
        <fieldset>
          <legend>Shading</legend>
          {#each Object.entries(SHADINGS) as [key, s] (key)}
            <label><input type="radio" name="shading" value={key} checked={look.shading === key} onchange={() => (look.shading = key as Shading)} />{s.label}</label>
          {/each}
        </fieldset>
        <fieldset>
          <legend>Colours</legend>
          {#each Object.entries(COLOURS) as [key, c] (key)}
            <label><input type="radio" name="colours" value={key} checked={look.colours === key} onchange={() => (look.colours = key as Colours)} />{c.label}</label>
          {/each}
        </fieldset>
        <label class="toggle"><input type="checkbox" bind:checked={look.animate} />Animate zooming</label>
        <label class="toggle" title="Stripes over what the Cleanup tab could free"><input type="checkbox" bind:checked={look.hatch} />Hatch reclaimable space</label>
      </div>
    {/if}
  </div>
  {#if tip}
    <div class="tip" style:left={`${tip.x}px`} style:top={`${tip.y}px`}>
      <strong>{tip.title}</strong>
      {#each tip.lines as line (line)}<span>{line}</span>{/each}
      {#if tip.warn}<span class="warn">{tip.warn}</span>{/if}
    </div>
  {/if}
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

  .failed {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    margin: 0;
    color: #c5c5c5;
  }

  .tip {
    position: absolute;
    z-index: 2;
    display: flex;
    flex-direction: column;
    gap: 2px;
    max-width: 300px;
    padding: var(--space-2) var(--space-3);
    border-radius: var(--radius-md);
    background: rgba(32, 32, 32, 0.96);
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #fff;
    font-size: var(--text-sm);
    pointer-events: none;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.4);
  }

  .tip strong {
    font-weight: 600;
    overflow-wrap: anywhere;
  }

  .tip span {
    color: #c8c8c8;
    overflow-wrap: anywhere;
  }

  .tip .warn {
    color: #fce100;
  }

  .look {
    position: absolute;
    top: 6px;
    right: 6px;
    z-index: 3;
  }

  .lookbtn {
    display: grid;
    place-items: center;
    width: 28px;
    height: 24px;
    padding: 0;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: var(--radius-sm);
    background: rgba(32, 32, 32, 0.8);
    color: #e6e6e6;
  }

  .lookbtn:hover,
  .lookbtn[aria-expanded="true"] {
    background: rgba(48, 48, 48, 0.95);
  }

  .lookmenu {
    position: absolute;
    top: 30px;
    right: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    min-width: 180px;
    padding: var(--space-2) var(--space-3);
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: var(--radius-md);
    background: rgba(32, 32, 32, 0.97);
    color: #fff;
    font-size: var(--text-sm);
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.4);
  }

  fieldset {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0;
    padding: 0;
    border: 0;
  }

  legend {
    margin-bottom: 2px;
    color: #c8c8c8;
    font-weight: 600;
  }

  .toggle {
    padding-top: var(--space-1);
    border-top: 1px solid rgba(255, 255, 255, 0.1);
  }

  label {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: 2px 0;
  }
</style>
