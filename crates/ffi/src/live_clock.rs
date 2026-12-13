/// How far behind the input the view runs, so the audio it shows has
/// always arrived. Covers a callback of 1024 frames at 48 kHz.
const LAG_SECS: f64 = 0.025;

/// How much of the gap to the input the view closes each frame.
const EASING: f64 = 0.1;

/// The live view's "now" on the input clock. The input advances a whole
/// callback at a time, so the view runs a little behind it at the
/// input's rate and eases toward it, to scroll evenly.
#[derive(Default)]
pub struct LiveClock {
    shown: Option<(f64, f64)>,
}

impl LiveClock {
    /// Where the view should end for the frame shown at `secs`, on any
    /// clock in seconds, with the input at `heard` samples.
    pub fn at(&mut self, heard: u64, rate: u32, secs: f64) -> u64 {
        let rate = f64::from(rate);
        let lag = rate * LAG_SECS;
        let target = (heard as f64 - lag).max(0.0);
        let shown = match self.shown {
            Some((shown, then)) => {
                let ran = shown + (secs - then).max(0.0) * rate;
                let eased = ran + (target - ran) * EASING;
                if (target - eased).abs() > lag * 4.0 {
                    target
                } else {
                    eased.max(shown).min(heard as f64)
                }
            }
            None => target,
        };
        self.shown = Some((shown, secs));
        shown as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    const FRAME: f64 = 1.0 / 60.0;

    #[test]
    fn starts_a_little_behind_the_input() {
        let mut clock = LiveClock::default();
        assert_eq!(clock.at(48_000, RATE, 0.0), 46_800);
    }

    #[test]
    fn moves_evenly_while_the_input_jumps_a_callback_at_a_time() {
        let mut clock = LiveClock::default();
        let mut steps = Vec::new();
        let mut last = clock.at(48_000, RATE, 0.0);
        for frame in 1..=120 {
            let elapsed = FRAME * f64::from(frame);
            let heard = 48_000 + (elapsed * 48_000.0) as u64 / 512 * 512;
            let now = clock.at(heard, RATE, elapsed);
            steps.push(now - last);
            last = now;
        }
        let settled = &steps[30..];
        let (least, most) = (settled.iter().min().unwrap(), settled.iter().max().unwrap());
        assert!(most - least < 100, "steps ranged {least}..{most}");
    }

    #[test]
    fn never_runs_ahead_of_the_input() {
        let mut clock = LiveClock::default();
        clock.at(48_000, RATE, 0.0);
        assert!(clock.at(48_000, RATE, 0.04) <= 48_000);
    }

    #[test]
    fn jumps_when_the_input_starts_over() {
        let mut clock = LiveClock::default();
        clock.at(480_000, RATE, 0.0);
        assert_eq!(clock.at(2_400, RATE, FRAME), 1_200);
    }
}
