<script lang="ts">
  // The list while a file type is picked in the Types panel: the largest matching
  // files under the current folder, flat, each with the folder it is in.
  import { formatBytes, sizeOf, type Described, type Row, type SizeMode } from "./api";

  interface Props {
    files: Described[];
    /** The current folder's path, cut from the front of each file's folder. */
    base: string;
    folderSize: number;
    mode: SizeMode;
    selected: number | null;
    select: (row: Row) => void;
    reveal: (row: Row) => void;
  }

  let { files, base, folderSize, mode, selected, select, reveal }: Props = $props();

  const pct = (n: number) => Math.min(100, folderSize > 0 ? (n / folderSize) * 100 : 0);
  /** The folder holding a file, shown from the current folder down. */
  function where(path: string, name: string): string {
    const dir = path.slice(0, Math.max(0, path.length - name.length - 1));
    const rel = dir.startsWith(base) ? dir.slice(base.length).replace(/^\\/, "") : dir;
    return rel || "(here)";
  }
</script>

{#each files as f (f.row.id)}
  {@const size = sizeOf(f.row, mode)}
  <div
    class="row flat"
    class:selected={selected === f.row.id}
    data-id={f.row.id}
    role="treeitem"
    aria-selected={selected === f.row.id}
    tabindex="0"
    style:--depth={0}
    onclick={() => select(f.row)}
    onkeydown={(e) => e.key === "Enter" && select(f.row)}
  >
    <div class="name">
      <span class="chevron-gap"></span>
      <span class="icon" aria-hidden="true">
        <svg viewBox="0 0 16 16"><path d="M4 1.5h5l3.5 3.5v9a.5.5 0 0 1-.5.5H4a.5.5 0 0 1-.5-.5V2a.5.5 0 0 1 .5-.5zM9 1.5V5h3.5" /></svg>
      </span>
      <span class="label" title={f.path}>{f.row.name}</span>
      <span class="where" title={f.path}>{where(f.path, f.row.name)}</span>
    </div>
    <div class="size">{formatBytes(size)}</div>
    <div class="bar" aria-label={`${pct(size).toFixed(1)}% of the folder`}>
      <span class="fill" style:width={`${pct(size)}%`}></span>
      <span class="pct">{pct(size) >= 0.1 ? `${pct(size).toFixed(1)}%` : ""}</span>
    </div>
    <div class="files"></div>
    <div class="actions">
      <button class="ghost" title="Show in Explorer" aria-label="Show in Explorer" onclick={() => reveal(f.row)}>
        <svg viewBox="0 0 16 16"><path d="M9 2.5h4.5V7M13.5 2.5 7.5 8.5M12 9.5v3a1 1 0 0 1-1 1H3.5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h3" /></svg>
      </button>
    </div>
  </div>
{/each}

<style>
  .where {
    flex: 1 1 auto;
    min-width: 0;
    margin-left: var(--space-2);
    overflow: hidden;
    color: var(--text-3);
    font-size: var(--text-sm);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
