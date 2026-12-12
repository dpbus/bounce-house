use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::app::App;

/// How often the app is ticked. The meters' decay is tuned to this.
const TICK: Duration = Duration::from_micros(16_667);

/// The app, ticked on its own thread so meters, bounces and device
/// faults keep moving whether or not anything is drawing it. Clients
/// lock it to read or change it, and never tick it themselves.
pub struct AppEngine {
    app: Arc<Mutex<App>>,
    /// Dropping this wakes the thread and ends it.
    stop: Option<Sender<()>>,
    ticker: Option<JoinHandle<()>>,
}

impl AppEngine {
    pub fn start(app: App) -> Self {
        let app = Arc::new(Mutex::new(app));
        let (stop, stopped) = mpsc::channel();
        let shared = Arc::clone(&app);
        let ticker = thread::Builder::new()
            .name("app engine".into())
            .spawn(move || {
                run_every(TICK, &stopped, || match shared.lock() {
                    Ok(mut app) => {
                        app.tick();
                        true
                    }
                    Err(_) => false,
                })
            })
            .expect("spawn app engine thread");
        AppEngine {
            app,
            stop: Some(stop),
            ticker: Some(ticker),
        }
    }

    /// Hold it briefly: ticking waits while it's held.
    pub fn lock(&self) -> MutexGuard<'_, App> {
        self.app.lock().expect("app engine thread panicked")
    }
}

impl Drop for AppEngine {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(ticker) = self.ticker.take() {
            let _ = ticker.join();
        }
    }
}

/// Calls `tick` every `period` until `stopped` hears anything or hangs
/// up, or `tick` returns false. Falls behind rather than catching up.
fn run_every(period: Duration, stopped: &Receiver<()>, mut tick: impl FnMut() -> bool) {
    let mut next = Instant::now();
    loop {
        if !tick() {
            return;
        }
        next += period;
        let wait = next.saturating_duration_since(Instant::now());
        if wait.is_zero() {
            next = Instant::now();
        }
        if stopped.recv_timeout(wait) != Err(RecvTimeoutError::Timeout) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::last_used::LastUsed;
    use crate::settings::Settings;

    #[test]
    fn ticks_on_its_own_until_stopped() {
        let (stop, stopped) = mpsc::channel();
        let ticker = thread::spawn(move || {
            let mut ticks = 0;
            run_every(Duration::from_millis(5), &stopped, || {
                ticks += 1;
                true
            });
            ticks
        });
        thread::sleep(Duration::from_millis(100));
        drop(stop);
        assert!(ticker.join().unwrap() >= 5);
    }

    #[test]
    fn stops_when_tick_gives_up() {
        let (_stop, stopped) = mpsc::channel();
        let mut ticks = 0;
        run_every(Duration::from_millis(1), &stopped, || {
            ticks += 1;
            ticks < 3
        });
        assert_eq!(ticks, 3);
    }

    #[test]
    fn dropping_the_app_engine_ends_its_thread_promptly() {
        let engine = AppEngine::start(App::new(Settings::default(), LastUsed::default()));
        let _ = engine.lock().transport();
        let dropped = Instant::now();
        drop(engine);
        assert!(dropped.elapsed() < Duration::from_millis(500));
    }
}
