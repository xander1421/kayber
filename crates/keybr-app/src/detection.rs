//! Match connected keyboards by product name without reading key events or opening Studio.
use keybr_engine::settings::{CyberFxSettings, DeckModelId};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use web_time::{Duration, Instant};

#[cfg(target_os = "macos")]
mod macos;

pub fn model(name: &str) -> Option<DeckModelId> {
    use DeckModelId::*;
    let name = name.to_ascii_lowercase();
    if name
        .split_whitespace()
        .take(4)
        .eq(["hyperx", "alloy", "origins", "core"])
    {
        return Some(HyperXOriginsCore);
    }
    if name == "macbook pro" {
        return Some(MacBookPro);
    }
    let mut words = name.split(|c: char| !c.is_ascii_alphanumeric());
    if words.clone().any(|word| word == "keychron") {
        if words.clone().any(|word| matches!(word, "iso" | "jis")) {
            return None;
        }
        // The K10 deck has 104 keys. Extended variants add keys above the numpad.
        let extended = words
            .clone()
            .any(|word| matches!(word, "pro" | "max" | "he"));
        return words.find_map(|word| match word {
            "k2" => Some(KeychronK2),
            "k6" | "k6pro" => Some(KeychronK6),
            "k8" | "k8pro" | "k8max" | "k8he" => Some(KeychronK8),
            "k10" if !extended => Some(KeychronK10),
            _ => None,
        });
    }
    words.find_map(|word| match word {
        "totem" | "totem38" => Some(TotemSplit38),
        "corne" | "crkbd" | "corne42" => Some(Corne42),
        "sweep" | "sweep34" => Some(Sweep34),
        "planck" => Some(Ortho48),
        "sofle" | "sofle58" => Some(Sofle58),
        "alice" | "alice65" => Some(AliceErgo),
        "dactyl" | "dactylmanuform" => Some(Dactyl2077),
        "slab" if name.contains("60") => Some(Slab60),
        _ => None,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Match {
    #[default]
    None,
    One(DeckModelId, &'static str),
    Multiple,
    Unavailable,
}

impl Match {
    fn add(&mut self, name: &str, bus: &'static str) {
        if let Some(deck) = model(name) {
            *self = match *self {
                Self::None => Self::One(deck, bus),
                Self::One(existing, _) if existing == deck => *self,
                _ => Self::Multiple,
            };
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn linux_keyboards(
    devices: &str,
) -> impl Iterator<Item = (&str, &'static str, &str, Option<u32>)> {
    devices.split("\n\n").filter_map(|block| {
        let field = |key| block.lines().find_map(|line| line.strip_prefix(key));
        let handlers = field("H: Handlers=")?;
        if !handlers.split_whitespace().any(|h| h == "kbd")
            || handlers.split_whitespace().any(|h| h.starts_with("mouse"))
        {
            return None;
        }
        // Media interfaces also have a kbd handler. Require Enter, A and Space
        // in the kernel capability bitmap (least significant word last).
        if let Some(keys) = field("B: KEY=") {
            let bits =
                keys.split_whitespace()
                    .rev()
                    .take(2)
                    .enumerate()
                    .fold(0u64, |acc, (i, hex)| {
                        let word = u64::from_str_radix(hex, 16).unwrap_or(0);
                        acc | word.checked_shl(i as u32 * usize::BITS).unwrap_or(0)
                    });
            let required = (1u64 << 28) | (1 << 30) | (1 << 57);
            if bits & required != required {
                return None;
            }
        }
        let name = field("N: Name=")?.trim_matches('"');
        let (bus, id) = match field("I: Bus=")?.split_whitespace().next()? {
            "0003" => {
                let path = field("S: Sysfs=").unwrap_or_default();
                // All HID interfaces of a USB device share one physical parent.
                let parent = path
                    .split_once("/input/")
                    .and_then(|(base, _)| base.rsplitn(3, '/').nth(2));
                ("USB", parent.unwrap_or(name))
            }
            "0005" => (
                "Bluetooth",
                field("U: Uniq=").filter(|s| !s.is_empty()).unwrap_or(name),
            ),
            _ => return None,
        };
        let event = handlers
            .split_whitespace()
            .find_map(|h| h.strip_prefix("event")?.parse().ok());
        Some((name, bus, id, event))
    })
}

#[cfg(target_os = "linux")]
fn linux_devices(devices: &str) -> Match {
    let mut found = Match::None;
    for (name, bus, _, _) in linux_keyboards(devices) {
        found.add(name, bus);
    }
    found
}

#[cfg(target_os = "linux")]
fn probe() -> Scan {
    let Ok(devices) = std::fs::read_to_string("/proc/bus/input/devices") else {
        return Match::Unavailable.into();
    };
    let mut scan = Scan::from(linux_devices(&devices));
    if scan.found == Match::Multiple {
        for (name, _, _, event) in linux_keyboards(&devices) {
            let Some(deck) = model(name) else { continue };
            let Some(file) =
                event.and_then(|n| std::fs::File::open(format!("/dev/input/event{n}")).ok())
            else {
                // Partial access would bias switching toward the readable board.
                scan.sources.clear();
                break;
            };
            scan.sources.push((deck, file));
        }
    }
    scan
}

#[cfg(target_os = "linux")]
fn any_key_down(file: &std::fs::File) -> bool {
    use std::os::fd::AsRawFd;
    // EVIOCGKEY snapshots current state. Never read or store the event stream.
    let mut bits = [0u8; 96];
    let request = libc::_IOR::<[u8; 96]>(b'E' as u32, 0x18);
    // SAFETY: the descriptor is live and the writable bitmap matches the ioctl size.
    let result = unsafe { libc::ioctl(file.as_raw_fd(), request, bits.as_mut_ptr()) };
    result >= 0 && bits.iter().any(|&b| b != 0)
}

#[cfg(target_os = "linux")]
fn sole_active(mut decks: impl Iterator<Item = DeckModelId>) -> Option<DeckModelId> {
    let first = decks.next()?;
    decks.all(|deck| deck == first).then_some(first)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn probe() -> Match {
    let Ok(api) = hidapi::HidApi::new() else {
        return Match::Unavailable;
    };
    let mut found = Match::None;
    for dev in api
        .device_list()
        .filter(|d| d.usage_page() == 1 && d.usage() == 6)
    {
        let bus = match dev.bus_type() {
            hidapi::BusType::Bluetooth => "Bluetooth",
            hidapi::BusType::Usb => "USB",
            _ => "HID",
        };
        let name = match (dev.vendor_id(), dev.product_id()) {
            (0x03f0, 0x098f) => "HyperX Alloy Origins Core",
            _ => dev.product_string().unwrap_or_default(),
        };
        found.add(name, bus);
    }
    found
}

#[cfg(not(any(
    target_arch = "wasm32",
    target_os = "linux",
    target_os = "windows",
    target_os = "macos"
)))]
fn probe() -> Match {
    Match::Unavailable
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(inline_js = "
    export async function keyboardNames(ask) {
        if (!navigator.hid) throw new Error('WebHID unavailable');
        if (ask) await navigator.hid.requestDevice({ filters: [] });
        const devices = await navigator.hid.getDevices();
        return devices.map(d => d.productName);
    }")]
    extern "C" {
        #[wasm_bindgen(catch, js_name = keyboardNames)]
        pub async fn names(ask: bool) -> Result<JsValue, JsValue>;
    }
}

#[derive(Default)]
struct Scan {
    found: Match,
    #[cfg(target_os = "macos")]
    builtin: Option<i64>,
    #[cfg(target_os = "linux")]
    sources: Vec<(DeckModelId, std::fs::File)>,
}

impl From<Match> for Scan {
    fn from(found: Match) -> Self {
        Self {
            found,
            #[cfg(target_os = "macos")]
            builtin: None,
            #[cfg(target_os = "linux")]
            sources: Vec::new(),
        }
    }
}

#[derive(Default)]
pub struct Detector {
    pending: Option<Receiver<Scan>>,
    last: Option<Instant>,
    scan: Scan,
    #[cfg(target_os = "macos")]
    monitor: Option<macos::Monitor>,
}

impl Detector {
    fn start(&mut self, _ask: bool) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.last = Some(Instant::now());
        #[cfg(not(target_arch = "wasm32"))]
        {
            // macOS HIDAPI schedules its process-wide IOHIDManager on the first
            // caller's CFRunLoop. Keep that thread alive even across auto-detect toggles.
            static WORKER: std::sync::OnceLock<mpsc::Sender<mpsc::Sender<Scan>>> =
                std::sync::OnceLock::new();
            let requests = WORKER.get_or_init(|| {
                let (requests, jobs) = mpsc::channel::<mpsc::Sender<Scan>>();
                let _ = std::thread::Builder::new()
                    .name("keyboard-scan".into())
                    .spawn(move || {
                        for reply in jobs {
                            let scan: Scan = probe().into();
                            #[cfg(target_os = "macos")]
                            let scan = Scan {
                                builtin: macos::builtin_type(),
                                ..scan
                            };
                            let _ = reply.send(scan);
                        }
                    });
                requests
            });
            // A disconnected worker drops the reply sender, reported as Unavailable by update.
            let _ = requests.send(tx);
        }
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let mut found = Match::None;
            match browser::names(_ask).await {
                Ok(names) => {
                    for name in js_sys::Array::from(&names)
                        .iter()
                        .filter_map(|v| v.as_string())
                    {
                        found.add(&name, "WebHID");
                    }
                }
                Err(_) => found = Match::Unavailable,
            }
            let _ = tx.send(Scan::from(found));
        });
    }

    pub fn update(&mut self, fx: &mut CyberFxSettings) {
        if !fx.auto_detect_keyboard {
            *self = Self::default();
            fx.detected_deck = None;
            return;
        }
        // AppKit dispatches local events independently of egui's text events.
        // Consume the source before any early return, including during a rescan.
        #[cfg(target_os = "macos")]
        if let Some(kind) = self.monitor.as_ref().and_then(macos::Monitor::take) {
            self.select_source(fx, kind);
        }
        if let Some(rx) = &self.pending {
            self.scan = match rx.try_recv() {
                Ok(found) => found,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Match::Unavailable.into(),
            };
            self.pending = None;
        }
        #[cfg(target_os = "macos")]
        if self.monitor.is_none() && self.scan.builtin.is_some() {
            self.monitor = macos::Monitor::install();
        }
        fx.detected_deck = match self.scan.found {
            #[cfg(target_os = "macos")]
            _ if self.scan.builtin.is_some()
                && (fx.detected_deck.is_none()
                    || fx.detected_deck == Some(DeckModelId::MacBookPro)
                    || !matches!(self.scan.found, Match::One(deck, _) if Some(deck) == fx.detected_deck)) =>
            {
                Some(DeckModelId::MacBookPro)
            }
            Match::One(deck, _) => Some(deck),
            #[cfg(target_os = "linux")]
            Match::Multiple => fx
                .detected_deck
                .filter(|d| self.scan.sources.iter().any(|(deck, _)| deck == d)),
            _ => None,
        };
        if self
            .last
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(3))
        {
            self.start(false);
        }
    }

    #[cfg(target_os = "linux")]
    pub fn on_keypress(&self, fx: &mut CyberFxSettings) {
        if fx.auto_detect_keyboard {
            let active = self
                .scan
                .sources
                .iter()
                .filter_map(|(deck, file)| any_key_down(file).then_some(*deck));
            if let Some(deck) = sole_active(active) {
                fx.detected_deck = Some(deck);
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn select_source(&self, fx: &mut CyberFxSettings, kind: i64) {
        if !fx.auto_detect_keyboard {
            return;
        }
        if self.scan.builtin == Some(kind) {
            fx.detected_deck = Some(DeckModelId::MacBookPro);
        } else if matches!(kind, 40..=42) {
            // Generic external ANSI, ISO and JIS types. Preserve the current
            // deck on an unknown type instead of assuming the USB keyboard.
            if let Match::One(deck, _) = self.scan.found {
                fx.detected_deck = Some(deck);
            }
        }
    }

    #[cfg(target_os = "macos")]
    pub fn has_builtin(&self) -> bool {
        self.scan.builtin.is_some()
    }

    pub fn controls(&mut self, ui: &mut egui::Ui, fx: &mut CyberFxSettings) {
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut fx.auto_detect_keyboard, "Auto-detect keyboard")
                .on_hover_text("Match the 3D keyboard to a connected device. Selecting a deck switches to manual.");
            if !fx.auto_detect_keyboard {
                ui.weak(format!("Manual · {}", fx.active_deck().label()));
                return;
            }
            let status = match self.scan.found {
                #[cfg(target_os = "macos")]
                Match::One(_, _) if self.monitor.is_some() => format!("Following typing · {}", fx.active_deck().label()),
                #[cfg(target_os = "macos")]
                _ if fx.detected_deck == Some(DeckModelId::MacBookPro) => "MacBook Pro · Built-in".into(),
                Match::One(deck, bus) => format!("{} · {bus}", deck.label()),
                #[cfg(target_os = "linux")]
                Match::Multiple if !self.scan.sources.is_empty() => fx.detected_deck
                    .map(|deck| format!("Following typing · {}", deck.label()))
                    .unwrap_or_else(|| "Type to switch keyboards".into()),
                Match::Multiple => "Multiple keyboards found. Choose a deck below.".into(),
                Match::Unavailable => "Detection unavailable. Choose a deck below.".into(),
                Match::None if self.pending.is_some() => "Checking keyboards…".into(),
                Match::None if cfg!(target_arch = "wasm32") => "No supported keyboard shared.".into(),
                Match::None => "No matching keyboard connected.".into(),
            };
            ui.weak(status);
            #[cfg(target_arch = "wasm32")]
            if self.scan.found != Match::Unavailable && ui.add_enabled(self.pending.is_none(), egui::Button::new("Choose HID device"))
                .on_hover_text("Share a supported keyboard with this site. Some keyboards are hidden by the browser.")
                .clicked() {
                self.start(true);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DeckModelId::*;

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires the USB HyperX Alloy Origins Core"]
    fn connected_hyperx_overrides_manual_fallback() {
        let mut fx = CyberFxSettings {
            deck_model: Slab60,
            ..Default::default()
        };
        let mut detector = Detector::default();
        detector.update(&mut fx);
        let start = Instant::now();
        while detector.pending.is_some() && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
            detector.update(&mut fx);
        }
        assert_eq!(detector.scan.found, Match::One(HyperXOriginsCore, "USB"));
        let Some(internal) = detector.scan.builtin else {
            assert_eq!(fx.active_deck(), HyperXOriginsCore);
            return;
        };
        assert_eq!(fx.active_deck(), MacBookPro);
        detector.select_source(&mut fx, 40);
        detector.update(&mut fx);
        assert_eq!(fx.active_deck(), HyperXOriginsCore);
        detector.select_source(&mut fx, internal);
        detector.update(&mut fx);
        assert_eq!(fx.active_deck(), MacBookPro);
        detector.select_source(&mut fx, 40);
        assert_eq!(fx.active_deck(), HyperXOriginsCore);
        fx.select_deck(Slab60);
        detector.select_source(&mut fx, internal);
        assert_eq!(fx.active_deck(), Slab60);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_hid_scans_survive_repeated_detection_toggles() {
        let mut detector = Detector::default();
        let mut fx = CyberFxSettings::default();
        for _ in 0..12 {
            fx.auto_detect_keyboard = true;
            detector.update(&mut fx);
            let reply = detector.pending.take().expect("scan started");
            reply
                .recv_timeout(Duration::from_secs(5))
                .expect("scan completed");
            fx.auto_detect_keyboard = false;
            detector.update(&mut fx);
            assert!(detector.pending.is_none());
        }
    }

    #[test]
    fn names_match_whole_tokens_and_known_decks() {
        for deck in DeckModelId::ALL {
            assert_eq!(model(deck.label()), Some(deck));
        }
        assert_eq!(model("HyperX Alloy Origins"), None);
        assert_eq!(model("HyperX Alloy Origins 60"), None);
        assert_eq!(model("HyperX Alloy Origins Core"), Some(HyperXOriginsCore));
        assert_eq!(model("ZMK_CRKBD"), Some(Corne42));
        assert_eq!(model("TOTEM Keyboard"), Some(TotemSplit38));
        assert_eq!(model("Totemic Keyboard"), None);
        assert_eq!(model("SAMSUNG_Android"), None);
        assert_eq!(model("ZMK"), None);
    }

    #[test]
    fn keychron_matches_supported_ansi_models_only() {
        for (name, deck) in [
            ("Keytron Keychron K2", KeychronK2),
            ("Keychron K6 Pro ANSI", KeychronK6),
            ("Keytron Keychron K6", KeychronK6),
            ("KEYCHRON_K8-MAX", KeychronK8),
            ("Keychron K8Pro", KeychronK8),
            ("Keychron Keychron K10 Keyboard", KeychronK10),
        ] {
            assert_eq!(model(name), Some(deck), "{name}");
        }
        for name in [
            "K8 Keyboard",
            "NotKeychron K6",
            "Keychron K20",
            "Keychron K60",
            "Keychron K80",
            "Keychron K100",
            "Keychron K6 ISO",
            "Keychron K8 Pro JIS",
            "Keychron K10 Pro",
            "Keychron K10 Max",
            "Keychron K10 HE",
        ] {
            assert_eq!(model(name), None, "{name}");
        }
    }

    #[test]
    fn detection_restores_fallback_and_respects_manual_selection() {
        let mut fx = CyberFxSettings {
            deck_model: Corne42,
            ..Default::default()
        };
        let mut detector = Detector {
            last: Some(Instant::now()),
            ..Default::default()
        };
        let mut report = |fx: &mut CyberFxSettings, found| {
            let (tx, rx) = mpsc::channel();
            tx.send(Scan::from(found)).unwrap();
            detector.pending = Some(rx);
            detector.update(fx);
        };
        let totem = Match::One(TotemSplit38, "Bluetooth");
        report(&mut fx, totem);
        assert_eq!(fx.active_deck(), TotemSplit38);
        let json = serde_json::to_string(&fx).unwrap();
        assert!(!json.contains("detected_deck"));
        assert_eq!(
            serde_json::from_str::<CyberFxSettings>(&json)
                .unwrap()
                .active_deck(),
            Corne42
        );
        report(&mut fx, Match::None);
        assert_eq!(fx.active_deck(), Corne42);
        report(&mut fx, totem);
        assert_eq!(fx.active_deck(), TotemSplit38);
        fx.select_deck(Ortho48);
        report(&mut fx, totem);
        assert_eq!(fx.active_deck(), Ortho48);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn follows_only_an_unambiguous_typing_source() {
        assert_eq!(sole_active([KeychronK2].into_iter()), Some(KeychronK2));
        assert_eq!(
            sole_active([TotemSplit38, TotemSplit38].into_iter()),
            Some(TotemSplit38)
        );
        assert_eq!(sole_active([KeychronK2, TotemSplit38].into_iter()), None);
        assert_eq!(sole_active([].into_iter()), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_ignores_non_keyboards_and_handles_multiple_devices() {
        let bt =
            "I: Bus=0005 Vendor=1234\nN: Name=\"TOTEM Keyboard\"\nH: Handlers=sysrq kbd event17";
        let usb = "I: Bus=0003 Vendor=1234\nN: Name=\"Corne\"\nH: Handlers=kbd event3";
        assert_eq!(linux_devices(usb), Match::One(Corne42, "USB"));
        assert_eq!(linux_devices(&bt.replace("kbd", "mouse")), Match::None);
        assert_eq!(
            linux_devices(&format!("{bt}\n\n{bt}")),
            Match::One(TotemSplit38, "Bluetooth")
        );
        assert_eq!(linux_devices(&format!("{bt}\n\n{usb}")), Match::Multiple);
    }
}
