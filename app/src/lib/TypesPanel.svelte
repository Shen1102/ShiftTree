<script lang="ts">
  // The Types panel: space by file type in the current folder. Clicking a type (or an
  // extension under it) filters the treemap and the list to it; clicking it again clears.
  import { SvelteSet } from "svelte/reactivity";
  import type { Snippet } from "svelte";
  import * as api from "./api";
  import { formatBytes, formatCount, type GroupRow, type SizeMode, type TypeFilter } from "./api";
  import { GROUPS } from "./treemap";
  import { palette } from "./look.svelte";

  interface Props {
    folderId: number;
    folderSize: number;
    mode: SizeMode;
    /** Changes whenever a new scan replaces the old one. */
    version: unknown;
    filter: TypeFilter | null;
    onfilter: (f: TypeFilter | null) => void;
    /** The panel's tabs, shown in its header in place of its title. */
    tabs?: Snippet;
  }

  let { folderId, folderSize, mode, version, filter, onfilter, tabs }: Props = $props();

  let groups = $state<GroupRow[]>([]);
  let failed = $state("");
  let busy = $state(false);
  const open = new SvelteSet<number>();
  let request = 0;

  $effect(() => {
    const [id, by] = [folderId, mode];
    void version;
    const mine = ++request;
    busy = true;
    api
      .types(id, by)
      .then((g) => {
        if (mine !== request) return;
        groups = g;
        failed = "";
      })
      .catch((e) => (failed = String(e)))
      .finally(() => {
        if (mine === request) busy = false;
      });
  });

  const pct = (n: number) => (folderSize > 0 ? (n / folderSize) * 100 : 0);
  const pctText = (n: number) => {
    const p = pct(n);
    return p >= 0.1 ? `${p.toFixed(1)}%` : p > 0 ? "<0.1%" : "0%";
  };
  const isGroup = (g: number) => filter != null && filter.group === g && filter.ext == null;
  const isExt = (g: number, ext: string) => filter != null && filter.group === g && filter.ext === ext;

  function pickGroup(g: number) {
    onfilter(isGroup(g) ? null : { group: g });
  }
  function pickExt(g: number, ext: string) {
    onfilter(isExt(g, ext) ? null : { group: g, ext });
  }
  function toggle(g: number) {
    if (open.has(g)) open.delete(g);
    else open.add(g);
  }
</script>

