//! Multi-layer programmable keyboard keymap parser & chord resolver.
//!
//! Supports two standard formats with zero external dependencies (native + WASM):
//! - `keymap-drawer` YAML (`keymap.yaml`, e.g. `~/.config/totem-overlay/keymap.yaml`)
//! - ZMK devicetree `.keymap` (`bindings = < &kp Q &hm LALT S &lt 1 SPACE ... >;`)
//!
//! Resolves any target character into its exact physical layer, tap position, and
//! hold-trigger positions (layer-hold thumbs + opposite-hand Shift) so the 3D deck
//! can auto-switch layers and illuminate real split-keyboard chords.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum BindingKind {
    #[default]
    Normal,
    Trans,
    Held,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct KeymapBinding {
    pub tap: String,
    #[serde(default)]
    pub hold: Option<String>,
    #[serde(default)]
    pub kind: BindingKind,
}

impl KeymapBinding {
    pub fn normal(tap: impl Into<String>, hold: Option<String>) -> Self {
        Self {
            tap: tap.into(),
            hold,
            kind: BindingKind::Normal,
        }
    }

    pub fn trans() -> Self {
        Self {
            tap: String::new(),
            hold: None,
            kind: BindingKind::Trans,
        }
    }

    pub fn held() -> Self {
        Self {
            tap: String::new(),
            hold: None,
            kind: BindingKind::Held,
        }
    }

    pub fn none() -> Self {
        Self {
            tap: String::new(),
            hold: None,
            kind: BindingKind::None,
        }
    }

    /// True if `tap` is an unknown-tap placeholder (`"?"`) paired with a known hold action.
    pub fn is_placeholder_tap(&self) -> bool {
        self.kind == BindingKind::Normal && self.tap.trim() == "?" && self.hold.is_some()
    }

    /// Compact primary display legend for a 3D keycap face.
    pub fn primary_label(&self) -> &str {
        match self.kind {
            BindingKind::Trans => "·",
            BindingKind::Held => "HELD",
            BindingKind::None => "",
            BindingKind::Normal => {
                if self.is_placeholder_tap() {
                    self.hold.as_deref().unwrap_or("")
                } else {
                    self.tap.as_str()
                }
            }
        }
    }

    /// Secondary hold legend rendered subtly below the primary legend (omitted if already promoted).
    pub fn secondary_hold_label(&self) -> Option<&str> {
        if self.kind != BindingKind::Normal || self.is_placeholder_tap() {
            return None;
        }
        self.hold.as_deref().filter(|h| !h.is_empty())
    }

    /// Character directly produced when tapping this binding (lowercase for letters).
    pub fn output_char(&self) -> Option<char> {
        if self.kind != BindingKind::Normal || self.is_placeholder_tap() {
            return None;
        }
        token_to_char(&self.tap)
    }

    /// True if tapping or holding this binding acts as Shift.
    pub fn is_shift_key(&self) -> bool {
        if self.kind != BindingKind::Normal {
            return false;
        }
        let check = |s: &str| {
            matches!(
                s.trim().to_ascii_uppercase().as_str(),
                "SHIFT" | "SHFT" | "LSHFT" | "RSHFT" | "LSHIFT" | "RSHIFT" | "LSFT" | "RSFT"
            )
        };
        check(&self.tap) || self.hold.as_deref().is_some_and(check)
    }

