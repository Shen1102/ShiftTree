<script lang="ts">
  // The tooltip of the treemap and the sunburst.
  import type { Tip } from "./tips";
  let { x, y, title, lines, warn }: { x: number; y: number } & Tip = $props();
</script>

<div class="tip" style:left={`${x}px`} style:top={`${y}px`}>
  <strong>{title}</strong>
  {#each lines as line (line)}<span>{line}</span>{/each}
  {#if warn}<span class="warn">{warn}</span>{/if}
</div>

<style>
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
</style>
