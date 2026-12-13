//! Ultra-low-latency procedural mechanical-switch & rhythmic flow audio synth.
//!
//! Runs identically on:
//! - **Native Desktop** (Linux ALSA/PipeWire, macOS CoreAudio, Windows DirectSound) via `tinyaudio`
//!   (`48 kHz`, `256`-frame callback ≈ `5.3 ms` buffer, zero heap allocations per keystroke)
//! - **WebAssembly** via browser WebAudio (`AudioContext` + `BiquadFilterNode`, `<2 ms` trigger)
//!
//! Acoustic design tuned for human motor-learning flow (OPTIMAL theory):
//! - Clean stroke: 2-layer tactile PBT switch thock (brief stem transient + woody body sweep)
//!   with ±4% spatial pitch variation across keyboard columns (prevents flat robotic fatigue)
//! - Clean word completion: quiet warm pentatonic phrase chime (replaces per-char scale spam)
//! - Backspace: soft 15ms key release tick
//! - Error: gentle damped low-pass felt thud (never a harsh sawtooth buzzer)
//! - Lesson complete / Key or Deck unlock: clean resolving harmonic chord

use keybr_engine::settings::SoundProfile;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Mutex};

const WORD_CHIME_NOTES: [f32; 4] = [523.25, 587.33, 659.25, 783.99]; // C5, D5, E5, G5

