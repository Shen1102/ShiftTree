<script lang="ts">
  // One folder's rows, with expandable children rendered recursively.
  import TreeRows from "./TreeRows.svelte";
  import { formatBytes, formatCount, sizeOf, UNKNOWN, UNKNOWN_HINT, type Listing, type Row, type SizeMode } from "./api";

  interface Props {
    listing: Listing;
    depth: number;
    mode: SizeMode;
    expanded: Map<number, Listing>;
    loading: Set<number>;
    toggle: (row: Row) => void;
    zoom: (row: Row) => void;
    reveal: (row: Row) => void;
    /** The selected item (shared with the treemap). */
    selected: number | null;
    select: (row: Row) => void;
  }

  let { listing, depth, mode, expanded, loading, toggle, zoom, reveal, selected, select }: Props = $props();

  const parentSize = $derived(Math.max(1, sizeOf(listing.folder, mode)));
  const pct = (n: number) => Math.min(100, (n / parentSize) * 100);
</script>

{#each listing.rows as row (row.id)}
  {@const size = sizeOf(row, mode)}
  {@const open = expanded.has(row.id)}
  <div
    class="row"
    class:dir={row.isDir}
    class:selected={selected === row.id}
    data-id={row.id}
    role="treeitem"
    aria-expanded={row.hasChildren ? open : undefined}
    aria-selected={selected === row.id}
    tabindex="0"
    style:--depth={depth}
    onclick={() => select(row)}
    ondblclick={() => row.isDir && zoom(row)}
    onkeydown={(e) => {
      if (e.key === "Enter" && row.isDir) zoom(row);
      if ((e.key === "ArrowRight" && !open) || (e.key === "ArrowLeft" && open)) row.hasChildren && toggle(row);
    }}
  >
    <div class="name">
      {#if row.hasChildren}
        <button class="chevron" class:open aria-label={open ? "Collapse" : "Expand"} onclick={() => toggle(row)}>
          {#if loading.has(row.id)}<span class="spinner"></span>{:else}<svg viewBox="0 0 16 16"><path d="M6 4l4 4-4 4" /></svg>{/if}
        </button>
      {:else}
        <span class="chevron-gap"></span>
      {/if}
      <span class="icon" aria-hidden="true">
        {#if row.isDir}
          <svg viewBox="0 0 16 16"><path d="M1.5 4.5a1 1 0 0 1 1-1h3.6l1.4 1.5h6a1 1 0 0 1 1 1v6.5a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z" /></svg>
        {:else}
          <svg viewBox="0 0 16 16"><path d="M4 1.5h5l3.5 3.5v9a.5.5 0 0 1-.5.5H4a.5.5 0 0 1-.5-.5V2a.5.5 0 0 1 .5-.5zM9 1.5V5h3.5" /></svg>
        {/if}
      </span>
      <span class="label" title={row.name === UNKNOWN && !row.isDir ? UNKNOWN_HINT : row.name}>{row.name}</span>
      {#if row.incomplete}
        <span
          class="warn"
          role="img"
          aria-label={row.unreadable ? "Couldn't be read" : "Not fully counted"}
          title={row.unreadable ? "Couldn't be read: its contents aren't counted" : "Some folders inside couldn't be read: the size may be larger"}
        >⚠</span>
      {/if}
      {#if row.cloud}<span class="badge cloud" title="Online-only: stored in the cloud, takes no space here">Cloud</span>{/if}
      {#if row.hardlinkOf}<span class="badge link" title={`Hardlink: the space is counted at ${row.hardlinkOf}`}>Hardlink</span>{/if}
    </div>
    <div class="size" class:muted={!!row.hardlinkOf}>{formatBytes(size)}</div>
    <div class="bar" aria-label={`${pct(size).toFixed(1)}% of parent`}>
      <span class="fill" style:width={`${pct(size)}%`}></span>
      <span class="pct">{pct(size) >= 0.1 ? `${pct(size).toFixed(1)}%` : ""}</span>
    </div>
    <div class="files">{row.isDir ? formatCount(row.files) : ""}</div>
    <div class="actions">
      <button class="ghost" title="Show in Explorer" aria-label="Show in Explorer" onclick={() => reveal(row)}>
        <svg viewBox="0 0 16 16"><path d="M9 2.5h4.5V7M13.5 2.5 7.5 8.5M12 9.5v3a1 1 0 0 1-1 1H3.5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h3" /></svg>
      </button>
    </div>
  </div>
  {#if open}
    {@const child = expanded.get(row.id)}
    {#if child}
      <TreeRows listing={child} depth={depth + 1} {mode} {expanded} {loading} {toggle} {zoom} {reveal} {selected} {select} />
    {/if}
  {/if}
{/each}

{#if listing.more}
  {@const size = sizeOf(listing.more, mode)}
  <div class="row more" style:--depth={depth}>
    <div class="name"><span class="chevron-gap"></span><span class="label">{formatCount(listing.more.count)} more items</span></div>
    <div class="size">{formatBytes(size)}</div>
    <div class="bar"><span class="fill" style:width={`${pct(size)}%`}></span><span class="pct">{pct(size).toFixed(1)}%</span></div>
    <div class="files">{formatCount(listing.more.files)}</div>
    <div class="actions"></div>
  </div>
{/if}
