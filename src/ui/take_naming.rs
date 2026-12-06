use crossterm::event::{KeyCode, KeyEvent};

use crate::app::App;
use crate::dispatch::{Action, fire};
use crate::ui::ModalOutcome;
use crate::ui::text_input::TextInput;

/// Why the take-naming overlay is open. Determines cancellation
/// behaviour: T-press marker rollback vs. plain close.
#[derive(Clone, Copy, Debug)]
pub enum TakeOrigin {
    /// T placed a marker; cancel rolls it back.
    Fresh,
    /// N targets an existing marker; cancel just closes.
    Retroactive,
}

/// Inline take-naming overlay. Renders within the recording panel
/// rather than as a centered modal, so it owns no `draw`.
pub struct TakeNaming {
    input: TextInput,
    origin: TakeOrigin,
    segment: usize,
}

impl TakeNaming {
    pub fn fresh(segment: usize) -> Self {
        Self::new(TakeOrigin::Fresh, segment)
    }

    pub fn retroactive(segment: usize) -> Self {
        Self::new(TakeOrigin::Retroactive, segment)
    }

    fn new(origin: TakeOrigin, segment: usize) -> Self {
        Self {
            input: TextInput::new(),
            origin,
            segment,
        }
    }

    pub fn input(&self) -> &TextInput {
        &self.input
    }

    pub fn handle_key(&mut self, key: KeyEvent, app: &mut App) -> ModalOutcome {
        match key.code {
            KeyCode::Esc => {
                self.cancel(app);
                ModalOutcome::Close
            }
            KeyCode::Enter => {
                if self.input.value().trim().is_empty() {
                    self.cancel(app);
                } else {
                    let action = Action::CreateTake {
                        segment: self.segment,
                        name: self.input.value().to_string(),
                    };
                    fire(action, app);
                }
                ModalOutcome::Close
            }
            _ => {
                self.input.handle_edit_key(key);
                ModalOutcome::Stay
            }
        }
    }

    fn cancel(&self, app: &mut App) {
        if matches!(self.origin, TakeOrigin::Fresh) {
            fire(Action::DeleteLastMarker, app);
        }
    }
}