    /// True if tapping this binding acts as Backspace.
    pub fn is_backspace_key(&self) -> bool {
        self.kind == BindingKind::Normal
            && matches!(
                self.tap.trim().to_ascii_uppercase().as_str(),
                "BSPC" | "BKSP" | "BACKSPACE"
            )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeymapLayer {
    pub name: String,
    pub short_name: String,
    pub keys: Vec<KeymapBinding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomKeymap {
    pub name: String,
    #[serde(default)]
    pub keyboard_hint: Option<String>,
    pub layers: Vec<KeymapLayer>,
}

/// Exact physical chord needed to produce a character on a layered keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedChord {
    pub layer_idx: usize,
    pub layer_name: String,
    pub key_pos: usize,
    pub hold_positions: Vec<usize>,
    pub hold_labels: Vec<String>,
    pub tap_label: String,
    pub needs_shift: bool,
}

impl CustomKeymap {
    /// Parse either `keymap-drawer` YAML (`keymap.yaml`) or ZMK `.keymap` devicetree text.
    pub fn parse(source: &str, name_hint: Option<&str>) -> Result<Self, String> {
        let trimmed = source.trim();
        if trimmed.is_empty() {
            return Err("Keymap text is empty.".to_string());
        }
        let is_zmk_dts = trimmed.contains("bindings")
            && trimmed.contains('<')
            && (trimmed.contains("&kp")
                || trimmed.contains("&trans")
                || trimmed.contains("&lt")
                || trimmed.contains("&mt")
                || trimmed.contains("&mo"));
        if is_zmk_dts {
            parse_zmk_keymap(trimmed, name_hint)
        } else {
            parse_keymap_drawer_yaml(trimmed, name_hint)
        }
    }

    /// Built-in stock Mechboards / GEIGEIGEIST Totem 38 4-layer preset (`BASE / NAVI / SYM / ADJ`).
    pub fn builtin_totem_38() -> Self {
        const STOCK_YAML: &str = r##"
layout: {zmk_keyboard: totem}
layers:
  BASE:
    - [Q, W, E, R, T, Y, U, I, O, P]
    - [A, {t: S, h: Alt}, {t: D, h: Ctrl}, {t: F, h: Shift}, G, H, {t: J, h: Shift}, {t: K, h: Ctrl}, {t: L, h: AltGr}, ;]
    - [{t: "?", h: Shift}, Z, X, C, V, B, N, M, ",", ., /, /]
    - [{t: "?", h: GUI}, {t: "?", h: Ctrl}, {t: SPACE, h: NAVI}, {t: RET, h: SYM}, BSPC, BSPC]
  NAVI (hold SPACE):
    - [ESC, BT CLR, UP, "=", "{", "}", KP 7, KP 8, KP 9, KP +]
    - [LSHFT, LEFT, DOWN, RIGHT, "[", "]", KP 4, KP 5, KP 6, KP -]
    - [{type: trans}, DEL, PG UP, CAPS, PG DN, (, ), KP 1, KP 2, KP 3, KP *, {type: trans}]
    - [{type: trans}, {type: trans}, {type: held}, ADJ, KP 0, {type: trans}]
  SYM (hold RET):
    - ["!", "@", "#", $, "%", ^, "&", AltGr+U, "'", '"']
    - [AltGr+A, {type: trans}, AltGr+S, {type: trans}, {type: trans}, MUTE, Sft+ AltGr+4, AltGr+5, AltGr+4, AltGr+O]
    - [{type: trans}, AltGr+ F18, AltGr+ F19, {type: trans}, {type: trans}, {type: trans}, VOL DN, VOL UP, PREV, NEXT, \, {type: trans}]
    - [{type: trans}, GIF, ADJ, {type: held}, PLAY PAUSE, {type: trans}]
  ADJ (hold SPACE + RET):
    - [RESET, BT CLR, OUT TOG, {type: trans}, {type: trans}, {type: trans}, F7, F8, F9, F12]
    - [BOOT LOADER, BT NXT, {type: trans}, {type: trans}, {type: trans}, {type: trans}, F4, F5, F6, F11]
    - [STUDIO UNLOCK, {type: trans}, BT PRV, {type: trans}, {type: trans}, {type: trans}, {type: trans}, F1, F2, F3, F10, {type: trans}]
    - [{type: trans}, {type: trans}, {type: held}, {type: held}, {type: trans}, {type: trans}]
"##;
        Self::parse(STOCK_YAML, Some("TOTEM 38")).expect("built-in totem preset must parse")
    }

    pub fn key_count(&self) -> usize {
        self.layers.first().map(|l| l.keys.len()).unwrap_or(0)
    }

    pub fn base_layer(&self) -> Option<&KeymapLayer> {
        self.layers.first()
    }

    /// Physical trigger positions held to activate `layer_idx`.
    pub fn layer_triggers(&self, layer_idx: usize) -> Vec<usize> {
        if layer_idx == 0 {
            return Vec::new();
        }
        let Some(layer) = self.layers.get(layer_idx) else {
            return Vec::new();
        };

        // 1. Explicit `{type: held}` markers in keymap-drawer YAML are ground truth.
        let held_positions: Vec<usize> = layer
            .keys
            .iter()
            .enumerate()
            .filter_map(|(pos, b)| (b.kind == BindingKind::Held).then_some(pos))
            .collect();
        if !held_positions.is_empty() {
            return held_positions;
        }

        // 2. Otherwise search BASE layer for a hold-tap or layer key targeting `layer.short_name`.
        let want = layer.short_name.to_ascii_uppercase();
        if let Some(base) = self.layers.first() {
            let direct: Vec<usize> = base
                .keys
                .iter()
                .enumerate()
                .filter_map(|(pos, b)| {
                    if b.kind != BindingKind::Normal {
                        return None;
                    }
                    let hold_match = b
                        .hold
                        .as_deref()
                        .is_some_and(|h| h.trim().to_ascii_uppercase() == want);
                    let tap_match = b.tap.trim().to_ascii_uppercase() == want;
                    (hold_match || tap_match).then_some(pos)
                })
                .collect();
            if !direct.is_empty() {
                return direct;
            }
        }

        // 3. Chained layer triggers (e.g. ADJ triggered by holding NAVI + pressing ADJ key).
        for (other_idx, other) in self.layers.iter().enumerate().skip(1) {
            if other_idx == layer_idx {
                continue;
            }
            if let Some(pos) = other.keys.iter().position(|b| {
                b.kind == BindingKind::Normal
                    && (b.tap.trim().to_ascii_uppercase() == want
                        || b.hold
                            .as_deref()
                            .is_some_and(|h| h.trim().to_ascii_uppercase() == want))
            }) {
                let mut combo = self.layer_triggers(other_idx);
                if !combo.contains(&pos) {
                    combo.push(pos);
                }
                return combo;
            }
        }

        Vec::new()
    }

    /// Resolve a physical Backspace key position on the base layer.
    pub fn find_backspace_pos(&self) -> Option<usize> {
        self.base_layer()?
            .keys
            .iter()
            .position(KeymapBinding::is_backspace_key)
    }

    /// Resolve any typable character into its physical layer, tap key, and held trigger keys.
    pub fn resolve_char(&self, ch: char) -> Option<ResolvedChord> {
        // 1. Direct match on any layer (BASE first, then NAVI / SYM / ADJ ...).
        //    For lowercase letters, match case-insensitively on layer keys; uppercase needs Shift.
        if !ch.is_ascii_uppercase() {
            for (layer_idx, layer) in self.layers.iter().enumerate() {
                if let Some((pos, binding)) = layer
                    .keys
                    .iter()
                    .enumerate()
                    .find(|(_, b)| b.output_char() == Some(ch))
                {
                    return Some(self.build_chord(layer_idx, pos, binding, false));
                }
            }
        }

        // 2. Uppercase ASCII letter -> base lowercase key + Shift.
        if ch.is_ascii_uppercase() {
            let lower = ch.to_ascii_lowercase();
            for (layer_idx, layer) in self.layers.iter().enumerate() {
                if let Some((pos, binding)) = layer
                    .keys
                    .iter()
                    .enumerate()
                    .find(|(_, b)| b.output_char() == Some(lower))
                {
                    return Some(self.build_chord(layer_idx, pos, binding, true));
                }
            }
        }

        // 3. Shifted punctuation / symbol fallback (e.g. `?` -> Shift + `/`, `:` -> Shift + `;`,
        //    `_` -> Shift + `-` on NAVI, `<` -> Shift + `,`).
        if let Some(unshifted) = unshifted_ascii_pair(ch) {
            for (layer_idx, layer) in self.layers.iter().enumerate() {
                if let Some((pos, binding)) = layer
                    .keys
                    .iter()
                    .enumerate()
                    .find(|(_, b)| b.output_char() == Some(unshifted))
                {
                    return Some(self.build_chord(layer_idx, pos, binding, true));
                }
            }
        }

        None
    }

    fn build_chord(
        &self,
        layer_idx: usize,
        key_pos: usize,
        binding: &KeymapBinding,
        needs_shift: bool,
    ) -> ResolvedChord {
        let layer = &self.layers[layer_idx];
        let mut hold_positions = self.layer_triggers(layer_idx);
        let mut hold_labels: Vec<String> = hold_positions
            .iter()
            .map(|&p| self.describe_trigger(p, &layer.short_name))
            .collect();

        if needs_shift {
            if let Some(shift_pos) = self.pick_shift_pos(layer_idx, key_pos, &hold_positions) {
                if !hold_positions.contains(&shift_pos) {
                    hold_positions.push(shift_pos);
                    hold_labels.push(self.describe_shift(layer_idx, shift_pos));
                }
            }
        }

        let tap_label = self
            .base_layer()
            .and_then(|b| b.keys.get(key_pos))
            .map(|b| {
                let p = b.primary_label();
                if p.is_empty() {
                    binding.primary_label().to_string()
                } else {
                    p.to_string()
                }
            })
            .unwrap_or_else(|| binding.primary_label().to_string());

        ResolvedChord {
            layer_idx,
            layer_name: layer.short_name.clone(),
            key_pos,
            hold_positions,
            hold_labels,
            tap_label,
            needs_shift,
        }
    }

    fn describe_trigger(&self, pos: usize, target_layer: &str) -> String {
        if let Some(base_b) = self.base_layer().and_then(|l| l.keys.get(pos)) {
            let tap = base_b.primary_label();
            if !tap.is_empty() && !tap.eq_ignore_ascii_case(target_layer) {
                return format!("{tap}->{target_layer}");
            }
        }
        target_layer.to_string()
    }

    fn describe_shift(&self, layer_idx: usize, pos: usize) -> String {
        if let Some(b) = self.layers.get(layer_idx).and_then(|l| l.keys.get(pos)) {
            if b.is_shift_key() && b.hold.is_none() {
                return "SHIFT".to_string();
            }
        }
        if let Some(base_b) = self.base_layer().and_then(|l| l.keys.get(pos)) {
            let tap = base_b.primary_label();
            if !tap.is_empty() && !tap.eq_ignore_ascii_case("SHIFT") && !tap.eq_ignore_ascii_case("SHFT") {
                return format!("{tap}->SHIFT");
            }
        }
        "SHIFT".to_string()
    }

    fn pick_shift_pos(
        &self,
        layer_idx: usize,
        target_pos: usize,
        already_held: &[usize],
    ) -> Option<usize> {
        let total = self.key_count();
        let target_left = is_left_half_pos(target_pos, total);

        let mut candidates: Vec<(usize, i32)> = Vec::new();
        let active_layer = self.layers.get(layer_idx)?;
        let base_layer = self.layers.first()?;

        for pos in 0..active_layer.keys.len() {
            if pos == target_pos || already_held.contains(&pos) {
                continue;
            }
            let effective = match active_layer.keys[pos].kind {
                BindingKind::Trans => base_layer.keys.get(pos),
                _ => Some(&active_layer.keys[pos]),
            };
            let Some(b) = effective else { continue };
            if !b.is_shift_key() {
                continue;
            }
            let is_left = is_left_half_pos(pos, total);
            let mut score = 0i32;
            // Strongly prefer opposite hand for clean ergonomic chording.
            if is_left != target_left {
                score += 100;
            }
            // Prefer dedicated Shift (or pure Shift on active layer) slightly over hold-tap when on same tier,
            // while still allowing home-row Shift (F/J) on opposite hand.
            if b.hold.is_none() || b.is_placeholder_tap() {
                score += 10;
            }
            candidates.push((pos, score));
        }

        candidates.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        candidates.first().map(|&(pos, _)| pos)
    }

    /// Collect all directly typable non-base layer characters (digits, brackets, operators, quotes, symbols)
    /// for generating targeted layer-chord drills.
    pub fn layer_drill_chars(&self) -> Vec<char> {
        let mut out = Vec::new();
        for layer in self.layers.iter().skip(1) {
            for b in &layer.keys {
                if let Some(ch) = b.output_char() {
                    if ch.is_ascii_graphic() && !ch.is_ascii_alphabetic() && !out.contains(&ch) {
                        out.push(ch);
                    }
                }
            }
        }
        out
    }

    /// Summary of all bindings across layers for a single physical slot (used in 3D hover tooltip).
    pub fn describe_slot(&self, pos: usize) -> String {
        let mut parts = Vec::new();
        for layer in &self.layers {
            let Some(b) = layer.keys.get(pos) else { continue };
            let txt = match b.kind {
                BindingKind::Trans => continue,
                BindingKind::None => continue,
                BindingKind::Held => "HELD".to_string(),
                BindingKind::Normal => {
                    if let Some(h) = b.secondary_hold_label() {
                        format!("{} (hold {})", b.primary_label(), h)
                    } else {
                        b.primary_label().to_string()
                    }
                }
            };
            if !txt.is_empty() {
                parts.push(format!("{}: {}", layer.short_name, txt));
            }
        }
        if parts.is_empty() {
            format!("POS #{pos} · (transparent)")
        } else {
            format!("POS #{pos} · {}", parts.join("  |  "))
        }
    }

    /// Export this keymap to `keymap-drawer` YAML (`keymap.yaml`) so external tools like
    /// `TotemOverlay.sh` stay in sync after live ZMK Studio edits.
    pub fn to_keymap_drawer_yaml(&self) -> String {
        let mut out = String::new();
        out.push_str("# Exported live from ZMK Studio by keybr-rs\n");
        if let Some(ref hint) = self.keyboard_hint {
            out.push_str(&format!("layout: {{zmk_keyboard: {hint}}}\n"));
        }
        out.push_str("layers:\n");
        let row_splits: &[usize] = match self.key_count() {
            38 => &[10, 10, 12, 6],
            42 => &[12, 12, 12, 6],
            34 => &[10, 10, 10, 4],
            _ => &[10],
        };
        for layer in &self.layers {
            out.push_str(&format!("  {}:\n", layer.name));
            let mut offset = 0usize;
            let mut split_idx = 0usize;
            while offset < layer.keys.len() {
                let take = row_splits
                    .get(split_idx)
                    .copied()
                    .unwrap_or(10)
                    .min(layer.keys.len() - offset);
                split_idx += 1;
                let items: Vec<String> = layer.keys[offset..offset + take]
                    .iter()
                    .map(format_yaml_binding)
                    .collect();
                out.push_str(&format!("    - [{}]\n", items.join(", ")));
                offset += take;
            }
        }
        out
    }
}

fn format_yaml_binding(b: &KeymapBinding) -> String {
    match b.kind {
        BindingKind::Trans => "{type: trans}".into(),
        BindingKind::Held => "{type: held}".into(),
        BindingKind::None => "{type: none}".into(),
        BindingKind::Normal => {
            if let Some(ref h) = b.hold {
                format!("{{t: {}, h: {}}}", yaml_quote(&b.tap), yaml_quote(h))
            } else {
                yaml_quote(&b.tap)
            }
        }
    }
}

fn yaml_quote(s: &str) -> String {
    if s.is_empty() {
        return "\"\"".into();
    }
    let needs_quote = s.chars().any(|c| {
        matches!(
            c,
            '!' | '@' | '#' | '%' | '^' | '&' | '*' | '{' | '}' | '[' | ']' | ',' | ':' | '"' | '\'' | '\\' | '?' | '=' | '|' | '>' | '<' | '`' | '~'
        )
    });
    if !needs_quote {
        return s.to_string();
    }
    if s == "\"" {
        return "'\"'".into();
    }
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// Approximate left/right half classification for common split matrix sizes (34, 38, 42, 58).
fn is_left_half_pos(pos: usize, total: usize) -> bool {
    match total {
        // Totem 38: 10 (5+5), 10 (5+5), 12 (6+6), 6 (3+3)
        38 => {
            if pos < 10 {
                pos < 5
            } else if pos < 20 {
                pos < 15
            } else if pos < 32 {
                pos < 26
            } else {
                pos < 35
            }
        }
        // Sweep 34: 10, 10, 10, 4
        34 => {
            if pos < 30 {
                (pos % 10) < 5
            } else {
                pos < 32
            }
        }
        // Corne 42: 12, 12, 12, 6
        42 => {
            if pos < 36 {
                (pos % 12) < 6
            } else {
                pos < 39
            }
        }
        // Sofle 58: 12, 12, 12, 14 (6+2enc? or 7+7), 8 -> approximate per-row half
        58 => {
            if pos < 36 {
                (pos % 12) < 6
            } else if pos < 50 {
                (pos - 36) < 7
            } else {
                (pos - 50) < 4
            }
        }
        _ => (pos % 10) < 5,
    }
}

fn token_to_char(raw: &str) -> Option<char> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let mut chars = s.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        if ch.is_ascii_alphabetic() {
            return Some(ch.to_ascii_lowercase());
        }
        if ch.is_ascii_graphic() {
            return Some(ch);
        }
        return None;
    }

    let upper = s.to_ascii_uppercase();
    match upper.as_str() {
        "SPACE" | "SPC" => Some(' '),
        "TAB" => Some('\t'),
        "KP 0" | "KP_N0" | "KP0" | "N0" => Some('0'),
        "KP 1" | "KP_N1" | "KP1" | "N1" => Some('1'),
        "KP 2" | "KP_N2" | "KP2" | "N2" => Some('2'),
        "KP 3" | "KP_N3" | "KP3" | "N3" => Some('3'),
        "KP 4" | "KP_N4" | "KP4" | "N4" => Some('4'),
        "KP 5" | "KP_N5" | "KP5" | "N5" => Some('5'),
        "KP 6" | "KP_N6" | "KP6" | "N6" => Some('6'),
        "KP 7" | "KP_N7" | "KP7" | "N7" => Some('7'),
        "KP 8" | "KP_N8" | "KP8" | "N8" => Some('8'),
        "KP 9" | "KP_N9" | "KP9" | "N9" => Some('9'),
        "KP +" | "KP_PLUS" | "PLUS" => Some('+'),
        "KP -" | "KP_MINUS" | "MINUS" => Some('-'),
        "KP *" | "KP_MULTIPLY" | "KP_ASTERISK" | "STAR" | "ASTRK" | "ASTERISK" => Some('*'),
        "KP /" | "KP_DIVIDE" | "FSLH" | "SLASH" => Some('/'),
        "KP ." | "KP_DOT" | "DOT" | "PERIOD" => Some('.'),
        "KP =" | "KP_EQUAL" | "EQUAL" => Some('='),
        "COMMA" => Some(','),
        "SEMI" | "SEMICOLON" => Some(';'),
        "COLON" => Some(':'),
        "SQT" | "APOS" => Some('\''),
        "DQT" => Some('"'),
        "BSLH" => Some('\\'),
        "PIPE" => Some('|'),
        "LBRC" => Some('{'),
        "RBRC" => Some('}'),
        "LBKT" => Some('['),
        "RBKT" => Some(']'),
        "LPAR" => Some('('),
        "RPAR" => Some(')'),
        "EXCL" => Some('!'),
        "AT" => Some('@'),
        "HASH" | "POUND" => Some('#'),
        "DLLR" => Some('$'),
        "PRCNT" => Some('%'),
        "CARET" => Some('^'),
        "AMPS" => Some('&'),
        "UNDER" => Some('_'),
        "GRAVE" => Some('`'),
        "TILDE" => Some('~'),
        "LT" => Some('<'),
        "GT" => Some('>'),
        "QMARK" => Some('?'),
        _ => None,
    }
}

fn unshifted_ascii_pair(ch: char) -> Option<char> {
    Some(match ch {
        '?' => '/',
        ':' => ';',
        '<' => ',',
        '>' => '.',
        '"' => '\'',
        '~' => '`',
        '!' => '1',
        '@' => '2',
        '#' => '3',
        '$' => '4',
        '%' => '5',
        '^' => '6',
        '&' => '7',
        '*' => '8',
        '(' => '9',
        ')' => '0',
        '_' => '-',
        '+' => '=',
        '{' => '[',
        '}' => ']',
        '|' => '\\',
        _ => return None,
    })
}

// ============================================================================
// keymap-drawer YAML parser (zero external crate dependencies)
// ============================================================================

fn parse_keymap_drawer_yaml(source: &str, name_hint: Option<&str>) -> Result<CustomKeymap, String> {
    let mut keyboard_hint: Option<String> = None;
    let mut layers: Vec<KeymapLayer> = Vec::new();
    let mut in_layers = false;
    let mut layers_indent = 0usize;
    let mut cur_layer_indent: Option<usize> = None;

    for raw_line in source.lines() {
        let line = strip_yaml_comment(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = line.chars().take_while(|c| *c == ' ' || *c == '\t').count();

        if !in_layers {
            if let Some(kb) = extract_yaml_field(trimmed, "zmk_keyboard")
                .or_else(|| extract_yaml_field(trimmed, "qmk_keyboard"))
            {
                keyboard_hint = Some(kb);
            }
            if trimmed == "layers:" {
                in_layers = true;
                layers_indent = indent;
            }
            continue;
        }

        // Exit `layers:` when another section starts at the same or lower indentation.
        if indent <= layers_indent && !trimmed.starts_with('-') {
            break;
        }

        if let Some(rest) = trimmed.strip_prefix('-') {
            let item = rest.trim();
            let Some(layer) = layers.last_mut() else {
                continue;
            };
            if item.starts_with('[') && item.ends_with(']') {
                let inner = &item[1..item.len() - 1];
                for tok in split_top_level(inner, ',') {
                    layer.keys.push(parse_yaml_binding(tok));
                }
            } else if !item.is_empty() {
                layer.keys.push(parse_yaml_binding(item));
            }
        } else if let Some(colon_pos) = find_unquoted_char(trimmed, ':') {
            // New layer header (`  BASE:` or `  NAVI (hold SPACE):`)
            let after = trimmed[colon_pos + 1..].trim();
            if after.is_empty() && cur_layer_indent.map_or(true, |li| indent <= li) {
                cur_layer_indent = Some(indent);
                let raw_name = unquote_yaml(trimmed[..colon_pos].trim());
                let short_name = raw_name
                    .split(|c: char| c.is_whitespace() || c == '(')
                    .next()
                    .unwrap_or(&raw_name)
                    .trim()
                    .to_string();
                layers.push(KeymapLayer {
                    name: raw_name,
                    short_name,
                    keys: Vec::new(),
                });
            }
        }
    }

    layers.retain(|l| !l.keys.is_empty());
    if layers.is_empty() {
        return Err("No layers found in keymap YAML (expected `layers:` section).".to_string());
    }

    let name = keyboard_hint
        .as_ref()
        .map(|k| k.to_ascii_uppercase())
        .or_else(|| {
            name_hint
                .filter(|h| !h.eq_ignore_ascii_case("keymap"))
                .map(|h| h.to_ascii_uppercase())
        })
        .unwrap_or_else(|| format!("CUSTOM {}", layers[0].keys.len()));

    Ok(CustomKeymap {
        name,
        keyboard_hint,
        layers,
    })
}

fn parse_yaml_binding(raw: &str) -> KeymapBinding {
    let s = raw.trim();
    if s.is_empty() || s == "null" || s == "~" {
        return KeymapBinding::none();
    }
    if s.starts_with('{') && s.ends_with('}') {
        let inner = &s[1..s.len() - 1];
        let mut tap = String::new();
        let mut hold: Option<String> = None;
        let mut kind = BindingKind::Normal;
        for pair in split_top_level(inner, ',') {
            let Some(cp) = find_unquoted_char(pair, ':') else {
                continue;
            };
            let k = unquote_yaml(pair[..cp].trim()).to_ascii_lowercase();
            let v = unquote_yaml(pair[cp + 1..].trim());
            match k.as_str() {
                "t" | "tap" => tap = v,
                "h" | "hold" => {
                    if !v.is_empty() {
                        hold = Some(v);
                    }
                }
                "type" => match v.to_ascii_lowercase().as_str() {
                    "trans" => kind = BindingKind::Trans,
                    "held" => kind = BindingKind::Held,
                    "none" => kind = BindingKind::None,
                    _ => {}
                },
                _ => {}
            }
        }
        return KeymapBinding { tap, hold, kind };
    }

    let val = unquote_yaml(s);
    match val.as_str() {
        "" => KeymapBinding::none(),
        "▽" | "&trans" => KeymapBinding::trans(),
        "&none" => KeymapBinding::none(),
        _ => KeymapBinding::normal(val, None),
    }
}

fn strip_yaml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_escape = false;
    for (idx, ch) in line.char_indices() {
        if in_double {
            if prev_escape {
                prev_escape = false;
            } else if ch == '\\' {
                prev_escape = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '\'' => in_single = true,
                '"' => in_double = true,
                '#' => {
                    // YAML comments start at col 0 or after whitespace
                    if idx == 0 || line[..idx].chars().next_back().is_some_and(char::is_whitespace) {
                        return &line[..idx];
                    }
                }
                _ => {}
            }
        }
    }
    line
}

fn extract_yaml_field(line: &str, key: &str) -> Option<String> {
    let idx = line.find(key)?;
    let rest = &line[idx + key.len()..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let end = rest
        .find(|c: char| c == ',' || c == '}' || c == '\n')
        .unwrap_or(rest.len());
    let val = unquote_yaml(rest[..end].trim());
    (!val.is_empty()).then_some(val)
}

fn find_unquoted_char(s: &str, needle: char) -> Option<usize> {
    let mut in_single = false;
    let mut in_double = false;
    let mut esc = false;
    for (idx, ch) in s.char_indices() {
        if in_double {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else if ch == '"' {
            in_double = true;
        } else if ch == '\'' {
            in_single = true;
        } else if ch == needle {
            return Some(idx);
        }
    }
    None
}

fn split_top_level(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut depth = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    let mut esc = false;

    for (idx, ch) in s.char_indices() {
        if in_double {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        match ch {
            '"' => in_double = true,
            '\'' => in_single = true,
            '{' | '[' => depth += 1,
            '}' | ']' => depth = (depth - 1).max(0),
            c if c == sep && depth == 0 => {
                out.push(&s[start..idx]);
                start = idx + c.len_utf8();
            }
            _ => {}
        }
    }
    if start <= s.len() {
        let tail = &s[start..];
        if !tail.trim().is_empty() {
            out.push(tail);
        }
    }
    out
}

fn unquote_yaml(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        let inner = &t[1..t.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(n) = chars.next() {
                    match n {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        other => {
                            out.push('\\');
                            out.push(other);
                        }
                    }
                }
            } else {
                out.push(c);
            }
        }
        return out;
    }
    if t.len() >= 2 && t.starts_with('\'') && t.ends_with('\'') {
        return t[1..t.len() - 1].replace("''", "'");
    }
    t.to_string()
}

// ============================================================================
// ZMK `.keymap` devicetree parser
// ============================================================================

fn parse_zmk_keymap(source: &str, name_hint: Option<&str>) -> Result<CustomKeymap, String> {
    let clean = strip_c_comments(source);
    let mut layers: Vec<KeymapLayer> = Vec::new();
    let mut search_from = 0usize;

    while let Some(rel) = clean[search_from..].find("bindings") {
        let b_pos = search_from + rel;
        let after_kw = &clean[b_pos + "bindings".len()..];
        let Some(eq_rel) = after_kw.find('=') else {
            break;
        };
        let after_eq = &after_kw[eq_rel + 1..];
        let Some(lt_rel) = after_eq.find('<') else {
            break;
        };
        let content_start = b_pos + "bindings".len() + eq_rel + 1 + lt_rel + 1;
        let Some(gt_rel) = clean[content_start..].find('>') else {
            break;
        };
        let bindings_str = &clean[content_start..content_start + gt_rel];
        search_from = content_start + gt_rel + 1;

        // Ignore combo / macro bindings blocks (small < 20 keys).
        let keys = parse_zmk_bindings_block(bindings_str);
        if keys.len() < 20 {
            continue;
        }

        let layer_name = infer_zmk_layer_name(&clean[..b_pos], layers.len());
        let short_name = layer_name
            .split(|c: char| c.is_whitespace() || c == '(')
            .next()
            .unwrap_or(&layer_name)
            .to_ascii_uppercase();
        layers.push(KeymapLayer {
            name: layer_name,
            short_name,
            keys,
        });
    }

    if layers.is_empty() {
        return Err("No keyboard layers (>= 20 keys) found in ZMK `.keymap`.".to_string());
    }

    // Resolve numeric layer references (`&lt 1 SPACE` -> hold `"NAVI"`).
    let short_names: Vec<String> = layers.iter().map(|l| l.short_name.clone()).collect();
    for layer in &mut layers {
        for b in &mut layer.keys {
            if let Some(ref mut h) = b.hold {
                if let Ok(idx) = h.parse::<usize>() {
                    if let Some(sn) = short_names.get(idx) {
                        *h = sn.clone();
                    }
                }
            }
            if let Some(rest) = b.tap.strip_prefix("L#") {
                if let Ok(idx) = rest.parse::<usize>() {
                    if let Some(sn) = short_names.get(idx) {
                        b.tap = sn.clone();
                    }
                }
            }
        }
    }

    let name = name_hint
        .map(str::to_string)
        .unwrap_or_else(|| format!("ZMK {}", layers[0].keys.len()));

    Ok(CustomKeymap {
        name,
        keyboard_hint: None,
        layers,
    })
}

fn strip_c_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let bytes = src.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out
}

fn infer_zmk_layer_name(prefix: &str, idx: usize) -> String {
    let Some(open_brace) = prefix.rfind('{') else {
        return format!("L{idx}");
    };
    let inside = &prefix[open_brace + 1..];
    for key in ["display-name", "label"] {
        if let Some(pos) = inside.find(key) {
            let after = &inside[pos + key.len()..];
            if let Some(q1) = after.find('"') {
                if let Some(q2) = after[q1 + 1..].find('"') {
                    let lbl = after[q1 + 1..q1 + 1 + q2].trim();
                    if !lbl.is_empty() {
                        return lbl.to_string();
                    }
                }
            }
        }
    }
    let before = prefix[..open_brace].trim_end();
    let ident: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if ident.is_empty() {
        format!("L{idx}")
    } else {
        ident
            .trim_end_matches("_layer")
            .replace('_', " ")
            .to_ascii_uppercase()
    }
}

fn parse_zmk_bindings_block(block: &str) -> Vec<KeymapBinding> {
    let mut keys = Vec::new();
    for raw_entry in block.split('&').skip(1) {
        let tokens: Vec<&str> = raw_entry.split_whitespace().collect();
        let Some(&behavior) = tokens.first() else {
            continue;
        };
        let b = match behavior {
            "trans" => KeymapBinding::trans(),
            "none" => KeymapBinding::none(),
            "studio_unlock" => KeymapBinding::normal("STUDIO UNLOCK", None),
            "bootloader" => KeymapBinding::normal("BOOT", None),
            "sys_reset" => KeymapBinding::normal("RESET", None),
            "bt" => {
                let sub = tokens.get(1).copied().unwrap_or("");
                KeymapBinding::normal(format!("BT {}", sub.trim_start_matches("BT_")), None)
            }
            "out" => {
                let sub = tokens.get(1).copied().unwrap_or("TOG");
                KeymapBinding::normal(format!("OUT {}", sub.trim_start_matches("OUT_")), None)
            }
            "kp" => {
                let code = tokens.get(1).copied().unwrap_or("");
                KeymapBinding::normal(zmk_keycode_to_label(code), None)
            }
            "mt" | "hm" | "hml" | "hmr" | "bhm" => {
                let hold_code = tokens.get(1).copied().unwrap_or("");
                let tap_code = tokens.get(2).copied().unwrap_or("");
                KeymapBinding::normal(
                    zmk_keycode_to_label(tap_code),
                    Some(zmk_keycode_to_label(hold_code)),
                )
            }
            "lt" => {
                let layer_tok = tokens.get(1).copied().unwrap_or("0");
                let tap_code = tokens.get(2).copied().unwrap_or("");
                KeymapBinding::normal(zmk_keycode_to_label(tap_code), Some(layer_tok.to_string()))
            }
            "mo" | "to" | "tog" | "sl" => {
                let layer_tok = tokens.get(1).copied().unwrap_or("0");
                let lbl = if layer_tok.chars().all(|c| c.is_ascii_digit()) {
                    format!("L#{layer_tok}")
                } else {
                    layer_tok.to_ascii_uppercase()
                };
                KeymapBinding::normal(lbl, None)
            }
            other => KeymapBinding::normal(other.to_ascii_uppercase(), None),
        };
        keys.push(b);
    }
    keys
}

fn zmk_keycode_to_label(code: &str) -> String {
    let c = code.trim();
    if let Some(inner) = c.strip_prefix("LS(").and_then(|s| s.strip_suffix(')')) {
        let base = zmk_keycode_to_label(inner);
        return match base.as_str() {
            "1" => "!".into(),
            "2" => "@".into(),
            "3" => "#".into(),
            "4" => "$".into(),
            "5" => "%".into(),
            "6" => "^".into(),
            "7" => "&".into(),
            "8" => "*".into(),
            "9" => "(".into(),
            "0" => ")".into(),
            "-" => "_".into(),
            "=" => "+".into(),
            "[" => "{".into(),
            "]" => "}".into(),
            "'" => "\"".into(),
            ";" => ":".into(),
            "," => "<".into(),
            "." => ">".into(),
            "/" => "?".into(),
            "\\" => "|".into(),
            "`" => "~".into(),
            _ => format!("S+{base}"),
        };
    }
    if let Some(inner) = c.strip_prefix("RA(").and_then(|s| s.strip_suffix(')')) {
        return format!("AltGr+{}", zmk_keycode_to_label(inner));
    }

    match c {
        "SPACE" | "SPC" => "SPACE".into(),
        "RET" | "ENTER" | "RETURN" => "RET".into(),
        "BSPC" | "BACKSPACE" => "BSPC".into(),
        "DEL" | "DELETE" => "DEL".into(),
        "ESC" | "ESCAPE" => "ESC".into(),
        "TAB" => "TAB".into(),
        "LSHFT" | "LSHIFT" | "RSHFT" | "RSHIFT" => "Shift".into(),
        "LCTRL" | "RCTRL" => "Ctrl".into(),
        "LALT" => "Alt".into(),
        "RALT" => "AltGr".into(),
        "LGUI" | "RGUI" | "LWIN" | "RWIN" => "GUI".into(),
        "COMMA" => ",".into(),
        "DOT" | "PERIOD" => ".".into(),
        "FSLH" | "SLASH" => "/".into(),
        "BSLH" | "BACKSLASH" => "\\".into(),
        "SEMI" | "SEMICOLON" => ";".into(),
        "SQT" | "APOS" => "'".into(),
        "DQT" => "\"".into(),
        "EQUAL" => "=".into(),
        "PLUS" => "+".into(),
        "MINUS" => "-".into(),
        "UNDER" => "_".into(),
        "LBKT" => "[".into(),
        "RBKT" => "]".into(),
        "LBRC" => "{".into(),
        "RBRC" => "}".into(),
        "LPAR" => "(".into(),
        "RPAR" => ")".into(),
        "EXCL" => "!".into(),
        "AT" => "@".into(),
        "HASH" => "#".into(),
        "DLLR" => "$".into(),
        "PRCNT" => "%".into(),
        "CARET" => "^".into(),
        "AMPS" => "&".into(),
        "ASTRK" | "STAR" => "*".into(),
        "GRAVE" => "`".into(),
        "TILDE" => "~".into(),
        "PIPE" => "|".into(),
        "COLON" => ":".into(),
        "QMARK" => "?".into(),
        "LT" => "<".into(),
        "GT" => ">".into(),
        "N0" => "0".into(),
        "N1" => "1".into(),
        "N2" => "2".into(),
        "N3" => "3".into(),
        "N4" => "4".into(),
        "N5" => "5".into(),
        "N6" => "6".into(),
        "N7" => "7".into(),
        "N8" => "8".into(),
        "N9" => "9".into(),
        "KP_N0" => "KP 0".into(),
        "KP_N1" => "KP 1".into(),
        "KP_N2" => "KP 2".into(),
        "KP_N3" => "KP 3".into(),
        "KP_N4" => "KP 4".into(),
        "KP_N5" => "KP 5".into(),
        "KP_N6" => "KP 6".into(),
        "KP_N7" => "KP 7".into(),
        "KP_N8" => "KP 8".into(),
        "KP_N9" => "KP 9".into(),
        "KP_PLUS" => "KP +".into(),
        "KP_MINUS" => "KP -".into(),
        "KP_MULTIPLY" | "KP_ASTERISK" => "KP *".into(),
        "KP_DIVIDE" => "KP /".into(),
        "C_MUTE" => "MUTE".into(),
        "C_VOL_UP" => "VOL UP".into(),
        "C_VOL_DN" => "VOL DN".into(),
        "C_PP" => "PLAY".into(),
        "C_PREV" => "PREV".into(),
        "C_NEXT" => "NEXT".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_totem_keymap_yaml_and_resolves_chords() {
        let km = CustomKeymap::builtin_totem_38();
        assert_eq!(km.layers.len(), 4);
        assert_eq!(km.key_count(), 38);
        assert_eq!(km.keyboard_hint.as_deref(), Some("totem"));

        // Generic filename stem `"keymap"` must resolve to keyboard_hint ("TOTEM")
        let from_generic = CustomKeymap::parse(&km.to_keymap_drawer_yaml(), Some("keymap"))
            .expect("parse generic stem");
        assert_eq!(from_generic.name, "TOTEM");

        // BASE Space is on inner left thumb (pos 34), not middle thumb (pos 33)
        let sp = km.resolve_char(' ').expect("space");
        assert_eq!(sp.layer_idx, 0);
        assert_eq!(sp.key_pos, 34);
        assert!(sp.hold_positions.is_empty());

        // NAVI symbols & keypad digits resolve to layer 1 + hold pos 34 (SPACE->NAVI)
        let brace = km.resolve_char('{').expect("{");
        assert_eq!(brace.layer_idx, 1);
        assert_eq!(brace.key_pos, 4); // T slot
        assert_eq!(brace.hold_positions, vec![34]);

        let seven = km.resolve_char('7').expect("7");
        assert_eq!(seven.layer_idx, 1);
        assert_eq!(seven.key_pos, 6); // U slot
        assert_eq!(seven.hold_positions, vec![34]);

        let zero = km.resolve_char('0').expect("0");
        assert_eq!(zero.layer_idx, 1);
        assert_eq!(zero.key_pos, 36); // right middle thumb
        assert_eq!(zero.hold_positions, vec![34]);

        // SYM symbols resolve to layer 2 + hold pos 35 (RET->SYM)
        let excl = km.resolve_char('!').expect("!");
        assert_eq!(excl.layer_idx, 2);
        assert_eq!(excl.key_pos, 0); // Q slot
        assert_eq!(excl.hold_positions, vec![35]);

        let dquote = km.resolve_char('"').expect("\"");
        assert_eq!(dquote.layer_idx, 2);
        assert_eq!(dquote.key_pos, 9); // P slot
        assert_eq!(dquote.hold_positions, vec![35]);

        let bslash = km.resolve_char('\\').expect("\\");
        assert_eq!(bslash.layer_idx, 2);
        assert_eq!(bslash.key_pos, 30); // / slot
        assert_eq!(bslash.hold_positions, vec![35]);

        // Placeholder `?` on `{t: "?", h: Shift}` must NOT hijack literal `?`;
        // literal `?` resolves to Shift + `/` (pos 30) using left-hand Shift!
        let qmark = km.resolve_char('?').expect("?");
        assert_eq!(qmark.layer_idx, 0);
        assert_eq!(qmark.key_pos, 30);
        assert!(qmark.needs_shift);
        assert!(qmark.hold_positions.contains(&20) || qmark.hold_positions.contains(&13));

        // Uppercase left-hand `A` picks right-hand Shift (pos 16 = J/Shift)
        let cap_a = km.resolve_char('A').expect("A");
        assert_eq!(cap_a.layer_idx, 0);
        assert_eq!(cap_a.key_pos, 10);
        assert!(cap_a.needs_shift);
        assert_eq!(cap_a.hold_positions, vec![16]);

        // ADJ triggers require holding BOTH inner thumbs (34 + 35)
        assert_eq!(km.layer_triggers(3), vec![34, 35]);

        // Layer drill characters include numbers, brackets, operators, and quotes
        let drills = km.layer_drill_chars();
        for expected in ['{', '}', '[', ']', '(', ')', '7', '0', '+', '-', '*', '!', '"', '\'', '\\'] {
            assert!(drills.contains(&expected), "missing drill char {expected}");
        }
    }

    #[test]
    fn parses_zmk_devicetree_keymap() {
        let dts = r#"
            keymap {
                compatible = "zmk,keymap";
                base_layer {
                    display-name = "BASE";
                    bindings = <
                        &kp Q &kp W &kp E &kp R &kp T  &kp Y &kp U &kp I &kp O &kp P
                        &kp A &hm LALT S &hm LCTRL D &hm LSHFT F &kp G  &kp H &hm RSHFT J &hm RCTRL K &hm RALT L &kp SEMI
                        &kp LSHFT &kp Z &kp X &kp C &kp V &kp B  &kp N &kp M &kp COMMA &kp DOT &kp FSLH &kp FSLH
                        &kp LGUI &kp LCTRL &lt 1 SPACE  &lt 2 RET &kp BSPC &kp BSPC
                    >;
                };
                navi_layer {
                    display-name = "NAVI";
                    bindings = <
                        &kp ESC &bt BT_CLR &kp UP &kp EQUAL &kp LBRC  &kp RBRC &kp KP_N7 &kp KP_N8 &kp KP_N9 &kp KP_PLUS
                        &kp LSHFT &kp LEFT &kp DOWN &kp RIGHT &kp LBKT  &kp RBKT &kp KP_N4 &kp KP_N5 &kp KP_N6 &kp KP_MINUS
                        &trans &kp DEL &kp PG_UP &kp CAPS &kp PG_DN &kp LS(N9)  &kp LS(N0) &kp KP_N1 &kp KP_N2 &kp KP_N3 &kp KP_MULTIPLY &trans
                        &trans &trans &trans  &mo 3 &kp KP_N0 &trans
                    >;
                };
            };
        "#;
        let km = CustomKeymap::parse(dts, Some("Totem DTS")).expect("parse zmk dts");
        assert_eq!(km.layers.len(), 2);
        assert_eq!(km.key_count(), 38);
        assert_eq!(km.layers[0].keys[11].tap, "S");
        assert_eq!(km.layers[0].keys[11].hold.as_deref(), Some("Alt"));
        assert_eq!(km.layers[0].keys[34].hold.as_deref(), Some("NAVI"));

        let lparen = km.resolve_char('(').expect("(");
        assert_eq!(lparen.layer_idx, 1);
        assert_eq!(lparen.key_pos, 25);
        assert_eq!(lparen.hold_positions, vec![34]);
    }
}
