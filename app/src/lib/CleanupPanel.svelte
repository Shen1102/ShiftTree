<script lang="ts">
  // The Cleanup tab: what the Cleanup Rules found in the whole scan, by rule, biggest
  // first. Clicking a rule shows only its items in the treemap and list; clicking an
  // item selects it. Ticked rules and items go to the Review screen to be deleted.
  import { SvelteSet } from "svelte/reactivity";
  import { untrack, type Snippet } from "svelte";
  import * as api from "./api";
  import { formatAgo, formatBytes, formatCount, type Cleanup, type CleanupGroup, type Risk } from "./api";
  import { canTick, emptyPicks, isTicked, toggleItem, toggleRule, type Picks } from "./picks";

  interface Props {
    /** Changes whenever a new scan replaces the old one. */
    version: { version: number };
    /** The rule whose items are shown, if any. */
    rule: string | null;
    onfilter: (g: CleanupGroup | null) => void;
    onselect: (id: number) => void;
    /** Whether anything is ticked, which ties the page to these ids. */
    onticks: (any: boolean) => void;
    /** Opens the Review screen for what is ticked. */
    onreview: (picks: Picks) => void;
    /** The panel's tabs, shown in its header. */
    tabs: Snippet;
  }

  let { version, rule, onfilter, onselect, onticks, onreview, tabs }: Props = $props();

  let picks = $state<Picks>(emptyPicks());
  let ticked = $state<{ count: number; size: number; drive: { root: string; free: number } | null }>({
    count: 0,
    size: 0,
    drive: null,
  });
  let tickRequest = 0;
  const anyTicked = $derived(picks.rules.length > 0 || picks.add.length > 0);
  $effect(() => {
    onticks(anyTicked);
    return () => onticks(false);
  });
  $effect(() => {
    const p = $state.snapshot(picks);
    const mine = ++tickRequest;
    if (!p.rules.length && !p.add.length) {
      ticked = { count: 0, size: 0, drive: null };
      return;
    }
    api
      .review(untrack(() => version.version), p, 0)
      .then(
        (r) => mine === tickRequest && (ticked = { count: r.count, size: r.safe + r.caution, drive: r.drives[0] ?? null }),
      )
      .catch((e) => mine === tickRequest && (failed = String(e)));
  });

  let data = $state<Cleanup | null>(null);
  let failed = $state("");
  let busy = $state(false);
  let copied = $state("");
  const open = new SvelteSet<string>();
  let request = 0;

  $effect(() => {
    void version;
    picks = emptyPicks(); // ids change with every scan and delete
    const mine = ++request;
    busy = true;
    api
      .cleanup()
      .then((c) => {
        if (mine !== request) return;
        data = c;
        failed = "";
      })
      .catch((e) => (failed = String(e)))
      .finally(() => {
        if (mine === request) busy = false;
      });
  });

  const RISK: Record<Risk, string> = { safe: "Safe", caution: "Caution", "dont-touch": "Don't touch" };
  const free = $derived(data ? data.safe + data.caution : 0);

  function toggle(id: string) {
    if (open.has(id)) open.delete(id);
    else open.add(id);
  }
  async function copy(command: string) {
    try {
      await navigator.clipboard.writeText(command);
      copied = command;
      setTimeout(() => copied === command && (copied = ""), 1500);
    } catch {
      copied = "";
    }
  }
  /** The folder an item is in, for showing under its name. */
  const folderOf = (path: string, name: string) => path.slice(0, Math.max(0, path.length - name.length - 1));
</script>

