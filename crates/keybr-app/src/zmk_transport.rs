//! Non-blocking background ZMK Studio RPC client (Linux BlueZ BLE GATT + USB CDC Serial).
//!
//! Runs all D-Bus / serial I/O on a dedicated worker thread communicating over `mpsc` channels
//! so `keybr-rs` keeps its `<100µs` 3D UI frame time while reading and writing live ZMK keymaps.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};

use keybr_engine::zmk_studio::{
    BehaviorDetails, DeviceInfo, LockState, ZmkBinding, ZmkKeymap,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZmkDeviceEntry {
    TypingOnly {
        name: String,
        bus: &'static str,
        id: String,
    },
    Ble {
        name: String,
        address: String,
        char_path: String,
        mtu: usize,
    },
    UsbSerial {
        name: String,
        path: String,
    },
}

impl ZmkDeviceEntry {
    pub fn display_label(&self) -> String {
        match self {
            Self::TypingOnly { name, bus, .. } => format!("{bus} · {name} · Typing only"),
            Self::Ble { name, address, .. } => format!("BLE · {name} ({address})"),
            Self::UsbSerial { name, path } => format!("USB · {name} ({path})"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum StudioCommand {
    ScanDevices,
    Connect(ZmkDeviceEntry),
    Disconnect,
    RefreshAll,
    SetBinding {
        layer_id: u32,
        key_position: i32,
        binding: ZmkBinding,
    },
    SaveChanges,
    DiscardChanges,
    RenameLayer {
        layer_id: u32,
        name: String,
    },
    AddLayer,
    RemoveLayer(u32),
    MoveLayer {
        start_index: u32,
        dest_index: u32,
    },
    LockKeyboard,
}

#[derive(Debug, Clone)]
pub enum StudioEvent {
    DevicesFound(Vec<ZmkDeviceEntry>),
    Connected {
        transport_label: String,
        info: DeviceInfo,
        lock_state: LockState,
    },
    Disconnected(String),
    LockState(LockState),
    BehaviorsLoaded(HashMap<u32, BehaviorDetails>),
    KeymapLoaded {
        keymap: ZmkKeymap,
        unsaved: bool,
    },
    BindingUpdated {
        layer_id: u32,
        key_position: i32,
        binding: ZmkBinding,
    },
    UnsavedChanged(bool),
    Status(String),
    Error(String),
}

/// Handle held by `KeybrApp` to send commands and poll non-blocking events from the ZMK worker.
pub struct ZmkStudioClient {
    cmd_tx: Sender<StudioCommand>,
    evt_rx: Receiver<StudioEvent>,
}

impl ZmkStudioClient {
    pub fn spawn() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();

        #[cfg(target_os = "linux")]
        {
            std::thread::Builder::new()
                .name("zmk-studio-rpc".into())
                .spawn(move || linux_impl::worker_loop(cmd_rx, evt_tx))
                .expect("spawn zmk-studio-rpc worker");
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = cmd_rx;
            let _ = evt_tx;
        }

        Self { cmd_tx, evt_rx }
    }

    pub fn send(&self, cmd: StudioCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    pub fn drain_events(&self) -> Vec<StudioEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.evt_rx.try_recv() {
            out.push(ev);
        }
        out
    }

    pub const fn is_supported() -> bool {
        cfg!(target_os = "linux")
    }
}

/// Synchronous direct discovery helper (also used by CLI/integration tests on Linux).
#[cfg(target_os = "linux")]
pub fn scan_zmk_devices() -> Vec<ZmkDeviceEntry> {
    linux_impl::scan_devices()
}

#[cfg(target_os = "linux")]
mod linux_impl {
    use std::collections::{HashMap, VecDeque};
    use std::ffi::CString;
    use std::os::unix::io::RawFd;
    use std::sync::mpsc::{Receiver, Sender, TryRecvError};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use dbus::arg::{self, RefArg, Variant};
    use dbus::blocking::Connection;
    use dbus::blocking::stdintf::org_freedesktop_dbus::{
        ObjectManager, PropertiesPropertiesChanged,
    };
    use dbus::message::SignalArgs;
    use keybr_engine::zmk_studio::{
        BehaviorDetails, FrameDecoder, LockState, SetBindingStatus, StudioMessage,
        StudioNotification, StudioRequest, StudioResponsePayload, ZMK_STUDIO_RPC_CHAR_UUID,
        decode_response, encode_frame, encode_request,
    };

    use super::{StudioCommand, StudioEvent, ZmkDeviceEntry};

    trait RpcTransport {
        fn send_frame(&mut self, frame: &[u8]) -> Result<(), String>;
        fn poll_frames(&mut self, timeout: Duration) -> Result<Vec<Vec<u8>>, String>;
        fn label(&self) -> String;
    }

    // ------------------------------------------------------------------------
    // Linux BlueZ BLE GATT Transport (`org.bluez.GattCharacteristic1`)
    // ------------------------------------------------------------------------

    struct BleGattTransport {
        conn: Connection,
        char_path: String,
        label: String,
        mtu: usize,
        rx_chunks: Arc<Mutex<VecDeque<Vec<u8>>>>,
        decoder: FrameDecoder,
        notifying_started: bool,
    }

    impl BleGattTransport {
        fn connect(name: &str, address: &str, char_path: &str, mtu: usize) -> Result<Self, String> {
            let conn = Connection::new_system().map_err(|e| format!("D-Bus connect failed: {e}"))?;
            let rx_chunks: Arc<Mutex<VecDeque<Vec<u8>>>> = Arc::new(Mutex::new(VecDeque::new()));
            let rx_clone = Arc::clone(&rx_chunks);
            let path_obj = dbus::Path::new(char_path).map_err(|e| e.to_string())?;
            let rule = PropertiesPropertiesChanged::match_rule(None, Some(&path_obj)).static_clone();
            conn.add_match(rule, move |sig: PropertiesPropertiesChanged, _, _| {
                if sig.interface_name == "org.bluez.GattCharacteristic1" {
                    if let Some(val) = sig.changed_properties.get("Value") {
                        if let Some(bytes) = arg::cast::<Vec<u8>>(&val.0) {
                            if !bytes.is_empty() {
                                if let Ok(mut q) = rx_clone.lock() {
                                    q.push_back(bytes.clone());
                                }
                            }
                        }
                    }
                }
                true
            })
            .map_err(|e| format!("D-Bus add_match failed: {e}"))?;

            let proxy = conn.with_proxy("org.bluez", char_path, Duration::from_secs(4));
            let mut notifying_started = false;
            match proxy.method_call::<(), _, _, _>("org.bluez.GattCharacteristic1", "StartNotify", ()) {
                Ok(()) => notifying_started = true,
                Err(e) => {
                    let msg = e.to_string();
                    if !msg.contains("Already notifying") && !msg.contains("InProgress") {
                        return Err(format!("BLE StartNotify failed: {msg}"));
                    }
                }
            }

            Ok(Self {
                conn,
                char_path: char_path.to_string(),
                label: format!("BLE · {name} ({address})"),
                mtu: mtu.max(23),
                rx_chunks,
                decoder: FrameDecoder::default(),
                notifying_started,
            })
        }
    }

    impl Drop for BleGattTransport {
        fn drop(&mut self) {
            if self.notifying_started {
                let proxy = self
                    .conn
                    .with_proxy("org.bluez", &self.char_path, Duration::from_millis(600));
                let _ = proxy.method_call::<(), _, _, _>(
                    "org.bluez.GattCharacteristic1",
                    "StopNotify",
                    (),
                );
            }
        }
    }

    impl RpcTransport for BleGattTransport {
        fn send_frame(&mut self, frame: &[u8]) -> Result<(), String> {
            let max_chunk = self.mtu.saturating_sub(3).clamp(20, 60);
            let proxy = self
                .conn
                .with_proxy("org.bluez", &self.char_path, Duration::from_secs(4));
            for chunk in frame.chunks(max_chunk) {
                let opts: HashMap<String, Variant<Box<dyn RefArg>>> = HashMap::new();
                proxy
                    .method_call::<(), _, _, _>(
                        "org.bluez.GattCharacteristic1",
                        "WriteValue",
                        (chunk.to_vec(), opts),
                    )
                    .map_err(|e| format!("BLE WriteValue failed: {e}"))?;
            }
            Ok(())
        }

        fn poll_frames(&mut self, timeout: Duration) -> Result<Vec<Vec<u8>>, String> {
            self.conn
                .process(timeout)
                .map_err(|e| format!("D-Bus process failed: {e}"))?;
            let mut frames = Vec::new();
            if let Ok(mut q) = self.rx_chunks.lock() {
                while let Some(chunk) = q.pop_front() {
                    frames.extend(self.decoder.push_bytes(&chunk));
                }
            }
            Ok(frames)
        }

        fn label(&self) -> String {
            self.label.clone()
        }
    }

    // ------------------------------------------------------------------------
    // Linux USB CDC ACM Serial Transport (`/dev/ttyACM*`)
    // ------------------------------------------------------------------------

    struct UsbSerialTransport {
        fd: RawFd,
        label: String,
        decoder: FrameDecoder,
    }

    impl UsbSerialTransport {
        fn connect(name: &str, path: &str) -> Result<Self, String> {
            let cpath = CString::new(path).map_err(|e| e.to_string())?;
            let fd = unsafe {
                libc::open(
                    cpath.as_ptr(),
                    libc::O_RDWR | libc::O_NOCTTY | libc::O_NONBLOCK,
                )
            };
            if fd < 0 {
                let err = std::io::Error::last_os_error();
                return Err(format!("Cannot open {path}: {err}"));
            }
            unsafe {
                let mut tty: libc::termios = std::mem::zeroed();
                if libc::tcgetattr(fd, &mut tty) == 0 {
                    libc::cfmakeraw(&mut tty);
                    libc::cfsetispeed(&mut tty, libc::B115200);
                    libc::cfsetospeed(&mut tty, libc::B115200);
                    tty.c_cflag |= libc::CLOCAL | libc::CREAD;
                    libc::tcsetattr(fd, libc::TCSANOW, &tty);
                    libc::tcflush(fd, libc::TCIOFLUSH);
                }
            }
            Ok(Self {
                fd,
                label: format!("USB · {name} ({path})"),
                decoder: FrameDecoder::default(),
            })
        }
    }

    impl Drop for UsbSerialTransport {
        fn drop(&mut self) {
            unsafe {
                libc::close(self.fd);
            }
        }
    }

    impl RpcTransport for UsbSerialTransport {
        fn send_frame(&mut self, frame: &[u8]) -> Result<(), String> {
            let mut off = 0usize;
            let deadline = Instant::now() + Duration::from_secs(3);
            while off < frame.len() {
                let n = unsafe {
                    libc::write(
                        self.fd,
                        frame[off..].as_ptr() as *const libc::c_void,
                        frame.len() - off,
                    )
                };
                if n > 0 {
                    off += n as usize;
                } else {
                    let err = std::io::Error::last_os_error();
                    if err.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                    return Err(format!("USB serial write failed: {err}"));
                }
            }
            Ok(())
        }

        fn poll_frames(&mut self, timeout: Duration) -> Result<Vec<Vec<u8>>, String> {
            let mut pfd = libc::pollfd {
                fd: self.fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let ms = timeout.as_millis().min(i32::MAX as u128) as i32;
            let rc = unsafe { libc::poll(&mut pfd, 1, ms) };
            if rc < 0 {
                return Err(format!(
                    "USB serial poll error: {}",
                    std::io::Error::last_os_error()
                ));
            }
            if (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                return Err("USB serial device disconnected".into());
            }
            let mut frames = Vec::new();
            if (pfd.revents & libc::POLLIN) != 0 {
                let mut buf = [0u8; 512];
                loop {
                    let n = unsafe {
                        libc::read(self.fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len())
                    };
                    if n > 0 {
                        frames.extend(self.decoder.push_bytes(&buf[..n as usize]));
                    } else {
                        break;
                    }
                }
            }
            Ok(frames)
        }

        fn label(&self) -> String {
            self.label.clone()
        }
    }

    // ------------------------------------------------------------------------
    // Device Discovery (BlueZ BLE GATT + Linux `/dev/ttyACM*`)
    // ------------------------------------------------------------------------

    fn add_typing_devices(devices: &mut Vec<ZmkDeviceEntry>, input: &str) {
        for (name, bus, id, _) in crate::detection::linux_keyboards(input) {
            let listed = devices.iter().any(|device| match device {
                ZmkDeviceEntry::Ble { address, .. } => bus == "Bluetooth" && address.eq_ignore_ascii_case(id),
                ZmkDeviceEntry::UsbSerial { path, .. } => {
                    let tty = path.trim_start_matches("/dev/");
                    bus == "USB" && std::fs::canonicalize(format!("/sys/class/tty/{tty}/device/.."))
                        .is_ok_and(|root| root == std::path::PathBuf::from(format!("/sys{id}")))
                }
                ZmkDeviceEntry::TypingOnly { bus: other_bus, id: other_id, .. } =>
                    bus == *other_bus && id == other_id,
            });
            if !listed {
                devices.push(ZmkDeviceEntry::TypingOnly {
                    name: name.to_owned(), bus, id: id.to_owned(),
                });
            }
        }
    }

    #[test]
    fn studio_lists_one_entry_per_keyboard_and_keeps_ble_editable() {
        let mut devices = vec![ZmkDeviceEntry::Ble {
            name: "TOTEM".into(),
            address: "AA:BB".into(),
            char_path: "test".into(),
            mtu: 23,
        }];
        let usb = "I: Bus=0003\nN: Name=\"Keytron Keychron K2\"\nS: Sysfs=/devices/usb5/5-3/5-3:1.0/hid/input/input4\nH: Handlers=kbd event4\nB: KEY=fffffffffffffffe";
        let ble = "I: Bus=0005\nN: Name=\"TOTEM Keyboard\"\nU: Uniq=aa:bb\nH: Handlers=kbd event17";
        let media = usb.replace("fffffffffffffffe", "1000").replace("5-3", "5-4");
        let mouse = usb.replace("kbd", "kbd mouse0").replace("5-3", "5-5");
        let duplicate = usb.replace("1.0/hid", "1.1/hid");
        add_typing_devices(&mut devices, &format!("{usb}\n\n{ble}\n\n{media}\n\n{mouse}\n\n{duplicate}"));
        assert_eq!(devices.len(), 2);
        assert!(matches!(devices[0], ZmkDeviceEntry::Ble { .. }));
        assert_eq!(devices[1].display_label(), "USB · Keytron Keychron K2 · Typing only");
    }

    pub fn scan_devices() -> Vec<ZmkDeviceEntry> {
        let mut out = Vec::new();

        // 1. BlueZ connected BLE keyboards exposing ZMK Studio RPC characteristic UUID
        if let Ok(conn) = Connection::new_system() {
            let proxy = conn.with_proxy("org.bluez", "/", Duration::from_secs(3));
            if let Ok(objs) = proxy.get_managed_objects() {
                let mut dev_meta: HashMap<String, (String, String, bool)> = HashMap::new();
                for (path, ifaces) in &objs {
                    if let Some(dev) = ifaces.get("org.bluez.Device1") {
                        let name = arg::prop_cast::<String>(dev, "Alias")
                            .or_else(|| arg::prop_cast::<String>(dev, "Name"))
                            .cloned()
                            .unwrap_or_else(|| "BLE Device".to_string());
                        let addr = arg::prop_cast::<String>(dev, "Address")
                            .cloned()
                            .unwrap_or_default();
                        let connected = arg::prop_cast::<bool>(dev, "Connected")
                            .copied()
                            .unwrap_or(false);
                        dev_meta.insert(path.to_string(), (name, addr, connected));
                    }
                }
                for (path, ifaces) in &objs {
                    let Some(ch) = ifaces.get("org.bluez.GattCharacteristic1") else {
                        continue;
                    };
                    let uuid = arg::prop_cast::<String>(ch, "UUID")
                        .map(|s| s.to_ascii_lowercase())
                        .unwrap_or_default();
                    if uuid != ZMK_STUDIO_RPC_CHAR_UUID {
                        continue;
                    }
                    let path_s = path.to_string();
                    let mtu = arg::prop_cast::<u16>(ch, "MTU")
                        .copied()
                        .unwrap_or(23) as usize;
                    // Parent device path is `/org/bluez/hciX/dev_XX_XX...`
                    let dev_path = dev_meta
                        .keys()
                        .find(|dp| path_s.starts_with(String::as_str(dp)))
                        .cloned();
                    let (name, address, connected) = dev_path
                        .and_then(|dp| dev_meta.get(&dp).cloned())
                        .unwrap_or_else(|| ("ZMK BLE".into(), String::new(), true));
                    if connected {
                        out.push(ZmkDeviceEntry::Ble {
                            name,
                            address,
                            char_path: path_s,
                            mtu,
                        });
                    }
                }
            }
        }

        // 2. USB CDC ACM serial devices (`/dev/ttyACM*`)
        if let Ok(entries) = std::fs::read_dir("/dev") {
            let mut acms: Vec<String> = entries
                .flatten()
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    n.starts_with("ttyACM").then_some(n)
                })
                .collect();
            acms.sort();
            for dev_name in acms {
                let path = format!("/dev/{dev_name}");
                let product = std::fs::read_to_string(format!(
                    "/sys/class/tty/{dev_name}/device/../product"
                ))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| dev_name.clone());
                // A CDC port alone could be a phone or modem. ZMK keyboards also
                // expose USB HID (interface class 03), or identify themselves as ZMK.
                let usb = format!("/sys/class/tty/{dev_name}/device/..");
                let manufacturer = std::fs::read_to_string(format!("{usb}/manufacturer")).unwrap_or_default();
                let has_hid = std::fs::read_dir(&usb).is_ok_and(|entries| {
                    entries.flatten().any(|e| {
                        e.file_name().to_string_lossy().contains(':')
                            && std::fs::read_to_string(e.path().join("bInterfaceClass"))
                                .is_ok_and(|class| class.trim() == "03")
                    })
                });
                if !has_hid && crate::detection::model(&product).is_none()
                    && !product.to_ascii_lowercase().contains("zmk")
                    && !manufacturer.to_ascii_lowercase().contains("zmk")
                {
                    continue;
                }
                out.push(ZmkDeviceEntry::UsbSerial {
                    name: product,
                    path,
                });
            }
        }

        out
    }

    // ------------------------------------------------------------------------
    // RPC Session Helper + Background Worker Loop
    // ------------------------------------------------------------------------

    struct Session {
        transport: Box<dyn RpcTransport>,
        next_req_id: u32,
        behaviors: HashMap<u32, BehaviorDetails>,
        lock_state: LockState,
        pending_notifs: VecDeque<StudioNotification>,
    }

    impl Session {
        fn new(transport: Box<dyn RpcTransport>) -> Self {
            Self {
                transport,
                next_req_id: 1,
                behaviors: HashMap::new(),
                lock_state: LockState::Locked,
                pending_notifs: VecDeque::new(),
            }
        }

        fn call(
            &mut self,
            req: &StudioRequest,
            timeout: Duration,
        ) -> Result<StudioResponsePayload, String> {
            let id = self.next_req_id;
            self.next_req_id = self.next_req_id.wrapping_add(1).max(1);
            let frame = encode_frame(&encode_request(id, req));
            self.transport.send_frame(&frame)?;

            let deadline = Instant::now() + timeout;
            while Instant::now() < deadline {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let slice = remaining.min(Duration::from_millis(50));
                let frames = self.transport.poll_frames(slice)?;
                for raw in frames {
                    match decode_response(&raw) {
                        Ok(StudioMessage::Response {
                            request_id,
                            payload,
                        }) if request_id == id => {
                            return Ok(payload);
                        }
                        Ok(StudioMessage::Notification(n)) => {
                            self.pending_notifs.push_back(n);
                        }
                        _ => {}
                    }
                }
            }
            Err(format!("RPC request #{id} timed out"))
        }

        fn poll_notifications(&mut self) -> Result<Vec<StudioNotification>, String> {
            let frames = self.transport.poll_frames(Duration::from_millis(30))?;
            for raw in frames {
                if let Ok(StudioMessage::Notification(n)) = decode_response(&raw) {
                    self.pending_notifs.push_back(n);
                }
            }
            Ok(self.pending_notifs.drain(..).collect())
        }

        fn fetch_full_state(&mut self, evt_tx: &Sender<StudioEvent>) -> Result<(), String> {
            // 1. Check lock state first
            if let StudioResponsePayload::LockState(ls) =
                self.call(&StudioRequest::GetLockState, Duration::from_secs(3))?
            {
                self.lock_state = ls;
                let _ = evt_tx.send(StudioEvent::LockState(ls));
                if ls == LockState::Locked {
                    let _ = evt_tx.send(StudioEvent::Status(
                        "Connected (LOCKED) — press STUDIO UNLOCK on keyboard to load & edit keymap.".into(),
                    ));
                    return Ok(());
                }
            }

            // 2. Fetch behavior metadata once per connection
            if self.behaviors.is_empty() {
                let _ = evt_tx.send(StudioEvent::Status("Reading firmware behaviors...".into()));
                match self.call(&StudioRequest::ListAllBehaviors, Duration::from_secs(4))? {
                    StudioResponsePayload::BehaviorList(ids) => {
                        for bid in ids {
                            if let Ok(StudioResponsePayload::BehaviorDetails(det)) = self.call(
                                &StudioRequest::GetBehaviorDetails(bid),
                                Duration::from_secs(3),
                            ) {
                                self.behaviors.insert(det.id, det);
                            }
                        }
                        let _ = evt_tx.send(StudioEvent::BehaviorsLoaded(self.behaviors.clone()));
                    }
                    StudioResponsePayload::MetaError(me) => {
                        return Err(me.label().to_string());
                    }
                    _ => {}
                }
            }

            // 3. Fetch live keymap + unsaved status
            let _ = evt_tx.send(StudioEvent::Status("Reading live keymap...".into()));
            let keymap = match self.call(&StudioRequest::GetKeymap, Duration::from_secs(6))? {
                StudioResponsePayload::Keymap(km) => km,
                StudioResponsePayload::MetaError(me) => return Err(me.label().to_string()),
                other => return Err(format!("Unexpected GetKeymap response: {other:?}")),
            };
            let unsaved = match self.call(&StudioRequest::CheckUnsavedChanges, Duration::from_secs(3)) {
                Ok(StudioResponsePayload::UnsavedChanges(u)) => u,
                _ => false,
            };
            let _ = evt_tx.send(StudioEvent::KeymapLoaded { keymap, unsaved });
            let _ = evt_tx.send(StudioEvent::Status(
                "Live keymap synced from keyboard (UNLOCKED).".into(),
            ));
            Ok(())
        }
    }

    pub fn worker_loop(cmd_rx: Receiver<StudioCommand>, evt_tx: Sender<StudioEvent>) {
        let mut session: Option<Session> = None;

        loop {
            let cmd_res = if session.is_some() {
                cmd_rx.try_recv()
            } else {
                match cmd_rx.recv() {
                    Ok(c) => Ok(c),
                    Err(_) => break,
                }
            };

            match cmd_res {
                Ok(cmd) => handle_command(cmd, &mut session, &evt_tx),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => break,
            }

            if let Some(ref mut sess) = session {
                match sess.poll_notifications() {
                    Ok(notifs) => {
                        let mut just_unlocked = false;
                        for n in notifs {
                            match n {
                                StudioNotification::LockStateChanged(ls) => {
                                    let prev = sess.lock_state;
                                    sess.lock_state = ls;
                                    let _ = evt_tx.send(StudioEvent::LockState(ls));
                                    if ls == LockState::Unlocked && prev != LockState::Unlocked {
                                        just_unlocked = true;
                                    }
                                }
                                StudioNotification::UnsavedChangesChanged(u) => {
                                    let _ = evt_tx.send(StudioEvent::UnsavedChanged(u));
                                }
                            }
                        }
                        if just_unlocked {
                            if let Err(e) = sess.fetch_full_state(&evt_tx) {
                                let _ = evt_tx.send(StudioEvent::Error(e));
                            }
                        }
                    }
                    Err(err) => {
                        let _ = evt_tx.send(StudioEvent::Disconnected(err));
                        session = None;
                    }
                }
            }
        }
    }

    fn handle_command(
        cmd: StudioCommand,
        session: &mut Option<Session>,
        evt_tx: &Sender<StudioEvent>,
    ) {
        match cmd {
            StudioCommand::ScanDevices => {
                let mut devs = scan_devices();
                if let Ok(input) = std::fs::read_to_string("/proc/bus/input/devices") {
                    add_typing_devices(&mut devs, &input);
                }
                let _ = evt_tx.send(StudioEvent::DevicesFound(devs));
            }
            StudioCommand::Disconnect => {
                *session = None;
                let _ = evt_tx.send(StudioEvent::Disconnected("Disconnected.".into()));
            }
            StudioCommand::Connect(dev) => {
                *session = None;
                let _ = evt_tx.send(StudioEvent::Status(format!(
                    "Connecting to {}...",
                    dev.display_label()
                )));
                let tr_res: Result<Box<dyn RpcTransport>, String> = match dev {
                    ZmkDeviceEntry::TypingOnly { .. } => Err("No ZMK Studio interface detected.".into()),
                    ZmkDeviceEntry::Ble {
                        ref name,
                        ref address,
                        ref char_path,
                        mtu,
                    } => BleGattTransport::connect(name, address, char_path, mtu)
                        .map(|t| Box::new(t) as Box<dyn RpcTransport>),
                    ZmkDeviceEntry::UsbSerial { ref name, ref path } => {
                        UsbSerialTransport::connect(name, path)
                            .map(|t| Box::new(t) as Box<dyn RpcTransport>)
                    }
                };
                match tr_res {
                    Ok(tr) => {
                        let transport_label = tr.label();
                        let mut sess = Session::new(tr);
                        let info = match sess.call(&StudioRequest::GetDeviceInfo, Duration::from_secs(4)) {
                            Ok(StudioResponsePayload::DeviceInfo(di)) => di,
                            Ok(StudioResponsePayload::MetaError(me)) => {
                                let _ = evt_tx.send(StudioEvent::Error(me.label().into()));
                                return;
                            }
                            Err(e) => {
                                let _ = evt_tx.send(StudioEvent::Error(format!(
                                    "Connected transport but GetDeviceInfo failed: {e}"
                                )));
                                return;
                            }
                            _ => keybr_engine::zmk_studio::DeviceInfo {
                                name: "ZMK Device".into(),
                                serial_number: Vec::new(),
                            },
                        };
                        let lock_state = match sess.call(&StudioRequest::GetLockState, Duration::from_secs(3)) {
                            Ok(StudioResponsePayload::LockState(ls)) => ls,
                            _ => LockState::Locked,
                        };
                        sess.lock_state = lock_state;
                        let _ = evt_tx.send(StudioEvent::Connected {
                            transport_label,
                            info,
                            lock_state,
                        });
                        if lock_state == LockState::Unlocked {
                            if let Err(e) = sess.fetch_full_state(evt_tx) {
                                let _ = evt_tx.send(StudioEvent::Error(e));
                            }
                        } else {
                            let _ = evt_tx.send(StudioEvent::Status(
                                "Connected (LOCKED) — press STUDIO UNLOCK combo on keyboard to load & edit.".into(),
                            ));
                        }
                        *session = Some(sess);
                    }
                    Err(e) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                }
            }
            StudioCommand::RefreshAll => {
                let Some(sess) = session.as_mut() else {
                    let _ = evt_tx.send(StudioEvent::Error("Not connected to a keyboard.".into()));
                    return;
                };
                if let Err(e) = sess.fetch_full_state(evt_tx) {
                    let _ = evt_tx.send(StudioEvent::Error(e));
                }
            }
            StudioCommand::SetBinding {
                layer_id,
                key_position,
                binding,
            } => {
                let Some(sess) = session.as_mut() else {
                    let _ = evt_tx.send(StudioEvent::Error("Not connected.".into()));
                    return;
                };
                let req = StudioRequest::SetLayerBinding {
                    layer_id,
                    key_position,
                    binding,
                };
                match sess.call(&req, Duration::from_secs(4)) {
                    Ok(StudioResponsePayload::SetLayerBinding(SetBindingStatus::Ok)) => {
                        let _ = evt_tx.send(StudioEvent::BindingUpdated {
                            layer_id,
                            key_position,
                            binding,
                        });
                        let _ = evt_tx.send(StudioEvent::UnsavedChanged(true));
                        let _ = evt_tx.send(StudioEvent::Status(format!(
                            "Updated pos #{key_position} on layer id {layer_id} (RAM live — click SAVE TO FLASH to persist)."
                        )));
                    }
                    Ok(StudioResponsePayload::SetLayerBinding(err_st)) => {
                        let _ = evt_tx.send(StudioEvent::Error(format!(
                            "Keyboard rejected binding: {err_st:?}"
                        )));
                    }
                    Ok(StudioResponsePayload::MetaError(me)) => {
                        let _ = evt_tx.send(StudioEvent::Error(me.label().into()));
                    }
                    Err(e) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                    _ => {}
                }
            }
            StudioCommand::SaveChanges => {
                let Some(sess) = session.as_mut() else { return };
                match sess.call(&StudioRequest::SaveChanges, Duration::from_secs(6)) {
                    Ok(StudioResponsePayload::SaveChanges(Ok(()))) => {
                        let _ = evt_tx.send(StudioEvent::UnsavedChanged(false));
                        let _ = evt_tx.send(StudioEvent::Status(
                            "Saved keymap changes to keyboard NVS flash!".into(),
                        ));
                    }
                    Ok(StudioResponsePayload::SaveChanges(Err(e))) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                    Ok(StudioResponsePayload::MetaError(me)) => {
                        let _ = evt_tx.send(StudioEvent::Error(me.label().into()));
                    }
                    Err(e) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                    _ => {}
                }
            }
            StudioCommand::DiscardChanges => {
                let Some(sess) = session.as_mut() else { return };
                match sess.call(&StudioRequest::DiscardChanges, Duration::from_secs(5)) {
                    Ok(StudioResponsePayload::DiscardChanges(true)) => {
                        let _ = evt_tx.send(StudioEvent::UnsavedChanged(false));
                        let _ = evt_tx.send(StudioEvent::Status(
                            "Discarded unsaved edits; reloading flash keymap...".into(),
                        ));
                        let _ = sess.fetch_full_state(evt_tx);
                    }
                    Ok(StudioResponsePayload::MetaError(me)) => {
                        let _ = evt_tx.send(StudioEvent::Error(me.label().into()));
                    }
                    Err(e) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                    _ => {
                        let _ = evt_tx.send(StudioEvent::Error("DiscardChanges failed.".into()));
                    }
                }
            }
            StudioCommand::RenameLayer { layer_id, name } => {
                let Some(sess) = session.as_mut() else { return };
                match sess.call(
                    &StudioRequest::SetLayerProps {
                        layer_id,
                        name: name.clone(),
                    },
                    Duration::from_secs(4),
                ) {
                    Ok(StudioResponsePayload::SetLayerProps(Ok(()))) => {
                        let _ = evt_tx.send(StudioEvent::Status(format!(
                            "Renamed layer id {layer_id} to '{name}'."
                        )));
                        let _ = sess.fetch_full_state(evt_tx);
                    }
                    Ok(StudioResponsePayload::SetLayerProps(Err(e))) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                    Ok(StudioResponsePayload::MetaError(me)) => {
                        let _ = evt_tx.send(StudioEvent::Error(me.label().into()));
                    }
                    Err(e) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                    _ => {}
                }
            }
            StudioCommand::AddLayer => {
                let Some(sess) = session.as_mut() else { return };
                match sess.call(&StudioRequest::AddLayer, Duration::from_secs(4)) {
                    Ok(StudioResponsePayload::AddLayer(Ok((idx, _)))) => {
                        let _ = evt_tx.send(StudioEvent::Status(format!(
                            "Added new layer at index {idx}."
                        )));
                        let _ = sess.fetch_full_state(evt_tx);
                    }
                    Ok(StudioResponsePayload::AddLayer(Err(e))) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                    Ok(StudioResponsePayload::MetaError(me)) => {
                        let _ = evt_tx.send(StudioEvent::Error(me.label().into()));
                    }
                    Err(e) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                    _ => {}
                }
            }
            StudioCommand::RemoveLayer(idx) => {
                let Some(sess) = session.as_mut() else { return };
                match sess.call(&StudioRequest::RemoveLayer(idx), Duration::from_secs(4)) {
                    Ok(StudioResponsePayload::RemoveLayer(Ok(()))) => {
                        let _ = evt_tx.send(StudioEvent::Status(format!("Removed layer #{idx}.")));
                        let _ = sess.fetch_full_state(evt_tx);
                    }
                    Ok(StudioResponsePayload::RemoveLayer(Err(e))) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                    Ok(StudioResponsePayload::MetaError(me)) => {
                        let _ = evt_tx.send(StudioEvent::Error(me.label().into()));
                    }
                    Err(e) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                    _ => {}
                }
            }
            StudioCommand::MoveLayer {
                start_index,
                dest_index,
            } => {
                let Some(sess) = session.as_mut() else { return };
                match sess.call(
                    &StudioRequest::MoveLayer {
                        start_index,
                        dest_index,
                    },
                    Duration::from_secs(4),
                ) {
                    Ok(StudioResponsePayload::MoveLayer(Ok(km))) => {
                        let _ = evt_tx.send(StudioEvent::KeymapLoaded {
                            keymap: km,
                            unsaved: true,
                        });
                        let _ = evt_tx.send(StudioEvent::Status(format!(
                            "Moved layer {start_index} -> {dest_index}."
                        )));
                    }
                    Ok(StudioResponsePayload::MoveLayer(Err(e))) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                    Ok(StudioResponsePayload::MetaError(me)) => {
                        let _ = evt_tx.send(StudioEvent::Error(me.label().into()));
                    }
                    Err(e) => {
                        let _ = evt_tx.send(StudioEvent::Error(e));
                    }
                    _ => {}
                }
            }
            StudioCommand::LockKeyboard => {
                let Some(sess) = session.as_mut() else { return };
                let _ = sess.call(&StudioRequest::Lock, Duration::from_secs(3));
                sess.lock_state = LockState::Locked;
                let _ = evt_tx.send(StudioEvent::LockState(LockState::Locked));
                let _ = evt_tx.send(StudioEvent::Status("Keyboard locked.".into()));
            }
        }
    }
}
