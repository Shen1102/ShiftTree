// Treemap colours (feature 2.5): OKLab maths (Björn Ottosson, 2020), the standard
// palette, the same palette evened out to one lightness, and a colour-blind-safe one.
// Colour-blindness simulation: Machado, Oliveira and Fernandes (2009), severity 1.

export type Lab = [number, number, number];
export interface Swatch {
  name: string;
  color: string;
  /** Other, System and Unknown space: kept neutral, never evened out. */
  grey?: boolean;
}

const toLinear = (c: number) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const toGamma = (c: number) => (c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055);

function linearToOklab([r, g, b]: [number, number, number]): Lab {
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

function oklabToLinear([L, a, b]: Lab): [number, number, number] {
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ];
}

/** OKLab of an sRGB colour with channels 0–1. */
export const toOklab = (rgb: [number, number, number]): Lab => linearToOklab(rgb.map(toLinear) as [number, number, number]);

function hexToRgb(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16);
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

export const hexToOklab = (hex: string): Lab => toOklab(hexToRgb(hex));

const inGamut = (rgb: number[]) => rgb.every((c) => c >= -1e-4 && c <= 1 + 1e-4);

export function oklabToHex(lab: Lab): string {
  const rgb = oklabToLinear(lab).map((c) => Math.round(toGamma(Math.min(1, Math.max(0, c))) * 255));
  return "#" + rgb.map((c) => c.toString(16).padStart(2, "0")).join("");
}

/** The hue angle in degrees, 0–360. */
export const hueOf = ([, a, b]: Lab) => ((Math.atan2(b, a) * 180) / Math.PI + 360) % 360;

export const deltaE = (p: Lab, q: Lab) => Math.hypot(p[0] - q[0], p[1] - q[1], p[2] - q[2]);

/** `hex` at OKLab lightness `L`, same hue, with chroma reduced only as far as sRGB needs. */
export function withLightness(hex: string, L: number): string {
  const [, a, b] = hexToOklab(hex);
  const c = Math.hypot(a, b);
  const h = Math.atan2(b, a);
  let lo = 0;
  let hi = c;
  for (let i = 0; i < 30; i++) {
    const mid = (lo + hi) / 2;
    if (inGamut(oklabToLinear([L, mid * Math.cos(h), mid * Math.sin(h)]))) lo = mid;
    else hi = mid;
  }
  return oklabToHex([L, lo * Math.cos(h), lo * Math.sin(h)]);
}

/** Machado et al. (2009) simulation matrices at full severity, for linear RGB. */
export const CVD = {
  protanopia: [
    [0.152286, 1.052583, -0.204868],
    [0.114503, 0.786281, 0.099216],
    [-0.003882, -0.048116, 1.051998],
  ],
  deuteranopia: [
    [0.367322, 0.860646, -0.227968],
    [0.280085, 0.672501, 0.047413],
    [-0.01182, 0.04294, 0.968881],
  ],
  tritanopia: [
    [1.255528, -0.076749, -0.178779],
    [-0.078411, 0.930809, 0.147602],
    [0.004733, 0.691367, 0.3039],
  ],
};

/** How `hex` looks with the given colour blindness, in OKLab. */
export function simulate(hex: string, kind: keyof typeof CVD): Lab {
  const lin = hexToRgb(hex).map(toLinear);
  const m = CVD[kind];
  const out = m.map((row) => Math.min(1, Math.max(0, row[0] * lin[0] + row[1] * lin[1] + row[2] * lin[2])));
  return linearToOklab(out as [number, number, number]);
}

/** In `treemap::Group` order; the drawing code indexes these by group number. */
export const STANDARD: Swatch[] = [
  { name: "Other", color: "#8b8d98", grey: true },
  { name: "Video", color: "#e5484d" },
  { name: "Audio", color: "#f76b15" },
  { name: "Images", color: "#ffc53d" },
  { name: "Archives", color: "#ab4aba" },
  { name: "Disk images & VMs", color: "#6e56cf" },
  { name: "Programs & libraries", color: "#3e63dd" },
  { name: "Code", color: "#12a594" },
  { name: "Documents", color: "#e93d82" },
  { name: "Text & data", color: "#46a758" },
  { name: "Game assets", color: "#00a2c7" },
  { name: "System", color: "#a18072", grey: true },
  { name: "Unknown space", color: "#6f6f6f", grey: true },
];

/** OKLab lightness the evened-out colours share. */
export const EVEN_LIGHTNESS = 0.66;

export const EVEN: Swatch[] = STANDARD.map((s) => (s.grey ? s : { ...s, color: withLightness(s.color, EVEN_LIGHTNESS) }));

/** Paul Tol's "muted" scheme for nine main types, Okabe–Ito orange for the tenth
 * (Tol's has nine colours); greys of clearly different lightness. */
export const BLIND: Swatch[] = [
  { name: "Other", color: "#9a9a9a", grey: true },
  { name: "Video", color: "#cc6677" },
  { name: "Audio", color: "#ddcc77" },
  { name: "Images", color: "#999933" },
  { name: "Archives", color: "#882255" },
  { name: "Disk images & VMs", color: "#aa4499" },
  { name: "Programs & libraries", color: "#88ccee" },
  { name: "Code", color: "#44aa99" },
  { name: "Documents", color: "#332288" },
  { name: "Text & data", color: "#117733" },
  { name: "Game assets", color: "#e69f00" },
  { name: "System", color: "#c8c8c8", grey: true },
  { name: "Unknown space", color: "#5e5e5e", grey: true },
];
