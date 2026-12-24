// Run with `pnpm test`. Ticks in the Duplicates tab: one copy of each group always stays.
import { canTickCopy, stillTicked, type Copy } from "./copies.js";

let failed = 0;
function expect(name: string, got: unknown, want: unknown) {
  if (JSON.stringify(got) === JSON.stringify(want)) console.log(`ok   ${name}`);
  else {
    failed++;
    console.log(`FAIL ${name}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
  }
}

const copy = (id: number, risk: Copy["risk"] = "safe"): Copy => ({ row: { id }, risk });
const [a, b, c] = [copy(1), copy(2), copy(3, "caution")];
const locked = copy(4, "dont-touch");

expect("any copy can be ticked at first", [a, b, c].map((f) => canTickCopy([a, b, c], new Set(), f)), [true, true, true]);
expect("the last copy left can't be", [a, b, c].map((f) => canTickCopy([a, b, c], new Set([1, 3]), f)), [true, false, true]);
expect("a protected copy can't be", canTickCopy([a, locked], new Set(), locked), false);
expect("but it counts as one that stays", canTickCopy([a, locked], new Set(), a), true);

expect("ticks survive when nothing changed", [...stillTicked([{ files: [a, b, c] }], new Set([2, 3]))], [2, 3]);
expect("files no longer listed are unticked", [...stillTicked([{ files: [a, b] }], new Set([2, 3]))], [2]);
expect("a group that split off with all copies ticked keeps one", [...stillTicked([{ files: [a, b] }], new Set([1, 2]))], [2]);

if (failed) {
  console.log(`${failed} failed`);
  throw new Error("copies tests failed");
}
