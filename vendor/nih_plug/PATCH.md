# Local patch

Source: https://github.com/robbert-vdh/nih-plug (`nih_plug`, the `src` folder) at de421011f41a6d10fc8c7a6084e4f4dee0143683.

Only `src/event_loop/background_thread.rs` is changed (and `Cargo.toml`: no workspace or profiles, `nih_plug_derive` comes from git at the same revision).

All instances of a plugin share one worker thread for background tasks. When a host removed an instance while one of its tasks was still queued, the worker ended itself at that task. Two things then went wrong:

- if it was the last instance, telling the worker to stop failed with a panic, and that aborted the host;
- if other instances were open, their background tasks were never run again.

On Linux, a VST3's automated knobs go through this thread while its window is closed, so every plugin could meet it there.

The worker now skips such a task and carries on. Stopping it no longer panics: not when it has already ended, not when a task had panicked, and not when the last instance goes away on the worker thread itself (removed while its own task was running). The tests at the end of the file cover these four cases. The folder is not a member of the workspace, so run them on a copy:

    cp -R vendor/nih_plug /tmp/nih_plug && printf '\n[workspace]\n' >> /tmp/nih_plug/Cargo.toml
    cargo test --manifest-path /tmp/nih_plug/Cargo.toml --lib background_thread
