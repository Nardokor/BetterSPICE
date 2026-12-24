// Where the cached static layer of the schematic (symbols, labels: editor.ts draw) lands on the canvas in a frame.
// Pure (no DOM) so the tests in ui/tests load it in Node.

export interface LayerView { ox: number; oy: number; scale: number }

export interface BlitPlacement {
  /** true: the zoom differs from the layer's, the layer is drawn scaled with the exact view (a zoom gesture) */
  scaled: boolean;
  /** source offset into the overscanned layer, whole device px (unscaled only) */
  sx: number; sy: number;
  /** the view origin (css px) the blitted layer shows. Everything else of the frame (the GPU wires, grid, junctions and
   *  dots, the Canvas2D overlays) is drawn at this origin so it lines up with the symbols to the device pixel. */
  ox: number; oy: number;
}

/** The cached layer was rendered at `layer` with `margin` css px of overscan on every side; the view is now at
 *  `ox`, `oy`, `scale`; `dpr` device px per css px. A pan inside the margin copies the layer at a whole-pixel offset
 *  (a fractional one would resample it blurry), so the symbols show the view rounded to the device pixel: up to half
 *  a device px off the exact view, a different amount every frame of a pan with a fractional scale factor, a trackpad
 *  or a CSS zoom. Drawing the wires at the exact view made them slide against the pins they end on while panning. */
export function blitPlacement(ox: number, oy: number, scale: number, layer: LayerView, margin: number, dpr: number): BlitPlacement {
  if (scale !== layer.scale) return { scaled: true, sx: 0, sy: 0, ox, oy };
  const sx = Math.round((margin - (ox - layer.ox)) * dpr), sy = Math.round((margin - (oy - layer.oy)) * dpr);
  return { scaled: false, sx, sy, ox: layer.ox + margin - sx / dpr, oy: layer.oy + margin - sy / dpr };
}
