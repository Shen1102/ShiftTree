// Decodes the treemap layout sent by Rust (crates/treemap/src/wire.rs) and draws it
// with WebGL2: one instanced draw call, cushion shading in the fragment shader
// (docs/adr/0005). Byte offsets must match wire.rs; its test pins them.

import { STANDARD, type Swatch } from "./colours";
import type { ShadingParams } from "./look.svelte";

export const HEADER_BYTES = 16;
export const TILE_BYTES = 52;
export const FOLDER_BYTES = 24;

export const KIND_FILE = 0;
export const KIND_MORE = 1;
export const KIND_UNKNOWN = 2;

/** One colour per file-type group, indexed by the group number from Rust. */
/** Group names in `treemap::Group` order; colours come from the palette in use (look.svelte.ts). */
export const GROUPS: { name: string }[] = STANDARD.map(({ name }) => ({ name }));

export interface MapData {
  buffer: ArrayBuffer;
  tileCount: number;
  folderCount: number;
  /** x, y, w, h per tile. */
  rects: Float32Array;
  ids: Uint32Array;
  parents: Uint32Array;
  counts: Uint32Array;
  groups: Uint8Array;
  kinds: Uint8Array;
  sizes: Float32Array;
  /** x, y, w, h per folder box. */
  folderRects: Float32Array;
  folderIds: Uint32Array;
  folderParents: Uint32Array;
  labels: { tile: number; name: string }[];
  /** Tile indexes per 32 px grid cell, for hit-testing. */
  grid: { cols: number; rows: number; cells: number[][] };
}

const CELL = 32;

export function decode(buffer: ArrayBuffer, width: number, height: number): MapData {
  const v = new DataView(buffer);
  const magic = String.fromCharCode(v.getUint8(0), v.getUint8(1), v.getUint8(2), v.getUint8(3));
  if (magic !== "STM1") throw new Error("Unexpected treemap data");
  const n = v.getUint32(4, true);
  const m = v.getUint32(8, true);
  const k = v.getUint32(12, true);
  const rects = new Float32Array(n * 4);
  const ids = new Uint32Array(n);
  const parents = new Uint32Array(n);
  const counts = new Uint32Array(n);
  const groups = new Uint8Array(n);
  const kinds = new Uint8Array(n);
  const sizes = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const at = HEADER_BYTES + i * TILE_BYTES;
    for (let c = 0; c < 4; c++) rects[i * 4 + c] = v.getFloat32(at + c * 4, true);
    ids[i] = v.getUint32(at + 32, true);
    parents[i] = v.getUint32(at + 36, true);
    counts[i] = v.getUint32(at + 40, true);
    groups[i] = v.getUint8(at + 44);
    kinds[i] = v.getUint8(at + 46);
    sizes[i] = v.getFloat32(at + 48, true);
  }
  const fBase = HEADER_BYTES + n * TILE_BYTES;
  const folderRects = new Float32Array(m * 4);
  const folderIds = new Uint32Array(m);
  const folderParents = new Uint32Array(m);
  for (let i = 0; i < m; i++) {
    const at = fBase + i * FOLDER_BYTES;
    for (let c = 0; c < 4; c++) folderRects[i * 4 + c] = v.getFloat32(at + c * 4, true);
    folderIds[i] = v.getUint32(at + 16, true);
    folderParents[i] = v.getUint32(at + 20, true);
  }
  const text = new TextDecoder();
  const labels: { tile: number; name: string }[] = [];
  let at = fBase + m * FOLDER_BYTES;
  for (let i = 0; i < k; i++) {
    const tile = v.getUint32(at, true);
    const len = v.getUint16(at + 4, true);
    labels.push({ tile, name: text.decode(new Uint8Array(buffer, at + 6, len)) });
    at += 6 + len;
  }

  const cols = Math.max(1, Math.ceil(width / CELL));
  const rows = Math.max(1, Math.ceil(height / CELL));
  const cells: number[][] = Array.from({ length: cols * rows }, () => []);
  for (let i = 0; i < n; i++) {
    const [x, y, w, h] = rects.subarray(i * 4, i * 4 + 4);
    if (w <= 0 || h <= 0) continue;
    const c0 = Math.max(0, Math.floor(x / CELL));
    const c1 = Math.min(cols - 1, Math.floor((x + w) / CELL));
    const r0 = Math.max(0, Math.floor(y / CELL));
    const r1 = Math.min(rows - 1, Math.floor((y + h) / CELL));
    for (let r = r0; r <= r1; r++) for (let c = c0; c <= c1; c++) cells[r * cols + c].push(i);
  }
  return {
    buffer,
    tileCount: n,
    folderCount: m,
    rects,
    ids,
    parents,
    counts,
    groups,
    kinds,
    sizes,
    folderRects,
    folderIds,
    folderParents,
    labels,
    grid: { cols, rows, cells },
  };
}

