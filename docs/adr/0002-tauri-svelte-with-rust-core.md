# Tauri 2 + Svelte 5 UI over a Rust core

All scanning, the Tree, treemap layout, Snapshots and Cleanup Rules live in Rust; the UI is Svelte 5 + TypeScript in a Tauri 2 WebView and only renders what Rust sends it. Chosen for rich UI with a small installer, and so heavy restyles (planned) never touch core logic.

## Considered Options

- egui / Slint / GPUI (pure Rust): faster to draw, but rich, polished UI is much more work. disktree shows GPUI can be fast; revisit only if WebView rendering becomes the bottleneck.
- WinUI 3 / C#: most native look, but two languages and no path off Windows.
