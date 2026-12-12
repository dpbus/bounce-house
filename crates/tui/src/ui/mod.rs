pub(crate) mod footer;
mod header;
mod home;
mod input;
mod keymap;
mod modals;
mod panels;
mod text_input;
mod view;
mod widgets;

pub use panels::channel_strips::ChannelStrips;

pub enum ModalOutcome {
    Stay,
    Close,
}

use std::io::{self, stdout};
use std::time::Duration;

use crossterm::{
    event::{self, Event},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::prelude::*;

use bounce_core::app::App;
use bounce_core::app_engine::AppEngine;
use bounce_core::last_used::LastUsed;
use bounce_core::settings::{self, Settings};
use bounce_core::template::Template;

use crate::ui::view::View;

pub fn run(settings: Settings, template: Option<Template>) -> io::Result<()> {
    terminal::enable_raw_mode()?;
    execute!(stdout(), EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;

    let result = bootstrap(&mut terminal, settings, template);

    terminal::disable_raw_mode()?;
    execute!(stdout(), LeaveAlternateScreen)?;

    result
}

fn bootstrap(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    settings: Settings,
    template: Option<Template>,
) -> io::Result<()> {
    let last_used = LastUsed::load(&settings::state_path());
    let engine = AppEngine::start(App::new(settings, last_used));
    let mut view = View::new(template);
    main_loop(terminal, &engine, &mut view)
}

fn main_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    engine: &AppEngine,
    view: &mut View,
) -> io::Result<()> {
    loop {
        {
            let app = engine.lock();
            view.follow_stage(&app);
            view.tick();
            if let Some(fault) = app.drain_device_faults().last() {
                view.flash_device_fault(fault);
            }
            terminal.draw(|frame| view.draw(frame, &app))?;
        }

        if event::poll(Duration::from_millis(16))?
            && let Event::Key(key) = event::read()?
            && matches!(
                view.handle_key(key, &mut engine.lock()),
                input::Outcome::Quit
            )
        {
            break;
        }
    }
    Ok(())
}
