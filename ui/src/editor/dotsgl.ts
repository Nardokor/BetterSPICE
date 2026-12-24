// Current dots on the GPU (New live look). A second WebGL2 canvas sits ABOVE the Canvas2D schematic (the dots are drawn over
// the symbols, as before) and holds nothing else, so a dot tick redraws this one small canvas and the heavy Canvas2D layer is
// left alone. One instance per straight piece of a wire or a part lead: static data (the piece, which dots it owns, the part
// body gap) uploaded when the sheet changes, two floats per piece per tick (the phase of the dots, the size bin of the current).
// The fragment shader finds the nearest dot of the piece (dots sit DOT_SPACING apart from the phase) and shades the same
// round-capped dash the Canvas2D version strokes: an outline stroke and a core stroke (looks.ts dotShape). The Canvas2D
// code (Editor.drawNewDots) stays the fallback when WebGL2 is missing or lost, in the Classic look, and in the energy view.
import { shader, program } from './gl';
import type { Geometry } from './geometry';
import { DOT_SPACING, DOT_BINS, I_MIN, dotBin } from './looks';
import type { BscDoc } from '../engine/types';

/** the dot pieces of a sheet: static attributes and where each piece takes its phase and current from */
export interface DotSegs {
  n: number;
  /** per piece, 9 floats: ax, ay, bx, by (world px), lo, hi (the arc range whose dots it owns), skip0, skip1, s0 (arc length at its start) */
  data: Float32Array;
  /** wire index or -1 */
  wire: Int32Array;
  /** lead pieces: the dot path (its running position) and the part index into the frame's pin currents */
  path: ({ pos: number; pin: number } | null)[];
  part: Int32Array;
}

const EPS = 1e-4;

export function buildDotSegs(doc: BscDoc, geo: Geometry, G: number): DotSegs {
  const rows: number[][] = [], wire: number[] = [], path: ({ pos: number; pin: number } | null)[] = [], part: number[] = [];
  doc.wires.forEach((w, i) => {
    const ax = w[0] * G, ay = w[1] * G, bx = w[2] * G, by = w[3] * G;
    const len = Math.hypot(bx - ax, by - ay);
    if (len < 1) return;
    rows.push([ax, ay, bx, by, -EPS, len, 1, 0, 0]);
    wire.push(i); path.push(null); part.push(-1);
  });
  for (const g of geo.parts) {
    for (const dp of g.dots) {
      const pts = dp.pts, nseg = pts.length / 2 - 1;
      let s0 = 0;
      for (let k = 0; k < nseg; k++) {
        const ax = pts[k * 2], ay = pts[k * 2 + 1], bx = pts[k * 2 + 2], by = pts[k * 2 + 3];
        const L = Math.hypot(bx - ax, by - ay);
        // ownership of a dot at the joint: the piece before owns up to joint + EPS, the piece after beyond it (never both)
        const lo = k === 0 ? -EPS : s0 + EPS, hi = k === nseg - 1 ? dp.len : s0 + L + EPS;
        rows.push([ax, ay, bx, by, lo, hi, dp.skip ? dp.skip[0] : 1, dp.skip ? dp.skip[1] : 0, s0]);
        wire.push(-1); path.push(dp); part.push(g.idx);
        s0 += L;
      }
    }
  }
  const n = rows.length, data = new Float32Array(n * 9);
  rows.forEach((r, i) => data.set(r, i * 9));
  return { n, data, wire: Int32Array.from(wire), path, part: Int32Array.from(part) };
}

const VS = `#version 300 es
layout(location=0) in vec2 corner;
layout(location=1) in vec4 aSeg;
layout(location=2) in vec4 aRange;
layout(location=3) in float aS0;
layout(location=4) in vec2 aDyn;     // phase (world px), size bin (< 0: no dots)
uniform vec3 view;                   // scale (device px per world px), ox, oy (device px)
uniform vec2 res;
out float vU; out float vV;
flat out float vPhase; flat out float vBin; flat out vec4 vRange;
void main() {
  if (aDyn.y < 0.0) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); vU = 0.0; vV = 0.0; vPhase = 0.0; vBin = 0.0; vRange = vec4(0.0); return; }
  vec2 p0 = aSeg.xy, d = aSeg.zw - aSeg.xy;
  float L = length(d);
  vec2 t = L > 1e-6 ? d / L : vec2(1.0, 0.0);
  vec2 n = vec2(-t.y, t.x);
  float m = 1.5 / view.x;
  float pad = 8.5 + m, wide = 3.0 + m;
  float u = mix(-pad, L + pad, corner.x);
  float v = (corner.y * 2.0 - 1.0) * wide;
  vec2 w = p0 + t * u + n * v;
  vec2 p = w * view.x + view.yz;
  vU = u + aS0; vV = v; vPhase = aDyn.x; vBin = aDyn.y; vRange = aRange;
  gl_Position = vec4(p.x / res.x * 2.0 - 1.0, 1.0 - p.y / res.y * 2.0, 0.0, 1.0);
}`;

