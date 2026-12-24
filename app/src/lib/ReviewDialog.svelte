<script lang="ts">
  // The Review screen: exactly what will be moved to the Recycle Bin, then progress,
  // then what happened (docs/adr/0009). Nothing is ever deleted for good.
  import { onMount } from "svelte";
  import * as api from "./api";
  import { formatBytes, formatCount, type Deleted, type Review, type Risk } from "./api";

  interface Props {
    /** What would be moved: at most `limit` items listed. */
    load: (limit: number) => Promise<Review>;
    /** Moves exactly those items. */
    remove: () => Promise<Deleted>;
    ondeleted: (d: Deleted) => void;
    onclose: () => void;
  }

  let { load, remove, ondeleted, onclose }: Props = $props();

  /** Items listed on the Review screen; the rest are counted. */
  const LIMIT = 1000;
  const RISK: Record<Risk, string> = { safe: "Safe", caution: "Caution", "dont-touch": "Don't touch" };

  let dialog: HTMLDialogElement | undefined = $state();
  let phase = $state<"loading" | "review" | "deleting" | "done">("loading");
  let review = $state<Review | null>(null);
  let result = $state<Deleted | null>(null);
  let failed = $state("");
  let understood = $state(false);
  let progress = $state({ done: 0, total: 0 });
  let stopping = $state(false);

  const cautionCount = $derived(review ? review.items.filter((i) => i.risk === "caution").length : 0);
  const copies = $derived(!!review?.items.some((i) => i.stays));
  const canGo = $derived(!!review && review.count > 0 && (review.caution === 0 || understood));
  const notMoved = $derived(result ? result.items.filter((i) => i.outcome !== "moved") : []);

  onMount(() => {
    dialog?.showModal();
    load(LIMIT)
      .then((r) => {
        review = r;
        phase = "review";
      })
      .catch((e) => (failed = String(e)));
    const off = api.onDeleteProgress((p) => (progress = p));
    return () => void off.then((f) => f());
  });

  async function go() {
    if (!review) return;
    phase = "deleting";
    progress = { done: 0, total: review.count };
    try {
      result = await remove();
      phase = "done";
      ondeleted(result);
    } catch (e) {
      failed = String(e);
      phase = "review";
    }
  }

  function stop() {
    stopping = true;
    void api.cancelDelete();
  }

  /** Esc closes, except while items are being moved. */
  function cancel(e: Event) {
    e.preventDefault();
    if (phase !== "deleting") onclose();
  }

  const folderOf = (path: string, name: string) => path.slice(0, Math.max(0, path.length - name.length - 1));
  const drive = (root: string) => root.replace(/\\$/, "");
</script>

