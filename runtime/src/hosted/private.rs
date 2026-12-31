//! The picture of a hidden window has no private text (`WindowApplication::
//! private_text`). A window that comes back shows its last picture until the
//! application has drawn the next one, however much later that is. So a window
//! that is hidden with a password in its picture draws one more without it.
#[derive(Default)]
pub(super) struct PrivateText {
    /// The last accepted picture has the private text.
    shown: bool,
    /// It lacks a text that the application wanted there.
    covered: bool,
}

impl PrivateText {
    /// What the picture of this window may have now.
    pub fn allowed<'a>(visible: bool, text: Option<(u32, &'a str)>) -> Option<(u32, &'a str)> {
        text.filter(|_| visible)
    }

    /// A picture was accepted. `wanted` is what the application asked for.
    pub fn drawn(&mut self, visible: bool, wanted: bool) {
        self.shown = visible && wanted;
        self.covered = !visible && wanted;
    }

    /// The picture on screen has to change, although the application may have
    /// nothing new to show: to take the text away, or to give it back.
    pub fn due(&self, visible: bool) -> bool {
        if visible {
            self.covered
        } else {
            self.shown
        }
    }

    /// Nobody tells an application that its window was hidden, so the runtime
    /// looks as long as there is something to cover.
    pub fn watches(&self) -> bool {
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hidden_window_loses_its_private_text_once_and_gets_it_back() {
        let text = Some((7, "tajne"));
        let mut private = PrivateText::default();
        assert!(!private.due(true) && !private.due(false) && !private.watches());

        assert_eq!(PrivateText::allowed(true, text), text);
        private.drawn(true, true);
        assert!(!private.due(true) && private.watches());

        // Hidden: one picture without the text, then nothing more to do.
        assert!(private.due(false));
        assert_eq!(PrivateText::allowed(false, text), None);
        private.drawn(false, true);
        assert!(!private.due(false) && !private.watches());

        // Shown again: the application still has the eye on.
        assert!(private.due(true));
        private.drawn(true, true);
        assert!(!private.due(true));
    }

    #[test]
    fn an_application_that_hides_its_text_itself_is_not_asked_twice() {
        let mut private = PrivateText::default();
        private.drawn(true, true);
        assert!(private.due(false));
        private.drawn(false, false);
        assert!(!private.due(false) && !private.due(true) && !private.watches());
    }

    #[test]
    fn a_window_without_private_text_draws_nothing_while_hidden() {
        let mut private = PrivateText::default();
        private.drawn(true, false);
        assert!(!private.due(false) && !private.due(true) && !private.watches());
    }
}