<aside class="cleanup" aria-label="Cleanup suggestions" aria-busy={busy}>
  <div class="head">
    {@render tabs()}
    {#if rule}<button class="link" onclick={() => onfilter(null)}>Clear filter</button>{/if}
  </div>
  <div class="body">
    {#if failed}
      <p class="empty">{failed}</p>
    {:else if data}
      {#if data.ruleError}<p class="rule-error">{data.ruleError}</p>{/if}
      <div class="totals">
        {#if free > 0}
          <p class="free"><strong>{formatBytes(free)}</strong> can be freed</p>
          <p class="split">
            <span class="badge safe">Safe</span> {formatBytes(data.safe)}
            {#if data.caution > 0}<span class="badge caution">Caution</span> {formatBytes(data.caution)}{/if}
          </p>
        {:else}
          <p class="free">Nothing to free here that ShiftTree knows of.</p>
        {/if}
        {#if data.tools > 0}
          <p class="tools">{formatBytes(data.tools)} more via Windows' and programs' own tools</p>
        {/if}
      </div>
      {#each data.groups as g (g.rule)}
        <div class="trow group" class:on={rule === g.rule} class:dim={g.risk === "dont-touch"}>
          {#if canTick(g) && g.risk === "safe"}
            <input
              type="checkbox"
              class="tick"
              aria-label={`Delete the safe items of ${g.name}`}
              checked={picks.rules.includes(g.rule)}
              onchange={() => (picks = toggleRule(picks, g))}
            />
          {:else}
            <span class="tick-space" title={g.command ? "Freed by its own tool, not by ShiftTree" : g.risk === "caution" ? "Open it and tick items one by one" : "Shown only to explain the space"}></span>
          {/if}
          <button
            class="chevron"
            class:open={open.has(g.rule)}
            aria-label={open.has(g.rule) ? "Hide details" : "Show details"}
            onclick={() => toggle(g.rule)}
          >
            <svg viewBox="0 0 16 16"><path d="M6 4l4 4-4 4" /></svg>
          </button>
          <button
            class="pick"
            aria-pressed={rule === g.rule}
            title={rule === g.rule ? "Clear the filter" : `Show only these in the treemap and list`}
            onclick={() => onfilter(rule === g.rule ? null : g)}
          >
            <span class="name">{g.name}</span>
            <span class="size">{formatBytes(g.size)}</span>
            <span class="badge {g.risk}">{g.risk !== "dont-touch" && g.command ? "Use a tool" : RISK[g.risk]}</span>
            <span class="count">{formatCount(g.count)} {g.count === 1 ? "item" : "items"}</span>
          </button>
        </div>
        {#if open.has(g.rule)}
          <div class="detail">
            <p class="why">{g.why}</p>
            {#if g.command}
              <div class="command">
                <code>{g.command}</code>
                <button class="secondary small" onclick={() => copy(g.command!)}>{copied === g.command ? "Copied" : "Copy"}</button>
              </div>
            {/if}
            <ul class="items">
              {#each g.items as item (item.row.id)}
                <li class="irow">
                  {#if canTick(g) && item.risk !== "dont-touch"}
                    <input
                      type="checkbox"
                      class="tick"
                      aria-label={`Delete ${item.row.name}`}
                      checked={isTicked(picks, g, { id: item.row.id, risk: item.risk })}
                      onchange={() => (picks = toggleItem(picks, g, { id: item.row.id, risk: item.risk }))}
                    />
                  {/if}
                  <button class="item" title={item.path} onclick={() => onselect(item.row.id)}>
                    <span class="iname">{item.row.name}</span>
                    <span class="isize">{formatBytes(item.row.onDisk)}</span>
                    <span class="iwhere">{folderOf(item.path, item.row.name)}{item.modified ? ` · changed ${formatAgo(item.modified)}` : ""}</span>
                    {#if item.risk !== g.risk}
                      <span class="iwarn"><span class="badge {item.risk}">{RISK[item.risk]}</span> {item.warnings.join("; ")}</span>
                    {/if}
                  </button>
                </li>
              {/each}
            </ul>
            {#if g.more > 0}<p class="more">and {formatCount(g.more)} more{g.items.length === 0 ? " (each under 1 MB)" : ""}</p>{/if}
          </div>
        {/if}
      {/each}
    {/if}
  </div>
  {#if ticked.count > 0}
    <div class="foot">
      <span>
        {formatCount(ticked.count)} {ticked.count === 1 ? "item" : "items"} · <strong>{formatBytes(ticked.size)}</strong>
        {#if ticked.drive}
          <span class="after" title="Free space now, and once the Recycle Bin is emptied">
            {ticked.drive.root.replace(/\\$/, "")} {formatBytes(ticked.drive.free)} → {formatBytes(ticked.drive.free + ticked.size)} free
          </span>
        {/if}
      </span>
      <span class="foot-actions">
        <button class="link" onclick={() => (picks = emptyPicks())}>Clear</button>
        <button class="primary" onclick={() => onreview($state.snapshot(picks))}>Review…</button>
      </span>
    </div>
  {/if}
</aside>

<style>
  .cleanup {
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

  .rule-error {
    margin: var(--space-1);
    padding: var(--space-2);
    border-radius: var(--radius-sm);
    background: var(--warn-bg);
    color: var(--warn-text);
    font-size: var(--text-sm);
  }

  .totals {
    padding: var(--space-2) var(--space-2) var(--space-3);
    border-bottom: 1px solid var(--border);
    margin-bottom: var(--space-1);
  }

  .totals p {
    margin: 0;
  }

  .free {
    font-size: var(--text-md);
  }

  .free strong {
    font-family: var(--font-display);
    font-size: var(--text-lg);
  }

  .split,
  .tools {
    margin-top: var(--space-1) !important;
    color: var(--text-2);
    font-size: var(--text-sm);
    font-variant-numeric: tabular-nums;
  }

  .badge {
    display: inline-block;
    padding: 0 6px;
    border-radius: 999px;
    font-size: var(--text-xs);
    font-weight: 600;
    line-height: 18px;
    white-space: nowrap;
  }

  .badge.safe {
    background: var(--safe-bg);
    color: var(--safe-text);
  }

  .badge.caution {
    background: var(--warn-bg);
    color: var(--warn-text);
  }

  .badge.dont-touch {
    background: var(--bar-track);
    color: var(--text-2);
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
    opacity: 0.6;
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
    color: inherit;
    font: inherit;
    text-align: left;
  }

  .pick:hover {
    background: var(--surface-hover);
  }

  .pick .name {
    grid-area: name;
    overflow: hidden;
    font-weight: 500;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pick .size {
    grid-area: size;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .pick .badge {
    grid-area: badge;
    justify-self: start;
  }

  .pick .count {
    grid-area: count;
    color: var(--text-2);
    font-size: var(--text-xs);
    text-align: right;
  }

  .detail {
    margin: 0 0 var(--space-2) 26px;
    font-size: var(--text-sm);
  }

  .why {
    margin: 2px var(--space-2) var(--space-2) var(--space-1);
    color: var(--text-2);
  }

  .command {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    margin: 0 var(--space-2) var(--space-2) var(--space-1);
  }

  .command code {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    padding: 2px 6px;
    border-radius: var(--radius-sm);
    background: var(--surface-2);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .small {
    padding: 2px 8px;
    font-size: var(--text-xs);
  }

  .items {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .item {
    display: grid;
    width: 100%;
    grid-template-columns: 1fr auto;
    grid-template-areas:
      "iname isize"
      "iwhere iwhere"
      "iwarn iwarn";
    column-gap: var(--space-2);
    padding: 3px var(--space-2) 3px var(--space-1);
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: inherit;
    font: inherit;
    text-align: left;
  }

  .item:hover {
    background: var(--surface-hover);
  }

  .iname {
    grid-area: iname;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .isize {
    grid-area: isize;
    font-variant-numeric: tabular-nums;
  }

  .iwhere {
    grid-area: iwhere;
    overflow: hidden;
    color: var(--text-3);
    font-size: var(--text-xs);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .iwarn {
    grid-area: iwarn;
    margin-top: 2px;
    color: var(--text-2);
    font-size: var(--text-xs);
  }

  .tick {
    flex: none;
    align-self: center;
    margin: 0 2px 0 4px;
    accent-color: var(--accent);
  }

  .tick-space {
    flex: none;
    width: 19px;
  }

  .irow {
    display: flex;
    align-items: flex-start;
  }

  .irow .tick {
    align-self: flex-start;
    margin-top: 6px;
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

  .after {
    display: block;
    color: var(--text-2);
    font-size: var(--text-xs);
  }

  .foot-actions {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .more {
    margin: var(--space-1) var(--space-2);
    color: var(--text-3);
  }
</style>
