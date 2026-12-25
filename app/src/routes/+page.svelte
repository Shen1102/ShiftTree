<script lang="ts">
  import { onMount } from "svelte";
  import { SvelteMap, SvelteSet } from "svelte/reactivity";
  import { open, save } from "@tauri-apps/plugin-dialog";
  import TreeRows from "$lib/TreeRows.svelte";
  import Treemap from "$lib/Treemap.svelte";
  import Sunburst from "$lib/Sunburst.svelte";
  import { look, VIEWS } from "$lib/look.svelte";
  import AgePanel from "$lib/AgePanel.svelte";
  import TypesPanel from "$lib/TypesPanel.svelte";
  import FilteredRows from "$lib/FilteredRows.svelte";
  import CleanupPanel from "$lib/CleanupPanel.svelte";
  import ReviewDialog from "$lib/ReviewDialog.svelte";
  import SavedScans from "$lib/SavedScans.svelte";
  import ChangesNotice from "$lib/ChangesNotice.svelte";
  import MoreMenu from "$lib/MoreMenu.svelte";
  import Notices, { type Notice } from "$lib/Notices.svelte";
  import DuplicatesPanel from "$lib/DuplicatesPanel.svelte";
  import type { Picks } from "$lib/picks";
  import { pace, START } from "$lib/live";
  import { GROUPS } from "$lib/treemap";
  import { tick } from "svelte";
  import * as api from "$lib/api";
  import { formatBytes, formatCount, formatDuration, sizeOf, type Drive, type Listing, type PreviewRow, type Row, type ScanSummary, type SizeMode, type Described, type FileFilter, AGES, type CleanupGroup, type Deleted, type Review, type Changes, type SavedScan, formatAgo } from "$lib/api";

  type Phase = "start" | "scanning" | "results";

  let phase = $state<Phase>("start");
  let drives = $state<Drive[]>([]);
  let scanning = $state("");
  let progress = $state({ entries: 0, elapsedMs: 0, total: 0 });
  let preview = $state<PreviewRow[]>([]);
  const previewMax = $derived(Math.max(1, ...preview.map((r) => sizeOf(r, mode))));
  const rowLabel = (r: PreviewRow) =>
    r.kind === "loose" ? `Files in ${scanning.replace(/\\$/, "")}` : r.kind === "other" ? "Other folders" : r.name;
  let summary = $state<ScanSummary | null>(null);
  let error = $state("");
  let mode = $state<SizeMode>("onDisk");
  let current = $state<Listing | null>(null);
  let showSkipped = $state(false);
  let selected = $state<number | null>(null);
  // The treemap pane: shown or not, and its share of the height (remembered).
  let showMap = $state(localStorage.getItem("treemap.show") !== "0");
  let mapShare = $state(Math.min(0.8, Math.max(0.15, Number(localStorage.getItem("treemap.share")) || 0.45)));
  let split: HTMLDivElement | undefined = $state();
  $effect(() => localStorage.setItem("treemap.show", showMap ? "1" : "0"));
  $effect(() => localStorage.setItem("treemap.share", String(mapShare)));

  // The Types panel: shown or not, and its width (remembered).
  let showTypes = $state(localStorage.getItem("types.show") !== "0");
  let typesWidth = $state(Math.min(520, Math.max(300, Number(localStorage.getItem("types.width")) || 300)));
  let top: HTMLDivElement | undefined = $state();
  $effect(() => localStorage.setItem("types.show", showTypes ? "1" : "0"));
  $effect(() => localStorage.setItem("types.width", String(typesWidth)));

  // The side panel's tab (remembered).
  const SIDE_TABS = { types: "Types", age: "Age", cleanup: "Cleanup", dupes: "Duplicates" };
  type SideTab = keyof typeof SIDE_TABS;
  const savedTab = localStorage.getItem("side.tab");
  let sideTab = $state<SideTab>(savedTab && Object.hasOwn(SIDE_TABS, savedTab) ? (savedTab as SideTab) : "types");
  $effect(() => localStorage.setItem("side.tab", sideTab));

  // A Cleanup Rule picked in the Cleanup tab shows only its items, in the whole scan.
  let ruleFilter = $state<CleanupGroup | null>(null);
  function pickRule(g: CleanupGroup | null) {
    ruleFilter = g;
    if (g) filter = null;
  }

  // A file type or an age picked in the side panel filters the treemap and the list.
  let filter = $state<FileFilter | null>(null);
  $effect(() => {
    if (filter) ruleFilter = null;
  });
  let filtered = $state<Described[] | null>(null);
  let filterRequest = 0;

  /** What changed since the last saved scan of the same place (after a rescan). */
  let changes = $state<Changes | null>(null);
  /** The treemap is moving from how the last scan had it to now. */
  let replay = $state<{ since: number; version: number } | null>(null);
  let replayNote = $state("");
  function playChanges() {
    if (!changes || !summary) return;
    replayNote = "";
    replay = { since: changes.since, version: summary.version };
  }
  /** Why the scan just made wasn't saved, if it wasn't. */
  let saveNote = $state("");
  /** What was last exported, until the next scan or a click. */
  let exportNote = $state("");
  let exporting = $state(false);

  /** What the Review screen is showing, if it is open. */
  let reviewing = $state<{ load: (limit: number) => Promise<Review>; remove: () => Promise<Deleted> } | null>(null);
  function openReview(picks: Picks) {
    if (!current || !summary) return;
    const { version } = summary;
    const keep = [current.folder.id, selected ?? current.folder.id];
    reviewing = { load: (limit) => api.review(version, picks, limit), remove: () => api.deletePicked(version, picks, keep) };
  }
  function openCopiesReview(ids: number[]) {
    if (!current || !summary) return;
    const { version } = summary;
    const keep = [current.folder.id, selected ?? current.folder.id];
    reviewing = {
      load: (limit) => api.reviewCopies(version, ids, limit),
      remove: () => api.deleteCopies(version, ids, keep),
    };
  }

  // Live updates: off unless asked for (remembered).
  let live = $state(localStorage.getItem("live") === "1");
  $effect(() => localStorage.setItem("live", live ? "1" : "0"));
  /** Why they stopped; a rescan or the button starts them again. */
  let liveNote = $state("");
  let liveAt = $state("");
  let ticks = $state(false);
  /** New ids are on their way: a click now would be about the old ones. */
  let swapping = $state(false);
  /** A saved scan was just opened, and what changed since is being read. */
  let catching = $state(false);
  const updating = $derived(live && !catching && phase === "results" && !!summary?.canUpdate && !liveNote);
  $effect(() => {
    if (!updating) return;
    let on = true;
    let p = START;
    const look = async () => {
      // Ticks and the Review screen are about the ids on screen.
      if (!ticks && !reviewing) {
        const started = performance.now();
        try {
          const found = await api.lookForChanges();
          p = pace(p, found, performance.now() - started);
          if (found.state === "ready") {
            if (on && !ticks && !reviewing) await showChanges();
            else await api.forgetChanges();
          } else if (found.state === "same") nothingNew();
          if (on && found.state !== "failed") liveAt = new Date().toLocaleTimeString();
        } catch (e) {
          p = pace(p, { state: "failed", reason: String(e) }, performance.now() - started);
        }
        if (on && p.stopped) liveNote = p.stopped;
      }
      if (on) timer = setTimeout(look, p.wait);
    };
    let timer = setTimeout(look, p.wait);
    return () => {
      on = false;
      clearTimeout(timer);
    };
  });

  /** A saved scan on screen turned out to be how things are now. */
  function nothingNew(ms = 0) {
    if (summary?.mode === "saved") summary = { ...summary, mode: "update", changedFolders: 0, savedAt: null, elapsedMs: ms };
  }

  /** Brings a saved scan up to date, if that takes no admin rights and no full scan. */
  async function catchUp() {
    const version = summary?.version;
    const started = performance.now();
    catching = true;
    try {
      const found = await api.lookForChanges();
      if (summary?.version !== version || phase !== "results") return;
      if (found.state === "same") nothingNew(Math.round(performance.now() - started));
      else if (found.state === "ready") {
        // Ticks and the Review screen are about the ids on screen.
        if (ticks || reviewing) await api.forgetChanges();
        else await showChanges();
      }
    } catch {
      // It stays the saved scan, and says so.
    } finally {
      catching = false;
    }
  }

  /** Swaps in the new results: same folder, selection and open folders, under their new ids. */
  async function showChanges() {
    if (!current || !summary) return;
    swapping = true;
    try {
      const opened = [...expanded.keys()];
      const chosen = selected;
      const s = await api.showChanges(summary.version, current.folder.id, chosen == null ? opened : [chosen, ...opened]);
      if (!s) return;
      const keep = [...s.keep];
      const nowSelected = chosen == null ? null : (keep.shift() ?? null);
      const by = mode;
      const [folder, rule, ...lists] = await Promise.all([
        api.children(s.folder, by),
        ruleFilter ? api.cleanup().then((c) => c.groups.find((g) => g.rule === ruleFilter?.rule) ?? null) : null,
        ...keep.filter((id) => id != null).map((id) => api.children(id, by)),
      ]);
      // How the results were made, and how long that took, stays as it was.
      const { mode: how, elapsedMs, note, changedFolders, savedAt } = summary;
      // (A saved scan is one no longer.)
      summary = how === "saved" ? s.summary : { ...s.summary, mode: how, elapsedMs, note, changedFolders, savedAt };
      if (changes) changes = { ...changes, after: s.summary.onDisk };
      current = folder;
      selected = nowSelected;
      ruleFilter = rule;
      expanded.clear();
      for (const l of lists) expanded.set(l.folder.id, l);
    } catch (e) {
      error = String(e);
    } finally {
      swapping = false;
    }
  }
  /** Items went to the Recycle Bin: the scan was updated without them, with new ids. */
  async function afterDelete(d: Deleted) {
    if (!summary) return;
    const [folder, sel] = d.keep;
    ruleFilter = null;
    expanded.clear();
    try {
      const root = await api.describe(summary.rootId);
      const free = d.drives.find((x) => summary?.path.toUpperCase().startsWith(x.root.toUpperCase()));
      summary = {
        ...summary,
        version: d.version,
        onDisk: root.row.onDisk,
        logical: root.row.logical,
        files: root.row.files,
        driveFree: summary.driveFree != null && free ? free.freeAfter : summary.driveFree,
      };
      current = await api.children(folder ?? summary.rootId, mode);
      selected = sel != null && sel !== folder ? sel : null;
    } catch (e) {
      error = String(e);
    }
  }
  $effect(() => {
    const [f, folder, by] = [filter, current?.folder.id, mode];
    void summary;
    if (!f || folder == null) {
      filtered = null;
      return;
    }
    const mine = ++filterRequest;
    api
      .filteredFiles(folder, by, { ...f })
      .then((files) => {
        if (mine === filterRequest) filtered = files;
      })
      .catch((e) => (error = String(e)));
  });
  const filterLabel = (f: FileFilter) =>
    "age" in f ? (f.age === AGES.length - 1 ? "files with no known date" : `files last changed ${f.age === 0 ? "in the past month" : AGES[f.age].toLowerCase()}`)
    : f.ext == null ? `${GROUPS[f.group].name.toLowerCase()} files` : f.ext === "" ? "files without an extension" : `.${f.ext} files`;

  function dragTypes(e: PointerEvent) {
    if (!top) return;
    const target = e.currentTarget as HTMLElement;
    target.setPointerCapture(e.pointerId);
    const box = top.getBoundingClientRect();
    const move = (m: PointerEvent) => {
      typesWidth = Math.min(520, Math.max(300, box.right - m.clientX));
    };
    const up = () => {
      target.removeEventListener("pointermove", move);
      target.removeEventListener("pointerup", up);
    };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", up);
  }

  function dragDivider(e: PointerEvent) {
    if (!split) return;
    const target = e.currentTarget as HTMLElement;
    target.setPointerCapture(e.pointerId);
    const box = split.getBoundingClientRect();
    const move = (m: PointerEvent) => {
      mapShare = Math.min(0.8, Math.max(0.15, (box.bottom - m.clientY) / box.height));
    };
    const up = () => {
      target.removeEventListener("pointermove", move);
      target.removeEventListener("pointerup", up);
    };
    target.addEventListener("pointermove", move);
    target.addEventListener("pointerup", up);
  }

  /** Selects an item anywhere in the scan: zooms out to the top first if it is not
   * under the current folder (unless a filter's flat list is shown). */
  async function selectAnywhere(id: number) {
    if (swapping) return;
    selected = id;
    if (!current || !summary) return;
    if (!filter && !ruleFilter) {
      try {
        const chain = await api.ancestors(id);
        if (!chain.includes(current.folder.id)) {
          await zoomTo(summary.rootId);
          return;
        }
      } catch (e) {
        error = String(e);
        return;
      }
    }
    await showSelected();
  }

  /** Selects an item and shows its row in the list, opening the folders above it. */
  async function selectEntry(id: number) {
    if (swapping) return;
    selected = id;
    await showSelected();
  }

  /** Opens the folders between the current folder and the selected item, and scrolls to its row. */
  async function showSelected() {
    const id = selected;
    if (!current || id == null) return;
    if (filter || ruleFilter) {
      // The filtered list is flat: just bring the row into view if it is listed.
      await tick();
      document.querySelector(`[data-id="${id}"]`)?.scrollIntoView({ block: "nearest" });
      return;
    }
    try {
      const chain = await api.ancestors(id);
      const from = chain.indexOf(current.folder.id);
      if (from < 0) return;
      for (const folder of chain.slice(from + 1, -1)) {
        if (!expanded.has(folder)) expanded.set(folder, await api.children(folder, mode));
      }
      await tick();
      document.querySelector(`[data-id="${id}"]`)?.scrollIntoView({ block: "nearest" });
    } catch (e) {
      error = String(e);
    }
  }
  const expanded = new SvelteMap<number, Listing>();
  const loading = new SvelteSet<number>();

  onMount(() => {
    api.drives().then((d) => (drives = d)).catch((e) => (error = String(e)));
    const off = api.onProgress((p) => (progress = p));
    const offPreview = api.onPreview((rows) => (preview = rows));
    const offSaved = api.onSaved((s) => (saveNote = s.ok ? "" : s.message));
    const offChanges = api.onChanges((c) => (changes = c));
    return () => {
      void offSaved.then((f) => f());
      void offChanges.then((f) => f());
      void off.then((f) => f());
      void offPreview.then((f) => f());
    };
  });

  async function startScan(path: string, full = false) {
    error = "";
    scanning = path;
    progress = { entries: 0, elapsedMs: 0, total: 0 };
    preview = [];
    selected = null;
    filter = null;
    ruleFilter = null;
    changes = null;
    replayNote = "";
    saveNote = "";
    exportNote = "";
    liveNote = "";
    liveAt = "";
    phase = "scanning";
    try {
      summary = await api.scan(path, full);
      expanded.clear();
      showSkipped = false;
      current = await api.children(summary.rootId, mode);
      phase = "results";
    } catch (e) {
      error = String(e);
      phase = summary ? "results" : "start";
    }
  }

  /** Opens a saved scan at once, in place of a rescan. */
  async function openSavedScan(s: SavedScan) {
    error = "";
    scanning = s.path;
    progress = { entries: 0, elapsedMs: 0, total: 0 };
    preview = [];
    selected = null;
    filter = null;
    ruleFilter = null;
    changes = null;
    replayNote = "";
    saveNote = "";
    exportNote = "";
    phase = "scanning";
    try {
      summary = await api.openSaved(s.path, s.takenAt);
      expanded.clear();
      showSkipped = false;
      current = await api.children(summary.rootId, mode);
      phase = "results";
      if (summary.canUpdate) void catchUp();
    } catch (e) {
      error = String(e);
      phase = summary ? "results" : "start";
    }
  }

  async function chooseFolder() {
    const picked = await open({ directory: true, title: "Choose a folder to scan" });
    if (typeof picked === "string") startScan(picked);
  }

  async function exportCurrent() {
    if (!current || !summary) return;
    const { id, name } = current.folder;
    const path = await save({
      title: `Export ${current.path}`,
      defaultPath: `${name.replace(/[\\/:*?"<>|]/g, "")} sizes.csv`,
      filters: [
        { name: "CSV, for spreadsheets", extensions: ["csv"] },
        { name: "JSON, for programs", extensions: ["json"] },
      ],
    });
    if (!path) return;
    exporting = true;
    exportNote = "";
    try {
      const d = await api.exportFolder(id, path, summary.savedAt ?? null);
      exportNote = `Exported ${formatCount(d.items)} items to ${path}.${d.leftOut ? ` ${formatCount(d.leftOut)} under 1 MB were left out; their folders still count them.` : ""}`;
    } catch (e) {
      error = String(e);
    } finally {
      exporting = false;
    }
  }

  async function toggle(row: Row) {
    if (swapping) return;
    const before = summary?.version;
    if (expanded.has(row.id)) {
      expanded.delete(row.id);
      return;
    }
    loading.add(row.id);
    try {
      const listing = await api.children(row.id, mode);
      if (summary?.version === before && !swapping) expanded.set(row.id, listing);
    } catch (e) {
      error = String(e);
    } finally {
      loading.delete(row.id);
    }
  }

  async function zoomTo(id: number) {
    if (swapping) return;
    const before = summary?.version;
    try {
      const listing = await api.children(id, mode);
      if (summary?.version !== before || swapping) return;
      current = listing;
      expanded.clear();
      await showSelected();
    } catch (e) {
      error = String(e);
    }
  }

  async function setMode(m: SizeMode) {
    if (m === mode || !current || swapping) return;
    mode = m;
    // Reload what is on screen so rows re-sort by the chosen size.
    const ids = [...expanded.keys()];
    const [top, ...rest] = await Promise.all([api.children(current.folder.id, m), ...ids.map((id) => api.children(id, m))]);
    current = top;
    ids.forEach((id, i) => expanded.set(id, rest[i]));
  }

  async function showSkippedFolder(path: string) {
    try {
      const id = await api.locate(path);
      if (id != null) await zoomTo(id);
    } catch (e) {
      error = String(e);
    }
  }

  /** Zooms out one level; at the top it goes to the start screen (the results stay). */
  function goUp() {
    if (!current) return;
    const crumbs = current.crumbs;
    if (crumbs.length > 1) zoomTo(crumbs[crumbs.length - 2].id);
    else phase = "start";
  }

  // Backspace, Alt+Left and the mouse's back button zoom out (never leave the results).
  function onWindowKey(e: KeyboardEvent) {
    if (e.key === "Escape" && (filter || ruleFilter) && phase === "results") {
      filter = null;
      ruleFilter = null;
      return;
    }
    if (phase !== "results" || !current || current.crumbs.length < 2) return;
    const t = e.target as HTMLElement | null;
    if (t && (t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.isContentEditable)) return;
    if (e.key === "Backspace" || (e.altKey && e.key === "ArrowLeft")) {
      e.preventDefault();
      goUp();
    }
  }
  function onWindowMouse(e: MouseEvent) {
    if (e.button !== 3 || phase !== "results" || !current || current.crumbs.length < 2) return;
    e.preventDefault();
    goUp();
  }

  const HOW = {
    fast: { name: "Fast Scan", hint: "Read the drive's file table directly (admin)" },
    walk: { name: "Walk Scan", hint: "Listed every folder one by one" },
    update: { name: "Instant Rescan", hint: "Listed only the folders that changed since the last scan" },
    saved: { name: "Saved scan", hint: "Opened from a saved scan; Rescan to see it as it is now" },
  };

  /** What there is to say about the results, most important first. */
  const notices = $derived.by(() => {
    const out: Notice[] = [];
    const s = summary;
    if (!s) return out;
    if (exportNote) out.push({ key: "export", text: exportNote, action: { label: "Dismiss", run: () => (exportNote = "") } });
    if (replayNote) out.push({ key: "replay", text: replayNote, action: { label: "Dismiss", run: () => (replayNote = "") } });
    if (s.mode === "saved")
      out.push({ key: "saved", text: catching ? "Looking for what changed since this scan was saved…" : "This is a saved scan; files may have changed since. Rescan to see them as they are now and what changed." });
    if (live && liveNote) out.push({ key: "live", warn: true, text: `Live updates stopped: ${liveNote}. Rescan to go on from there.` });
    if (s.skippedTotal > 0) {
      const one = s.skippedTotal === 1;
      out.push({
        key: "skipped",
        warn: true,
        text: `${formatCount(s.skippedTotal)} ${one ? "folder" : "folders"} couldn't be read and ${one ? "isn't" : "aren't"} counted (marked ⚠).`,
        action: { label: showSkipped ? "Hide" : "Show", run: () => (showSkipped = !showSkipped) },
      });
    }
    if (s.damagedRecords > 0)
      out.push({ key: "damaged", warn: true, text: `${formatCount(s.damagedRecords)} damaged ${s.damagedRecords === 1 ? "record was" : "records were"} skipped; the files they held aren't counted.` });
    if (saveNote) out.push({ key: "save", warn: true, text: saveNote });
    if (s.note) out.push({ key: "note", text: s.note });
    return out;
  });

  const reveal = (row: Row) => api.reveal(row.id).catch((e) => (error = String(e)));
  const used = (d: Drive) => d.total - d.free;
  const usedPct = (d: Drive) => (d.total ? (used(d) / d.total) * 100 : 0);
