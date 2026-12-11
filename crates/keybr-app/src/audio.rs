//! Ultra-low-latency procedural cyberpunk mechanical switch & combo audio synth.
//! Uses browser WebAudio (`AudioContext`) directly on WASM (zero sample downloads, <2ms trigger).

pub struct CyberAudio {
    #[cfg(target_arch = "wasm32")]
    ctx: Option<web_sys::AudioContext>,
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
        }
    }

    pub fn play_hit(&mut self, streak: usize, enabled: bool) {
        if !enabled {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.trigger_wasm_hit(streak);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = streak;
        }
    }

    pub fn play_error(&mut self, enabled: bool) {
        if !enabled {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.trigger_wasm_error();
        }
    }

    pub fn play_unlock(&mut self, enabled: bool) {
        if !enabled {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.trigger_wasm_arpeggio();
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
    fn trigger_wasm_hit(&mut self, streak: usize) {
        let Some(ctx) = self.ensure_ctx() else { return };
        let now = ctx.current_time();

        // Tactile mechanical switch thock (short triangle chirp 240Hz -> 90Hz)
        if let (Ok(osc), Ok(gain)) = (ctx.create_oscillator(), ctx.create_gain()) {
            osc.set_type(web_sys::OscillatorType::Triangle);
            let _ = osc.frequency().set_value_at_time(260.0, now);
            let _ = osc
                .frequency()
                .exponential_ramp_to_value_at_time(78.0, now + 0.028);
            let _ = gain.gain().set_value_at_time(0.09, now);
            let _ = gain
                .gain()
                .exponential_ramp_to_value_at_time(0.0008, now + 0.032);
            let _ = osc.connect_with_audio_node(&gain);
            let _ = gain.connect_with_audio_node(&ctx.destination());
            let _ = osc.start_with_when(now);
            let _ = osc.stop_with_when(now + 0.035);
        }

        // Subtle futuristic pentatonic harmonic rising with combo streak
        const PENTATONIC: [f32; 8] = [523.25, 587.33, 659.25, 783.99, 880.0, 1046.5, 1174.66, 1318.5];
        let freq = PENTATONIC[streak % PENTATONIC.len()];
        if let (Ok(osc), Ok(gain)) = (ctx.create_oscillator(), ctx.create_gain()) {
            osc.set_type(web_sys::OscillatorType::Sine);
            let _ = osc.frequency().set_value_at_time(freq, now);
            let _ = gain.gain().set_value_at_time(0.022, now);
            let _ = gain
                .gain()
                .exponential_ramp_to_value_at_time(0.0005, now + 0.055);
            let _ = osc.connect_with_audio_node(&gain);
            let _ = gain.connect_with_audio_node(&ctx.destination());
            let _ = osc.start_with_when(now);
            let _ = osc.stop_with_when(now + 0.06);
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn trigger_wasm_error(&mut self) {
        let Some(ctx) = self.ensure_ctx() else { return };
        let now = ctx.current_time();
        if let (Ok(osc), Ok(gain)) = (ctx.create_oscillator(), ctx.create_gain()) {
            osc.set_type(web_sys::OscillatorType::Sawtooth);
            let _ = osc.frequency().set_value_at_time(142.0, now);
            let _ = osc
                .frequency()
                .exponential_ramp_to_value_at_time(86.0, now + 0.085);
            let _ = gain.gain().set_value_at_time(0.06, now);
            let _ = gain
                .gain()
                .exponential_ramp_to_value_at_time(0.0008, now + 0.09);
            let _ = osc.connect_with_audio_node(&gain);
            let _ = gain.connect_with_audio_node(&ctx.destination());
            let _ = osc.start_with_when(now);
            let _ = osc.stop_with_when(now + 0.095);
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn trigger_wasm_arpeggio(&mut self) {
        let Some(ctx) = self.ensure_ctx() else { return };
        let now = ctx.current_time();
        for (i, &freq) in [440.0f32, 659.25, 880.0, 1174.66].iter().enumerate() {
            let t = now + (i as f64) * 0.055;
            if let (Ok(osc), Ok(gain)) = (ctx.create_oscillator(), ctx.create_gain()) {
                osc.set_type(web_sys::OscillatorType::Triangle);
                let _ = osc.frequency().set_value_at_time(freq, t);
                let _ = gain.gain().set_value_at_time(0.045, t);
                let _ = gain
                    .gain()
                    .exponential_ramp_to_value_at_time(0.0005, t + 0.16);
                let _ = osc.connect_with_audio_node(&gain);
                let _ = gain.connect_with_audio_node(&ctx.destination());
                let _ = osc.start_with_when(t);
                let _ = osc.stop_with_when(t + 0.18);
            }
        }
    }
}
