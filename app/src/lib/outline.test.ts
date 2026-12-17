// Run with `pnpm test`. The hover outline must go up to a folder that is big enough
// to see; the view's own folder (index 0) means no outline.
import { outlineFolder } from "./outline.js";

const NO_PARENT = 0xffffffff;
// Folder boxes as x, y, w, h: 0 the view, 1 a big folder, 2 a small one inside it,
// 3 a tiny one inside that, 4 a tiny one straight under the view.
const rects = new Float32Array([0, 0, 800, 400, 0, 0, 400, 400, 10, 10, 30, 30, 12, 12, 4, 4, 600, 10, 5, 5]);
const parents = new Uint32Array([NO_PARENT, 0, 1, 2, 0]);

let failed = 0;
function expect(name: string, got: number, want: number) {
  if (got === want) console.log(`ok   ${name}`);
  else {
    failed++;
    console.log(`FAIL ${name}: got ${got}, want ${want}`);
  }
}

expect("a folder big enough keeps its own outline", outlineFolder(rects, parents, 2, 24), 2);
expect("a tiny folder moves up to the nearest visible one", outlineFolder(rects, parents, 3, 24), 2);
expect("a narrow folder counts as too small", outlineFolder(rects, parents, 2, 40), 1);
expect("a tiny folder under the view gives no outline", outlineFolder(rects, parents, 4, 24), 0);
expect("the view itself gives no outline", outlineFolder(rects, parents, 0, 24), 0);

if (failed) {
  console.log(`${failed} failed`);
  throw new Error("outline tests failed");
}
