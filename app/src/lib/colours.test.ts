// Run with `pnpm test`. T1–T3 of the treemap colours round (feature 2.5).
import { BLIND, CVD, deltaE, EVEN, hexToOklab, hueOf, oklabToHex, simulate, STANDARD, toOklab } from "./colours.js";

let failed = 0;
function check(name: string, ok: boolean, detail = "") {
  if (ok) console.log(`ok   ${name}`);
  else {
    failed++;
    console.log(`FAIL ${name} ${detail}`);
  }
}
const near = (a: number, b: number, e: number) => Math.abs(a - b) <= e;

// T1: OKLab against Björn Ottosson's published values.
const refs: [string, [number, number, number], [number, number, number]][] = [
  ["white", [1, 1, 1], [1.0, 0.0, 0.0]],
  ["black", [0, 0, 0], [0.0, 0.0, 0.0]],
  ["red", [1, 0, 0], [0.62796, 0.22486, 0.12585]],
  ["green", [0, 1, 0], [0.86644, -0.23389, 0.1795]],
  ["blue", [0, 0, 1], [0.45201, -0.03246, -0.31153]],
];
for (const [name, rgb, want] of refs) {
  const got = toOklab(rgb);
  check(`OKLab of ${name}`, got.every((v, i) => near(v, want[i], 0.0005)), `got ${got.map((v) => v.toFixed(5))}`);
}
const back = oklabToHex(hexToOklab("#3e63dd"));
check("hex survives OKLab and back", back === "#3e63dd", `got ${back}`);

// T2: the evened-out colours share one lightness and keep their hue.
const hues = STANDARD.filter((c) => !c.grey);
const lights = EVEN.filter((c) => !c.grey).map((c) => hexToOklab(c.color)[0]);
const target = lights[0];
check("even colours share one lightness", lights.every((l) => near(l, target, 0.02)), `got ${lights.map((l) => l.toFixed(3))}`);
for (let i = 0; i < hues.length; i++) {
  const before = hueOf(hexToOklab(hues[i].color));
  const after = hueOf(hexToOklab(EVEN.filter((c) => !c.grey)[i].color));
  const diff = Math.abs(((after - before + 540) % 360) - 180);
  check(`${hues[i].name} keeps its hue`, diff <= 3, `moved ${diff.toFixed(1)}°`);
}
check("greys stay as they were", EVEN.filter((c) => c.grey).every((c, i) => c.color === STANDARD.filter((s) => s.grey)[i].color));

// T3: the colour-blind palette stays distinct under each simulated colour blindness,
// and the standard one does not (so the test can tell them apart).
const MIN = 0.05;
function worstPair(palette: { name: string; color: string; grey?: boolean }[], kind: keyof typeof CVD) {
  const main = palette.filter((c) => !c.grey).map((c) => ({ name: c.name, lab: simulate(c.color, kind) }));
  let worst = { d: Infinity, pair: "" };
  for (let i = 0; i < main.length; i++)
    for (let j = i + 1; j < main.length; j++) {
      const d = deltaE(main[i].lab, main[j].lab);
      if (d < worst.d) worst = { d, pair: `${main[i].name} / ${main[j].name}` };
    }
  return worst;
}
let standardFails = false;
for (const kind of Object.keys(CVD) as (keyof typeof CVD)[]) {
  const w = worstPair(BLIND, kind);
  check(`colour-blind palette is distinct for ${kind}`, w.d >= MIN, `${w.pair}: ${w.d.toFixed(3)}`);
  if (worstPair(STANDARD, kind).d < MIN) standardFails = true;
}
check("the standard palette fails at least one simulation", standardFails);
const greys = BLIND.filter((c) => c.grey).map((c) => hexToOklab(c.color)[0]);
check(
  "colour-blind greys differ clearly in lightness",
  greys.every((l, i) => greys.every((m, j) => i === j || Math.abs(l - m) >= 0.08)),
  `got ${greys.map((l) => l.toFixed(3))}`,
);
check("all palettes have 13 colours", [STANDARD, EVEN, BLIND].every((p) => p.length === 13));

if (failed) {
  console.log(`${failed} failed`);
  throw new Error("colour tests failed");
}
