<script lang="ts">
  // The ⋯ menu on the treemap and the sunburst: which of the two to show, and its look.
  import { COLOURS, look, SHADINGS, VIEWS, type Colours, type Shading, type View } from "./look.svelte";

  let menuOpen = $state(false);
  function closeMenu(e: MouseEvent) {
    if (!(e.target as HTMLElement).closest(".look")) menuOpen = false;
  }
</script>

<svelte:window onclick={closeMenu} onkeydown={(e) => e.key === "Escape" && (menuOpen = false)} />

<div class="look" role="presentation" onclick={(e) => e.stopPropagation()} ondblclick={(e) => e.stopPropagation()} onmousemove={(e) => e.stopPropagation()}>
  <button class="lookbtn" aria-label="Map look" aria-expanded={menuOpen} title="View, shading and colours" onclick={() => (menuOpen = !menuOpen)}>
    <svg viewBox="0 0 16 16"><path d="M3.5 8h.01M8 8h.01M12.5 8h.01" stroke-width="2.4" /></svg>
  </button>
  {#if menuOpen}
    <div class="lookmenu" role="dialog" aria-label="Map look">
      <fieldset>
        <legend>View</legend>
        {#each Object.entries(VIEWS) as [key, label] (key)}
          <label><input type="radio" name="view" value={key} checked={look.view === key} onchange={() => (look.view = key as View)} />{label}</label>
        {/each}
      </fieldset>
      {#if look.view === "treemap"}
        <fieldset>
          <legend>Shading</legend>
          {#each Object.entries(SHADINGS) as [key, s] (key)}
            <label><input type="radio" name="shading" value={key} checked={look.shading === key} onchange={() => (look.shading = key as Shading)} />{s.label}</label>
          {/each}
        </fieldset>
      {/if}
      <fieldset>
        <legend>Colours</legend>
        {#each Object.entries(COLOURS) as [key, c] (key)}
          <label><input type="radio" name="colours" value={key} checked={look.colours === key} onchange={() => (look.colours = key as Colours)} />{c.label}</label>
        {/each}
      </fieldset>
      <label class="toggle"><input type="checkbox" bind:checked={look.animate} />Animate zooming</label>
      <label class="toggle" title="Stripes over what the Cleanup tab could free"><input type="checkbox" bind:checked={look.hatch} />Hatch reclaimable space</label>
    </div>
  {/if}
</div>

<style>
  .look {
    position: absolute;
    top: 6px;
    right: 6px;
    z-index: 3;
  }

  .lookbtn {
    display: grid;
    place-items: center;
    width: 28px;
    height: 24px;
    padding: 0;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: var(--radius-sm);
    background: rgba(32, 32, 32, 0.8);
    color: #e6e6e6;
  }

  .lookbtn:hover,
  .lookbtn[aria-expanded="true"] {
    background: rgba(48, 48, 48, 0.95);
  }

  .lookmenu {
    position: absolute;
    top: 30px;
    right: 0;
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    min-width: 180px;
    padding: var(--space-2) var(--space-3);
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: var(--radius-md);
    background: rgba(32, 32, 32, 0.97);
    color: #fff;
    font-size: var(--text-sm);
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.4);
  }

  fieldset {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin: 0;
    padding: 0;
    border: 0;
  }

  legend {
    margin-bottom: 2px;
    color: #c8c8c8;
    font-weight: 600;
  }

  .toggle {
    padding-top: var(--space-1);
    border-top: 1px solid rgba(255, 255, 255, 0.1);
  }

  label {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding: 2px 0;
  }
</style>
