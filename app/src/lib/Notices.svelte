<script module lang="ts">
  export interface Notice {
    key: string;
    text: string;
    /** Something is missing or went wrong, rather than just worth knowing. */
    warn?: boolean;
    action?: { label: string; title?: string; run: () => void };
  }
</script>

<script lang="ts">
  // What there is to say about the results: the first message, the rest on request.
  import type { Snippet } from "svelte";

  interface Props {
    /** Most important first. */
    notices: Notice[];
    /** Shown under the notice with this key. */
    detail?: { key: string; body: Snippet } | null;
  }
  let { notices, detail = null }: Props = $props();

  let all = $state(false);
  const shown = $derived(all ? notices : notices.slice(0, 1));
</script>

<ul class="notices" role="status">
  {#each shown as n, i (n.key)}
    <li>
      <svg class:warn={n.warn} viewBox="0 0 16 16" aria-hidden="true">
        {#if n.warn}<path d="M8 2.5 14 13H2zM8 6.5v3M8 11.3h.01" />{:else}<path d="M8 14A6 6 0 1 0 8 2a6 6 0 0 0 0 12zM8 7.5V11M8 5.2h.01" />{/if}
      </svg>
      <span class="text">{n.text}</span>
      {#if n.action}<button class="act" title={n.action.title} onclick={n.action.run}>{n.action.label}</button>{/if}
      {#if i === 0 && notices.length > 1}
        <button class="act rest" aria-expanded={all} onclick={() => (all = !all)}>{all ? "Show less" : `${notices.length - 1} more`}</button>
      {/if}
      {#if detail?.key === n.key}<div class="detail">{@render detail.body()}</div>{/if}
    </li>
  {/each}
</ul>

<style>
  .notices {
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--text-sm);
  }

  li {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px var(--space-2);
    padding: 6px var(--space-3);
  }

  svg {
    flex: none;
    color: var(--text-3);
  }

  svg.warn {
    color: var(--warn-icon);
  }

  .text {
    flex: 0 1 auto;
    min-width: 0;
    max-width: calc(100% - 160px);
    overflow-wrap: anywhere;
  }

  .act {
    padding: 0;
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--accent);
    white-space: nowrap;
  }

  .act:hover {
    text-decoration: underline;
  }

  .rest {
    margin-left: auto;
  }

  .detail {
    flex-basis: 100%;
    max-height: 120px;
    padding-left: var(--space-5);
    overflow: auto;
  }
</style>
