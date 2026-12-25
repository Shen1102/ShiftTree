// Typed wrappers over the Rust commands in src-tauri/src/lib.rs. The UI only renders these.
import type { Picks } from "./picks";
import type { Looked } from "./live";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type SizeMode = "onDisk" | "logical";

export interface Drive {
  path: string;
  label: string;
  total: number;
  free: number;
  kind: "fixed" | "removable" | "network";
  fileSystem: string;
}

export interface Row {
  id: number;
  name: string;
  isDir: boolean;
  onDisk: number;
  logical: number;
  files: number;
  hasChildren: boolean;
  cloud: boolean;
  /** Its contents could not be listed. */
  unreadable: boolean;
  /** Unreadable, or holds something that is: its size may be larger. */
  incomplete: boolean;
  hardlinkOf: string | null;
}

/** Name of the Entry holding used space a whole-drive scan could not attribute. */
export const UNKNOWN = "<Unknown>";
export const UNKNOWN_HINT =
  "Space in use that the scan couldn't attribute: NTFS system files, unreadable folders, files changing during the scan.";

export interface SkippedFolder {
  path: string;
  /** e.g. "access denied". */
  reason: string;
}

export interface More {
  count: number;
  onDisk: number;
  logical: number;
  files: number;
}

export interface Listing {
  folder: Row;
  path: string;
  crumbs: { id: number; name: string }[];
  rows: Row[];
  more: More | null;
}

export interface ScanSummary {
  /** Which results the ids are from; whatever deletes must say so. */
  version: number;
  /** Live updates can go on from here. */
  canUpdate: boolean;
  rootId: number;
  path: string;
  entries: number;
  files: number;
  onDisk: number;
  logical: number;
  skipped: SkippedFolder[];
  /** Something in the scan could not be counted. */
  incomplete: boolean;
  /** The drive's size and free space, when a whole drive was scanned. */
  driveTotal: number | null;
  driveFree: number | null;
  skippedTotal: number;
  elapsedMs: number;
  /** "fast": read the MFT directly; "walk": listed every folder; "update": listed only folders that changed; "saved": opened from a saved scan. */
  mode: "fast" | "walk" | "update" | "saved";
  /** Folders an "update" listed again. */
  changedFolders: number;
  /** Why a Fast Scan was not used, when one was wanted. */
  note: string | null;
  damagedRecords: number;
  /** When it was made, if opened from a saved scan (Unix seconds). */
  savedAt: number | null;
}

export interface Progress {
  entries: number;
  elapsedMs: number;
  /** What `entries` counts up to (Fast Scan); 0 when unknown. */
  total: number;
}

/** One row of the Walk Scan's live preview. */
export interface PreviewRow {
  name: string;
  /** "loose": files directly in the scanned folder; "other": folders past the limit. */
  kind: "folder" | "loose" | "other";
  onDisk: number;
  logical: number;
  files: number;
  /** Every folder under it has been listed. */
  done: boolean;
}

/** Rows shown per folder before the rest are summed into one "more" row. */
export const ROW_LIMIT = 200;

export const drives = () => invoke<Drive[]>("drives");
/** `full`: read everything, even if only what changed since the current scan would do. */
export const scan = (path: string, full = false) => invoke<ScanSummary>("scan", { path, full });
/** Looks for changes since the results on screen, and gets new ones ready. */
export const lookForChanges = () => invoke<Looked>("look_for_changes");
export interface Shown {
  summary: ScanSummary;
  /** The folder in view, or the nearest above it that is still there. */
  folder: number;
  /** The new id of each one asked for (null: gone). */
  keep: (number | null)[];
}
/** Swaps in what `lookForChanges` got ready; null if that can't be done now. */
export const showChanges = (version: number, folder: number, keep: number[]) =>
  invoke<Shown | null>("show_changes", { version, folder, keep });
