//! Local Cyber-Race 2077 engine: race against calibrated AI Netrunner pace bots
//! and your own recorded Ghost Replay from past races.

use serde::{Deserialize, Serialize};

use crate::rng::Rng;

/// Recorded timeline of a finished player run for deterministic Ghost Replays.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GhostReplay {
    pub label: String,
    pub wpm: f64,
    pub accuracy: f64,
    /// `(elapsed_sec, chars_typed)` keyframes (or legacy `progress_0_to_1` if `total_chars == 0`).
    pub frames: Vec<(f32, f32)>,
    #[serde(default)]
    pub total_chars: usize,
}

impl GhostReplay {
    pub fn progress_at_for_len(&self, elapsed_sec: f32, target_len: usize) -> f32 {
        if self.frames.is_empty() || elapsed_sec <= 0.0 {
            return 0.0;
        }
        let interp = self.sample_raw(elapsed_sec);
        if self.total_chars > 0 {
            (interp / (target_len.max(1) as f32)).clamp(0.0, 1.0)
        } else {
            interp.clamp(0.0, 1.0)
        }
    }

    pub fn progress_at(&self, elapsed_sec: f32) -> f32 {
        self.progress_at_for_len(elapsed_sec, self.total_chars.max(1))
    }

    fn sample_raw(&self, elapsed_sec: f32) -> f32 {
        for pair in self.frames.windows(2) {
            let (t0, v0) = pair[0];
            let (t1, v1) = pair[1];
            if elapsed_sec >= t0 && elapsed_sec <= t1 {
                let span = (t1 - t0).max(1e-4);
                let alpha = (elapsed_sec - t0) / span;
                return v0 + (v1 - v0) * alpha;
            }
        }
        // Beyond recorded timeline: extrapolate cleanly at recorded WPM if using chars_typed.
        if let Some(&(last_t, last_v)) = self.frames.last() {
            if self.total_chars > 0 && elapsed_sec > last_t {
                let cps = ((self.wpm * 5.0) / 60.0) as f32;
                return last_v + (elapsed_sec - last_t) * cps;
            }
            return last_v;
        }
        0.0
    }
}

#[derive(Debug, Clone)]
pub struct RaceCar {
    pub name: String,
    pub color_rgb: [u8; 3],
    pub is_player: bool,
    pub is_ghost: bool,
    pub base_wpm: f64,
    pub phase_seed: f64,
    pub progress: f32,
    pub current_wpm: f64,
    pub finish_time_sec: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RacePhase {
    Countdown,
    Racing,
    Finished,
}

/// Complete local typing race session.
#[derive(Debug, Clone)]
pub struct CyberRace {
    pub text: String,
    pub phase: RacePhase,
    pub countdown_sec: f32,
    pub elapsed_sec: f32,
    pub cars: Vec<RaceCar>,
    pub ghost: Option<GhostReplay>,
    pub recorded_frames: Vec<(f32, f32)>,
    last_record_t: f32,
}

impl CyberRace {
    pub fn new(
        text: String,
        player_name: &str,
        bot_difficulty_wpm: f64,
        ghost: Option<GhostReplay>,
        rng: &mut Rng,
    ) -> Self {
        let mut cars = vec![RaceCar {
            name: player_name.to_string(),
            color_rgb: [0, 240, 255], // Cyber cyan
            is_player: true,
            is_ghost: false,
            base_wpm: 0.0,
            phase_seed: 0.0,
            progress: 0.0,
            current_wpm: 0.0,
            finish_time_sec: None,
        }];

        if let Some(ref g) = ghost {
            cars.push(RaceCar {
                name: format!("GHOST ({:.0} WPM)", g.wpm),
                color_rgb: [252, 238, 10], // Cyber yellow
                is_player: false,
                is_ghost: true,
                base_wpm: g.wpm,
                phase_seed: 0.0,
                progress: 0.0,
                current_wpm: 0.0,
                finish_time_sec: None,
            });
        }

        let bot_profiles = [
            ("V-RUNNER", [255, 42, 109], 0.88),
            ("ZERO-DAY", [176, 38, 255], 1.00),
            ("CHROME-9", [5, 255, 161], 1.14),
        ];

        for (name, color, mult) in bot_profiles {
            let jitter = 0.96 + rng.next_f64() * 0.08;
            cars.push(RaceCar {
                name: name.to_string(),
                color_rgb: color,
                is_player: false,
                is_ghost: false,
                base_wpm: (bot_difficulty_wpm * mult * jitter).clamp(18.0, 160.0),
                phase_seed: rng.next_f64() * 6.28318,
                progress: 0.0,
                current_wpm: 0.0,
                finish_time_sec: None,
            });
        }

        Self {
            text,
            phase: RacePhase::Countdown,
            countdown_sec: 3.0,
            elapsed_sec: 0.0,
            cars,
            ghost,
            recorded_frames: vec![(0.0, 0.0)],
            last_record_t: 0.0,
        }
    }

