/** Folders narrower or shorter than this (px) are too small to show as the hover outline. */
export const MIN_OUTLINE_SIDE = 24;

/**
 * The folder box to outline when hovering an item in `folder`: that folder, or the
 * nearest folder above it whose box is at least `minSide` px on both sides. Returns 0
 * (the view's own folder, meaning no outline) when none below the view is big enough.
 */
export function outlineFolder(rects: Float32Array, parents: Uint32Array, folder: number, minSide: number): number {
  let f = folder;
  while (f > 0 && f < parents.length && (rects[f * 4 + 2] < minSide || rects[f * 4 + 3] < minSide)) f = parents[f];
  return f > 0 && f < parents.length ? f : 0;
}