export const forgetChanges = () => invoke<void>("forget_changes");
export const cancelScan = () => invoke<void>("cancel_scan");
export const children = (id: number, by: SizeMode, limit = ROW_LIMIT) =>
  invoke<Listing>("children", { id, by, limit });
export const reveal = (id: number) => invoke<void>("reveal", { id });
/** The treemap of folder `id` for a view of `width` × `height` CSS px (binary, see treemap.ts). */
export const treemap = (
  id: number,
  by: SizeMode,
  width: number,
  height: number,
  filter: FileFilter | null = null,
  rule: string | null = null,
) => invoke<ArrayBuffer>("treemap", { id, by, width, height, filter, rule });
/** The treemap of folder `id` as the scan saved at `since` had it, with the ids of now. */
export const treemapBefore = (version: number, since: number, id: number, by: SizeMode, width: number, height: number, filter: FileFilter | null) =>
  invoke<ArrayBuffer>("treemap_before", { version, since, id, by, width, height, filter });
/** The same as a sunburst (binary, see rings.ts). */
export const sunburst = (id: number, by: SizeMode, width: number, height: number, filter: FileFilter | null, rule: string | null) =>
  invoke<ArrayBuffer>("sunburst", { id, by, width, height, filter, rule });

export type Risk = "safe" | "caution" | "dont-touch";
export interface CleanupItem {
  row: Row;
  path: string;
  risk: Risk;
  /** Why the risk is higher than the rule's (e.g. inside a git repository). */
  warnings: string[];
  /** When anything in it last changed (Unix seconds), if known. */
  modified: number | null;
}
export interface CleanupGroup {
  /** The Cleanup Rule's id. */
  rule: string;
  name: string;
  risk: Risk;
  why: string;
  /** The tool that frees this space; ShiftTree does not delete it itself. */
  command: string | null;
  /** Size on disk of every item. */
  size: number;
  count: number;
  /** Items not listed (at most 500 are, none under 1 MB). */
  more: number;
  items: CleanupItem[];
}
export interface Cleanup {
  /** What was wrong with your rules.toml (then only the built-in rules are used). */
  ruleError: string | null;
  /** Biggest first; Don't Touch last. */
  groups: CleanupGroup[];
  safe: number;
  caution: number;
  tools: number;
  dontTouch: number;
}
/** What the Cleanup Rules found in the whole scan. */
export const cleanup = () => invoke<Cleanup>("cleanup");

export interface ReviewItem {
  row: Row;
  path: string;
  risk: Risk;
  /** The Cleanup Rule's id. */
  rule: string;
  warnings: string[];
  /** For a duplicate: a copy that stays. */
  stays: string | null;
}
export interface Review {
  count: number;
  safe: number;
  caution: number;
  /** The largest items, biggest first (as many as asked for). */
  items: ReviewItem[];
  drives: { root: string; free: number }[];
}
/** Exactly what deleting these ticks would move; with `limit` 0 just the totals. */
export const review = (version: number, picks: Picks, limit: number) =>
  invoke<Review>("review", { version, picks, limit });

export interface DeletedItem {
  path: string;
  name: string;
  outcome: "moved" | "skipped" | "failed";
  reason: string;
  size: number;
}
export interface Deleted {
  /** The results without them, which `keep` is about. */
  version: number;
  items: DeletedItem[];
  moved: number;
  movedCount: number;
  drives: { root: string; freeBefore: number; freeAfter: number; binBytes: number; binItems: number }[];
  cancelled: boolean;
  /** The new ids of the ids passed as `keep` (null where deleted). */
  keep: (number | null)[];
}
/** Moves the ticked items to the Recycle Bin, each checked again first. */
export const deletePicked = (version: number, picks: Picks, keep: number[]) =>
  invoke<Deleted>("delete_picked", { version, picks, keep });
export const cancelDelete = () => invoke<void>("cancel_delete");
export const onDeleteProgress = (f: (p: { done: number; total: number }) => void): Promise<UnlistenFn> =>
  listen<{ done: number; total: number }>("delete-progress", (e) => f(e.payload));

