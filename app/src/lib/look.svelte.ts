// Treemap or sunburst, and how it looks (feature 2.5): shading style and colour palette, remembered.
import { BLIND, EVEN, type Swatch } from "./colours";

export type Shading = "classic" | "flat" | "soft" | "contrast";
export type Colours = "standard" | "blind";
export type View = "treemap" | "sunburst";

export const VIEWS: Record<View, string> = { treemap: "Treemap", sunburst: "Sunburst" };

/** Light = ambient + diffuse × (cushion facing the light); edges darken by `edge`. */
export interface ShadingParams {
  label: string;
  ambient: number;
  diffuse: number;
  /** Brightness kept on the line between tiles (0 black, 1 no line). */
  edge: number;
  /** Width of that line in device pixels. */
  edgeWidth: number;
}

export const SHADINGS: Record<Shading, ShadingParams> = {
  classic: { label: "Classic", ambient: 0.32, diffuse: 0.78, edge: 0.45, edgeWidth: 1 },
  flat: { label: "Flat", ambient: 0.9, diffuse: 0, edge: 0.45, edgeWidth: 1 },
  soft: { label: "Soft", ambient: 0.55, diffuse: 0.5, edge: 0.6, edgeWidth: 1 },
  contrast: { label: "High contrast", ambient: 0.2, diffuse: 0.95, edge: 0.15, edgeWidth: 2 },
};

export const COLOURS: Record<Colours, { label: string; palette: Swatch[] }> = {
  standard: { label: "Standard", palette: EVEN },
  blind: { label: "Colour-blind safe", palette: BLIND },
};

const pick = <T extends string>(key: string, options: Record<T, unknown>, fallback: T): T => {
  const v = localStorage.getItem(key);
  return v != null && v in options ? (v as T) : fallback;
};

export const look = $state({
  view: pick<View>("map.view", VIEWS, "treemap"),
  shading: pick<Shading>("treemap.shading", SHADINGS, "classic"),
  colours: pick<Colours>("treemap.colours", COLOURS, "standard"),
  /** Animate zooming and the size switch (off as well when Windows' animations are). */
  animate: localStorage.getItem("treemap.animate") !== "0",
  /** Hatch the space ShiftTree could free (feature 2.4). */
  hatch: localStorage.getItem("treemap.hatch") !== "0",
});

$effect.root(() => {
  $effect(() => localStorage.setItem("map.view", look.view));
  $effect(() => localStorage.setItem("treemap.shading", look.shading));
  $effect(() => localStorage.setItem("treemap.colours", look.colours));
  $effect(() => localStorage.setItem("treemap.animate", look.animate ? "1" : "0"));
  $effect(() => localStorage.setItem("treemap.hatch", look.hatch ? "1" : "0"));
});

/** Whether to animate now: the user's choice, unless the system asks for less motion. */
export const animating = (): boolean => look.animate && !matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The palette in use, in `treemap::Group` order. */
export const palette = (): Swatch[] => COLOURS[look.colours].palette;
