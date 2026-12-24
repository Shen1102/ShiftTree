// What is ticked in the Duplicates tab: single files, by id. One copy of every group
// always stays, and the backend refuses a delete that would leave none.
import type { Risk } from "./api";

export interface Copy {
  row: { id: number };
  risk: Risk;
}

/** It may be ticked (or unticked): not protected, and not the last copy left. */
export function canTickCopy(files: Copy[], ticked: ReadonlySet<number>, copy: Copy): boolean {
  if (copy.risk === "dont-touch") return false;
  return ticked.has(copy.row.id) || files.some((f) => f !== copy && !ticked.has(f.row.id));
}

/** The ticks that still hold after the groups changed (a check of every byte can split
 * or drop a group): only listed files, and never a whole group. */
export function stillTicked(groups: { files: Copy[] }[], ticked: ReadonlySet<number>): Set<number> {
  const out = new Set<number>();
  for (const { files } of groups) {
    const on = files.filter((f) => ticked.has(f.row.id));
    if (on.length === files.length) on.shift();
    for (const f of on) out.add(f.row.id);
  }
  return out;
}