    pub fn tick(&mut self, dt_sec: f32, player_progress: f32, player_wpm: f64) {
        let dt = dt_sec.clamp(0.0, 0.1);
        match self.phase {
            RacePhase::Countdown => {
                self.countdown_sec -= dt;
                if self.countdown_sec <= 0.0 {
                    self.countdown_sec = 0.0;
                    self.phase = RacePhase::Racing;
                }
            }
            RacePhase::Racing => {
                self.elapsed_sec += dt;
                let char_len = self.text.chars().count().max(1);
                let char_len_f = char_len as f64;

                if self.elapsed_sec - self.last_record_t >= 0.25 {
                    self.recorded_frames
                        .push((self.elapsed_sec, player_progress * (char_len as f32)));
                    self.last_record_t = self.elapsed_sec;
                }

                for car in &mut self.cars {
                    if car.finish_time_sec.is_some() {
                        continue;
                    }
                    if car.is_player {
                        car.progress = player_progress.clamp(0.0, 1.0);
                        car.current_wpm = player_wpm;
                        if car.progress >= 1.0 {
                            car.finish_time_sec = Some(self.elapsed_sec);
                            self.recorded_frames.push((self.elapsed_sec, char_len as f32));
                        }
                    } else if car.is_ghost {
                        if let Some(ref g) = self.ghost {
                            car.progress = g.progress_at_for_len(self.elapsed_sec, char_len);
                            car.current_wpm = g.wpm;
                            if car.progress >= 1.0 {
                                car.finish_time_sec = Some(self.elapsed_sec);
                            }
                        }
                    } else {
                        // Smooth realistic burst/cadence modulation around base_wpm
                        let t = self.elapsed_sec as f64;
                        let cadence = 1.0
                            + 0.12 * (t * 0.9 + car.phase_seed).sin()
                            + 0.07 * (t * 2.3 + car.phase_seed * 1.7).cos();
                        let inst_wpm = (car.base_wpm * cadence).max(10.0);
                        let chars_per_sec = (inst_wpm * 5.0) / 60.0;
                        car.current_wpm = inst_wpm;
                        car.progress = (car.progress + ((chars_per_sec * (dt as f64)) / char_len_f) as f32)
                            .clamp(0.0, 1.0);
                        if car.progress >= 1.0 {
                            car.finish_time_sec = Some(self.elapsed_sec);
                        }
                    }
                }

                if self.cars[0].finish_time_sec.is_some() {
                    self.phase = RacePhase::Finished;
                }
            }
            RacePhase::Finished => {}
        }
    }

    /// 1-based standing of player car (1 = 1st place).
    pub fn player_rank(&self) -> usize {
        let p = &self.cars[0];
        let mut rank = 1;
        for other in self.cars.iter().skip(1) {
            let ahead = match (p.finish_time_sec, other.finish_time_sec) {
                (Some(pt), Some(ot)) => ot < pt,
                (None, Some(_)) => true,
                (Some(_), None) => false,
                (None, None) => other.progress > p.progress,
            };
            if ahead {
                rank += 1;
            }
        }
        rank
    }
}