/** The tile under (x, y) in CSS px, or -1. */
export function tileAt(d: MapData, x: number, y: number): number {
  const c = Math.floor(x / CELL);
  const r = Math.floor(y / CELL);
  if (c < 0 || r < 0 || c >= d.grid.cols || r >= d.grid.rows) return -1;
  for (const i of d.grid.cells[r * d.grid.cols + c]) {
    const tx = d.rects[i * 4];
    const ty = d.rects[i * 4 + 1];
    if (x >= tx && y >= ty && x < tx + d.rects[i * 4 + 2] && y < ty + d.rects[i * 4 + 3]) return i;
  }
  return -1;
}

const VERTEX = `#version 300 es
in vec2 a_corner;
in vec4 a_rect;    // the rectangle the tile record has (and its cushion is for)
in vec4 a_other;   // the other end of its move: where it starts (enter) or goes (exit)
in float a_fade;   // 1: nothing to grow from, so it fades in
in vec4 a_cushion;
in vec3 a_style; // group, kind, marks (bit 0 matched, bit 1 reclaimable)
uniform vec2 u_size;
uniform float u_mix;   // 0 at a_other, 1 at a_rect
uniform float u_alpha; // the layer's opacity
uniform float u_enter; // 1 for the arriving layer: fading tiles follow u_mix
out vec2 v_pos;
out vec2 v_cpos;
out vec4 v_rect;
out vec4 v_cushion;
out float v_alpha;
flat out int v_group;
flat out int v_kind;
flat out int v_matched;
flat out int v_reclaim;
void main() {
  vec4 r = mix(a_other, a_rect, u_mix);
  vec2 p = r.xy + a_corner * r.zw;
  v_pos = p;
  v_cpos = a_rect.xy + a_corner * a_rect.zw; // the same point on the record's cushion
  v_rect = r;
  v_cushion = a_cushion;
  v_alpha = u_alpha * (u_enter > 0.5 && a_fade > 0.5 ? u_mix : 1.0);
  v_group = int(a_style.x);
  v_kind = int(a_style.y);
  int marks = int(a_style.z);
  v_matched = marks & 1;
  v_reclaim = (marks >> 1) & 1;
  vec2 clip = p / u_size * 2.0 - 1.0;
  gl_Position = vec4(clip.x, -clip.y, 0.0, 1.0);
}`;

const FRAGMENT = `#version 300 es
precision highp float;
in vec2 v_pos;
in vec2 v_cpos;
in vec4 v_rect;
in vec4 v_cushion;
in float v_alpha;
flat in int v_group;
flat in int v_kind;
flat in int v_matched;
flat in int v_reclaim;
uniform vec3 u_palette[13];
uniform float u_hatch; // 1: hatch reclaimable space
uniform vec4 u_focus; // the hovered item's folder; w = 0 when none
uniform float u_px;   // one device pixel in CSS px
uniform vec4 u_shade; // ambient, diffuse, edge brightness, edge width (device px)
out vec4 color;
const vec3 LIGHT = normalize(vec3(-1.0, -1.0, 6.0));
void main() {
  float nx = -(2.0 * v_cushion.y * v_cpos.x + v_cushion.x);
  float ny = -(2.0 * v_cushion.w * v_cpos.y + v_cushion.z);
  float diffuse = max(0.0, dot(normalize(vec3(nx, ny, 1.0)), LIGHT));
  float light = u_shade.x + u_shade.y * diffuse;
  vec3 base = u_palette[v_group];
  if (v_kind == 1) base = mix(base, vec3(0.45), 0.6); // smaller items: muted
  // Filtered out by the Types panel: dull grey.
  if (v_matched == 0) base = vec3(0.24);
  vec3 c = base * light;
  // Reclaimable space: diagonal stripes, light on dark tiles and dark on light ones,
  // so they read whatever the colour.
  if (u_hatch > 0.5 && v_reclaim == 1 && mod(v_pos.x + v_pos.y, 7.0) < 1.75) {
    float lum = dot(c, vec3(0.299, 0.587, 0.114));
    c = lum > 0.5 ? c * 0.5 : mix(c, vec3(1.0), 0.45);
  }
  // A thin dark line between tiles.
  float edge = min(min(v_pos.x - v_rect.x, v_rect.x + v_rect.z - v_pos.x),
                   min(v_pos.y - v_rect.y, v_rect.y + v_rect.w - v_pos.y));
  float line = u_shade.w * u_px;
  if (edge < line && v_rect.z > 3.0 * line && v_rect.w > 3.0 * line) c *= u_shade.z;
  if (u_focus.w > 0.0) {
    bool inside = v_pos.x >= u_focus.x && v_pos.y >= u_focus.y &&
                  v_pos.x <= u_focus.x + u_focus.z && v_pos.y <= u_focus.y + u_focus.w;
    if (!inside) c *= 0.5;
  }
  color = vec4(c, v_alpha);
}`;