/** A file-type filter: a group (index into GROUPS), optionally one extension ("" = none). */
export interface TypeFilter {
  group: number;
  ext?: string;
}
/** A band of the Age tab (its place in AGES). */
export interface AgeFilter {
  age: number;
}
/** What the treemap and the list are filtered to. */
export type FileFilter = TypeFilter | AgeFilter;
export interface ExtRow {
  /** Without the dot; empty unless kind is "named". */
  ext: string;
  kind: "named" | "none" | "rest" | "folder";
  size: number;
  files: number;
}
export interface GroupRow {
  group: number;
  size: number;
  files: number;
  exts: ExtRow[];
}
/** Space by file type under folder `id`, largest first. */
export const types = (id: number, by: SizeMode) => invoke<GroupRow[]>("types", { id, by });
/** How long ago files were last changed: the bands of `ages`, in its order. */
export const AGES = ["Past month", "1 to 6 months ago", "6 to 12 months ago", "1 to 2 years ago", "2 to 5 years ago", "Over 5 years ago", "Date not known"];
export interface Ages {
  bands: { size: number; files: number }[];
  /** Space folders take themselves, which has no age. */
  folders: number;
}
/** Space under folder `id` by when its files were last changed. */
export const ages = (id: number, by: SizeMode) => invoke<Ages>("ages", { id, by });
/** The largest files (up to 1000) a filter shows under folder `id`. */
export const filteredFiles = (id: number, by: SizeMode, filter: FileFilter) =>
  invoke<Described[]>("filtered_files", { id, by, filter });
export interface Described {
  row: Row;
  path: string;
}
export const describe = (id: number) => invoke<Described>("describe", { id });
/** The ids from the root down to `id`, both included. */
export const ancestors = (id: number) => invoke<number[]>("ancestors", { id });
/** Writes folder `id` to `path` (JSON if it ends in .json, else CSV), without items under 1 MB. */
export const exportFolder = (id: number, path: string, scannedAt: number | null) =>
  invoke<{ items: number; leftOut: number }>("export_folder", { id, path, scannedAt });
/** The folder holding the item at `path`, if the scan has it. */
export const locate = (path: string) => invoke<number | null>("locate", { path });
export const onProgress = (f: (p: Progress) => void): Promise<UnlistenFn> =>
  listen<Progress>("scan-progress", (e) => f(e.payload));
export const onPreview = (f: (rows: PreviewRow[]) => void): Promise<UnlistenFn> =>
  listen<PreviewRow[]>("scan-preview", (e) => f(e.payload));

export const sizeOf = (r: { onDisk: number; logical: number }, mode: SizeMode) =>
  mode === "onDisk" ? r.onDisk : r.logical;

const UNITS = ["B", "KB", "MB", "GB", "TB", "PB"];

