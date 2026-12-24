<script lang="ts">
  // The Duplicates tab: files with the same content in the scan, biggest savings
  // first. Found by size and a quick fingerprint ("Probable"); "Check every byte"
  // makes a group exact. Ticked copies go to the Review screen to be deleted; one copy
  // of each file always stays.
  import { onMount, untrack } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import type { Snippet } from "svelte";
  import * as api from "./api";
  import { formatAgo, formatBytes, formatCount, type DupFile, type Duplicates, type Keep, type Risk } from "./api";
  import { canTickCopy, stillTicked } from "./copies";

  interface Props {
    /** Changes whenever the scan changes; results are then cleared. */
    version: { version: number };
    onselect: (id: number) => void;
    onreveal: (id: number) => void;
    /** Whether anything is ticked, which ties the page to these ids. */
    onticks: (any: boolean) => void;
    /** Opens the Review screen for these copies. */
    onreview: (ids: number[]) => void;
    tabs: Snippet;
  }
  let { version, onselect, onreveal, onticks, onreview, tabs }: Props = $props();

  const SIZES = [
    { label: "1 MB", bytes: 1 << 20 },
    { label: "10 MB", bytes: 10 << 20 },
    { label: "100 MB", bytes: 100 << 20 },
  ];
  let minSize = $state(Number(localStorage.getItem("dupes.min")) || 1 << 20);
  $effect(() => localStorage.setItem("dupes.min", String(minSize)));

  let data = $state<Duplicates | null>(null);
  let running = $state(false);
  let progress = $state({ done: 0, total: 0 });
  let failed = $state("");
  let checking = $state<number | null>(null);
  const open = new SvelteSet<number>();

  const KEEP: { rule: Keep; label: string }[] = [
    { rule: "outside-downloads", label: "outside Downloads" },
    { rule: "oldest", label: "the oldest" },
    { rule: "newest", label: "the newest" },
    { rule: "shortest-path", label: "shortest path" },
  ];
  const RISK: Record<Risk, string> = { safe: "Safe", caution: "Caution", "dont-touch": "Don't touch" };
  const savedKeep = localStorage.getItem("dupes.keep");
  let keep = $state<Keep>(KEEP.find((k) => k.rule === savedKeep)?.rule ?? "outside-downloads");
  $effect(() => localStorage.setItem("dupes.keep", keep));

  let ticked = $state<ReadonlySet<number>>(new Set());
  let tickNote = $state("");
  const anyTicked = $derived(ticked.size > 0);
  $effect(() => {
    onticks(anyTicked);
    return () => onticks(false);
  });
  const total = $derived(
    (data?.groups ?? []).flatMap((g) => g.files).reduce((n, f) => n + (ticked.has(f.row.id) ? f.row.onDisk : 0), 0),
  );

  async function tickExtras() {
    tickNote = "";
    const mine = version.version;
    try {
      const ids = await api.extraCopies(mine, keep);
      if (mine !== version.version) return; // these ids are from before
      ticked = new Set(ids);
      if (ticked.size === 0) tickNote = "Nothing to tick: a project or program may need each of these copies. Open a group to choose yourself.";
    } catch (e) {
      failed = String(e);
    }
  }
  function toggleCopy(f: DupFile) {
    const next = new Set(ticked);
    if (!next.delete(f.row.id)) next.add(f.row.id);
    ticked = next;
  }

  let request = 0;
  // Show what was last found in this scan (the tab may have been switched away).
  $effect(() => {
    void version;
    // The same groups stay open; their places in the list may change.
    const wasOpen = untrack(() => new Set((data?.groups ?? []).filter((g) => open.has(g.index)).map((g) => g.files[0].path)));
    ticked = new Set(); // ids change with every scan and delete
    tickNote = "";
    const mine = ++request;
    api
      .duplicates()
      .then((d) => {
        if (mine !== request || running) return;
        data = d;
        open.clear();
        for (const g of d?.groups ?? []) if (g.files.some((f) => wasOpen.has(f.path))) open.add(g.index);
      })
      .catch(() => mine === request && (data = null));
  });

  onMount(() => {
    const off = api.onDupesProgress((p) => (progress = p));
    return () => void off.then((f) => f());
  });

  async function run() {
    running = true;
    failed = "";
    progress = { done: 0, total: 0 };
    open.clear();
    ticked = new Set();
    tickNote = "";
    try {
      data = await api.findDuplicates(minSize);
    } catch (e) {
      failed = String(e);
    } finally {
      running = false;
    }
  }

  async function check(index: number) {
    checking = index;
    const ids = new Set(data?.groups.find((g) => g.index === index)?.files.map((f) => f.row.id));
    try {
      data = await api.confirmDuplicates(version.version, index);
      ticked = stillTicked(data.groups, ticked);
      open.clear(); // the groups may have moved
      for (const g of data.groups) if (g.files.some((f) => ids.has(f.row.id))) open.add(g.index);
    } catch (e) {
      failed = String(e);
    } finally {
      checking = null;
    }
  }

  function toggle(i: number) {
    if (open.has(i)) open.delete(i);
    else open.add(i);
  }
  const folderOf = (path: string, name: string) => path.slice(0, Math.max(0, path.length - name.length - 1));