#[cfg(not(target_arch = "wasm32"))]
const SAMPLE_RATE: f32 = 48_000.0;
#[cfg(not(target_arch = "wasm32"))]
const MAX_VOICES: usize = 16;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
enum WaveKind {
    Triangle,
    Sine,
    ClickNoise,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
struct Voice {
    active: bool,
    kind: WaveKind,
    delay_samples: u32,
    age_samples: u32,
    duration_samples: u32,
    freq_start: f32,
    freq_end: f32,
    gain: f32,
    phase: f32,
    lp_state: f32,
    lp_alpha: f32,
    pan: f32, // -0.25..+0.25 subtle stereo spread
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for Voice {
    fn default() -> Self {
        Self {
            active: false,
            kind: WaveKind::Sine,
            delay_samples: 0,
            age_samples: 0,
            duration_samples: 1,
            freq_start: 200.0,
            freq_end: 80.0,
            gain: 0.0,
            phase: 0.0,
            lp_state: 0.0,
            lp_alpha: 0.3,
            pan: 0.0,
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct SynthEngine {
    voices: [Voice; MAX_VOICES],
    next_slot: usize,
    rng: u32,
}

#[cfg(not(target_arch = "wasm32"))]
impl SynthEngine {
    fn new() -> Self {
        Self {
            voices: [Voice::default(); MAX_VOICES],
            next_slot: 0,
            rng: 0x5EED_2077,
        }
    }

    fn spawn(&mut self, v: Voice) {
        // Prefer an inactive slot before overwriting oldest
        for slot in &mut self.voices {
            if !slot.active {
                *slot = v;
                return;
            }
        }
        self.voices[self.next_slot] = v;
        self.next_slot = (self.next_slot + 1) % MAX_VOICES;
    }

    #[inline]
    fn next_noise(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        ((x as f32) / (u32::MAX as f32)) * 2.0 - 1.0
    }

    fn mix_into(&mut self, out: &mut [f32]) {
        for frame in out.chunks_exact_mut(2) {
            let mut left = 0.0f32;
            let mut right = 0.0f32;
            for i in 0..MAX_VOICES {
                if !self.voices[i].active {
                    continue;
                }
                if self.voices[i].delay_samples > 0 {
                    self.voices[i].delay_samples -= 1;
                    continue;
                }
                let v = &mut self.voices[i];
                if v.age_samples >= v.duration_samples {
                    v.active = false;
                    continue;
                }
                let t = (v.age_samples as f32) / (v.duration_samples.max(1) as f32);
                v.age_samples += 1;

                // Smooth exponential-like pitch sweep and fast-attack envelope
                let freq = v.freq_start * (v.freq_end / v.freq_start.max(1.0)).powf(t);
                let attack = (t * 28.0).min(1.0);
                let decay = (1.0 - t).powf(2.1);
                let env = attack * decay * v.gain;

                let raw = match v.kind {
                    WaveKind::Sine => {
                        v.phase = (v.phase + freq / SAMPLE_RATE).fract();
                        (v.phase * std::f32::consts::TAU).sin()
                    }
                    WaveKind::Triangle => {
                        v.phase = (v.phase + freq / SAMPLE_RATE).fract();
                        4.0 * (v.phase - 0.5).abs() - 1.0
                    }
                    WaveKind::ClickNoise => {
                        let n = self.next_noise();
                        let v = &mut self.voices[i];
                        // Simple 1-pole high/low shaped transient
                        let prev = v.lp_state;
                        v.lp_state += v.lp_alpha * (n - v.lp_state);
                        v.lp_state - prev * 0.45
                    }
                };
                let v = &mut self.voices[i];
                let sample = match v.kind {
                    WaveKind::ClickNoise => raw * env,
                    _ => {
                        v.lp_state += v.lp_alpha * (raw - v.lp_state);
                        v.lp_state * env
                    }
                };
                let p = v.pan.clamp(-0.5, 0.5);
                left += sample * (0.5 - p);
                right += sample * (0.5 + p);
            }
            // Soft limiter to guarantee zero digital clipping
            frame[0] = (left * 1.4).tanh() * 0.72;
            frame[1] = (right * 1.4).tanh() * 0.72;
        }
    }
}

pub struct CyberAudio {
    #[cfg(target_arch = "wasm32")]
    ctx: Option<web_sys::AudioContext>,
    #[cfg(not(target_arch = "wasm32"))]
    engine: Arc<Mutex<SynthEngine>>,
    #[cfg(not(target_arch = "wasm32"))]
    device: Option<tinyaudio::OutputDevice>,
    #[cfg(not(target_arch = "wasm32"))]
    init_attempted: bool,
}

impl Default for CyberAudio {
    fn default() -> Self {
        Self::new()
    }
}

impl CyberAudio {
    pub fn new() -> Self {
        Self {
            #[cfg(target_arch = "wasm32")]
            ctx: None,
            #[cfg(not(target_arch = "wasm32"))]
            engine: Arc::new(Mutex::new(SynthEngine::new())),
            #[cfg(not(target_arch = "wasm32"))]
            device: None,
            #[cfg(not(target_arch = "wasm32"))]
            init_attempted: false,
        }
    }

    /// Pre-open the native audio stream at startup so the first keystroke never stalls 10–40ms on ALSA/PipeWire init.
    pub fn prewarm(&mut self, enabled: bool) {
        if !enabled {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = self.ensure_native_device();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn ensure_native_device(&mut self) -> bool {
        if self.device.is_some() {
            return true;
        }
        if self.init_attempted {
            return false;
        }
        self.init_attempted = true;
        let eng = Arc::clone(&self.engine);
        let params = tinyaudio::OutputDeviceParameters {
            channels_count: 2,
            sample_rate: SAMPLE_RATE as usize,
            // 128 frames @ 48 kHz = 2.67 ms period (matches PipeWire native low-latency quantum)
            channel_sample_count: 128,
        };
        match tinyaudio::run_output_device(params, move |data| {
            if let Ok(mut guard) = eng.try_lock() {
                guard.mix_into(data);
            } else {
                data.fill(0.0);
            }
        }) {
            Ok(dev) => {
                self.device = Some(dev);
                true
            }
            Err(_) => false,
        }
    }

    /// Play a keystroke hit synthesized for the selected mechanical switch profile
    /// with subtle ±4% column pitch & stereo spread.
    pub fn play_hit(&mut self, key_col_hint: usize, profile: SoundProfile, enabled: bool) {
        if !enabled {
            return;
        }
        let col_norm = ((key_col_hint % 10) as f32) / 9.0; // 0..1 across keyboard
        let pitch_mult = 0.96 + col_norm * 0.08;
        #[cfg(not(target_arch = "wasm32"))]
        let pan = (col_norm - 0.5) * 0.30;

        #[cfg(target_arch = "wasm32")]
        self.trigger_wasm_switch(profile, pitch_mult);

        #[cfg(not(target_arch = "wasm32"))]
        if self.ensure_native_device() {
            if let Ok(mut eng) = self.engine.lock() {
                match profile {
                    SoundProfile::PbtThock => {
                        eng.spawn(Voice {
                            active: true,
                            kind: WaveKind::Triangle,
                            delay_samples: 0,
                            age_samples: 0,
                            duration_samples: (SAMPLE_RATE * 0.026) as u32,
                            freq_start: 178.0 * pitch_mult,
                            freq_end: 62.0 * pitch_mult,
                            gain: 0.30,
                            phase: 0.0,
                            lp_state: 0.0,
                            lp_alpha: 0.24,
                            pan,
                        });
                        eng.spawn(Voice {
                            active: true,
                            kind: WaveKind::ClickNoise,
                            delay_samples: 0,
                            age_samples: 0,
                            duration_samples: (SAMPLE_RATE * 0.0045) as u32,
                            freq_start: 2400.0,
                            freq_end: 1800.0,
                            gain: 0.14,
                            phase: 0.0,
                            lp_state: 0.0,
                            lp_alpha: 0.52,
                            pan,
                        });
                    }
                    SoundProfile::ClickyBlue => {
                        // Tactile housing snap + sharp dual-stage click jacket
                        eng.spawn(Voice {
                            active: true,
                            kind: WaveKind::Triangle,
                            delay_samples: 0,
                            age_samples: 0,
                            duration_samples: (SAMPLE_RATE * 0.018) as u32,
                            freq_start: 285.0 * pitch_mult,
                            freq_end: 118.0 * pitch_mult,
                            gain: 0.22,
                            phase: 0.0,
                            lp_state: 0.0,
                            lp_alpha: 0.42,
                            pan,
                        });
                        eng.spawn(Voice {
                            active: true,
                            kind: WaveKind::ClickNoise,
                            delay_samples: 0,
                            age_samples: 0,
                            duration_samples: (SAMPLE_RATE * 0.005) as u32,
                            freq_start: 3800.0,
                            freq_end: 2200.0,
                            gain: 0.32,
                            phase: 0.0,
                            lp_state: 0.0,
                            lp_alpha: 0.85,
                            pan,
                        });
                        eng.spawn(Voice {
                            active: true,
                            kind: WaveKind::ClickNoise,
                            delay_samples: (SAMPLE_RATE * 0.0085) as u32,
                            age_samples: 0,
                            duration_samples: (SAMPLE_RATE * 0.0035) as u32,
                            freq_start: 4200.0,
                            freq_end: 2600.0,
                            gain: 0.18,
                            phase: 0.0,
                            lp_state: 0.0,
                            lp_alpha: 0.90,
                            pan,
                        });
                    }
                    SoundProfile::SilentLinear => {
                        // Silicone-damped quiet bottom-out
                        eng.spawn(Voice {
                            active: true,
                            kind: WaveKind::Sine,
                            delay_samples: 0,
                            age_samples: 0,
                            duration_samples: (SAMPLE_RATE * 0.019) as u32,
                            freq_start: 122.0 * pitch_mult,
                            freq_end: 48.0 * pitch_mult,
                            gain: 0.18,
                            phase: 0.0,
                            lp_state: 0.0,
                            lp_alpha: 0.16,
                            pan,
                        });
                        eng.spawn(Voice {
                            active: true,
                            kind: WaveKind::ClickNoise,
                            delay_samples: 0,
                            age_samples: 0,
                            duration_samples: (SAMPLE_RATE * 0.0025) as u32,
                            freq_start: 1400.0,
                            freq_end: 900.0,
                            gain: 0.06,
                            phase: 0.0,
                            lp_state: 0.0,
                            lp_alpha: 0.28,
                            pan,
                        });
                    }
                    SoundProfile::Typewriter => {
                        // Mechanical hammer impact + metallic slug clack
                        eng.spawn(Voice {
                            active: true,
                            kind: WaveKind::Triangle,
                            delay_samples: 0,
                            age_samples: 0,
                            duration_samples: (SAMPLE_RATE * 0.032) as u32,
                            freq_start: 146.0 * pitch_mult,
                            freq_end: 44.0 * pitch_mult,
                            gain: 0.34,
                            phase: 0.0,
                            lp_state: 0.0,
                            lp_alpha: 0.36,
                            pan,
                        });
                        eng.spawn(Voice {
                            active: true,
                            kind: WaveKind::ClickNoise,
                            delay_samples: 0,
                            age_samples: 0,
                            duration_samples: (SAMPLE_RATE * 0.011) as u32,
                            freq_start: 3000.0,
                            freq_end: 1400.0,
                            gain: 0.28,
                            phase: 0.0,
                            lp_state: 0.0,
                            lp_alpha: 0.78,
                            pan,
                        });
                    }
                    SoundProfile::CyberSynth => {
                        // Crisp optical glass-sine transient + harmonic chirp
                        eng.spawn(Voice {
                            active: true,
                            kind: WaveKind::Sine,
                            delay_samples: 0,
                            age_samples: 0,
                            duration_samples: (SAMPLE_RATE * 0.025) as u32,
                            freq_start: 315.0 * pitch_mult,
                            freq_end: 155.0 * pitch_mult,
                            gain: 0.20,
                            phase: 0.0,
                            lp_state: 0.0,
                            lp_alpha: 0.55,
                            pan,
                        });
                        eng.spawn(Voice {
                            active: true,
                            kind: WaveKind::Sine,
                            delay_samples: 0,
                            age_samples: 0,
                            duration_samples: (SAMPLE_RATE * 0.011) as u32,
                            freq_start: 630.0 * pitch_mult,
                            freq_end: 440.0 * pitch_mult,
                            gain: 0.09,
                            phase: 0.0,
                            lp_state: 0.0,
                            lp_alpha: 0.65,
                            pan,
                        });
                    }
                }
            }
        }
    }

    /// Quiet warm pentatonic harmonic chime fired ONLY on clean zero-typo word completion.
    pub fn play_word_complete(&mut self, phrase_step: usize, enabled: bool) {
        if !enabled {
            return;
        }
        let freq = WORD_CHIME_NOTES[phrase_step % WORD_CHIME_NOTES.len()];
        #[cfg(target_arch = "wasm32")]
        self.trigger_wasm_tone(freq, freq, 0.095, 0.028, web_sys::OscillatorType::Sine, 1800.0);

        #[cfg(not(target_arch = "wasm32"))]
        if self.ensure_native_device() {
            if let Ok(mut eng) = self.engine.lock() {
                eng.spawn(Voice {
                    active: true,
                    kind: WaveKind::Sine,
                    delay_samples: 0,
                    age_samples: 0,
                    duration_samples: (SAMPLE_RATE * 0.095) as u32,
                    freq_start: freq,
                    freq_end: freq,
                    gain: 0.085,
                    phase: 0.0,
                    lp_state: 0.0,
                    lp_alpha: 0.45,
                    pan: 0.0,
                });
            }
        }
    }

    /// Subtle key-release tick for Backspace.
    pub fn play_backspace(&mut self, enabled: bool) {
        if !enabled {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        self.trigger_wasm_tone(340.0, 210.0, 0.016, 0.024, web_sys::OscillatorType::Triangle, 1200.0);

        #[cfg(not(target_arch = "wasm32"))]
        if self.ensure_native_device() {
            if let Ok(mut eng) = self.engine.lock() {
                eng.spawn(Voice {
                    active: true,
                    kind: WaveKind::Triangle,
                    delay_samples: 0,
                    age_samples: 0,
                    duration_samples: (SAMPLE_RATE * 0.016) as u32,
                    freq_start: 340.0,
                    freq_end: 210.0,
                    gain: 0.11,
                    phase: 0.0,
                    lp_state: 0.0,
                    lp_alpha: 0.25,
                    pan: 0.12,
                });
            }
        }
    }

    /// Gentle damped felt thud on error (replaces harsh sawtooth buzzer to protect flow state).
    pub fn play_error(&mut self, enabled: bool) {
        if !enabled {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        self.trigger_wasm_tone(114.0, 56.0, 0.044, 0.055, web_sys::OscillatorType::Sine, 320.0);

        #[cfg(not(target_arch = "wasm32"))]
        if self.ensure_native_device() {
            if let Ok(mut eng) = self.engine.lock() {
                eng.spawn(Voice {
                    active: true,
                    kind: WaveKind::Sine,
                    delay_samples: 0,
                    age_samples: 0,
                    duration_samples: (SAMPLE_RATE * 0.044) as u32,
                    freq_start: 114.0,
                    freq_end: 56.0,
                    gain: 0.22,
                    phase: 0.0,
                    lp_state: 0.0,
                    lp_alpha: 0.14,
                    pan: 0.0,
                });
            }
        }
    }

    /// Warm resolving chord on lesson completion.
    pub fn play_lesson_complete(&mut self, clean: bool, enabled: bool) {
        if !enabled {
            return;
        }
        let notes: &[f32] = if clean {
            &[523.25, 659.25, 783.99]
        } else {
            &[440.0, 659.25]
        };
        self.trigger_arpeggio(notes, 0.055, 0.14);
    }

    /// Bright ascending 4-note hardware chime on key mastery or 3D deck unlock.
    pub fn play_unlock(&mut self, enabled: bool) {
        if !enabled {
            return;
        }
        self.trigger_arpeggio(&[440.0, 659.25, 880.0, 1174.66], 0.052, 0.17);
    }

    fn trigger_arpeggio(&mut self, notes: &[f32], step_sec: f32, dur_sec: f32) {
        #[cfg(target_arch = "wasm32")]
        {
            let Some(ctx) = self.ensure_ctx() else { return };
            let now = ctx.current_time();
            for (i, &freq) in notes.iter().enumerate() {
                let t = now + (i as f64) * (step_sec as f64);
                if let (Ok(osc), Ok(filter), Ok(gain)) = (
                    ctx.create_oscillator(),
                    ctx.create_biquad_filter(),
                    ctx.create_gain(),
                ) {
                    osc.set_type(web_sys::OscillatorType::Triangle);
                    let _ = osc.frequency().set_value_at_time(freq, t);
                    filter.set_type(web_sys::BiquadFilterType::Lowpass);
                    let _ = filter.frequency().set_value_at_time(2200.0, t);
                    let _ = gain.gain().set_value_at_time(0.036, t);
                    let _ = gain
                        .gain()
                        .exponential_ramp_to_value_at_time(0.0005, t + dur_sec as f64);
                    let _ = osc.connect_with_audio_node(&filter);
                    let _ = filter.connect_with_audio_node(&gain);
                    let _ = gain.connect_with_audio_node(&ctx.destination());
                    let _ = osc.start_with_when(t);
                    let _ = osc.stop_with_when(t + dur_sec as f64 + 0.015);
                }
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        if self.ensure_native_device() {
            if let Ok(mut eng) = self.engine.lock() {
                for (i, &freq) in notes.iter().enumerate() {
                    eng.spawn(Voice {
                        active: true,
                        kind: WaveKind::Triangle,
                        delay_samples: ((i as f32) * step_sec * SAMPLE_RATE) as u32,
                        age_samples: 0,
                        duration_samples: (dur_sec * SAMPLE_RATE) as u32,
                        freq_start: freq,
                        freq_end: freq,
                        gain: 0.13,
                        phase: 0.0,
                        lp_state: 0.0,
                        lp_alpha: 0.32,
                        pan: ((i as f32) - 1.5) * 0.06,
                    });
                }
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn ensure_ctx(&mut self) -> Option<&web_sys::AudioContext> {
        if self.ctx.is_none() {
            if let Ok(ctx) = web_sys::AudioContext::new() {
                self.ctx = Some(ctx);
            }
        }
        if let Some(ref ctx) = self.ctx {
            let _ = ctx.resume();
        }
        self.ctx.as_ref()
    }

    #[cfg(target_arch = "wasm32")]
    fn trigger_wasm_switch(&mut self, profile: SoundProfile, pitch_mult: f32) {
        match profile {
            SoundProfile::PbtThock => {
                self.trigger_wasm_tone(
                    178.0 * pitch_mult,
                    62.0 * pitch_mult,
                    0.026,
                    0.085,
                    web_sys::OscillatorType::Triangle,
                    950.0,
                );
                self.trigger_wasm_tone(
                    1850.0 * pitch_mult,
                    920.0 * pitch_mult,
                    0.006,
                    0.018,
                    web_sys::OscillatorType::Sine,
                    2600.0,
                );
            }
            SoundProfile::ClickyBlue => {
                self.trigger_wasm_tone(
                    285.0 * pitch_mult,
                    118.0 * pitch_mult,
                    0.018,
                    0.065,
                    web_sys::OscillatorType::Triangle,
                    1900.0,
                );
                self.trigger_wasm_tone(
                    3200.0 * pitch_mult,
                    1600.0 * pitch_mult,
                    0.007,
                    0.042,
                    web_sys::OscillatorType::Square,
                    4200.0,
                );
            }
            SoundProfile::SilentLinear => {
                self.trigger_wasm_tone(
                    122.0 * pitch_mult,
                    48.0 * pitch_mult,
                    0.019,
                    0.045,
                    web_sys::OscillatorType::Sine,
                    520.0,
                );
            }
            SoundProfile::Typewriter => {
                self.trigger_wasm_tone(
                    146.0 * pitch_mult,
                    44.0 * pitch_mult,
                    0.032,
                    0.095,
                    web_sys::OscillatorType::Triangle,
                    1400.0,
                );
                self.trigger_wasm_tone(
                    2400.0 * pitch_mult,
                    980.0 * pitch_mult,
                    0.011,
                    0.045,
                    web_sys::OscillatorType::Sawtooth,
                    3200.0,
                );
            }
            SoundProfile::CyberSynth => {
                self.trigger_wasm_tone(
                    315.0 * pitch_mult,
                    155.0 * pitch_mult,
                    0.025,
                    0.062,
                    web_sys::OscillatorType::Sine,
                    2400.0,
                );
                self.trigger_wasm_tone(
                    630.0 * pitch_mult,
                    440.0 * pitch_mult,
                    0.012,
                    0.026,
                    web_sys::OscillatorType::Sine,
                    3000.0,
                );
            }
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn trigger_wasm_tone(
        &mut self,
        f_start: f32,
        f_end: f32,
        dur: f64,
        vol: f32,
        wave: web_sys::OscillatorType,
        cutoff_hz: f32,
    ) {
        let Some(ctx) = self.ensure_ctx() else { return };
        let now = ctx.current_time();
        if let (Ok(osc), Ok(filter), Ok(gain)) = (
            ctx.create_oscillator(),
            ctx.create_biquad_filter(),
            ctx.create_gain(),
        ) {
            osc.set_type(wave);
            let _ = osc.frequency().set_value_at_time(f_start, now);
            if (f_end - f_start).abs() > 0.5 {
                let _ = osc
                    .frequency()
                    .exponential_ramp_to_value_at_time(f_end.max(20.0), now + dur);
            }
            filter.set_type(web_sys::BiquadFilterType::Lowpass);
            let _ = filter.frequency().set_value_at_time(cutoff_hz, now);
            let _ = gain.gain().set_value_at_time(vol, now);
            let _ = gain
                .gain()
                .exponential_ramp_to_value_at_time(0.0005, now + dur + 0.004);
            let _ = osc.connect_with_audio_node(&filter);
            let _ = filter.connect_with_audio_node(&gain);
            let _ = gain.connect_with_audio_node(&ctx.destination());
            let _ = osc.start_with_when(now);
            let _ = osc.stop_with_when(now + dur + 0.008);
        }
    }
}