</script>

<svelte:window onkeydown={onWindowKey} onmouseup={onWindowMouse} />

<main>
  {#if phase === "start"}
    <section class="start">
      <header>
        <div>
          <h1>ShiftTree</h1>
          <p class="sub">See what is using space. Pick a drive or folder to scan.</p>
        </div>
        <div class="start-actions">
          {#if summary && current}
            <button class="secondary" title={`Back to the results for ${summary.path}`} onclick={() => (phase = "results")}>
              <svg viewBox="0 0 16 16"><path d="M10 3 5 8l5 5" /></svg>
              Back to results
            </button>
          {/if}
          <button class="secondary" onclick={chooseFolder}>
            <svg viewBox="0 0 16 16"><path d="M1.5 4.5a1 1 0 0 1 1-1h3.6l1.4 1.5h6a1 1 0 0 1 1 1v6.5a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z" /></svg>
            Choose folder…
          </button>
        </div>
      </header>

      <div class="drives">
        {#each drives as d (d.path)}
          <button class="drive" onclick={() => startScan(d.path)}>
            <span class="drive-head">
              <span class="drive-name">{d.label || "Local Disk"} <span class="letter">({d.path.replace("\\", "")})</span></span>
              <span class="kind">{d.kind}{d.fileSystem ? ` · ${d.fileSystem}` : ""}</span>
            </span>
            <span class="meter" class:full={usedPct(d) > 90}><span style:width={`${usedPct(d)}%`}></span></span>
            <span class="drive-foot">{formatBytes(d.free)} free of {formatBytes(d.total)}</span>
          </button>
        {/each}
      </div>

      <SavedScans onopen={openSavedScan} />
      <p class="hint">Whole NTFS drives get a Fast Scan, which asks for admin rights once per launch. Folders, other drives, or a declined request use the Walk Scan.</p>
    </section>
  {:else if phase === "scanning"}
    <section class="scanning" aria-live="polite">
      <div class="pulse"></div>
      <h2>Scanning {scanning}</h2>
      {#if progress.total > 0}
        {@const pct = Math.min(100, (progress.entries / progress.total) * 100)}
        <p class="count">{pct.toFixed(0)}% <span>of the file table read</span></p>
        <div class="readbar" role="progressbar" aria-valuenow={Math.round(pct)} aria-valuemin={0} aria-valuemax={100}>
          <span style:width={`${pct}%`}></span>
        </div>
      {:else}
        <p class="count">{formatCount(progress.entries)} <span>items found</span></p>
      {/if}
      <p class="sub">{formatDuration(progress.elapsedMs)}</p>
      <button class="secondary" onclick={() => api.cancelScan()}>Cancel</button>
      {#if preview.length > 0}
        <ol class="preview" aria-label="Largest folders so far">
          {#each preview as r (r.kind + r.name)}
            <li class:done={r.done}>
              <span class="pname" title={rowLabel(r)}>{rowLabel(r)}</span>
              <span class="pbar"><span style:width={`${(sizeOf(r, mode) / previewMax) * 100}%`}></span></span>
              <span class="psize">{formatBytes(sizeOf(r, mode))}</span>
              <span class="pfiles">{formatCount(r.files)} files</span>
              <span class="pstate" aria-label={r.done ? "finished" : "still counting"}>{r.done ? "✓" : ""}</span>
            </li>
          {/each}
        </ol>
      {/if}
    </section>
  {:else if summary && current}
    {@const up = current.crumbs.length > 1 ? `Up to ${current.crumbs[current.crumbs.length - 2].name}` : "Scan something else"}
    <header class="toolbar">
      <button class="ghost" title={up} aria-label={up} onclick={goUp}>
        <svg viewBox="0 0 16 16"><path d="M10 3 5 8l5 5" /></svg>
      </button>
      <nav class="crumbs" aria-label="Location">
        {#each current.crumbs as c, i (c.id)}
          {#if i > 0}<span class="sep">›</span>{/if}
          <button class="crumb" class:here={i === current.crumbs.length - 1} onclick={() => zoomTo(c.id)}>{c.name}</button>
        {/each}
      </nav>
      <div class="tools">
        <button
          class="tool"
          class:on={showMap}
          aria-pressed={showMap}
          aria-label={VIEWS[look.view]}
          title={`${showMap ? "Hide" : "Show"} the ${VIEWS[look.view].toLowerCase()}`}
          onclick={() => (showMap = !showMap)}
        >
          <svg viewBox="0 0 16 16"><path d="M2 2.5h12v11H2zM2 8.5h12M8.5 8.5v5" /></svg>
        </button>
        <button
          class="tool"
          class:on={showTypes}
          aria-pressed={showTypes}
          aria-label="Side panel"
          title={`${showTypes ? "Hide" : "Show"} the side panel (types, age, cleanup, duplicates)`}
          onclick={() => (showTypes = !showTypes)}
        >
          <svg viewBox="0 0 16 16"><path d="M2 2.5h12v11H2zM9.5 2.5v11M11.3 5.5h1M11.3 8h1" /></svg>
        </button>
        <MoreMenu>
          {#snippet children(close)}
            <fieldset class="menu-group">
              <legend>Sizes</legend>
              <label class="menu-item"><input type="radio" name="size" checked={mode === "onDisk"} onchange={() => setMode("onDisk")} />Size on disk</label>
              <label class="menu-item"><input type="radio" name="size" checked={mode === "logical"} onchange={() => setMode("logical")} />Logical size</label>
            </fieldset>
            <div class="menu-group">
              <label class="menu-item" class:off={!summary!.canUpdate}>
                <input
                  type="checkbox"
                  checked={live && !liveNote}
                  disabled={!summary!.canUpdate}
                  onchange={(e) => {
                    live = e.currentTarget.checked;
                    liveNote = "";
                  }}
                />
                <span>Live<small>{summary!.canUpdate ? "Changes show up by themselves" : "Rescan first (NTFS drives only)"}</small></span>
              </label>
            </div>
            <div class="menu-group">
              <button
                class="menu-item"
                disabled={exporting}
                onclick={() => {
                  close();
                  void exportCurrent();
                }}
              >
                <span>{exporting ? "Exporting…" : "Export…"}<small>This folder's sizes, as CSV or JSON</small></span>
              </button>
              <button class="menu-item" onclick={() => startScan(summary!.path, true)}>
                <span>Scan everything<small>Read every folder again, not just changes</small></span>
              </button>
            </div>
          {/snippet}
        </MoreMenu>
      </div>
      <button class="secondary" onclick={() => startScan(summary!.path)}>Rescan</button>
    </header>

    <section class="stats" aria-label="Summary">
      <strong>{formatBytes(sizeOf(current.folder, mode))}</strong>
      <span>{formatCount(current.folder.files)} {current.folder.files === 1 ? "file" : "files"}</span>
      {#if current.crumbs.length === 1 && summary.driveTotal != null && summary.driveFree != null}
        <span>{formatBytes(summary.driveFree)} free of {formatBytes(summary.driveTotal)}</span>
      {/if}
      <span class="how" title={`${HOW[summary.mode].hint}. ${formatCount(summary.entries)} items`}>
        {#if live && summary.canUpdate && !liveNote}<span class="live">Live{liveAt ? `, checked ${liveAt}` : ""}</span>{/if}
        {#if summary.mode === "saved"}
          Saved {formatAgo(summary.savedAt ?? 0)}
        {:else}
          {HOW[summary.mode].name}, {formatDuration(summary.elapsedMs)}{#if summary.mode === "update"}{", "}{summary.changedFolders === 0 ? "nothing changed" : summary.changedFolders === 1 ? "1 folder changed" : `${formatCount(summary.changedFolders)} folders changed`}{/if}
        {/if}
      </span>
    </section>

    {#if changes || notices.length > 0}
      <div class="messages">
        {#if changes}
          <ChangesNotice {changes} base={summary.path} playing={replay != null} onplay={showMap && look.view === "treemap" ? playChanges : null} />
        {/if}
        {#if notices.length > 0}
          {#snippet skippedList()}
            <ul class="skipped">
              {#each summary!.skipped as s (s.path)}
                <li>
                  <button class="link" title="Show the folder that holds it" onclick={() => showSkippedFolder(s.path)}>{s.path}</button><span class="reason"
                    >: {s.reason}</span
                  >
                </li>
              {/each}
              {#if summary!.skippedTotal > summary!.skipped.length}<li>…and {formatCount(summary!.skippedTotal - summary!.skipped.length)} more</li>{/if}
            </ul>
          {/snippet}
          <Notices {notices} detail={showSkipped ? { key: "skipped", body: skippedList } : null} />
        {/if}
      </div>
    {/if}

    <div class="split" bind:this={split}>
    <div class="top" bind:this={top} style:flex-basis={showMap ? `${(1 - mapShare) * 100}%` : "100%"}>
    <div class="table rows" role="tree" aria-label="Folder contents">
      {#if filter}
        <div class="filterbar">
          <span>Showing {filterLabel(filter)} in {current.path}{#if filtered && filtered.length >= 1000} · the largest 1,000{/if}</span>
          <button class="link" onclick={() => (filter = null)}>Clear</button>
        </div>
      {:else if ruleFilter}
        <div class="filterbar">
          <span>Showing {ruleFilter.name} in the whole scan{#if ruleFilter.more > 0} · the largest {formatCount(ruleFilter.items.length)}{/if}</span>
          <button class="link" onclick={() => (ruleFilter = null)}>Clear</button>
        </div>
      {/if}
      <div class="row head">
        <div class="name">Name</div>
        <div class="size">{mode === "onDisk" ? "Size on disk" : "Logical size"}</div>
        <div class="bar-head">% of {current.folder.name}</div>
        <div class="files">Files</div>
        <div></div>
      </div>
      <div class="body">
        {#if ruleFilter && summary}
          <FilteredRows
            files={ruleFilter.items}
            base={summary.path}
            folderSize={sizeOf(current.folder, mode)}
            {mode}
            {selected}
            select={(r) => (selected = r.id)}
            {reveal}
          />
        {:else if filter}
          {#if filtered && filtered.length === 0}
            <p class="empty">No {filterLabel(filter)} here.</p>
          {:else if filtered}
            <FilteredRows
              files={filtered}
              base={current.path}
              folderSize={sizeOf(current.folder, mode)}
              {mode}
              {selected}
              select={(r) => (selected = r.id)}
              {reveal}
            />
          {/if}
        {:else if current.rows.length === 0}
          <p class="empty">This folder is empty.</p>
        {:else}
          <TreeRows
            listing={current}
            depth={0}
            {mode}
            {expanded}
            {loading}
            {toggle}
            zoom={(r) => zoomTo(r.id)}
            {reveal}
            {selected}
            select={(r) => (selected = r.id)}
          />
        {/if}
      </div>
    </div>
    {#if showTypes}
      <div
        class="vdivider"
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize the side panel"
        onpointerdown={dragTypes}
      ></div>
      {#snippet sideTabs()}
        <div class="sidetabs" role="tablist">
          {#each Object.entries(SIDE_TABS) as [tab, name] (tab)}
            <button role="tab" aria-selected={sideTab === tab} class:on={sideTab === tab} onclick={() => (sideTab = tab as SideTab)}>{name}</button>
          {/each}
        </div>
      {/snippet}
      <div class="typespane" style:width={`${typesWidth}px`}>
        {#if sideTab === "types"}
          <TypesPanel
            folderId={current.folder.id}
            folderSize={sizeOf(current.folder, mode)}
            {mode}
            version={summary}
            filter={filter && "group" in filter ? filter : null}
            onfilter={(f) => (filter = f)}
            tabs={sideTabs}
          />
        {:else if sideTab === "age"}
          <AgePanel
            folderId={current.folder.id}
            folderSize={sizeOf(current.folder, mode)}
            {mode}
            version={summary}
            age={filter && "age" in filter ? filter.age : null}
            onpick={(age) => (filter = age == null ? null : { age })}
            tabs={sideTabs}
          />
        {:else if sideTab === "dupes"}
          <DuplicatesPanel
            version={summary}
            onselect={selectAnywhere}
            onreveal={(id) => api.reveal(id).catch((e) => (error = String(e)))}
            onticks={(any) => (ticks = any)}
            onreview={openCopiesReview}
            tabs={sideTabs}
          />
        {:else}
          <CleanupPanel
            version={summary}
            rule={ruleFilter?.rule ?? null}
            onfilter={pickRule}
            onselect={selectAnywhere}
            onticks={(any) => (ticks = any)}
            onreview={openReview}
            tabs={sideTabs}
          />
        {/if}
      </div>
    {/if}
    </div>
    {#if showMap}
      <div
        class="divider"
        role="separator"
        aria-orientation="horizontal"
        aria-label={`Resize the ${VIEWS[look.view].toLowerCase()}`}
        onpointerdown={dragDivider}
      ></div>
      <div class="mappane" style:flex-basis={`${mapShare * 100}%`}>
        {#if look.view === "sunburst"}
          <Sunburst
            rootId={current.folder.id}
            rootSize={sizeOf(current.folder, mode)}
            rootName={current.folder.name}
            parentId={current.crumbs.at(-2)?.id ?? null}
            {mode}
            version={summary}
            {selected}
            {filter}
            rule={ruleFilter?.rule ?? null}
            onselect={selectEntry}
            onzoom={(id) => zoomTo(id)}
          />
        {:else}
          <Treemap
            rootId={current.folder.id}
            rootSize={sizeOf(current.folder, mode)}
            {mode}
            version={summary}
            {selected}
            {filter}
            rule={ruleFilter?.rule ?? null}
            onselect={selectEntry}
            onzoom={(id) => zoomTo(id)}
            {replay}
            onreplayed={(problem) => {
              replay = null;
              replayNote = problem;
            }}
          />
        {/if}
      </div>
    {/if}
    </div>
  {/if}

  {#if reviewing}
    <ReviewDialog
      load={reviewing.load}
      remove={reviewing.remove}
      ondeleted={afterDelete}
      onclose={() => (reviewing = null)}
    />
  {/if}

  {#if error}
    <div class="error" role="alert">
      <span>{error}</span>
      <button class="ghost" aria-label="Dismiss" onclick={() => (error = "")}>✕</button>
    </div>
  {/if}
</main>

<style>
  main {
    display: flex;
    flex-direction: column;
    height: 100vh;
    padding: var(--space-4) var(--space-5);
    gap: var(--space-3);
  }

  h1 {
    margin: 0;
    font: 600 var(--text-xl) / 1.2 var(--font-display);
  }

  h2 {
    margin: 0;
    font: 600 var(--text-lg) / 1.3 var(--font-display);
    word-break: break-all;
  }

  .sub,
  .hint {
    margin: var(--space-1) 0 0;
    color: var(--text-2);
  }

  .hint {
    font-size: var(--text-sm);
    color: var(--text-3);
  }

  .start {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--space-5);
    max-width: 880px;
    margin: var(--space-6) auto 0;
    width: 100%;
  }

  .start header {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: var(--space-3);
    width: 100%;
  }

  .start-actions {
    display: flex;
    gap: var(--space-2);
  }

  .drives {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
    gap: var(--space-3);
    width: 100%;
  }

  .drive {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    padding: var(--space-4);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--surface);
    box-shadow: var(--shadow);
    text-align: left;
    transition: border-color 120ms ease, transform 120ms ease;
  }

  .drive:hover {
    border-color: var(--accent);
  }

  .drive:active {
    transform: scale(0.99);
  }

  .drive-head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: var(--space-2);
  }

  .drive-name {
    font-weight: 600;
  }

  .letter {
    color: var(--text-2);
    font-weight: 400;
  }

  .kind {
    font-size: var(--text-xs);
    color: var(--text-3);
    text-transform: capitalize;
  }

  .meter {
    height: 6px;
    border-radius: 3px;
    background: var(--bar-track);
    overflow: hidden;
  }

  .meter span {
    display: block;
    height: 100%;
    background: var(--accent);
  }

  .meter.full span {
    background: var(--danger);
  }

  .drive-foot {
    font-size: var(--text-sm);
    color: var(--text-2);
  }

  .scanning {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--space-2);
    flex: 1;
    text-align: center;
  }

  .count {
    margin: var(--space-3) 0 0;
    font: 600 40px / 1 var(--font-display);
    font-variant-numeric: tabular-nums;
  }

  .count span {
    font-size: var(--text-md);
    font-weight: 400;
    color: var(--text-2);
  }

  .readbar {
    width: min(420px, 80%);
    height: 6px;
    border-radius: 3px;
    background: var(--bar-track);
    overflow: hidden;
  }

  .readbar span {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 120ms linear;
  }

  .preview {
    width: min(720px, 100%);
    max-height: 45vh;
    overflow: auto;
    margin: var(--space-4) 0 0;
    padding: 0;
    list-style: none;
    text-align: left;
    font-size: var(--text-sm);
  }

  .preview li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 160px 84px 110px 16px;
    align-items: center;
    gap: var(--space-2);
    padding: 3px var(--space-2);
    border-radius: var(--radius-sm);
    color: var(--text-3);
  }

  .preview li.done {
    color: var(--text);
  }

  .pname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pbar {
    height: 6px;
    border-radius: 3px;
    background: var(--bar-track);
    overflow: hidden;
  }

  .pbar span {
    display: block;
    height: 100%;
    background: var(--accent);
    opacity: 0.55;
  }

  .preview li.done .pbar span {
    opacity: 1;
  }

  .psize,
  .pfiles {
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .pstate {
    color: var(--accent);
  }

  .scanning .secondary {
    margin-top: var(--space-4);
  }

  .pulse {
    width: 40px;
    height: 40px;
    border: 3px solid var(--bar-track);
    border-top-color: var(--accent);
    border-radius: 50%;
    animation: spin 900ms linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .toolbar {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .crumbs {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 2px;
    flex: 1;
    min-width: 0;
  }

  .crumb {
    padding: 2px var(--space-2);
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-2);
  }

  .crumb:hover {
    background: var(--surface-hover);
    color: var(--text);
  }

  .crumb.here {
    color: var(--text);
    font-weight: 600;
  }

  .sep {
    color: var(--text-3);
  }

  .tools {
    display: flex;
    gap: 2px;
  }

  .menu-group {
    display: flex;
    flex-direction: column;
    margin: 0;
    padding: var(--space-1) 0;
    border: 0;
  }

  .menu-group + .menu-group {
    border-top: 1px solid var(--border);
  }

  .menu-group legend {
    padding: var(--space-1) var(--space-2) 2px;
    color: var(--text-2);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .menu-item {
    display: flex;
    align-items: flex-start;
    gap: var(--space-2);
    padding: 6px var(--space-2);
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    text-align: left;
    cursor: pointer;
  }

  .menu-item:hover {
    background: var(--surface-hover);
  }

  .menu-item.off,
  .menu-item:disabled {
    color: var(--text-3);
    cursor: default;
  }

  .menu-item input {
    margin: 2px 0 0;
    accent-color: var(--accent);
  }

  .menu-item small {
    display: block;
    color: var(--text-2);
    font-size: var(--text-sm);
  }

  .stats {
    display: flex;
    align-items: baseline;
    gap: var(--space-4);
    color: var(--text-2);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .stats strong {
    color: var(--text);
    font: 600 var(--text-xl) / 1.2 var(--font-display);
  }

  .how {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    font-size: var(--text-sm);
    text-align: right;
    text-overflow: ellipsis;
  }

  .live {
    margin-right: var(--space-3);
    color: var(--accent);
  }

  .messages {
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--surface);
  }

  .messages > :global(* + *) {
    border-top: 1px solid var(--border);
  }

  .skipped {
    margin: 0;
    padding: 0;
    list-style: none;
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  .reason {
    color: var(--text-2);
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    text-decoration: underline;
  }

  .split {
    display: flex;
    flex-direction: column;
    flex: 1;
    min-height: 0;
  }

  .divider {
    flex: none;
    height: 10px;
    margin: 1px 0;
    cursor: row-resize;
    touch-action: none;
    background: linear-gradient(var(--border), var(--border)) center / 48px 3px no-repeat;
    border-radius: 2px;
  }

  .divider:hover {
    background-image: linear-gradient(var(--accent), var(--accent));
  }

  .mappane {
    display: flex;
    flex-grow: 0;
    flex-shrink: 1;
    min-height: 80px;
  }

  .top {
    display: flex;
    flex-grow: 0;
    flex-shrink: 1;
    min-height: 120px;
  }

  .vdivider {
    flex: none;
    width: 10px;
    margin: 0 1px;
    cursor: col-resize;
    touch-action: none;
    background: linear-gradient(var(--border), var(--border)) center / 3px 48px no-repeat;
    border-radius: 2px;
  }

  .vdivider:hover {
    background-image: linear-gradient(var(--accent), var(--accent));
  }

  .typespane {
    display: flex;
    flex: none;
    min-height: 0;
  }

  .typespane > :global(*) {
    flex: 1;
  }

  .sidetabs {
    display: flex;
    gap: 2px;
    margin-left: calc(-1 * var(--space-2));
  }

  .sidetabs button {
    padding: 3px var(--space-2);
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-2);
    font: inherit;
    font-weight: 600;
  }

  .sidetabs button:hover {
    background: var(--surface-hover);
  }

  .sidetabs button.on {
    background: var(--surface);
    color: var(--text);
    box-shadow: inset 0 -2px 0 var(--accent);
  }

  .filterbar {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    flex: none;
    padding: var(--space-1) var(--space-3);
    border-bottom: 1px solid var(--border);
    background: var(--accent-soft);
    font-size: var(--text-sm);
  }

  .filterbar span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .table {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
    min-height: 120px;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--surface);
    box-shadow: var(--shadow);
    overflow: hidden;
  }

  .table :global(.row.head) {
    height: 34px;
    border-bottom: 1px solid var(--border);
    border-radius: 0;
    background: var(--surface-2);
    color: var(--text-2);
    font-size: var(--text-sm);
    font-weight: 600;
  }

  .table :global(.row.head:hover) {
    background: var(--surface-2);
  }

  .table :global(.row.head .name) {
    padding-left: calc(var(--space-3) + 20px);
  }

  .bar-head {
    padding-left: var(--space-2);
  }

  .body {
    flex: 1;
    overflow: auto;
    padding: var(--space-1);
  }

  .empty {
    padding: var(--space-5);
    color: var(--text-3);
    text-align: center;
  }

  .error {
    position: fixed;
    right: var(--space-5);
    bottom: var(--space-5);
    display: flex;
    align-items: center;
    gap: var(--space-2);
    max-width: 480px;
    padding: var(--space-2) var(--space-2) var(--space-2) var(--space-3);
    border: 1px solid color-mix(in srgb, var(--danger) 45%, var(--border));
    border-radius: var(--radius-md);
    color: var(--danger);
    background: var(--surface);
    box-shadow: var(--shadow);
  }
</style>