<dialog bind:this={dialog} class="review" aria-labelledby="review-title" oncancel={cancel}>
  {#if phase === "loading"}
    <h2 id="review-title">Review</h2>
    <p class="lead">{failed || "Working out what is ticked…"}</p>
    <div class="actions"><button class="secondary" onclick={onclose}>Close</button></div>
  {:else if phase === "review" && review}
    <h2 id="review-title">
      Move {formatCount(review.count)} {review.count === 1 ? "item" : "items"} to the Recycle Bin?
    </h2>
    <p class="lead">
      <strong>{formatBytes(review.safe + review.caution)}</strong> will go to the Recycle Bin, where you can still
      restore anything. The space comes back once you empty it.
      {#if copies}
        One copy of each file stays. Every byte is compared with it just before a copy goes, and the copy is skipped if
        anything differs.
      {:else}
        Each item is checked again just before it goes and skipped if it changed since the scan.
      {/if}
    </p>
    <p class="split">
      <span class="badge safe">Safe</span> {formatBytes(review.safe)}
      {#if review.caution > 0}<span class="badge caution">Caution</span> {formatBytes(review.caution)}{/if}
      {#each review.drives as d (d.root)}<span class="drive">{drive(d.root)} has {formatBytes(d.free)} free now</span>{/each}
    </p>
    {#if review.caution > 0}
      <label class="understood">
        <input type="checkbox" bind:checked={understood} />
        <span>
          {cautionCount === 1 ? "One item needs" : `${formatCount(cautionCount)} items need`} care (marked Caution below).
          I've read why and still want {cautionCount === 1 ? "it" : "them"} moved.
        </span>
      </label>
    {/if}
    <ul class="list">
      {#each review.items as item (item.row.id)}
        <li class:caution={item.risk === "caution"}>
          <span class="iname" title={item.path}>{item.row.name}</span>
          <span class="isize">{formatBytes(item.row.onDisk)}</span>
          <span class="iwhere">{folderOf(item.path, item.row.name)}</span>
          {#if item.stays}<span class="istays" title={item.stays}>Stays: {item.stays}</span>{/if}
          {#if item.risk !== "safe"}
            <span class="iwarn"><span class="badge {item.risk}">{RISK[item.risk]}</span> {item.warnings.join("; ")}</span>
          {/if}
        </li>
      {/each}
    </ul>
    {#if review.count > review.items.length}
      <p class="more">and {formatCount(review.count - review.items.length)} smaller items</p>
    {/if}
    {#if failed}<p class="failed">{failed}</p>{/if}
    <div class="actions">
      <button class="secondary" onclick={onclose}>Cancel</button>
      <button class="primary" disabled={!canGo} onclick={go}>Move to Recycle Bin</button>
    </div>
  {:else if phase === "deleting"}
    <h2 id="review-title">Moving to the Recycle Bin…</h2>
    <p class="lead">{formatCount(progress.done)} of {formatCount(progress.total)} items</p>
    <div class="bar" role="progressbar" aria-valuemin={0} aria-valuemax={progress.total} aria-valuenow={progress.done}>
      <span style:width={`${progress.total ? (100 * progress.done) / progress.total : 0}%`}></span>
    </div>
    <div class="actions">
      <button class="secondary" disabled={stopping} onclick={stop}>{stopping ? "Stopping after this item…" : "Stop"}</button>
    </div>
  {:else if phase === "done" && result}
    <h2 id="review-title">
      {#if result.movedCount > 0}
        Moved {formatCount(result.movedCount)} {result.movedCount === 1 ? "item" : "items"} ({formatBytes(result.moved)}) to the
        Recycle Bin
      {:else}
        Nothing was moved
      {/if}
    </h2>
    {#if result.cancelled}<p class="lead">Stopped before the rest; they're still where they were.</p>{/if}
    {#each result.drives as d (d.root)}
      <p class="lead">
        {drive(d.root)} had {formatBytes(d.freeBefore)} free and has {formatBytes(d.freeAfter)} now. Its Recycle Bin holds
        <strong>{formatBytes(d.binBytes)}</strong> ({formatCount(d.binItems)} {d.binItems === 1 ? "item" : "items"}):
        empty it to get that space back.
      </p>
    {/each}
    {#if notMoved.length > 0}
      <h3>Not moved ({formatCount(notMoved.length)})</h3>
      <ul class="list">
        {#each notMoved as item (item.path)}
          <li class:caution={item.outcome === "failed"}>
            <span class="iname" title={item.path}>{item.name}</span>
            <span class="isize">{formatBytes(item.size)}</span>
            <span class="iwhere">{folderOf(item.path, item.name)}</span>
            <span class="iwarn">{item.outcome === "failed" ? "Failed" : "Skipped"}: {item.reason}</span>
          </li>
        {/each}
      </ul>
    {/if}
    <div class="actions"><button class="primary" onclick={onclose}>Done</button></div>
  {/if}
</dialog>

<style>
  .review {
    width: min(720px, calc(100vw - 48px));
    max-height: calc(100vh - 64px);
    padding: var(--space-5);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--surface);
    color: var(--text);
    box-shadow: 0 8px 32px rgb(0 0 0 / 0.24);
  }

  .review[open] {
    display: flex;
    flex-direction: column;
  }

  .review::backdrop {
    background: rgb(0 0 0 / 0.32);
  }

  h2 {
    margin: 0 0 var(--space-2);
    font-family: var(--font-display);
    font-size: var(--text-xl);
    font-weight: 600;
  }

  h3 {
    margin: var(--space-3) 0 var(--space-1);
    font-size: var(--text-md);
  }

  .lead {
    margin: 0 0 var(--space-2);
    color: var(--text-2);
  }

  .split {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
    margin: 0 0 var(--space-3);
    font-variant-numeric: tabular-nums;
  }

  .drive {
    margin-left: auto;
    color: var(--text-2);
  }

  .understood {
    display: flex;
    gap: var(--space-2);
    margin-bottom: var(--space-3);
    padding: var(--space-2) var(--space-3);
    border-radius: var(--radius-md);
    background: var(--warn-bg);
    color: var(--warn-text);
  }

  .understood input {
    accent-color: var(--accent);
  }

  .list {
    flex: 1 1 auto;
    min-height: 80px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    list-style: none;
  }

  .list li {
    display: grid;
    grid-template-columns: 1fr auto;
    grid-template-areas:
      "iname isize"
      "iwhere iwhere"
      "istays istays"
      "iwarn iwarn";
    column-gap: var(--space-2);
    padding: var(--space-1) var(--space-3);
    border-bottom: 1px solid var(--border);
  }

  .list li:last-child {
    border-bottom: 0;
  }

  .list li.caution {
    box-shadow: inset 3px 0 0 var(--warn-icon);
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

  .istays {
    grid-area: istays;
    overflow: hidden;
    color: var(--text-2);
    font-size: var(--text-xs);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .iwarn {
    grid-area: iwarn;
    color: var(--text-2);
    font-size: var(--text-xs);
  }

  .badge {
    display: inline-block;
    padding: 0 6px;
    border-radius: 999px;
    font-size: var(--text-xs);
    font-weight: 600;
    line-height: 18px;
  }

  .badge.safe {
    background: var(--safe-bg);
    color: var(--safe-text);
  }

  .badge.caution {
    background: var(--warn-bg);
    color: var(--warn-text);
  }

  .more {
    margin: var(--space-1) 0 0;
    color: var(--text-3);
    font-size: var(--text-sm);
  }

  .failed {
    margin: var(--space-2) 0 0;
    color: var(--danger);
  }

  .bar {
    height: 6px;
    margin: var(--space-2) 0;
    border-radius: 3px;
    background: var(--bar-track);
    overflow: hidden;
  }

  .bar span {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 0.15s;
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-2);
    margin-top: var(--space-4);
  }
</style>
