// Run with `pnpm test`. How often a Live Update looks for changes, and when it gives up.
import { pace, SOON_MS, START } from "./live.js";

let failed = 0;
function expect(name: string, got: unknown, want: unknown) {
  if (JSON.stringify(got) === JSON.stringify(want)) console.log(`ok   ${name}`);
  else {
    failed++;
    console.log(`FAIL ${name}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
  }
}

expect("quick looks come every ten seconds", pace(START, { state: "same" }, 200).wait, SOON_MS);
expect("slow ones seldom", pace(START, { state: "ready" }, 3_000).wait, 60_000);
expect("but at least every five minutes", pace(START, { state: "ready" }, 60_000).wait, 300_000);

const why = { state: "failed", reason: "why" } as const;
const twice = pace(pace(START, why, 10), why, 10);
expect("two failures are not the end", twice.stopped, null);
expect("three in a row are, with the reason", pace(twice, why, 10).stopped, "why");
expect("any answer between starts the count again", pace(pace(twice, { state: "later" }, 10), why, 10).stopped, null);

if (failed) {
  console.log(`${failed} failed`);
  throw new Error("live tests failed");
}
