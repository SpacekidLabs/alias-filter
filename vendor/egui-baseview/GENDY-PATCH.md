# Local keyboard forwarding patch

Source: https://github.com/BillyDM/egui-baseview at ec70c3fe6b2f070dcacbc22924431edbe24bd1c0.

Previously every native event returned Captured, preventing macOS baseview from forwarding QWERTY notes to a plugin's parent DAW after clicking its editor. This copy returns Ignored for keyboard input unless egui has an active text editor (IME output), or a focused widget needs navigation keys. Key repeats and releases follow the original press destination to avoid losing host note-offs during text focus changes. Unmatched releases are forwarded. Input events are still supplied to egui. Mouse events are unchanged.

The routing unit tests cover typing, mouse-focused controls, autorepeat, releases across focus changes, and navigation. macOS baseview forwards Ignored keyDown/keyUp to the native superclass. Actual musical typing still depends on the host enabling its computer MIDI keyboard and forwarding native events to it.

# Zoom patch

egui's zoom factor (`Context::set_zoom_factor`) is honoured: the screen rect, pointer positions and pixel scroll deltas are divided by it, and rendering uses the native pixels per point times the zoom. Upstream ignores the zoom, so a zoomed UI drew at the wrong size and the mouse missed. GENDY sets the zoom from the window width, so the whole editor scales when the window is resized. When the zoom changes while the pointer is still, egui's pointer position is moved to match the new zoom.


DATAMOS adds one more change: drag and drop. baseview's `DragEntered` / `DragMoved` / `DragDropped` mouse events (which upstream ignored) become egui's `hovered_files` and `dropped_files`, and a drag carrying files is accepted as a copy, so a sample can be dropped on the editor.

Windows keyboard focus: the window takes focus only while a text field is being edited and hands it back to the host window afterwards (`src/windows_focus.rs`), so the DAW keeps the spacebar and the computer keyboard. Upstream's `windows_keyboard_workaround` grabbed focus after every click.

# Still-window patch (ALIAS FILTER)

`on_frame` keeps the shapes it last drew. When a new frame has the same shapes, size, zoom and background and no texture changes, it is not tessellated or painted again, so a window where nothing moves costs almost no GPU time. It is still painted twice a second, in case the host opened the window unmapped or lost its contents.

# Pace patch

The window is no longer worked out and drawn on every tick of its timer (66 times a second). `src/pace.rs` decides: at once after the mouse, a key, a drop or a resize; as fast as the editor asks while the picture changes; about ten times a second once nothing has moved for 0.4 s. A picture that didn't change goes to the GPU only twice a second. The vendored nih_plug_egui no longer asks for a redraw on every tick. Tests: `cargo test -p egui-baseview`.

# Letters patch

2026-12-29: `src/renderer/opengl/renderer.rs` sends the whole sheet of letters to the graphics card once more, a moment after letters were added to it. In 1 of about 130 openings of a window on a Mac the added letters never showed (the digits of a new preset's values were missing for as long as the window was open). The cause is not known; every upload that was read back was complete. Tested by throwing the uploads away on purpose: the letters are back within a second.
