<script lang="ts">
  // After a rescan: what changed since the last saved scan of the same place.
  import { formatAgo, formatBytes, formatCount, type Changes } from "./api";

  interface Props {
    changes: Changes;
    /** The scanned folder's path, left off the start of each change's path. */
    base: string;
    /** Moves the map from how it was then to how it is now; null when no treemap is shown. */
    onplay: (() => void) | null;
    playing: boolean;
  }
  let { changes, base, onplay, playing }: Props = $props();
  let open = $state(false);

  const delta = $derived(changes.after - changes.before);
  const signed = (n: number) => (n === 0 ? "no change" : `${n > 0 ? "+" : "−"}${formatBytes(Math.abs(n))}`);
  const LABEL = { grew: "grew", shrank: "shrank", added: "new", removed: "gone" } as const;
  const short = (p: string) => {
    const b = base.replace(/\\$/, "");
    return p.toLowerCase().startsWith(b.toLowerCase() + "\\") ? p.slice(b.length + 1) : p;
  };
</script>

<div class="changes">
  <div class="bar">
  <button class="head" aria-expanded={open} onclick={() => (open = !open)} disabled={changes.count === 0}>
    <span>
      Since the scan {formatAgo(changes.since)}: <strong class:up={delta > 0} class:down={delta < 0}>{signed(delta)}</strong>
      ({formatBytes(changes.before)} → {formatBytes(changes.after)})
    </span>
    {#if changes.count > 0}
      <span class="more">{open ? "Hide" : "What changed"} ({formatCount(changes.count)})</span>
    {/if}
  </button>
  {#if onplay && changes.count > 0}
    <button class="play" disabled={playing} title="Shows this folder in the treemap as it was then, and how it became what it is now" onclick={onplay}>Show on the map</button>
  {/if}
  </div>
  {#if open}
    <ul>
      {#each changes.top as c (c.path)}
        <li>
          <span class="path" title={c.path}>{short(c.path)}</span>
          <span class="tag {c.status}">{LABEL[c.status]}</span>
          <span class="d" class:up={c.new > c.old} class:down={c.new < c.old}>{signed(c.new - c.old)}</span>
        </li>
      {/each}
      {#if changes.count > changes.top.length}
        <li class="rest">and {formatCount(changes.count - changes.top.length)} smaller changes</li>
      {/if}
    </ul>
  {/if}
</div>

<style>
  .changes {
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    background: var(--surface);
    font-size: var(--text-sm);
  }

  .bar {
    display: flex;
  }

  .head {
    display: flex;
    flex: 1;
    min-width: 0;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    padding: var(--space-1) var(--space-3);
    border: 0;
    background: none;
    text-align: left;
  }

  .head:disabled {
    cursor: default;
  }

  .more {
    color: var(--accent);
  }

  .play {
    padding: var(--space-1) var(--space-3);
    border: 0;
    background: none;
    color: var(--accent);
    white-space: nowrap;
  }

  .play:disabled {
    color: var(--text-3);
  }

  .up {
    color: var(--danger);
  }

  .down {
    color: var(--safe-text);
  }

  ul {
    max-height: 240px;
    margin: 0;
    padding: 0 0 var(--space-1);
    overflow-y: auto;
    border-top: 1px solid var(--border);
    list-style: none;
  }

  li {
    display: grid;
    grid-template-columns: 1fr auto 96px;
    gap: var(--space-2);
    padding: 2px var(--space-3);
    font-variant-numeric: tabular-nums;
  }

  .path {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .tag {
    color: var(--text-3);
    font-size: var(--text-xs);
  }

  .d {
    text-align: right;
  }

  .rest {
    display: block;
    color: var(--text-3);
  }
</style>
