//! Physical keyboard geometry, 8 cleanroom layouts, finger zones, and ergonomic bigram analyzer.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LayoutId {
    QwertyUs,
    QwertyUk,
    Dvorak,
    Colemak,
    ColemakDh,
    Workman,
    AzertyFr,
    QwertzDe,
}

impl LayoutId {
    pub const ALL: [Self; 8] = [
        Self::QwertyUs,
        Self::QwertyUk,
        Self::Dvorak,
        Self::Colemak,
        Self::ColemakDh,
        Self::Workman,
        Self::AzertyFr,
        Self::QwertzDe,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::QwertyUs => "qwerty-us",
            Self::QwertyUk => "qwerty-uk",
            Self::Dvorak => "dvorak",
            Self::Colemak => "colemak",
            Self::ColemakDh => "colemak-dh",
            Self::Workman => "workman",
            Self::AzertyFr => "azerty-fr",
            Self::QwertzDe => "qwertz-de",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::QwertyUs => "QWERTY (US)",
            Self::QwertyUk => "QWERTY (UK)",
            Self::Dvorak => "Dvorak",
            Self::Colemak => "Colemak",
            Self::ColemakDh => "Colemak-DH",
            Self::Workman => "Workman",
            Self::AzertyFr => "AZERTY (FR)",
            Self::QwertzDe => "QWERTZ (DE)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Hand {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Finger {
    LeftPinky,
    LeftRing,
    LeftMiddle,
    LeftIndex,
    LeftThumb,
    RightThumb,
    RightIndex,
    RightMiddle,
    RightRing,
    RightPinky,
}

impl Finger {
    pub const fn hand(self) -> Hand {
        match self {
            Self::LeftPinky
            | Self::LeftRing
            | Self::LeftMiddle
            | Self::LeftIndex
            | Self::LeftThumb => Hand::Left,
            Self::RightThumb
            | Self::RightIndex
            | Self::RightMiddle
            | Self::RightRing
            | Self::RightPinky => Hand::Right,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::LeftPinky => "L Pinky",
            Self::LeftRing => "L Ring",
            Self::LeftMiddle => "L Middle",
            Self::LeftIndex => "L Index",
            Self::LeftThumb => "L Thumb",
            Self::RightThumb => "R Thumb",
            Self::RightIndex => "R Index",
            Self::RightMiddle => "R Middle",
            Self::RightRing => "R Ring",
            Self::RightPinky => "R Pinky",
        }
    }

