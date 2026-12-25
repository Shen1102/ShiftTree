<script lang="ts">
  // Start screen: the last saved scan of each place (opens at once, no rescan), and
  // where scans are kept, with a warning when they can't be saved for lack of space.
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import * as api from "./api";
  import { formatAgo, formatBytes, type DataFolder, type SavedScan } from "./api";

  interface Props {
    onopen: (s: SavedScan) => void;
  }
  let { onopen }: Props = $props();

  let scans = $state<SavedScan[]>([]);
  let folder = $state<DataFolder | null>(null);
  let failed = $state("");

  async function load() {
    try {
      [scans, folder] = await Promise.all([api.recentScans(), api.dataFolder()]);
      failed = "";
    } catch (e) {
      failed = String(e);
    }
  }
  onMount(load);

  const tooFull = $derived(folder?.free != null && folder.free < folder.keepFree);
  const driveOf = (p: string) => p.slice(0, 2);

  async function choose() {
    const picked = await open({ directory: true, title: "Choose where ShiftTree keeps saved scans" });
    if (typeof picked !== "string") return;
    try {
      folder = await api.setDataFolder(picked);
      scans = await api.recentScans();
    } catch (e) {
      failed = String(e);
    }
  }
  async function reset() {
    folder = await api.setDataFolder(null);
    scans = await api.recentScans();
  }
</script>

{#if scans.length > 0}
  <section class="recent" aria-label="Saved scans">
    <h2>Saved scans</h2>
    <ul>
      {#each scans as s (s.path)}
        <li>
          <button class="saved" onclick={() => onopen(s)} title="Open at once, then look for what changed since">
            <span class="path">{s.path}</span>
            <span class="when">{formatAgo(s.takenAt)}</span>
          </button>
        </li>
      {/each}
    </ul>
  </section>
{/if}
{#if folder}
  <p class="where">
    {#if tooFull}
      <span class="warn">
        Scans aren't being saved: {driveOf(folder.path)} has {formatBytes(folder.free ?? 0)} free, and ShiftTree leaves at
        least {formatBytes(folder.keepFree)}. Keep them on another drive:
      </span>
    {:else}
      Scans are saved in <span class="mono" title={folder.path}>{folder.path}</span>
    {/if}
    <button class="link" onclick={choose}>Change…</button>
    {#if !folder.isDefault}<button class="link" onclick={reset}>Use the default</button>{/if}
  </p>
{/if}
{#if failed}<p class="where warn">{failed}</p>{/if}

<style>
  .recent {
    width: 100%;
  }

  h2 {
    margin: 0 0 var(--space-2);
    color: var(--text-2);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  ul {
    margin: 0;
    padding: var(--space-1);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--surface);
    box-shadow: var(--shadow);
    list-style: none;
  }

  .saved {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    width: 100%;
    height: 34px;
    padding: 0 var(--space-3);
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    text-align: left;
  }

  .saved:hover {
    background: var(--surface-hover);
  }

  .path {
    overflow: hidden;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .when {
    flex: none;
    color: var(--text-2);
    font-size: var(--text-sm);
  }

  .where {
    max-width: 720px;
    margin: 0;
    color: var(--text-2);
    font-size: var(--text-sm);
  }

  .mono {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  .warn {
    color: var(--warn-text);
  }

  .link {
    margin-left: var(--space-2);
    padding: 0;
    border: 0;
    background: none;
    color: var(--accent);
    font-size: var(--text-sm);
  }
</style>
