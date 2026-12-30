# Local patch

Source: https://github.com/RustAudio/baseview at 9a0b42c09d712777b2edb4c5e0cb6baf21e988f0 (MIT or Apache-2.0). The examples, the workspace and the dev-dependencies are left out.

**A host that is busy with the window while the window is drawing.** When the window tells the host about a moved knob, some hosts handle mouse, key and close events before they answer. Upstream borrows the window's handler a second time then and panics, which takes the whole host down; a window closed at that moment was still being used after it was freed.

- `src/macos/window.rs`, `src/win/window.rs`, `src/win/drop_target.rs`: an event that comes in while the handler is busy waits until it is done, and a frame is left out.
- The window's state is kept until the running event or frame is over, also when the host closes the window meanwhile.
- `src/macos/view.rs`: a view that is still there after its window was closed ignores events. Upstream reads freed memory.

Used by `vendor/egui-baseview` and `vendor/nih_plug_egui` through a path, not through `[patch]`: that would also replace the other baseview revision, which NIH-plug's standalone uses.