const FS = `#version 300 es
precision highp float;
in float vU; in float vV;
flat in float vPhase; flat in float vBin; flat in vec4 vRange;
uniform float scale;                 // device px per world px
uniform vec3 core; uniform vec3 edge;
out vec4 o;
void main() {
  float lvl = vBin / ${(DOT_BINS - 1).toFixed(1)};
  float width = 3.4, len = 3.4 + 10.6 * lvl, alpha = 0.45 + 0.55 * lvl;
  float hl = max(0.0, (len - width) * 0.5) + 0.01;
  float ctr = vPhase + floor((vU - vPhase) / ${DOT_SPACING.toFixed(1)} + 0.5) * ${DOT_SPACING.toFixed(1)};
  if (!(ctr > vRange.x && ctr < vRange.y)) discard;
  if (ctr > vRange.z && ctr < vRange.w) discard;
  float dx = max(abs(vU - ctr) - hl, 0.0);
  float d = length(vec2(dx, vV)) * scale;
  float aO = clamp((width + 1.8) * 0.5 * scale + 0.5 - d, 0.0, 1.0) * min(1.0, alpha + 0.3);
  float aC = clamp(width * 0.5 * scale + 0.5 - d, 0.0, 1.0) * alpha;
  float a = aC + aO * (1.0 - aC);
  if (a <= 0.0) discard;
  o = vec4(core * aC + edge * aO * (1.0 - aC), a);
}`;

const hex = (s: string) => [1, 3, 5].map(i => parseInt(s.slice(i, i + 2), 16) / 255);

export class DotLayer {
  readonly canvas: HTMLCanvasElement;
  private gl: WebGL2RenderingContext;
  private prog!: WebGLProgram;
  private quad!: WebGLBuffer;
  private stat!: WebGLBuffer;
  private dyn!: WebGLBuffer;
  private vao!: WebGLVertexArrayObject;
  private u = new Map<string, WebGLUniformLocation | null>();
  private n = 0;
  private cap = 0;
  private key: unknown[] = [];
  private segs: DotSegs | null = null;
  lost = false;
  /** the canvas holds dots now (so an empty frame must clear it) */
  private inked = false;
  /** the canvas element is shown (an empty layer is also hidden, not only cleared: see clear) */
  private shown = true;

  static create(host: HTMLElement, after: Element, onLost: () => void): DotLayer | null {
    if (typeof location !== 'undefined' && /[?&]gldots=0/.test(location.search)) return null;
    const c = document.createElement('canvas');
    c.className = 'bs-gl bs-gl-dots';
    c.setAttribute('aria-hidden', 'true');
    c.style.pointerEvents = 'none';
    const gl = c.getContext('webgl2', { powerPreference: 'high-performance', antialias: false, alpha: true, depth: false, stencil: false, premultipliedAlpha: true, preserveDrawingBuffer: false });
    if (!gl) return null;
    try {
      const s = new DotLayer(c, gl, onLost);
      host.insertBefore(c, after.nextSibling);
      return s;
    } catch (e) {
      console.error('WebGL2 dot layer disabled:', e);
      return null;
    }
  }

  private constructor(canvas: HTMLCanvasElement, gl: WebGL2RenderingContext, onLost: () => void) {
    this.canvas = canvas; this.gl = gl;
    canvas.addEventListener('webglcontextlost', e => { e.preventDefault(); this.lost = true; onLost(); });
    canvas.addEventListener('webglcontextrestored', () => { try { this.init(); this.lost = false; onLost(); } catch (e) { console.error(e); } });
    this.init();
  }

