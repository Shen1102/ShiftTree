# Treemap layout in Rust, sent as binary, drawn with WebGL2

The Tree is stored as flat arrays (~32 B per Entry plus a string pool) in the Rust side of the app. Rust computes the squarified layout per zoom root, culls rectangles under 1 px into "N small files", and returns only the visible rectangles as a raw `ArrayBuffer` via `tauri::ipc::Response`. The WebView draws them in one instanced WebGL2 call with cushion shading in the fragment shader, labels on a Canvas2D overlay, and does hover hit-testing locally.

As built (crates/treemap): children that would get under 9 px² are merged into one "N smaller items" tile per folder, with a cap of 250,000 tiles; Rust also computes each tile's cushion coefficients, so the shader only evaluates them. The wire format is pinned by a test in `crates/treemap/tests/wire.rs` and decoded in `app/src/lib/treemap.ts`. A D:-sized tree (3.6M items) lays out and encodes in about 25 ms (release).

## Considered Options

- JS layout (d3) + Canvas2D: fine to ~50k rectangles, not millions of Entries.
- WebGPU: faster, but less dependable in WebView2 today.
- Native wgpu surface under the WebView: fast but complex and fragile.