    /// Home key anchor coordinate `(x, y)` in standard key-unit space for travel distance calculation.
    pub const fn home_anchor(self) -> (f32, f32) {
        match self {
            Self::LeftPinky => (2.25, 2.5),
            Self::LeftRing => (3.25, 2.5),
            Self::LeftMiddle => (4.25, 2.5),
            Self::LeftIndex => (5.25, 2.5),
            Self::LeftThumb => (5.75, 4.5),
            Self::RightThumb => (8.25, 4.5),
            Self::RightIndex => (8.25, 2.5),
            Self::RightMiddle => (9.25, 2.5),
            Self::RightRing => (10.25, 2.5),
            Self::RightPinky => (11.25, 2.5),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RowZone {
    Number,
    Top,
    Home,
    Bottom,
    Space,
}

/// Physical keycap on a standard 60%/65% ANSI-style cyberdeck keyboard in keycap units (1u = 1.0).
#[derive(Debug, Clone)]
pub struct PhysicalKey {
    pub index: usize,
    pub code: &'static str,
    pub label: String,
    pub normal: Option<char>,
    pub shifted: Option<char>,
    /// Top-left X in key units (board spans 0.0..15.0).
    pub x: f32,
    /// Top-left Y in key units (5 rows: 0.0..5.0).
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub row: RowZone,
    pub finger: Finger,
    pub is_home_bump: bool,
    pub is_modifier: bool,
}

impl PhysicalKey {
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    pub fn travel_distance(&self) -> f32 {
        let (cx, cy) = self.center();
        let (hx, hy) = self.finger.home_anchor();
        ((cx - hx).powi(2) + (cy - hy).powi(2)).sqrt()
    }
}

/// Complete resolved keyboard layout with fast character-to-key lookup.
#[derive(Debug, Clone)]
pub struct KeyboardLayout {
    pub id: LayoutId,
    pub keys: Vec<PhysicalKey>,
    char_to_key: HashMap<char, (usize, bool)>,
}

impl KeyboardLayout {
    pub fn build(id: LayoutId) -> Self {
        let map = layout_char_maps(id);
        let mut keys = Vec::with_capacity(61);
        let mut char_to_key = HashMap::new();

        // Helper to push a keycap row
        let mut push_key = |code: &'static str,
                            label: String,
                            normal: Option<char>,
                            shifted: Option<char>,
                            x: f32,
                            y: f32,
                            width: f32,
                            row: RowZone,
                            finger: Finger,
                            is_home_bump: bool,
                            is_modifier: bool| {
            let index = keys.len();
            if let Some(ch) = normal {
                char_to_key.entry(ch).or_insert((index, false));
            }
            if let Some(sh) = shifted {
                char_to_key.entry(sh).or_insert((index, true));
            }
            keys.push(PhysicalKey {
                index,
                code,
                label,
                normal,
                shifted,
                x,
                y,
                width,
                height: 1.0,
                row,
                finger,
                is_home_bump,
                is_modifier,
            });
        };

        // Row 0: Number row (13 x 1u + Backspace 2u = 15u)
        let row0_fingers = [
            Finger::LeftPinky,
            Finger::LeftPinky,
            Finger::LeftRing,
            Finger::LeftMiddle,
            Finger::LeftIndex,
            Finger::LeftIndex,
            Finger::RightIndex,
            Finger::RightIndex,
            Finger::RightMiddle,
            Finger::RightRing,
            Finger::RightPinky,
            Finger::RightPinky,
            Finger::RightPinky,
        ];
        let row0_codes = [
            "Backquote", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7",
            "Digit8", "Digit9", "Digit0", "Minus", "Equal",
        ];
        let mut x = 0.0f32;
        for i in 0..13 {
            let (n, s) = map.row0[i];
            push_key(
                row0_codes[i],
                n.to_string(),
                Some(n),
                Some(s),
                x,
                0.0,
                1.0,
                RowZone::Number,
                row0_fingers[i],
                false,
                false,
            );
            x += 1.0;
        }
        push_key(
            "Backspace",
            "BKSP".into(),
            None,
            None,
            x,
            0.0,
            2.0,
            RowZone::Number,
            Finger::RightPinky,
            false,
            true,
        );

        // Row 1: Tab (1.5u) + 12 x 1u + Backslash (1.5u) = 15u
        let row1_fingers = [
            Finger::LeftPinky,
            Finger::LeftRing,
            Finger::LeftMiddle,
            Finger::LeftIndex,
            Finger::LeftIndex,
            Finger::RightIndex,
            Finger::RightIndex,
            Finger::RightMiddle,
            Finger::RightRing,
            Finger::RightPinky,
            Finger::RightPinky,
            Finger::RightPinky,
            Finger::RightPinky,
        ];
        let row1_codes = [
            "KeyQ", "KeyW", "KeyE", "KeyR", "KeyT", "KeyY", "KeyU", "KeyI", "KeyO", "KeyP",
            "BracketLeft", "BracketRight", "Backslash",
        ];
        push_key(
            "Tab",
            "TAB".into(),
            None,
            None,
            0.0,
            1.0,
            1.5,
            RowZone::Top,
            Finger::LeftPinky,
            false,
            true,
        );
        x = 1.5;
        for i in 0..13 {
            let (n, s) = map.row1[i];
            let w = if i == 12 { 1.5 } else { 1.0 };
            let lbl = if n.is_ascii_alphabetic() {
                n.to_ascii_uppercase().to_string()
            } else {
                n.to_string()
            };
            push_key(
                row1_codes[i],
                lbl,
                Some(n),
                Some(s),
                x,
                1.0,
                w,
                RowZone::Top,
                row1_fingers[i],
                false,
                false,
            );
            x += w;
        }

        // Row 2: Caps (1.75u) + 11 x 1u + Enter (2.25u) = 15u
        let row2_fingers = [
            Finger::LeftPinky,
            Finger::LeftRing,
            Finger::LeftMiddle,
            Finger::LeftIndex,
            Finger::LeftIndex,
            Finger::RightIndex,
            Finger::RightIndex,
            Finger::RightMiddle,
            Finger::RightRing,
            Finger::RightPinky,
            Finger::RightPinky,
        ];
        let row2_codes = [
            "KeyA", "KeyS", "KeyD", "KeyF", "KeyG", "KeyH", "KeyJ", "KeyK", "KeyL", "Semicolon",
            "Quote",
        ];
        push_key(
            "CapsLock",
            "CAPS".into(),
            None,
            None,
            0.0,
            2.0,
            1.75,
            RowZone::Home,
            Finger::LeftPinky,
            false,
            true,
        );
        x = 1.75;
        for i in 0..11 {
            let (n, s) = map.row2[i];
            let lbl = if n.is_ascii_alphabetic() {
                n.to_ascii_uppercase().to_string()
            } else {
                n.to_string()
            };
            push_key(
                row2_codes[i],
                lbl,
                Some(n),
                Some(s),
                x,
                2.0,
                1.0,
                RowZone::Home,
                row2_fingers[i],
                i == 3 || i == 6, // F and J tactile homing bars
                false,
            );
            x += 1.0;
        }
        push_key(
            "Enter",
            "ENTER".into(),
            Some('\n'),
            Some('\n'),
            x,
            2.0,
            2.25,
            RowZone::Home,
            Finger::RightPinky,
            false,
            true,
        );

        // Row 3: LShift (2.25u) + 10 x 1u + RShift (2.75u) = 15u
        let row3_fingers = [
            Finger::LeftPinky,
            Finger::LeftRing,
            Finger::LeftMiddle,
            Finger::LeftIndex,
            Finger::LeftIndex,
            Finger::RightIndex,
            Finger::RightIndex,
            Finger::RightMiddle,
            Finger::RightRing,
            Finger::RightPinky,
        ];
        let row3_codes = [
            "KeyZ", "KeyX", "KeyC", "KeyV", "KeyB", "KeyN", "KeyM", "Comma", "Period", "Slash",
        ];
        push_key(
            "ShiftLeft",
            "SHIFT".into(),
            None,
            None,
            0.0,
            3.0,
            2.25,
            RowZone::Bottom,
            Finger::LeftPinky,
            false,
            true,
        );
        x = 2.25;
        for i in 0..10 {
            let (n, s) = map.row3[i];
            let lbl = if n.is_ascii_alphabetic() {
                n.to_ascii_uppercase().to_string()
            } else {
                n.to_string()
            };
            push_key(
                row3_codes[i],
                lbl,
                Some(n),
                Some(s),
                x,
                3.0,
                1.0,
                RowZone::Bottom,
                row3_fingers[i],
                false,
                false,
            );
            x += 1.0;
        }
        push_key(
            "ShiftRight",
            "SHIFT".into(),
            None,
            None,
            x,
            3.0,
            2.75,
            RowZone::Bottom,
            Finger::RightPinky,
            false,
            true,
        );

        // Row 4: Bottom modifier & spacebar row (1.25+1.25+1.25 + 6.25 + 1.25+1.25+1.25+1.25 = 15u)
        push_key(
            "ControlLeft",
            "CTRL".into(),
            None,
            None,
            0.0,
            4.0,
            1.25,
            RowZone::Space,
            Finger::LeftPinky,
            false,
            true,
        );
        push_key(
            "MetaLeft",
            "SYS".into(),
            None,
            None,
            1.25,
            4.0,
            1.25,
            RowZone::Space,
            Finger::LeftThumb,
            false,
            true,
        );
        push_key(
            "AltLeft",
            "ALT".into(),
            None,
            None,
            2.5,
            4.0,
            1.25,
            RowZone::Space,
            Finger::LeftThumb,
            false,
            true,
        );
        push_key(
            "Space",
            "SPACE".into(),
            Some(' '),
            Some(' '),
            3.75,
            4.0,
            6.25,
            RowZone::Space,
            Finger::RightThumb,
            false,
            false,
        );
        push_key(
            "AltRight",
            "ALT".into(),
            None,
            None,
            10.0,
            4.0,
            1.25,
            RowZone::Space,
            Finger::RightThumb,
            false,
            true,
        );
        push_key(
            "MetaRight",
            "FN".into(),
            None,
            None,
            11.25,
            4.0,
            1.25,
            RowZone::Space,
            Finger::RightPinky,
            false,
            true,
        );
        push_key(
            "ContextMenu",
            "MENU".into(),
            None,
            None,
            12.5,
            4.0,
            1.25,
            RowZone::Space,
            Finger::RightPinky,
            false,
            true,
        );
        push_key(
            "ControlRight",
            "CTRL".into(),
            None,
            None,
            13.75,
            4.0,
            1.25,
            RowZone::Space,
            Finger::RightPinky,
            false,
            true,
        );

        Self {
            id,
            keys,
            char_to_key,
        }
    }

    /// Look up `(physical_key_index, requires_shift)` for a character.
    pub fn find_char(&self, ch: char) -> Option<(usize, bool)> {
        self.char_to_key.get(&ch).copied()
    }

    pub fn key_for_char(&self, ch: char) -> Option<&PhysicalKey> {
        self.find_char(ch).map(|(idx, _)| &self.keys[idx])
    }

    /// Ergonomic weight used when `keyboard_order` unlocking mode is enabled
    /// (favors home-row keys first, then top row, then bottom row).
    pub fn key_order_weight(&self, ch: char) -> f64 {
        match self.key_for_char(ch) {
            Some(k) => match k.row {
                RowZone::Home => 1.5,
                RowZone::Top => 1.0,
                RowZone::Bottom => 0.7,
                _ => 0.5,
            },
            None => 0.5,
        }
    }
}

struct RawLayoutRows {
    row0: [(char, char); 13],
    row1: [(char, char); 13],
    row2: [(char, char); 11],
    row3: [(char, char); 10],
}

fn layout_char_maps(id: LayoutId) -> RawLayoutRows {
    let us_row0 = [
        ('`', '~'), ('1', '!'), ('2', '@'), ('3', '#'), ('4', '$'), ('5', '%'), ('6', '^'),
        ('7', '&'), ('8', '*'), ('9', '('), ('0', ')'), ('-', '_'), ('=', '+'),
    ];
    match id {
        LayoutId::QwertyUs => RawLayoutRows {
            row0: us_row0,
            row1: [
                ('q', 'Q'), ('w', 'W'), ('e', 'E'), ('r', 'R'), ('t', 'T'), ('y', 'Y'), ('u', 'U'),
                ('i', 'I'), ('o', 'O'), ('p', 'P'), ('[', '{'), (']', '}'), ('\\', '|'),
            ],
            row2: [
                ('a', 'A'), ('s', 'S'), ('d', 'D'), ('f', 'F'), ('g', 'G'), ('h', 'H'), ('j', 'J'),
                ('k', 'K'), ('l', 'L'), (';', ':'), ('\'', '"'),
            ],
            row3: [
                ('z', 'Z'), ('x', 'X'), ('c', 'C'), ('v', 'V'), ('b', 'B'), ('n', 'N'), ('m', 'M'),
                (',', '<'), ('.', '>'), ('/', '?'),
            ],
        },
        LayoutId::QwertyUk => RawLayoutRows {
            row0: [
                ('`', '¬'), ('1', '!'), ('2', '"'), ('3', '£'), ('4', '$'), ('5', '%'), ('6', '^'),
                ('7', '&'), ('8', '*'), ('9', '('), ('0', ')'), ('-', '_'), ('=', '+'),
            ],
            row1: [
                ('q', 'Q'), ('w', 'W'), ('e', 'E'), ('r', 'R'), ('t', 'T'), ('y', 'Y'), ('u', 'U'),
                ('i', 'I'), ('o', 'O'), ('p', 'P'), ('[', '{'), (']', '}'), ('#', '~'),
            ],
            row2: [
                ('a', 'A'), ('s', 'S'), ('d', 'D'), ('f', 'F'), ('g', 'G'), ('h', 'H'), ('j', 'J'),
                ('k', 'K'), ('l', 'L'), (';', ':'), ('\'', '@'),
            ],
            row3: [
                ('z', 'Z'), ('x', 'X'), ('c', 'C'), ('v', 'V'), ('b', 'B'), ('n', 'N'), ('m', 'M'),
                (',', '<'), ('.', '>'), ('/', '?'),
            ],
        },
        LayoutId::Dvorak => RawLayoutRows {
            row0: [
                ('`', '~'), ('1', '!'), ('2', '@'), ('3', '#'), ('4', '$'), ('5', '%'), ('6', '^'),
                ('7', '&'), ('8', '*'), ('9', '('), ('0', ')'), ('[', '{'), (']', '}'),
            ],
            row1: [
                ('\'', '"'), (',', '<'), ('.', '>'), ('p', 'P'), ('y', 'Y'), ('f', 'F'), ('g', 'G'),
                ('c', 'C'), ('r', 'R'), ('l', 'L'), ('/', '?'), ('=', '+'), ('\\', '|'),
            ],
            row2: [
                ('a', 'A'), ('o', 'O'), ('e', 'E'), ('u', 'U'), ('i', 'I'), ('d', 'D'), ('h', 'H'),
                ('t', 'T'), ('n', 'N'), ('s', 'S'), ('-', '_'),
            ],
            row3: [
                (';', ':'), ('q', 'Q'), ('j', 'J'), ('k', 'K'), ('x', 'X'), ('b', 'B'), ('m', 'M'),
                ('w', 'W'), ('v', 'V'), ('z', 'Z'),
            ],
        },
        LayoutId::Colemak => RawLayoutRows {
            row0: us_row0,
            row1: [
                ('q', 'Q'), ('w', 'W'), ('f', 'F'), ('p', 'P'), ('g', 'G'), ('j', 'J'), ('l', 'L'),
                ('u', 'U'), ('y', 'Y'), (';', ':'), ('[', '{'), (']', '}'), ('\\', '|'),
            ],
            row2: [
                ('a', 'A'), ('r', 'R'), ('s', 'S'), ('t', 'T'), ('d', 'D'), ('h', 'H'), ('n', 'N'),
                ('e', 'E'), ('i', 'I'), ('o', 'O'), ('\'', '"'),
            ],
            row3: [
                ('z', 'Z'), ('x', 'X'), ('c', 'C'), ('v', 'V'), ('b', 'B'), ('k', 'K'), ('m', 'M'),
                (',', '<'), ('.', '>'), ('/', '?'),
            ],
        },
        LayoutId::ColemakDh => RawLayoutRows {
            row0: us_row0,
            row1: [
                ('q', 'Q'), ('w', 'W'), ('f', 'F'), ('p', 'P'), ('b', 'B'), ('j', 'J'), ('l', 'L'),
                ('u', 'U'), ('y', 'Y'), (';', ':'), ('[', '{'), (']', '}'), ('\\', '|'),
            ],
            row2: [
                ('a', 'A'), ('r', 'R'), ('s', 'S'), ('t', 'T'), ('g', 'G'), ('m', 'M'), ('n', 'N'),
                ('e', 'E'), ('i', 'I'), ('o', 'O'), ('\'', '"'),
            ],
            row3: [
                ('x', 'X'), ('c', 'C'), ('d', 'D'), ('v', 'V'), ('z', 'Z'), ('k', 'K'), ('h', 'H'),
                (',', '<'), ('.', '>'), ('/', '?'),
            ],
        },
        LayoutId::Workman => RawLayoutRows {
            row0: us_row0,
            row1: [
                ('q', 'Q'), ('d', 'D'), ('r', 'R'), ('w', 'W'), ('b', 'B'), ('j', 'J'), ('f', 'F'),
                ('u', 'U'), ('p', 'P'), (';', ':'), ('[', '{'), (']', '}'), ('\\', '|'),
            ],
            row2: [
                ('a', 'A'), ('s', 'S'), ('h', 'H'), ('t', 'T'), ('g', 'G'), ('y', 'Y'), ('n', 'N'),
                ('e', 'E'), ('o', 'O'), ('i', 'I'), ('\'', '"'),
            ],
            row3: [
                ('z', 'Z'), ('x', 'X'), ('m', 'M'), ('c', 'C'), ('v', 'V'), ('k', 'K'), ('l', 'L'),
                (',', '<'), ('.', '>'), ('/', '?'),
            ],
        },
        LayoutId::AzertyFr => RawLayoutRows {
            row0: [
                ('²', '~'), ('&', '1'), ('é', '2'), ('"', '3'), ('\'', '4'), ('(', '5'), ('-', '6'),
                ('è', '7'), ('_', '8'), ('ç', '9'), ('à', '0'), (')', '°'), ('=', '+'),
            ],
            row1: [
                ('a', 'A'), ('z', 'Z'), ('e', 'E'), ('r', 'R'), ('t', 'T'), ('y', 'Y'), ('u', 'U'),
                ('i', 'I'), ('o', 'O'), ('p', 'P'), ('^', '¨'), ('$', '£'), ('*', 'µ'),
            ],
            row2: [
                ('q', 'Q'), ('s', 'S'), ('d', 'D'), ('f', 'F'), ('g', 'G'), ('h', 'H'), ('j', 'J'),
                ('k', 'K'), ('l', 'L'), ('m', 'M'), ('ù', '%'),
            ],
            row3: [
                ('w', 'W'), ('x', 'X'), ('c', 'C'), ('v', 'V'), ('b', 'B'), ('n', 'N'), (',', '?'),
                (';', '.'), (':', '/'), ('!', '§'),
            ],
        },
        LayoutId::QwertzDe => RawLayoutRows {
            row0: [
                ('^', '°'), ('1', '!'), ('2', '"'), ('3', '§'), ('4', '$'), ('5', '%'), ('6', '&'),
                ('7', '/'), ('8', '('), ('9', ')'), ('0', '='), ('ß', '?'), ('´', '`'),
            ],
            row1: [
                ('q', 'Q'), ('w', 'W'), ('e', 'E'), ('r', 'R'), ('t', 'T'), ('z', 'Z'), ('u', 'U'),
                ('i', 'I'), ('o', 'O'), ('p', 'P'), ('ü', 'Ü'), ('+', '*'), ('#', '\''),
            ],
            row2: [
                ('a', 'A'), ('s', 'S'), ('d', 'D'), ('f', 'F'), ('g', 'G'), ('h', 'H'), ('j', 'J'),
                ('k', 'K'), ('l', 'L'), ('ö', 'Ö'), ('ä', 'Ä'),
            ],
            row3: [
                ('y', 'Y'), ('x', 'X'), ('c', 'C'), ('v', 'V'), ('b', 'B'), ('n', 'N'), ('m', 'M'),
                (',', ';'), ('.', ':'), ('-', '_'),
            ],
        },
    }
}

/// Comprehensive layout ergonomic analysis metrics (matching & extending keybr.com's Layouts page).
#[derive(Debug, Clone, Default)]
pub struct LayoutStats {
    pub home_row_ratio: f64,
    pub top_row_ratio: f64,
    pub bottom_row_ratio: f64,
    pub hand_switch_ratio: f64,
    pub finger_switch_ratio: f64,
    pub same_finger_bigram_ratio: f64,
    pub left_hand_ratio: f64,
    pub avg_travel_units: f64,
    pub finger_loads: [f64; 10],
    pub key_heat: HashMap<usize, f64>,
}

pub fn analyze_layout_ngrams(
    layout: &KeyboardLayout,
    ng1: &HashMap<u32, f64>,
    ng2: &HashMap<(u32, u32), f64>,
) -> LayoutStats {
    let mut total_unigram = 0.0;
    let mut home = 0.0;
    let mut top = 0.0;
    let mut bottom = 0.0;
    let mut left_hand = 0.0;
    let mut travel_sum = 0.0;
    let mut finger_counts = [0.0f64; 10];
    let mut key_counts: HashMap<usize, f64> = HashMap::new();

    for (&cp, &freq) in ng1 {
        if cp == 0x20 {
            continue;
        }
        let Some(ch) = char::from_u32(cp) else { continue };
        let Some(k) = layout.key_for_char(ch) else { continue };
        total_unigram += freq;
        match k.row {
            RowZone::Home => home += freq,
            RowZone::Top => top += freq,
            RowZone::Bottom => bottom += freq,
            _ => {}
        }
        if k.finger.hand() == Hand::Left {
            left_hand += freq;
        }
        travel_sum += (k.travel_distance() as f64) * freq;
        finger_counts[finger_slot(k.finger)] += freq;
        *key_counts.entry(k.index).or_insert(0.0) += freq;
    }

    let mut bigram_total = 0.0;
    let mut hand_switches = 0.0;
    let mut finger_switches = 0.0;
    let mut same_finger_diff_key = 0.0;

    for (&(cp0, cp1), &freq) in ng2 {
        if cp0 == 0x20 || cp1 == 0x20 {
            continue;
        }
        let (Some(c0), Some(c1)) = (char::from_u32(cp0), char::from_u32(cp1)) else {
            continue;
        };
        let (Some(k0), Some(k1)) = (layout.key_for_char(c0), layout.key_for_char(c1)) else {
            continue;
        };
        bigram_total += freq;
        if k0.finger.hand() != k1.finger.hand() {
            hand_switches += freq;
        }
        if k0.finger != k1.finger {
            finger_switches += freq;
        } else if k0.index != k1.index {
            same_finger_diff_key += freq;
        }
    }

    let u_denom = if total_unigram > 0.0 { total_unigram } else { 1.0 };
    let b_denom = if bigram_total > 0.0 { bigram_total } else { 1.0 };
    let max_key = key_counts.values().copied().fold(0.0f64, f64::max).max(1e-9);
    let key_heat = key_counts
        .into_iter()
        .map(|(idx, c)| (idx, c / max_key))
        .collect();
    let mut finger_loads = [0.0f64; 10];
    for i in 0..10 {
        finger_loads[i] = finger_counts[i] / u_denom;
    }

    LayoutStats {
        home_row_ratio: home / u_denom,
        top_row_ratio: top / u_denom,
        bottom_row_ratio: bottom / u_denom,
        hand_switch_ratio: hand_switches / b_denom,
        finger_switch_ratio: finger_switches / b_denom,
        same_finger_bigram_ratio: same_finger_diff_key / b_denom,
        left_hand_ratio: left_hand / u_denom,
        avg_travel_units: travel_sum / u_denom,
        finger_loads,
        key_heat,
    }
}

/// Analyze arbitrary text directly on a layout by counting its real unigrams & bigrams.
pub fn analyze_layout_text(layout: &KeyboardLayout, text: &str) -> LayoutStats {
    let mut ng1: HashMap<u32, f64> = HashMap::new();
    let mut ng2: HashMap<(u32, u32), f64> = HashMap::new();
    let mut prev: Option<u32> = None;
    for ch in text.chars() {
        let lower = ch.to_lowercase().next().unwrap_or(ch);
        let cp = lower as u32;
        *ng1.entry(cp).or_insert(0.0) += 1.0;
        if let Some(p) = prev {
            *ng2.entry((p, cp)).or_insert(0.0) += 1.0;
        }
        prev = Some(cp);
    }
    analyze_layout_ngrams(layout, &ng1, &ng2)
}

pub const fn finger_slot(finger: Finger) -> usize {
    match finger {
        Finger::LeftPinky => 0,
        Finger::LeftRing => 1,
        Finger::LeftMiddle => 2,
        Finger::LeftIndex => 3,
        Finger::LeftThumb => 4,
        Finger::RightThumb => 5,
        Finger::RightIndex => 6,
        Finger::RightMiddle => 7,
        Finger::RightRing => 8,
        Finger::RightPinky => 9,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coleman_and_dvorak_beat_qwerty_on_home_row() {
        let sample = "the quick brown fox jumps over the lazy dog and types clean english prose every single day with precision and steady rhythm";
        let qwerty = analyze_layout_text(&KeyboardLayout::build(LayoutId::QwertyUs), sample);
        let dvorak = analyze_layout_text(&KeyboardLayout::build(LayoutId::Dvorak), sample);
        let colemak = analyze_layout_text(&KeyboardLayout::build(LayoutId::Colemak), sample);
        assert!(dvorak.home_row_ratio > qwerty.home_row_ratio);
        assert!(colemak.home_row_ratio > qwerty.home_row_ratio);
        assert!(colemak.avg_travel_units < qwerty.avg_travel_units);
    }
}
