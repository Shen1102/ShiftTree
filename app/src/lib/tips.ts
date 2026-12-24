// What the tooltip says about an item of the treemap or the sunburst.
import * as api from "./api";
import { formatBytes, formatCount, UNKNOWN_HINT } from "./api";
import { GROUPS } from "./treemap";

export interface Tip {
  title: string;
  lines: string[];
  warn: string;
}

export interface Pointed {
  id: number;
  size: number;
  /** How many smaller items it stands for; 0 for a single item. */
  more: number;
  unknown: boolean;
  group: number;
  /** The folder drawn around it, if not the one in view: warns when it wasn't fully read. */
  folder: number | null;
}

/** Null when the item is gone from the scan. */
export async function tipFor(p: Pointed, rootSize: number): Promise<Tip | null> {
  const share = rootSize > 0 ? p.size / rootSize : 0;
  const size = `${formatBytes(p.size)} · ${(share * 100).toFixed(share < 0.01 ? 2 : 1)}% of view`;
  try {
    const [d, around] = await Promise.all([api.describe(p.id), p.folder != null ? api.describe(p.folder).catch(() => null) : null]);
    const warn = around?.row.incomplete ? "⚠ Some folders here couldn't be read: sizes may be larger" : "";
    if (p.more) return { title: `${formatCount(p.more)} smaller items`, lines: [`in ${d.path}`, size], warn };
    const lines = [d.path, `${size} · ${GROUPS[p.group].name}`];
    if (p.unknown) lines.push(UNKNOWN_HINT);
    return { title: d.row.name, lines, warn };
  } catch {
    return null;
  }
}
