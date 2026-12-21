//! Local GENDY patch: preserve the parent host's musical typing while using controls.
use keyboard_types::Code;
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct KeyboardRouting {
    // Each key-up follows its key-down, even if text focus changes while held.
    held: HashMap<Code, bool>,
}
impl KeyboardRouting {
    pub fn capture(
        &mut self,
        code: Code,
        pressed: bool,
        text_input: bool,
        widget_focus: bool,
    ) -> bool {
        let navigation = matches!(
            code,
            Code::Tab
                | Code::Enter
                | Code::NumpadEnter
                | Code::Escape
                | Code::ArrowUp
                | Code::ArrowDown
                | Code::ArrowLeft
                | Code::ArrowRight
        );
        let capture = text_input || (widget_focus && navigation);
        if pressed {
            *self.held.entry(code).or_insert(capture)
        } else {
            // A release may arrive after a focus change. Forward unmatched releases
            // so a parent host can stop a note that began outside the plugin.
            self.held.remove(&code).unwrap_or(false)
        }
    }
    pub fn clear(&mut self) {
        self.held.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn musical_keys_pass_through_focused_knobs_and_buttons() {
        let mut r = KeyboardRouting::default();
        for key in [
            Code::KeyA,
            Code::KeyW,
            Code::Digit1,
            Code::Space,
            Code::KeyZ,
        ] {
            assert!(!r.capture(key, true, false, true));
            assert!(!r.capture(key, false, false, true));
        }
    }
    #[test]
    fn releases_and_repeats_keep_their_original_destination() {
        let mut r = KeyboardRouting::default();
        assert!(!r.capture(Code::KeyA, true, false, true));
        assert!(!r.capture(Code::KeyA, true, true, true));
        assert!(!r.capture(Code::KeyA, false, true, true));
        assert!(r.capture(Code::KeyA, true, true, true));
        assert!(r.capture(Code::KeyA, true, false, false));
        assert!(r.capture(Code::KeyA, false, false, false));
    }
    #[test]
    fn text_and_navigation_are_retained_and_unmatched_releases_are_forwarded() {
        let mut r = KeyboardRouting::default();
        assert!(r.capture(Code::Digit1, true, true, true));
        assert!(r.capture(Code::ArrowDown, true, false, true));
        assert!(!r.capture(Code::KeyW, false, true, true));
        r.clear();
        assert!(!r.capture(Code::Digit1, false, true, true));
        assert!(!r.capture(Code::KeyA, true, false, false));
    }
}