function compile(gl: WebGL2RenderingContext, type: number, src: string): WebGLShader {
  const s = gl.createShader(type);
  if (!s) throw new Error("WebGL2: cannot create shader");
  gl.shaderSource(s, src);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? "shader error");
  return s;
}

function hexToRgb(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16);
  return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
}

/** One set of tiles on the GPU: the tile records plus where each moves from or to. */
interface Layer {
  vao: WebGLVertexArrayObject;
  tiles: WebGLBuffer;
  other: WebGLBuffer;
  fade: WebGLBuffer;
  count: number;
}

export class Renderer {
  private gl: WebGL2RenderingContext;
  private program: WebGLProgram;
  private corners: WebGLBuffer;
  /** The layout on screen (arriving), and the one it replaced (leaving). */
  private now: Layer;
  private before: Layer;
  private u: Record<string, WebGLUniformLocation | null>;

  constructor(private canvas: HTMLCanvasElement) {
    const gl = canvas.getContext("webgl2", { antialias: false, alpha: false });
    if (!gl) throw new Error("This system can't draw the treemap (WebGL2 is not available).");
    this.gl = gl;
    const p = gl.createProgram();
    if (!p) throw new Error("WebGL2: cannot create program");
    gl.attachShader(p, compile(gl, gl.VERTEX_SHADER, VERTEX));
    gl.attachShader(p, compile(gl, gl.FRAGMENT_SHADER, FRAGMENT));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) ?? "link error");
    this.program = p;
    this.u = Object.fromEntries(
      ["u_size", "u_palette", "u_focus", "u_px", "u_shade", "u_mix", "u_alpha", "u_enter", "u_hatch"].map((n) => [n, gl.getUniformLocation(p, n)]),
    );
    const corners = gl.createBuffer();
    if (!corners) throw new Error("WebGL2: cannot create buffers");
    this.corners = corners;
    gl.bindBuffer(gl.ARRAY_BUFFER, corners);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 0, 1, 1, 0, 1, 1]), gl.STATIC_DRAW);
    this.now = this.layer();
    this.before = this.layer();
  }

  private layer(): Layer {
    const gl = this.gl;
    const p = this.program;
    const vao = gl.createVertexArray();
    const tiles = gl.createBuffer();
    const other = gl.createBuffer();
    const fade = gl.createBuffer();
    if (!vao || !tiles || !other || !fade) throw new Error("WebGL2: cannot create buffers");
    gl.bindVertexArray(vao);
    const attr = (name: string, buf: WebGLBuffer, size: number, type: number, stride: number, offset: number, divisor: number) => {
      const loc = gl.getAttribLocation(p, name);
      gl.bindBuffer(gl.ARRAY_BUFFER, buf);
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, size, type, false, stride, offset);
      gl.vertexAttribDivisor(loc, divisor);
    };
    attr("a_corner", this.corners, 2, gl.FLOAT, 0, 0, 0);
    // The tile records as they arrived: rect at 0, cushion at 16, style at 44.
    attr("a_rect", tiles, 4, gl.FLOAT, TILE_BYTES, 0, 1);
    attr("a_cushion", tiles, 4, gl.FLOAT, TILE_BYTES, 16, 1);
    // group (byte 44), kind and matched: setData moves kind into byte 45 and matched
    // into 46 so the three read as one triple.
    attr("a_style", tiles, 3, gl.UNSIGNED_BYTE, TILE_BYTES, 44, 1);
    attr("a_other", other, 4, gl.FLOAT, 16, 0, 1);
    attr("a_fade", fade, 1, gl.UNSIGNED_BYTE, 1, 0, 1);
    gl.bindVertexArray(null);
    return { vao, tiles, other, fade, count: 0 };
  }

  /**
   * Shows a new layout. With `from` (and `fade`) its tiles move in from there, and
   * with `exit` the previous layout's tiles move there while fading out; see morph.ts.
   */
  setData(d: MapData, from?: Float32Array, fade?: Uint8Array, exit?: Float32Array | null) {
    const gl = this.gl;
    // The layout on screen becomes the leaving one.
    [this.before, this.now] = [this.now, this.before];
    if (exit && this.before.count * 4 === exit.length) {
      gl.bindBuffer(gl.ARRAY_BUFFER, this.before.other);
      gl.bufferData(gl.ARRAY_BUFFER, exit, gl.STATIC_DRAW);
    } else this.before.count = 0;

    const tiles = new Uint8Array(d.buffer, HEADER_BYTES, d.tileCount * TILE_BYTES).slice();
    // a_style reads bytes 44–46: move kind (46) into 45 and matched (47) into 46.
    for (let i = 0; i < d.tileCount; i++) {
      const at = i * TILE_BYTES;
      tiles[at + 45] = tiles[at + 46];
      tiles[at + 46] = tiles[at + 47];
    }
    const l = this.now;
    gl.bindBuffer(gl.ARRAY_BUFFER, l.tiles);
    gl.bufferData(gl.ARRAY_BUFFER, tiles, gl.STATIC_DRAW);
    gl.bindBuffer(gl.ARRAY_BUFFER, l.other);
    gl.bufferData(gl.ARRAY_BUFFER, from ?? d.rects, gl.STATIC_DRAW);
    gl.bindBuffer(gl.ARRAY_BUFFER, l.fade);
    gl.bufferData(gl.ARRAY_BUFFER, fade ?? new Uint8Array(d.tileCount), gl.STATIC_DRAW);
    l.count = d.tileCount;
  }

  /** Draws the frame at animation progress `t` (eased, 0–1; 1 when nothing moves). */
  draw(
    width: number,
    height: number,
    dpr: number,
    focus: [number, number, number, number] | null,
    palette: Swatch[],
    shade: ShadingParams,
    t = 1,
    hatch = true,
  ) {
    const gl = this.gl;
    const w = Math.max(1, Math.round(width * dpr));
    const h = Math.max(1, Math.round(height * dpr));
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }
    gl.viewport(0, 0, w, h);
    gl.clearColor(0.12, 0.12, 0.12, 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    if (this.now.count === 0 && (t >= 1 || this.before.count === 0)) return;
    gl.useProgram(this.program);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
    gl.uniform2f(this.u.u_size, width, height);
    gl.uniform3fv(this.u.u_palette, palette.flatMap((g) => hexToRgb(g.color)));
    gl.uniform4fv(this.u.u_focus, t < 1 ? [0, 0, 0, 0] : (focus ?? [0, 0, 0, 0]));
    gl.uniform1f(this.u.u_px, 1 / dpr);
    gl.uniform4f(this.u.u_shade, shade.ambient, shade.diffuse, shade.edge, shade.edgeWidth);
    gl.uniform1f(this.u.u_hatch, hatch ? 1 : 0);
    const pass = (l: Layer, mix: number, alpha: number, enter: number) => {
      if (l.count === 0) return;
      gl.uniform1f(this.u.u_mix, mix);
      gl.uniform1f(this.u.u_alpha, alpha);
      gl.uniform1f(this.u.u_enter, enter);
      gl.bindVertexArray(l.vao);
      gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, l.count);
    };
    // The leaving layout moves from its rects (mix 1) towards where it goes, fading.
    if (t < 1) pass(this.before, 1 - t, 1 - t, 0);
    pass(this.now, t, 1, 1);
    gl.bindVertexArray(null);
  }
}