<aside class="types" aria-label="Space by file type" aria-busy={busy}>
  <div class="head">
    {#if tabs}{@render tabs()}{:else}<span>Types</span>{/if}
    {#if filter}<button class="link" onclick={() => onfilter(null)}>Clear filter</button>{/if}
  </div>
  <div class="body">
    {#if failed}
      <p class="empty">{failed}</p>
    {:else if groups.length === 0 && !busy}
      <p class="empty">No files here.</p>
    {/if}
    {#each groups as g (g.group)}
      {@const info = { name: GROUPS[g.group].name, color: palette()[g.group].color }}
      <div class="trow group" class:on={isGroup(g.group)} class:dim={filter != null && filter.group !== g.group}>
        <button class="chevron" class:open={open.has(g.group)} aria-label={open.has(g.group) ? "Hide extensions" : "Show extensions"} onclick={() => toggle(g.group)}>
          <svg viewBox="0 0 16 16"><path d="M6 4l4 4-4 4" /></svg>
        </button>
        <button
          class="pick"
          aria-pressed={isGroup(g.group)}
          title={isGroup(g.group) ? "Clear the filter" : `Show only ${info.name.toLowerCase()} in the treemap and list`}
          onclick={() => pickGroup(g.group)}
        >
          <span class="swatch" style:background={info.color}></span>
          <span class="name">{info.name}</span>
          <span class="size">{formatBytes(g.size)}</span>
          <span class="meter"><span style:width={`${pct(g.size)}%`} style:background={info.color}></span></span>
          <span class="pct">{pctText(g.size)}</span>
          <span class="files">{formatCount(g.files)} {g.files === 1 ? "file" : "files"}</span>
        </button>
      </div>
      {#if open.has(g.group)}
        {#each g.exts as e (e.kind + e.ext)}
          {@const label = e.kind === "named" ? `.${e.ext}` : e.kind === "none" ? "No extension" : e.kind === "rest" ? "Other extensions" : "Folders themselves"}
          {@const pickable = e.kind === "named" || e.kind === "none"}
          <div class="trow ext" class:on={pickable && isExt(g.group, e.ext)}>
            {#if pickable}
              <button
                class="pick"
                aria-pressed={isExt(g.group, e.ext)}
                title={isExt(g.group, e.ext) ? "Clear the filter" : `Show only ${label} files`}
                onclick={() => pickExt(g.group, e.ext)}
              >
                <span class="name">{label}</span>
                <span class="size">{formatBytes(e.size)}</span>
                <span class="pct">{pctText(e.size)}</span>
                <span class="files">{formatCount(e.files)}</span>
              </button>
            {:else}
              <div class="pick static" title={e.kind === "rest" ? "Smaller extensions, summed" : "Space folders take for their own listing"}>
                <span class="name">{label}</span>
                <span class="size">{formatBytes(e.size)}</span>
                <span class="pct">{pctText(e.size)}</span>
                <span class="files">{e.kind === "folder" ? "" : formatCount(e.files)}</span>
              </div>
            {/if}
          </div>
        {/each}
      {/if}
    {/each}
  </div>
</aside>

<style>
  .types {
    height: 100%;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--surface);
    box-shadow: var(--shadow);
    overflow: hidden;
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 34px;
    flex: none;
    padding: 0 var(--space-3);
    border-bottom: 1px solid var(--border);
    background: var(--surface-2);
    color: var(--text-2);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent);
    font-size: var(--text-sm);
  }

  .body {
    flex: 1;
    overflow-y: auto;
    padding: var(--space-1);
  }

  .empty {
    padding: var(--space-3);
    color: var(--text-3);
  }

  .trow {
    display: flex;
    align-items: stretch;
    border-radius: var(--radius-sm);
  }

  .trow.on {
    background: var(--accent-soft);
    box-shadow: inset 2px 0 0 var(--accent);
  }

  .trow.dim {
    opacity: 0.55;
  }

  .trow .chevron {
    align-self: center;
  }

  .pick {
    display: grid;
    flex: 1;
    min-width: 0;
    padding: 4px var(--space-2) 4px var(--space-1);
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
  }

  button.pick:hover {
    background: var(--surface-hover);
  }

  .group .pick {
    grid-template-columns: 12px 1fr auto;
    grid-template-areas:
      "sw name size"
      ". meter meter"
      ". pct files";
    column-gap: var(--space-2);
    row-gap: 2px;
  }

  .swatch {
    grid-area: sw;
    align-self: center;
    width: 10px;
    height: 10px;
    border-radius: 2px;
  }

  .group .name {
    grid-area: name;
    font-weight: 500;
  }

  .group .size {
    grid-area: size;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .meter {
    grid-area: meter;
    height: 4px;
    border-radius: 2px;
    background: var(--bar-track);
    overflow: hidden;
  }

  .meter span {
    display: block;
    height: 100%;
  }

  .group .pct {
    grid-area: pct;
  }

  .group .files {
    grid-area: files;
    text-align: right;
  }

  .group .pct,
  .group .files {
    color: var(--text-2);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
  }

  .ext .pick {
    grid-template-columns: 1fr auto 52px 56px;
    column-gap: var(--space-2);
    margin-left: 26px;
    font-size: var(--text-sm);
  }

  .ext .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ext .size,
  .ext .pct,
  .ext .files {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .ext .pct,
  .ext .files {
    color: var(--text-2);
  }

  .static {
    color: var(--text-2);
  }
</style>
