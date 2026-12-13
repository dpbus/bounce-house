mod channel_picker;
mod help;
mod load_template;
mod save_template;
pub(crate) mod session_picker;
mod settings;
mod takes;
mod tracks;

use crossterm::event::KeyEvent;
use ratatui::Frame;

use bounce_core::app::App;

use crate::ui::ModalOutcome;
use crate::ui::view::View;

pub use channel_picker::ChannelPickerModal;
pub use help::HelpModal;
pub use load_template::LoadTemplateModal;
pub use save_template::SaveTemplateModal;
pub use session_picker::SessionPickerModal;
pub use settings::SettingsModal;
pub use takes::TakesModal;
pub use tracks::TracksModal;

/// One of the centered modal overlays the user can open. View holds at
/// most one at a time. Each variant carries the modal's own state —
/// buffers, cursors, lists.
pub enum ActiveModal {
    SaveTemplate(SaveTemplateModal),
    LoadTemplate(LoadTemplateModal),
    ChannelPicker(ChannelPickerModal),
    Settings(Box<SettingsModal>),
    Help(HelpModal),
    Takes(TakesModal),
    Tracks(TracksModal),
    SessionPicker(SessionPickerModal),
}

impl ActiveModal {
    pub fn handle_key(&mut self, key: KeyEvent, app: &mut App, view: &mut View) -> ModalOutcome {
        match self {
            ActiveModal::SaveTemplate(m) => m.handle_key(key, app, view),
            ActiveModal::LoadTemplate(m) => m.handle_key(key, app, view),
            ActiveModal::ChannelPicker(m) => m.handle_key(key, app, view),
            ActiveModal::Settings(m) => m.handle_key(key, app),
            ActiveModal::Help(m) => m.handle_key(key, app, view),
            ActiveModal::Takes(m) => m.handle_key(key, app, view),
            ActiveModal::Tracks(m) => m.handle_key(key, app, view),
            ActiveModal::SessionPicker(m) => m.handle_key(key, app, view),
        }
    }

    pub fn draw(&self, frame: &mut Frame, app: &App) {
        match self {
            ActiveModal::SaveTemplate(m) => m.draw(frame, app),
            ActiveModal::LoadTemplate(m) => m.draw(frame, app),
            ActiveModal::ChannelPicker(m) => m.draw(frame, app),
            ActiveModal::Settings(m) => m.draw(frame),
            ActiveModal::Help(m) => m.draw(frame, app),
            ActiveModal::Takes(m) => m.draw(frame, app),
            ActiveModal::Tracks(m) => m.draw(frame, app),
            ActiveModal::SessionPicker(m) => m.draw(frame, app),
        }
    }
}
