//! The inline-reply field of a card (docs/plan-notifications.md sections 3-5, research 4.3, 4.5), as a pure state
//! machine. The GTK glue (cards.rs) feeds it clicks, keys and focus changes and does what it answers.
//!
//! * `Closed`: no field; the Reply button shows in the button row (first, KDE's order).
//! * `Inviting`: the field is drawn but not active (KDE shows the field directly when reply is the only action). It
//!   never takes the keyboard by itself: a card must not take focus when it appears (plan section 5); a click on the
//!   field opens it.
//! * `Open`: the field is active. The card asks for the keyboard (`KeyboardMode::OnDemand`) only in this state and
//!   gives it back (`None`) after Send, Escape, or when the card goes.
//!
//! The card's timer holds while replying: the field is open and focused, or holds text (research 4.3). Send with an
//! empty (or blank) field does nothing, as KDE's disabled Send button.

/// The most a reply can hold, in characters (a guard, not a KDE rule).
pub const MAX_CHARS: usize = 4096;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ReplyField {
    #[default]
    Closed,
    Inviting,
    Open { text: String, focused: bool },
}

/// A key the field understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Backspace,
    Enter,
    Escape,
}

/// What the card must do after an event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    /// Send this text (`Backend::reply`); the field is closed.
    Send(String),
    /// The field was closed without sending.
    Cancelled,
}

impl ReplyField {
    /// The starting state: `Inviting` when reply is the only action (KDE shows the field at once), else `Closed`.
    pub fn new(reply_only: bool) -> Self {
        if reply_only {
            ReplyField::Inviting
        } else {
            ReplyField::Closed
        }
    }

    /// The Reply button, or a click on an inviting field: the field opens (focus comes from the compositor later).
    pub fn open(&mut self) {
        if !self.is_open() {
            *self = ReplyField::Open { text: String::new(), focused: false };
        }
    }

    /// The window gained or lost the keyboard focus.
    pub fn focus(&mut self, has: bool) {
        if let ReplyField::Open { focused, .. } = self {
            *focused = has;
        }
    }

    /// A key while open (keys in other states do nothing). `reply_only` decides where Escape goes back to.
    pub fn key(&mut self, key: Key, reply_only: bool) -> Outcome {
        let ReplyField::Open { text, .. } = self else { return Outcome::Nothing };
        match key {
            Key::Char(c) if !c.is_control() && text.chars().count() < MAX_CHARS => {
                text.push(c);
                Outcome::Nothing
            }
            Key::Char(_) => Outcome::Nothing,
            Key::Backspace => {
                text.pop();
                Outcome::Nothing
            }
            Key::Enter => self.submit(reply_only),
            Key::Escape => {
                *self = ReplyField::new(reply_only);
                Outcome::Cancelled
            }
        }
    }

    /// The Send button (or Enter): the text when there is any; the field closes.
    pub fn submit(&mut self, reply_only: bool) -> Outcome {
        let ReplyField::Open { text, .. } = self else { return Outcome::Nothing };
        if text.trim().is_empty() {
            return Outcome::Nothing;
        }
        let sent = std::mem::take(text);
        *self = ReplyField::new(reply_only);
        Outcome::Send(sent)
    }

    pub fn is_open(&self) -> bool {
        matches!(self, ReplyField::Open { .. })
    }

    /// Drawn in the pill row (open or inviting).
    pub fn is_drawn(&self) -> bool {
        !matches!(self, ReplyField::Closed)
    }

    /// What the field shows: the typed text ("" before anything is typed).
    pub fn text(&self) -> &str {
        match self {
            ReplyField::Open { text, .. } => text,
            _ => "",
        }
    }

    /// The keyboard mode the card window should have: OnDemand only while open.
    pub fn wants_keyboard(&self) -> bool {
        self.is_open()
    }

    /// research 4.3: the card's timer holds while the field is focused or holds text.
    pub fn holds_timer(&self) -> bool {
        matches!(self, ReplyField::Open { text, focused } if *focused || !text.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_type_send() {
        let mut f = ReplyField::new(false);
        assert!(!f.is_drawn() && !f.wants_keyboard() && !f.holds_timer());
        f.open();
        assert!(f.is_open() && f.wants_keyboard(), "OnDemand while open");
        assert!(!f.holds_timer(), "open but unfocused and empty: the timer runs (research 4.3)");
        f.focus(true);
        assert!(f.holds_timer(), "focused: held");
        for c in "hi!".chars() {
            assert_eq!(f.key(Key::Char(c), false), Outcome::Nothing);
        }
        f.key(Key::Backspace, false);
        assert_eq!(f.text(), "hi");
        f.focus(false);
        assert!(f.holds_timer(), "unfocused but holds text: still held");
        assert_eq!(f.key(Key::Enter, false), Outcome::Send("hi".into()));
        assert_eq!(f, ReplyField::Closed, "closed after Send: the keyboard goes back to None");
        assert!(!f.wants_keyboard());
    }

    #[test]
    fn empty_send_does_nothing_and_escape_cancels() {
        let mut f = ReplyField::new(false);
        f.open();
        f.key(Key::Char(' '), false);
        assert_eq!(f.submit(false), Outcome::Nothing, "blank: KDE's Send is disabled");
        assert!(f.is_open());
        assert_eq!(f.key(Key::Escape, false), Outcome::Cancelled);
        assert_eq!(f, ReplyField::Closed);
        // control characters are not typed; keys while closed do nothing
        f.open();
        f.key(Key::Char('\u{7}'), false);
        assert_eq!(f.text(), "");
        let mut closed = ReplyField::Closed;
        assert_eq!(closed.key(Key::Enter, false), Outcome::Nothing);
    }

    #[test]
    fn reply_only_starts_inviting_without_the_keyboard() {
        // KDE shows the field directly when reply is the only action; we never take focus on map (plan section 5)
        let mut f = ReplyField::new(true);
        assert!(f.is_drawn() && !f.is_open() && !f.wants_keyboard() && !f.holds_timer());
        f.open();
        f.key(Key::Char('x'), true);
        assert_eq!(f.key(Key::Escape, true), Outcome::Cancelled);
        assert_eq!(f, ReplyField::Inviting, "back to the inviting field, not closed");
        f.open();
        f.key(Key::Char('y'), true);
        assert_eq!(f.submit(true), Outcome::Send("y".into()));
        assert_eq!(f, ReplyField::Inviting);
    }

    #[test]
    fn the_length_is_capped() {
        let mut f = ReplyField::new(false);
        f.open();
        for _ in 0..MAX_CHARS + 10 {
            f.key(Key::Char('a'), false);
        }
        assert_eq!(f.text().chars().count(), MAX_CHARS);
    }
}