  private init() {
    const gl = this.gl;
    this.prog = program(gl, VS, FS);
    this.u.clear();
    this.key = []; this.segs = null; this.n = 0; this.cap = 0; this.inked = false;
    this.quad = gl.createBuffer()!;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.quad);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW);
    this.stat = gl.createBuffer()!;
    this.dyn = gl.createBuffer()!;
    this.vao = gl.createVertexArray()!;
    gl.bindVertexArray(this.vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.quad);
    gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.stat);
    gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 4, gl.FLOAT, false, 36, 0); gl.vertexAttribDivisor(1, 1);
    gl.enableVertexAttribArray(2); gl.vertexAttribPointer(2, 4, gl.FLOAT, false, 36, 16); gl.vertexAttribDivisor(2, 1);
    gl.enableVertexAttribArray(3); gl.vertexAttribPointer(3, 1, gl.FLOAT, false, 36, 32); gl.vertexAttribDivisor(3, 1);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.dyn);
    gl.enableVertexAttribArray(4); gl.vertexAttribPointer(4, 2, gl.FLOAT, false, 0, 0); gl.vertexAttribDivisor(4, 1);
    gl.bindVertexArray(null);
  }

  private loc(name: string) {
    if (!this.u.has(name)) this.u.set(name, this.gl.getUniformLocation(this.prog, name));
    return this.u.get(name)!;
  }

  resize(w: number, h: number) {
    if (this.canvas.width !== w || this.canvas.height !== h) { this.canvas.width = w; this.canvas.height = h; this.inked = false; }
  }

  /** The pieces of the sheet; rebuilt only when the wires or the geometry change. */
  setSegs(doc: BscDoc, geo: Geometry, grid: number): DotSegs {
    if (this.segs && this.key[0] === doc.wires && this.key[1] === geo) return this.segs;
    const s = buildDotSegs(doc, geo, grid), gl = this.gl;
    gl.bindBuffer(gl.ARRAY_BUFFER, this.stat);
    gl.bufferData(gl.ARRAY_BUFFER, s.data, gl.STATIC_DRAW);
    if (this.cap < s.n) { this.cap = s.n; gl.bindBuffer(gl.ARRAY_BUFFER, this.dyn); gl.bufferData(gl.ARRAY_BUFFER, this.cap * 8, gl.DYNAMIC_DRAW); }
    this.n = s.n; this.key = [doc.wires, geo]; this.segs = s;
    return s;
  }

  /** Draw: dyn = phase, bin per piece (bin < 0: none). core / edge: '#rrggbb'. */
  draw(view: { scale: number; ox: number; oy: number; dpr: number }, dyn: Float32Array, any: boolean, core: string, edge: string) {
    if (this.lost) return;
    const gl = this.gl, W = this.canvas.width, H = this.canvas.height;
    if (!any || !this.n) { this.clear(); return; }
    gl.viewport(0, 0, W, H);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    const S = view.scale * view.dpr;
    gl.useProgram(this.prog);
    gl.uniform3f(this.loc('view'), S, view.ox * view.dpr, view.oy * view.dpr);
    gl.uniform2f(this.loc('res'), W, H);
    gl.uniform1f(this.loc('scale'), S);
    const c = hex(core), e = hex(edge);
    gl.uniform3f(this.loc('core'), c[0], c[1], c[2]);
    gl.uniform3f(this.loc('edge'), e[0], e[1], e[2]);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.dyn);
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, dyn, 0, this.n * 2);
    gl.bindVertexArray(this.vao);
    gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, this.n);
    gl.bindVertexArray(null);
    this.inked = true;
    this.show(true);
  }

  /** Empty the layer: clear the canvas (once; nothing to do when it is empty already) and hide the element.
   *  The hide is what takes the dots off the screen. Below the dot zoom (Editor.draw, scale 0.3) this canvas gets one
   *  clear and then nothing at all until the view is zoomed back in, so the dots leaving the screen hung on one lone
   *  gl.clear being repainted by the webview's compositor (reported on Linux: the last dots stayed on screen, frozen,
   *  with the schematic zoomed out under them, until a zoom back in drew the layer again). A hidden element shows
   *  nothing, whatever its drawing buffer holds. */
  clear() {
    this.show(false);
    if (this.lost || !this.inked) return;
    const gl = this.gl;
    gl.viewport(0, 0, this.canvas.width, this.canvas.height);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    this.inked = false;
  }

  /** Whether the layer is on screen now (false once cleared, true once dots are drawn). */
  get visible() { return this.shown; }

  private show(on: boolean) {
    if (this.shown === on) return;
    this.shown = on;
    this.canvas.style.visibility = on ? '' : 'hidden';
  }

  destroy() {
    const ext = this.gl.getExtension('WEBGL_lose_context');
    this.canvas.remove();
    try { ext?.loseContext(); } catch { /* gone */ }
  }
}

/** The per-tick data of the pieces: phase of the dots (the running position modulo the spacing) and the size bin of the
 *  current, -1 where no dot is drawn (|I| <= I_MIN). `bins` is refilled only when `fresh` (a new frame). */
export function fillDyn(s: DotSegs, f: { wireI: ArrayLike<number>; pinI: ArrayLike<number>[] }, wirePos: Float64Array, dyn: Float32Array, bins: Float32Array, fresh: boolean): boolean {
  let any = false;
  const S2 = DOT_SPACING;
  if (fresh) {
    for (let j = 0; j < s.n; j++) {
      const wi = s.wire[j];
      let cur: number;
      if (wi >= 0) cur = f.wireI[wi];
      else { const pi = f.pinI[s.part[j]]; cur = pi ? pi[s.path[j]!.pin] : 0; }
      bins[j] = Math.abs(cur) > I_MIN ? dotBin(cur) : -1;
    }
  }
  for (let j = 0; j < s.n; j++) {
    const b = bins[j];
    dyn[2 * j + 1] = b;
    if (b < 0) continue;
    any = true;
    const wi = s.wire[j], pos = wi >= 0 ? wirePos[wi] : s.path[j]!.pos;
    dyn[2 * j] = ((pos % S2) + S2) % S2;
  }
  return any;
}
