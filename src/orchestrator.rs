use std::time::Instant;

/// Drift-resistant predictive clock for the virtual player.
/// The TUI renders `estimated_position()` every frame; a low-frequency
/// hard sync pulls the true value from the backend and resets the offset.
pub struct PredictiveClock {
    base_true: f64,
    base_instant: Instant,
    duration: f64,
    running: bool,
}

impl PredictiveClock {
    pub fn new() -> PredictiveClock {
        PredictiveClock {
            base_true: 0.0,
            base_instant: Instant::now(),
            duration: 0.0,
            running: false,
        }
    }

    pub fn on_load(&mut self, true_pos: f64, duration: f64) {
        self.base_true = true_pos;
        self.base_instant = Instant::now();
        self.duration = duration;
        self.running = true;
    }

    /// Hold the clock at a position with the estimate stopped — used when
    /// a stream has not begun yet (e.g. YouTube Music, where the load
    /// event fires before mpv resolves the URL). The bar must not fill
    /// against a wall-clock estimate from here; the clock starts at the
    /// first real time-pos event.
    pub fn hold(&mut self, true_pos: f64, duration: f64) {
        self.base_true = true_pos;
        self.base_instant = Instant::now();
        self.duration = duration;
        self.running = false;
    }

    pub fn is_running(&self) -> bool { self.running }

    pub fn set_running(&mut self, running: bool) {
        if running == self.running { return; }
        self.base_true = self.estimated_position();
        self.base_instant = Instant::now();
        self.running = running;
    }

    pub fn hard_sync(&mut self, true_pos: f64, duration: f64) {
        self.base_true = true_pos;
        self.duration = duration;
        self.base_instant = Instant::now();
    }

    pub fn estimated_position(&self) -> f64 {
        if !self.running { return self.base_true; }
        let elapsed = self.base_instant.elapsed().as_secs_f64();
        let upper = if self.duration > 0.0 { self.duration } else { self.base_true + elapsed + 1.0 };
        (self.base_true + elapsed).min(upper)
    }

    pub fn duration(&self) -> f64 { self.duration }

    /// Update just the duration without disturbing the position estimate
    /// (mpv reports a duration change while a track is already playing).
    pub fn set_duration(&mut self, duration: f64) { self.duration = duration; }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn predicts_elapsed_time() {
        let mut c = PredictiveClock::new();
        c.on_load(5.0, 100.0);
        std::thread::sleep(Duration::from_millis(50));
        let est = c.estimated_position();
        assert!((5.0..10.0).contains(&est), "est={}", est);
    }

    #[test]
    fn clamps_to_duration() {
        let mut c = PredictiveClock::new();
        c.on_load(99.5, 100.0);
        std::thread::sleep(Duration::from_millis(60));
        assert!(c.estimated_position() <= 100.0);
    }

    #[test]
    fn hard_sync_resets_offset() {
        let mut c = PredictiveClock::new();
        c.on_load(10.0, 100.0);
        std::thread::sleep(Duration::from_millis(30));
        c.hard_sync(12.3, 100.0);
        std::thread::sleep(Duration::from_millis(30));
        let est = c.estimated_position();
        assert!((12.3..14.0).contains(&est), "est={}", est);
    }
}