/** Binary units with Windows' familiar labels (1 GB = 1024³ bytes, as Explorer shows). */
export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  let i = 0;
  let v = n;
  while (v >= 1024 && i < UNITS.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v >= 100 ? v.toFixed(0) : v >= 10 ? v.toFixed(1) : v.toFixed(2)} ${UNITS[i]}`;
}

export const formatCount = (n: number) => n.toLocaleString();

export function formatDuration(ms: number): string {
  if (ms < 1000) return `${ms} ms`;
  const s = ms / 1000;
  if (s < 60) return `${s.toFixed(1)} s`;
  return `${Math.floor(s / 60)} min ${Math.round(s % 60)} s`;
}

export interface SavedScan {
  path: string;
  takenAt: number;
  bytes: number;
  pinned: boolean;
}
/** The newest saved scan of each place, newest first. */
export const recentScans = () => invoke<SavedScan[]>("recent_scans");
/** Opens a saved scan in place of the current one. */
export const openSaved = (path: string, takenAt: number) => invoke<ScanSummary>("open_saved", { path, takenAt });

export interface DataFolder {
  path: string;
  isDefault: boolean;
  /** Free space on its drive, if known. */
  free: number | null;
  /** Scans aren't saved when that would leave less than this free. */
  keepFree: number;
}
export const dataFolder = () => invoke<DataFolder>("data_folder");
/** Keeps saved scans and rules.toml in `path` from now on (null: the default). */
export const setDataFolder = (path: string | null) => invoke<DataFolder>("set_data_folder", { path });

export const onSaved = (f: (s: { ok: boolean; message: string }) => void): Promise<UnlistenFn> =>
  listen<{ ok: boolean; message: string }>("scan-saved", (e) => f(e.payload));

export interface ChangeRow {
  path: string;
  status: "grew" | "shrank" | "added" | "removed";
  old: number;
  new: number;
}
/** What changed since the last saved scan of the same place. */
export interface Changes {
  since: number;
  before: number;
  after: number;
  top: ChangeRow[];
  count: number;
}
export const onChanges = (f: (c: Changes) => void): Promise<UnlistenFn> =>
  listen<Changes>("scan-changes", (e) => f(e.payload));

/** "3 h ago", "yesterday", "4 months ago": how long ago, for scans and files. */
export function formatAgo(unixSeconds: number, now = Date.now()): string {
  const s = Math.max(0, Math.round(now / 1000 - unixSeconds));
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  if (s < 86400) return `${Math.floor(s / 3600)} h ago`;
  if (s < 2 * 86400) return "yesterday";
  if (s < 45 * 86400) return `${Math.floor(s / 86400)} days ago`;
  if (s < 365 * 86400) return `${Math.floor(s / (30 * 86400))} months ago`;
  const y = Math.floor(s / (365 * 86400));
  return y === 1 ? "a year ago" : `${y} years ago`;
}

export interface DupFile {
  row: Row;
  path: string;
  risk: Risk;
  /** Why it isn't simply safe to delete. */
  why: string | null;
  /** When it last changed (Unix seconds), if known. */
  modified: number | null;
}
export interface DupGroup {
  /** Its place in the full list, for `confirmDuplicates`. */
  index: number;
  size: number;
  wasted: number;
  /** Every byte compared; otherwise only a fingerprint (head, middle, tail) matched. */
  exact: boolean;
  files: DupFile[];
}
export interface Duplicates {
  groups: DupGroup[];
  count: number;
  wasted: number;
  probable: boolean;
  cancelled: boolean;
}
/** Duplicate files of at least `minSize` bytes in the scan. */
export const findDuplicates = (minSize: number) => invoke<Duplicates>("find_duplicates", { minSize });
/** The duplicates last found in this scan, if any. */
export const duplicates = () => invoke<Duplicates | null>("duplicates");
export const cancelDuplicates = () => invoke<void>("cancel_duplicates");
/** Compares every byte of one group; returns the whole list again. */
export const confirmDuplicates = (version: number, index: number) =>
  invoke<Duplicates>("confirm_duplicates", { version, index });
/** Which copy of each group stays. */
export type Keep = "outside-downloads" | "oldest" | "newest" | "shortest-path";
/** The copies in the listed groups that a keep rule would delete (never ones that need care). */
export const extraCopies = (version: number, keep: Keep) => invoke<number[]>("extra_copies", { version, keep });
/** Exactly what deleting these copies would move. */
export const reviewCopies = (version: number, ids: number[], limit: number) =>
  invoke<Review>("review_copies", { version, ids, limit });
/** Moves copies to the Recycle Bin, each compared byte for byte with one that stays first. */
export const deleteCopies = (version: number, ids: number[], keep: number[]) =>
  invoke<Deleted>("delete_copies", { version, ids, keep });
export const onDupesProgress = (f: (p: { done: number; total: number }) => void): Promise<UnlistenFn> =>
  listen<{ done: number; total: number }>("dupes-progress", (e) => f(e.payload));
