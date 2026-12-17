// What is ticked in the Cleanup tab. Mirrors `rules::Picks`: the backend works out the
// exact items from these, so the two always agree.
import type { Risk } from "./api";

export interface Picks {
  /** Whole rules ticked: their Safe items. */
  rules: string[];
  /** Single items ticked (Caution items need this). */
  add: number[];
  /** Safe items unticked inside a ticked rule. */
  remove: number[];
}
export interface PickGroup {
  rule: string;
  risk: Risk;
  command: string | null;
}
export interface PickItem {
  id: number;
  risk: Risk;
}

export const emptyPicks = (): Picks => ({ rules: [], add: [], remove: [] });

/** ShiftTree deletes only what no tool is for and that isn't Don't Touch. */
export const canTick = (g: PickGroup) => g.command === null && g.risk !== "dont-touch";

export function isTicked(p: Picks, g: PickGroup, item: PickItem): boolean {
  if (!canTick(g) || item.risk === "dont-touch" || p.remove.includes(item.id)) return false;
  return p.add.includes(item.id) || (item.risk === "safe" && p.rules.includes(g.rule));
}

export function toggleRule(p: Picks, g: PickGroup): Picks {
  if (!canTick(g)) return p;
  return p.rules.includes(g.rule)
    ? { ...p, rules: p.rules.filter((r) => r !== g.rule) }
    : { ...p, rules: [...p.rules, g.rule] };
}

export function toggleItem(p: Picks, g: PickGroup, item: PickItem): Picks {
  if (!canTick(g) || item.risk === "dont-touch") return p;
  const without = (xs: number[]) => xs.filter((x) => x !== item.id);
  if (isTicked(p, g, item)) {
    const viaRule = item.risk === "safe" && p.rules.includes(g.rule);
    return { ...p, add: without(p.add), remove: viaRule ? [...p.remove, item.id] : p.remove };
  }
  const viaRule = item.risk === "safe" && p.rules.includes(g.rule);
  return { ...p, remove: without(p.remove), add: viaRule ? p.add : [...p.add, item.id] };
}
