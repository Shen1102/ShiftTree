// Run with `pnpm test`. Ticks in the Cleanup tab: a ticked rule takes its Safe items;
// Caution items need their own tick; tool and Don't Touch items can't be ticked.
import { canTick, emptyPicks, isTicked, toggleItem, toggleRule, type PickGroup } from "./picks.js";

let failed = 0;
function expect(name: string, got: unknown, want: unknown) {
  if (JSON.stringify(got) === JSON.stringify(want)) console.log(`ok   ${name}`);
  else {
    failed++;
    console.log(`FAIL ${name}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
  }
}

const temp: PickGroup = { rule: "temp", risk: "safe", command: null };
const tool: PickGroup = { rule: "wu", risk: "caution", command: "cleanmgr" };
const keep: PickGroup = { rule: "winsxs", risk: "dont-touch", command: null };
const safe = { id: 1, risk: "safe" as const };
const careful = { id: 2, risk: "caution" as const };

let p = emptyPicks();
expect("nothing is ticked at first", isTicked(p, temp, safe), false);
p = toggleRule(p, temp);
expect("ticking a rule ticks its safe items", isTicked(p, temp, safe), true);
expect("but not its caution items", isTicked(p, temp, careful), false);
p = toggleItem(p, temp, careful);
expect("a caution item takes its own tick", isTicked(p, temp, careful), true);
p = toggleItem(p, temp, safe);
expect("unticking a safe item of a ticked rule", isTicked(p, temp, safe), false);
expect("is remembered as left out", p.remove, [1]);
p = toggleItem(p, temp, safe);
expect("ticking it again", [isTicked(p, temp, safe), p.remove], [true, []]);
p = toggleRule(p, temp);
expect("unticking the rule clears its items", [isTicked(p, temp, safe), isTicked(p, temp, careful)], [false, true]);
const q = toggleItem(emptyPicks(), temp, safe);
expect("a single item without its rule", [isTicked(q, temp, safe), q.add], [true, [1]]);
expect("tool rules can't be ticked", [canTick(tool), canTick(keep), canTick(temp)], [false, false, true]);
expect("ticking a tool rule does nothing", toggleRule(emptyPicks(), tool), emptyPicks());

if (failed) {
  console.log(`${failed} failed`);
  throw new Error("picks tests failed");
}
