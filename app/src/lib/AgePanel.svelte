<script lang="ts">
  // The Age tab: space in the current folder by when its files were last changed. A
  // click on a band filters the map and the list to it; clicking it again clears.
  import type { Snippet } from "svelte";
  import * as api from "./api";
  import { AGES, formatBytes, formatCount, type Ages, type SizeMode } from "./api";

  interface Props {
    folderId: number;
    folderSize: number;
    mode: SizeMode;
    /** Changes whenever a new scan replaces the old one. */
    version: unknown;
    /** The band picked, if any. */
    age: number | null;
    onpick: (age: number | null) => void;
    /** The panel's tabs, shown in its header. */
    tabs: Snippet;
  }

  let { folderId, folderSize, mode, version, age, onpick, tabs }: Props = $props();

  let ages = $state<Ages | null>(null);
  let failed = $state("");
  let busy = $state(false);
  let request = 0;

  $effect(() => {
    const [id, by] = [folderId, mode];
    void version;
    const mine = ++request;
    busy = true;
    api
      .ages(id, by)
      .then((a) => {
        if (mine !== request) return;
        ages = a;
        failed = "";
      })
      .catch((e) => {
        if (mine === request) failed = String(e);
      })
      .finally(() => {
        if (mine === request) busy = false;
      });
  });

  const pct = (n: number) => (folderSize > 0 ? (n / folderSize) * 100 : 0);
  const pctText = (n: number) => {
    const p = pct(n);
    return p >= 0.1 ? `${p.toFixed(1)}%` : p > 0 ? "<0.1%" : "0%";
  };
</script>

<aside class="ages" aria-label="Space by age" aria-busy={busy}>
  <div class="head">
    {@render tabs()}
    {#if age != null}<button class="link" onclick={() => onpick(null)}>Clear filter</button>{/if}
  </div>
  <div class="body">
    {#if failed}
      <p class="empty">{failed}</p>
    {:else if ages}
      <p class="note">When files were last changed. An app or game you installed recently can hold much older files.</p>
      {#each ages.bands as b, i (i)}
        {#if i < ages.bands.length - 1 || b.size > 0}
          <button
            class="band"
            class:on={age === i}
            class:dim={age != null && age !== i}
            aria-pressed={age === i}
            disabled={b.files === 0 && b.size === 0 && age !== i}
            title={age === i ? "Clear the filter" : "Show only these files in the map and list"}
            onclick={() => onpick(age === i ? null : i)}
          >
            <span class="name">{AGES[i]}</span>
            <span class="size">{formatBytes(b.size)}</span>
            <span class="meter"><span style:width={`${Math.min(100, pct(b.size))}%`}></span></span>
            <span class="pct">{pctText(b.size)}</span>
            <span class="files">{formatCount(b.files)} {b.files === 1 ? "file" : "files"}</span>
          </button>
        {/if}
      {/each}
      {#if ages.folders > 0}
        <p class="note">Folders themselves take {formatBytes(ages.folders)}.</p>
      {/if}
    {/if}
  </div>
</aside>

<style>
  .ages {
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

  .note {
    margin: 0;
    padding: var(--space-2);
    color: var(--text-2);
    font-size: var(--text-xs);
  }

  .band {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 2px var(--space-2);
    width: 100%;
    padding: 6px var(--space-2);
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
  }

  .band:hover:enabled {
    background: var(--surface-hover);
  }

  .band.on {
    background: var(--accent-soft);
    box-shadow: inset 2px 0 0 var(--accent);
  }

  .band.dim,
  .band:disabled {
    opacity: 0.55;
  }

  .name {
    font-weight: 500;
  }

  .size,
  .files {
    justify-self: end;
  }

  .size {
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .meter {
    grid-column: 1 / -1;
    height: 4px;
    border-radius: 2px;
    background: var(--bar-track);
    overflow: hidden;
  }

  .meter span {
    display: block;
    height: 100%;
    background: var(--accent);
  }

  .pct,
  .files {
    color: var(--text-2);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
  }
</style>