</script>

<aside class="dupes" aria-label="Duplicate files" aria-busy={running}>
  <div class="head">{@render tabs()}</div>
  <div class="body">
    <div class="controls">
      <label>
        At least
        <select bind:value={minSize} disabled={running}>
          {#each SIZES as s (s.bytes)}<option value={s.bytes}>{s.label}</option>{/each}
        </select>
      </label>
      {#if running}
        <button class="secondary" onclick={() => api.cancelDuplicates()}>Stop</button>
      {:else}
        <button class="primary" onclick={run}>{data ? "Find again" : "Find duplicates"}</button>
      {/if}
    </div>
    {#if running}
      <p class="note">Reading {formatCount(progress.done)} of {formatCount(progress.total)} files…</p>
      <div class="bar"><span style:width={`${progress.total ? (100 * progress.done) / progress.total : 0}%`}></span></div>
    {:else if failed}
      <p class="note warn">{failed}</p>
    {:else if !data}
      <p class="note">
        Finds files with the same content. Files of the same size are compared by a quick fingerprint of their start,
        middle and end; "Check every byte" makes sure. Online-only files are never read, and hardlinks are one file.
      </p>
    {:else if data.count === 0}
      <p class="note">{data.cancelled ? "Stopped." : "No duplicates of that size."}</p>
    {:else}
      <div class="totals">
        <p class="free"><strong>{formatBytes(data.wasted)}</strong> in extra copies</p>
        <p class="split">
          {formatCount(data.count)} {data.count === 1 ? "group" : "groups"}{data.probable ? " · some only probable" : ""}{data.cancelled ? " · stopped early" : ""}
        </p>
      </div>
      <div class="controls keep">
        <label>
          Keep
          <select bind:value={keep}>
            {#each KEEP as k (k.rule)}<option value={k.rule}>{k.label}</option>{/each}
          </select>
        </label>
        <button class="secondary" title="Copies a project or program may need are left for you to tick" onclick={tickExtras}>Tick the rest</button>
      </div>
      {#if tickNote}<p class="note">{tickNote}</p>{/if}
      {#each data.groups as g (g.index + ":" + g.files[0].row.id)}
        <div class="trow">
          <button class="chevron" class:open={open.has(g.index)} aria-label={open.has(g.index) ? "Hide copies" : "Show copies"} onclick={() => toggle(g.index)}>
            <svg viewBox="0 0 16 16"><path d="M6 4l4 4-4 4" /></svg>
          </button>
          <button class="pick" onclick={() => toggle(g.index)}>
            <span class="name">{g.files[0].row.name}</span>
            <span class="size">{formatBytes(g.wasted)}</span>
            <span class="badge" class:exact={g.exact}>{g.exact ? "Same" : "Probable"}</span>
            <span class="count">{g.files.length} × {formatBytes(g.size)}</span>
          </button>
        </div>
        {#if open.has(g.index)}
          <div class="detail">
            {#if !g.exact}
              <button class="secondary small" disabled={checking !== null} onclick={() => check(g.index)}>
                {checking === g.index ? "Checking…" : "Check every byte"}
              </button>
            {/if}
            <ul>
              {#each g.files as f (f.row.id)}
                <li class="irow">
                  <input
                    type="checkbox"
                    class="tick"
                    aria-label={`Delete ${f.path}`}
                    title={f.risk === "dont-touch" ? (f.why ?? "") : canTickCopy(g.files, ticked, f) ? "Delete this copy" : "One copy always stays"}
                    checked={ticked.has(f.row.id)}
                    disabled={!canTickCopy(g.files, ticked, f)}
                    onchange={() => toggleCopy(f)}
                  />
                  <button class="item" title={f.path} onclick={() => onselect(f.row.id)} ondblclick={() => onreveal(f.row.id)}>
                    <span class="iname">{f.row.name}</span>
                    <span class="iwhere">{folderOf(f.path, f.row.name)}{f.modified ? ` · changed ${formatAgo(f.modified)}` : ""}</span>
                    {#if f.risk !== "safe"}<span class="iwarn"><span class="badge">{RISK[f.risk]}</span> {f.why}</span>{/if}
                  </button>
                </li>
              {/each}
            </ul>
          </div>
        {/if}
      {/each}
      {#if data.count > data.groups.length}<p class="note">and {formatCount(data.count - data.groups.length)} smaller groups</p>{/if}
    {/if}
  </div>
  {#if ticked.size > 0 && !running}
    <div class="foot">
      <span>{formatCount(ticked.size)} {ticked.size === 1 ? "copy" : "copies"} · <strong>{formatBytes(total)}</strong></span>
      <span class="foot-actions">
        <button class="link" onclick={() => (ticked = new Set())}>Clear</button>
        <button class="primary" disabled={checking !== null} onclick={() => onreview([...ticked])}>Review…</button>
      </span>
    </div>
  {/if}
</aside>

<style>
  .dupes {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    height: 100%;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--surface);
    box-shadow: var(--shadow);
    overflow: hidden;
  }

  .head {
    display: flex;
    align-items: center;
    height: 34px;
    flex: none;
    padding: 0 var(--space-3);
    border-bottom: 1px solid var(--border);
    background: var(--surface-2);
    color: var(--text-2);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .body {
    flex: 1;
    overflow-y: auto;
    padding: var(--space-2);
  }

  .controls {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    font-size: var(--text-sm);
  }

  select {
    margin-left: var(--space-1);
    font: inherit;
  }

  .note {
    margin: var(--space-3) var(--space-1);
    color: var(--text-2);
    font-size: var(--text-sm);
  }

  .warn {
    color: var(--warn-text);
  }

  .bar {
    height: 4px;
    margin: 0 var(--space-1);
    border-radius: 2px;
    background: var(--bar-track);
    overflow: hidden;
  }

  .bar span {
    display: block;
    height: 100%;
    background: var(--accent);
  }

  .totals {
    margin: var(--space-3) 0 var(--space-1);
    padding: 0 var(--space-1) var(--space-2);
    border-bottom: 1px solid var(--border);
  }

  .totals p {
    margin: 0;
  }

  .free strong {
    font-family: var(--font-display);
    font-size: var(--text-lg);
  }

  .split {
    margin-top: var(--space-1) !important;
    color: var(--text-2);
    font-size: var(--text-sm);
  }

  .trow {
    display: flex;
    align-items: stretch;
  }

  .trow .chevron {
    align-self: center;
  }

  .pick {
    display: grid;
    flex: 1;
    min-width: 0;
    grid-template-columns: 1fr auto;
    grid-template-areas:
      "name size"
      "badge count";
    column-gap: var(--space-2);
    row-gap: 2px;
    padding: 4px var(--space-2) 4px var(--space-1);
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    text-align: left;
  }

  .pick:hover,
  .item:hover {
    background: var(--surface-hover);
  }

  .name {
    grid-area: name;
    overflow: hidden;
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .size {
    grid-area: size;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .badge {
    grid-area: badge;
    justify-self: start;
    padding: 0 6px;
    border-radius: 999px;
    background: var(--warn-bg);
    color: var(--warn-text);
    font-size: var(--text-xs);
    font-weight: 600;
    line-height: 18px;
  }

  .badge.exact {
    background: var(--safe-bg);
    color: var(--safe-text);
  }

  .count {
    grid-area: count;
    color: var(--text-2);
    font-size: var(--text-xs);
    text-align: right;
  }

  .detail {
    margin: 0 0 var(--space-2) 26px;
    font-size: var(--text-sm);
  }

  .small {
    min-height: 24px;
    margin: 2px 0 var(--space-1);
    padding: 2px 8px;
    font-size: var(--text-xs);
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .keep {
    margin: 0 var(--space-1) var(--space-2);
    white-space: nowrap;
  }

  .irow {
    display: flex;
    align-items: flex-start;
  }

  .tick {
    flex: none;
    margin: 6px 2px 0 4px;
    accent-color: var(--accent);
  }

  .iwarn {
    margin-top: 2px;
    color: var(--text-2);
    font-size: var(--text-xs);
  }

  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    flex: none;
    padding: var(--space-2) var(--space-3);
    border-top: 1px solid var(--border);
    background: var(--surface-2);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }

  .foot-actions {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent);
    font-size: var(--text-sm);
  }

  .item {
    display: grid;
    flex: 1;
    min-width: 0;
    padding: 3px var(--space-2) 3px var(--space-1);
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    text-align: left;
  }

  .iname,
  .iwhere {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .iwhere {
    color: var(--text-3);
    font-size: var(--text-xs);
  }
</style>
