<script lang="ts">
  // The ⋯ menu of the results: what is needed now and then, out of the way.
  import type { Snippet } from "svelte";

  interface Props {
    /** Gets a function that closes the menu, for items that are done after one click. */
    children: Snippet<[() => void]>;
  }
  let { children }: Props = $props();

  let open = $state(false);
  let root: HTMLDivElement | undefined = $state();
  let button: HTMLButtonElement | undefined = $state();
  const close = () => (open = false);

  function onkeydown(e: KeyboardEvent) {
    if (e.key !== "Escape" || !open) return;
    // Only the menu: Escape also clears a filter.
    e.stopPropagation();
    close();
    button?.focus();
  }
</script>

<svelte:window onpointerdown={(e) => open && !root?.contains(e.target as Node) && close()} />

<div class="more" bind:this={root} role="presentation" {onkeydown} onfocusout={(e) => e.relatedTarget && !root?.contains(e.relatedTarget as Node) && close()}>
  <button bind:this={button} class="tool" class:open aria-label="More options" title="More options" aria-expanded={open} onclick={() => (open = !open)}>
    <svg viewBox="0 0 16 16"><path d="M3.5 8h.01M8 8h.01M12.5 8h.01" stroke-width="2.2" /></svg>
  </button>
  {#if open}
    <div class="menu" role="group" aria-label="More options">{@render children(close)}</div>
  {/if}
</div>

<style>
  .more {
    position: relative;
  }

  .menu {
    position: absolute;
    top: calc(100% + var(--space-1));
    right: 0;
    z-index: 10;
    width: 264px;
    padding: var(--space-1);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-lg);
    background: var(--surface);
    box-shadow: 0 8px 24px rgb(0 0 0 / 0.24);
  }
</style>
