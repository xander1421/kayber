//! Pure-Rust, zero-dependency ZMK Studio RPC wire protocol implementation.
//!
//! Matches `zmkfirmware/zmk-studio-messages` (`studio.proto`, `core.proto`, `keymap.proto`,
//! `behaviors.proto`, `meta.proto`) and ZMK firmware `msg_framing.c` (`0xAB`/`0xAC`/`0xAD`)
//! byte-for-byte, plus bidirectional ZMK HID Usage (Page `0x07` + Page `0x0C` + modifier bits)
//! decoding/encoding for live read & write keymap editing.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::keymap::{BindingKind, CustomKeymap, KeymapBinding, KeymapLayer};

/// Official ZMK Studio BLE GATT Service UUID (`zmk/app/src/studio/uuid.h`).
pub const ZMK_STUDIO_SERVICE_UUID: &str = "00000000-0196-6107-c967-c5cfb1c2482a";
/// Official ZMK Studio BLE GATT RPC Characteristic UUID (`read`, `write`, `indicate`).
pub const ZMK_STUDIO_RPC_CHAR_UUID: &str = "00000001-0196-6107-c967-c5cfb1c2482a";

pub const FRAMING_SOF: u8 = 0xAB;
pub const FRAMING_ESC: u8 = 0xAC;
pub const FRAMING_EOF: u8 = 0xAD;

// ZMK modifier bitmask (shifted << 24 in keycode param)
pub const MOD_LCTL: u8 = 0x01;
pub const MOD_LSFT: u8 = 0x02;
pub const MOD_LALT: u8 = 0x04;
pub const MOD_LGUI: u8 = 0x08;
pub const MOD_RCTL: u8 = 0x10;
pub const MOD_RSFT: u8 = 0x20;
pub const MOD_RALT: u8 = 0x40;
pub const MOD_RGUI: u8 = 0x80;

pub const HID_PAGE_KEY: u16 = 0x07;
pub const HID_PAGE_CONSUMER: u16 = 0x0C;

#[inline]
pub const fn zmk_hid_usage(page: u16, id: u16, mods: u8) -> u32 {
    ((mods as u32) << 24) | (((page as u32) & 0xFF) << 16) | (id as u32)
}

#[inline]
pub const fn zmk_hid_mods(param: u32) -> u8 {
    ((param >> 24) & 0xFF) as u8
}

#[inline]
pub const fn zmk_hid_page(param: u32) -> u16 {
    ((param >> 16) & 0xFF) as u16
}

#[inline]
pub const fn zmk_hid_usage_id(param: u32) -> u16 {
    (param & 0xFFFF) as u16
}

// ============================================================================
// 1. ZMK Studio Serial / BLE GATT Framing (`0xAB` SOF, `0xAC` ESC, `0xAD` EOF)
// ============================================================================

pub fn encode_frame(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 8);
    out.push(FRAMING_SOF);
    for &b in payload {
        if matches!(b, FRAMING_SOF | FRAMING_ESC | FRAMING_EOF) {
            out.push(FRAMING_ESC);
        }
        out.push(b);
    }
    out.push(FRAMING_EOF);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameState {
    Idle,
    Data,
    Escaped,
    Err,
}

#[derive(Debug, Clone)]
pub struct FrameDecoder {
    state: FrameState,
    buf: Vec<u8>,
}

impl Default for FrameDecoder {
    fn default() -> Self {
        Self {
            state: FrameState::Idle,
            buf: Vec::with_capacity(256),
        }
    }
}

impl FrameDecoder {
    /// Feed incoming chunk bytes; returns any complete unescaped protobuf frames.
    pub fn push_bytes(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        for &b in bytes {
            match self.state {
                FrameState::Idle => {
                    if b == FRAMING_SOF {
                        self.buf.clear();
                        self.state = FrameState::Data;
                    }
                }
                FrameState::Data => match b {
                    FRAMING_SOF => {
                        self.buf.clear();
                        self.state = FrameState::Err;
                    }
                    FRAMING_ESC => self.state = FrameState::Escaped,
                    FRAMING_EOF => {
                        frames.push(std::mem::take(&mut self.buf));
                        self.state = FrameState::Idle;
                    }
                    other => self.buf.push(other),
                },
                FrameState::Escaped => {
                    self.buf.push(b);
                    self.state = FrameState::Data;
                }
                FrameState::Err => match b {
                    FRAMING_EOF => self.state = FrameState::Idle,
                    FRAMING_SOF => {
                        self.buf.clear();
                        self.state = FrameState::Data;
                    }
                    _ => {}
                },
            }
        }
        frames
    }
}

// ============================================================================
// 2. ZMK Studio RPC Domain Types
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LockState {
    Locked,
    Unlocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetaError {
    Generic,
    UnlockRequired,
    RpcNotFound,
    MsgDecodeFailed,
    MsgEncodeFailed,
}

impl MetaError {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Generic => "Generic ZMK error",
            Self::UnlockRequired => "Keyboard is locked — press STUDIO UNLOCK combo on keyboard",
            Self::RpcNotFound => "RPC method not supported by firmware",
            Self::MsgDecodeFailed => "Firmware failed to decode RPC request",
            Self::MsgEncodeFailed => "Firmware failed to encode RPC response",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: String,
    pub serial_number: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZmkBinding {
    pub behavior_id: i32,
    pub param1: u32,
    pub param2: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZmkLayer {
    pub id: u32,
    pub name: String,
    pub bindings: Vec<ZmkBinding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZmkKeymap {
    pub layers: Vec<ZmkLayer>,
    pub available_layers: u32,
    pub max_layer_name_length: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamValueType {
    Nil,
    Constant(u32),
    Range { min: i32, max: i32 },
    HidUsage { keyboard_max: u32, consumer_max: u32 },
    LayerId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamValueDesc {
    pub name: String,
    pub value_type: ParamValueType,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BehaviorParamSet {
    pub param1: Vec<ParamValueDesc>,
    pub param2: Vec<ParamValueDesc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BehaviorDetails {
    pub id: u32,
    pub display_name: String,
    pub metadata: Vec<BehaviorParamSet>,
}

impl BehaviorDetails {
    /// Classify what kind of parameter slot (`param1` or `param2`) expects.
    pub fn param1_expects_hid(&self) -> bool {
        self.metadata.iter().any(|s| {
            s.param1
                .iter()
                .any(|p| matches!(p.value_type, ParamValueType::HidUsage { .. }))
        })
    }

    pub fn param2_expects_hid(&self) -> bool {
        self.metadata.iter().any(|s| {
            s.param2
                .iter()
                .any(|p| matches!(p.value_type, ParamValueType::HidUsage { .. }))
        })
    }

    pub fn param1_expects_layer(&self) -> bool {
        self.metadata.iter().any(|s| {
            s.param1
                .iter()
                .any(|p| matches!(p.value_type, ParamValueType::LayerId))
        })
    }

    pub fn param1_constants(&self) -> Vec<(String, u32)> {
        let mut out = Vec::new();
        for set in &self.metadata {
            for p in &set.param1 {
                if let ParamValueType::Constant(v) = p.value_type {
                    if !out.iter().any(|(_, ev)| *ev == v) {
                        out.push((p.name.clone(), v));
                    }
                }
            }
        }
        out
    }

    pub fn param2_range_for_p1(&self, p1: u32) -> Option<(i32, i32)> {
        for set in &self.metadata {
            let p1_matches = set.param1.is_empty()
                || set.param1.iter().any(|p| match p.value_type {
                    ParamValueType::Constant(c) => c == p1,
                    ParamValueType::Range { min, max } => (p1 as i32) >= min && (p1 as i32) <= max,
                    ParamValueType::Nil => true,
                    _ => false,
                });
            if p1_matches {
                for p in &set.param2 {
                    if let ParamValueType::Range { min, max } = p.value_type {
                        return Some((min, max));
                    }
                }
            }
        }
        None
    }

    pub fn takes_no_params(&self) -> bool {
        self.metadata.is_empty()
            || self.metadata.iter().all(|s| {
                (s.param1.is_empty()
                    || s.param1
                        .iter()
                        .all(|p| matches!(p.value_type, ParamValueType::Nil)))
                    && (s.param2.is_empty()
                        || s.param2
                            .iter()
                            .all(|p| matches!(p.value_type, ParamValueType::Nil)))
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetBindingStatus {
    Ok,
    InvalidLocation,
    InvalidBehavior,
    InvalidParameters,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StudioRequest {
    GetDeviceInfo,
    GetLockState,
    Lock,
    ListAllBehaviors,
    GetBehaviorDetails(u32),
    GetKeymap,
    CheckUnsavedChanges,
    SetLayerBinding {
        layer_id: u32,
        key_position: i32,
        binding: ZmkBinding,
    },
    SaveChanges,
    DiscardChanges,
    SetLayerProps {
        layer_id: u32,
        name: String,
    },
    AddLayer,
    RemoveLayer(u32),
    MoveLayer {
        start_index: u32,
        dest_index: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StudioResponsePayload {
    MetaError(MetaError),
    DeviceInfo(DeviceInfo),
    LockState(LockState),
    BehaviorList(Vec<u32>),
    BehaviorDetails(BehaviorDetails),
    Keymap(ZmkKeymap),
    SetLayerBinding(SetBindingStatus),
    UnsavedChanges(bool),
    SaveChanges(Result<(), String>),
    DiscardChanges(bool),
    SetLayerProps(Result<(), String>),
    AddLayer(Result<(u32, ZmkLayer), String>),
    RemoveLayer(Result<(), String>),
    MoveLayer(Result<ZmkKeymap, String>),
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StudioNotification {
    LockStateChanged(LockState),
    UnsavedChangesChanged(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StudioMessage {
    Response {
        request_id: u32,
        payload: StudioResponsePayload,
    },
    Notification(StudioNotification),
}

// ============================================================================
// 3. Minimal Protobuf v3 Wire Codec (matching zmk-studio-messages proto3)
// ============================================================================

fn pb_write_varint(buf: &mut Vec<u8>, mut v: u64) {
    loop {
        let mut byte = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
            buf.push(byte);
        } else {
            buf.push(byte);
            break;
        }
    }
}

#[inline]
fn pb_zigzag_encode(v: i32) -> u64 {
    (((v << 1) ^ (v >> 31)) as u32) as u64
}

#[inline]
fn pb_zigzag_decode(u: u64) -> i32 {
    let n = u as u32;
    ((n >> 1) as i32) ^ -((n & 1) as i32)
}

fn pb_write_tag(buf: &mut Vec<u8>, field: u32, wire_type: u8) {
    pb_write_varint(buf, ((field as u64) << 3) | (wire_type as u64));
}

fn pb_write_varint_field(buf: &mut Vec<u8>, field: u32, val: u64) {
    pb_write_tag(buf, field, 0);
    pb_write_varint(buf, val);
}

fn pb_write_bytes_field(buf: &mut Vec<u8>, field: u32, data: &[u8]) {
    pb_write_tag(buf, field, 2);
    pb_write_varint(buf, data.len() as u64);
    buf.extend_from_slice(data);
}

/// Encode a `zmk.studio.Request` message to raw protobuf bytes (unframed).
pub fn encode_request(request_id: u32, req: &StudioRequest) -> Vec<u8> {
    let mut sub = Vec::with_capacity(32);
    let sub_field: u32 = match req {
        StudioRequest::GetDeviceInfo => {
            pb_write_varint_field(&mut sub, 1, 1);
            3
        }
        StudioRequest::GetLockState => {
            pb_write_varint_field(&mut sub, 2, 1);
            3
        }
        StudioRequest::Lock => {
            pb_write_varint_field(&mut sub, 3, 1);
            3
        }
        StudioRequest::ListAllBehaviors => {
            pb_write_varint_field(&mut sub, 1, 1);
            4
        }
        StudioRequest::GetBehaviorDetails(id) => {
            let mut inner = Vec::with_capacity(8);
            pb_write_varint_field(&mut inner, 1, *id as u64);
            pb_write_bytes_field(&mut sub, 2, &inner);
            4
        }
        StudioRequest::GetKeymap => {
            pb_write_varint_field(&mut sub, 1, 1);
            5
        }
        StudioRequest::SetLayerBinding {
            layer_id,
            key_position,
            binding,
        } => {
            let mut bmsg = Vec::with_capacity(16);
            if binding.behavior_id != 0 {
                pb_write_varint_field(&mut bmsg, 1, pb_zigzag_encode(binding.behavior_id));
            }
            if binding.param1 != 0 {
                pb_write_varint_field(&mut bmsg, 2, binding.param1 as u64);
            }
            if binding.param2 != 0 {
                pb_write_varint_field(&mut bmsg, 3, binding.param2 as u64);
            }
            let mut inner = Vec::with_capacity(32);
            if *layer_id != 0 {
                pb_write_varint_field(&mut inner, 1, *layer_id as u64);
            }
            if *key_position != 0 {
                pb_write_varint_field(&mut inner, 2, (*key_position as i64) as u64);
            }
            pb_write_bytes_field(&mut inner, 3, &bmsg);
            pb_write_bytes_field(&mut sub, 2, &inner);
            5
        }
        StudioRequest::CheckUnsavedChanges => {
            pb_write_varint_field(&mut sub, 3, 1);
            5
        }
        StudioRequest::SaveChanges => {
            pb_write_varint_field(&mut sub, 4, 1);
            5
        }
        StudioRequest::DiscardChanges => {
            pb_write_varint_field(&mut sub, 5, 1);
            5
        }
        StudioRequest::MoveLayer {
            start_index,
            dest_index,
        } => {
            let mut inner = Vec::with_capacity(12);
            if *start_index != 0 {
                pb_write_varint_field(&mut inner, 1, *start_index as u64);
            }
            if *dest_index != 0 {
                pb_write_varint_field(&mut inner, 2, *dest_index as u64);
            }
            pb_write_bytes_field(&mut sub, 8, &inner);
            5
        }
        StudioRequest::AddLayer => {
            pb_write_bytes_field(&mut sub, 9, &[]);
            5
        }
        StudioRequest::RemoveLayer(idx) => {
            let mut inner = Vec::with_capacity(8);
            if *idx != 0 {
                pb_write_varint_field(&mut inner, 1, *idx as u64);
            }
            pb_write_bytes_field(&mut sub, 10, &inner);
            5
        }
        StudioRequest::SetLayerProps { layer_id, name } => {
            let mut inner = Vec::with_capacity(name.len() + 10);
            if *layer_id != 0 {
                pb_write_varint_field(&mut inner, 1, *layer_id as u64);
            }
            if !name.is_empty() {
                pb_write_bytes_field(&mut inner, 2, name.as_bytes());
            }
            pb_write_bytes_field(&mut sub, 12, &inner);
            5
        }
    };

    let mut out = Vec::with_capacity(sub.len() + 12);
    if request_id != 0 {
        pb_write_varint_field(&mut out, 1, request_id as u64);
    }
    pb_write_bytes_field(&mut out, sub_field, &sub);
    out
}

struct PbReader<'a> {
    data: &'a [u8],
    pos: usize,
}

enum PbField<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
    Skip,
}

impl<'a> PbReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn read_varint(&mut self) -> Result<u64, String> {
        let mut out = 0u64;
        let mut shift = 0u32;
        while self.pos < self.data.len() {
            let b = self.data[self.pos];
            self.pos += 1;
            out |= ((b & 0x7F) as u64) << shift;
            if (b & 0x80) == 0 {
                return Ok(out);
            }
            shift += 7;
            if shift >= 64 {
                return Err("protobuf varint overflow".into());
            }
        }
        Err("unexpected EOF reading varint".into())
    }

    fn next_field(&mut self) -> Result<Option<(u32, PbField<'a>)>, String> {
        if self.is_eof() {
            return Ok(None);
        }
        let tag = self.read_varint()?;
        let field_num = (tag >> 3) as u32;
        let wire_type = (tag & 0x07) as u8;
        let val = match wire_type {
            0 => PbField::Varint(self.read_varint()?),
            1 => {
                if self.pos + 8 > self.data.len() {
                    return Err("EOF skipping 64-bit field".into());
                }
                self.pos += 8;
                PbField::Skip
            }
            2 => {
                let len = self.read_varint()? as usize;
                if self.pos + len > self.data.len() {
                    return Err("EOF reading length-delimited field".into());
                }
                let slice = &self.data[self.pos..self.pos + len];
                self.pos += len;
                PbField::Bytes(slice)
            }
            5 => {
                if self.pos + 4 > self.data.len() {
                    return Err("EOF skipping 32-bit field".into());
                }
                self.pos += 4;
                PbField::Skip
            }
            other => return Err(format!("unsupported protobuf wire type {other}")),
        };
        Ok(Some((field_num, val)))
    }
}

/// Decode a raw (unframed) `zmk.studio.Response` protobuf payload.
pub fn decode_response(bytes: &[u8]) -> Result<StudioMessage, String> {
    let mut r = PbReader::new(bytes);
    while let Some((f, v)) = r.next_field()? {
        match (f, v) {
            (1, PbField::Bytes(sub)) => return decode_request_response(sub),
            (2, PbField::Bytes(sub)) => return decode_notification(sub),
            _ => {}
        }
    }
    Err("empty zmk.studio.Response".into())
}

fn decode_request_response(bytes: &[u8]) -> Result<StudioMessage, String> {
    let mut r = PbReader::new(bytes);
    let mut request_id = 0u32;
    let mut payload = StudioResponsePayload::Empty;
    while let Some((f, v)) = r.next_field()? {
        match (f, v) {
            (1, PbField::Varint(n)) => request_id = n as u32,
            (2, PbField::Bytes(sub)) => payload = decode_meta_response(sub)?,
            (3, PbField::Bytes(sub)) => payload = decode_core_response(sub)?,
            (4, PbField::Bytes(sub)) => payload = decode_behaviors_response(sub)?,
            (5, PbField::Bytes(sub)) => payload = decode_keymap_response(sub)?,
            _ => {}
        }
    }
    Ok(StudioMessage::Response {
        request_id,
        payload,
    })
}

fn decode_notification(bytes: &[u8]) -> Result<StudioMessage, String> {
    let mut r = PbReader::new(bytes);
    while let Some((f, v)) = r.next_field()? {
        match (f, v) {
            (2, PbField::Bytes(sub)) => {
                let mut cr = PbReader::new(sub);
                while let Some((cf, cv)) = cr.next_field()? {
                    if cf == 1 {
                        if let PbField::Varint(st) = cv {
                            let ls = if st == 1 {
                                LockState::Unlocked
                            } else {
                                LockState::Locked
                            };
                            return Ok(StudioMessage::Notification(
                                StudioNotification::LockStateChanged(ls),
                            ));
                        }
                    }
                }
            }
            (5, PbField::Bytes(sub)) => {
                let mut kr = PbReader::new(sub);
                while let Some((kf, kv)) = kr.next_field()? {
                    if kf == 1 {
                        if let PbField::Varint(b) = kv {
                            return Ok(StudioMessage::Notification(
                                StudioNotification::UnsavedChangesChanged(b != 0),
                            ));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Err("unrecognized notification".into())
}

fn decode_meta_response(bytes: &[u8]) -> Result<StudioResponsePayload, String> {
    let mut r = PbReader::new(bytes);
    while let Some((f, v)) = r.next_field()? {
        match (f, v) {
            (1, PbField::Varint(_)) => return Ok(StudioResponsePayload::Empty),
            (2, PbField::Varint(code)) => {
                let err = match code {
                    1 => MetaError::UnlockRequired,
                    2 => MetaError::RpcNotFound,
                    3 => MetaError::MsgDecodeFailed,
                    4 => MetaError::MsgEncodeFailed,
                    _ => MetaError::Generic,
                };
                return Ok(StudioResponsePayload::MetaError(err));
            }
            _ => {}
        }
    }
    Ok(StudioResponsePayload::Empty)
}

fn decode_core_response(bytes: &[u8]) -> Result<StudioResponsePayload, String> {
    let mut r = PbReader::new(bytes);
    while let Some((f, v)) = r.next_field()? {
        match (f, v) {
            (1, PbField::Bytes(sub)) => {
                let mut ir = PbReader::new(sub);
                let mut name = String::new();
                let mut serial_number = Vec::new();
                while let Some((inf, inv)) = ir.next_field()? {
                    match (inf, inv) {
                        (1, PbField::Bytes(b)) => name = String::from_utf8_lossy(b).into_owned(),
                        (2, PbField::Bytes(b)) => serial_number = b.to_vec(),
                        _ => {}
                    }
                }
                return Ok(StudioResponsePayload::DeviceInfo(DeviceInfo {
                    name,
                    serial_number,
                }));
            }
            (2, PbField::Varint(st)) => {
                return Ok(StudioResponsePayload::LockState(if st == 1 {
                    LockState::Unlocked
                } else {
                    LockState::Locked
                }));
            }
            _ => {}
        }
    }
    Ok(StudioResponsePayload::Empty)
}

fn decode_behaviors_response(bytes: &[u8]) -> Result<StudioResponsePayload, String> {
    let mut r = PbReader::new(bytes);
    while let Some((f, v)) = r.next_field()? {
        match (f, v) {
            (1, PbField::Bytes(sub)) => {
                let mut lr = PbReader::new(sub);
                let mut ids = Vec::new();
                while let Some((lf, lv)) = lr.next_field()? {
                    match (lf, lv) {
                        (1, PbField::Varint(id)) => ids.push(id as u32),
                        (1, PbField::Bytes(packed)) => {
                            let mut pr = PbReader::new(packed);
                            while !pr.is_eof() {
                                ids.push(pr.read_varint()? as u32);
                            }
                        }
                        _ => {}
                    }
                }
                return Ok(StudioResponsePayload::BehaviorList(ids));
            }
            (2, PbField::Bytes(sub)) => {
                let mut dr = PbReader::new(sub);
                let mut id = 0u32;
                let mut display_name = String::new();
                let mut metadata = Vec::new();
                while let Some((df, dv)) = dr.next_field()? {
                    match (df, dv) {
                        (1, PbField::Varint(n)) => id = n as u32,
                        (2, PbField::Bytes(b)) => {
                            display_name = String::from_utf8_lossy(b).into_owned()
                        }
                        (3, PbField::Bytes(set_b)) => {
                            metadata.push(decode_param_set(set_b)?);
                        }
                        _ => {}
                    }
                }
                return Ok(StudioResponsePayload::BehaviorDetails(BehaviorDetails {
                    id,
                    display_name,
                    metadata,
                }));
            }
            _ => {}
        }
    }
    Ok(StudioResponsePayload::Empty)
}

fn decode_param_set(bytes: &[u8]) -> Result<BehaviorParamSet, String> {
    let mut r = PbReader::new(bytes);
    let mut set = BehaviorParamSet::default();
    while let Some((f, v)) = r.next_field()? {
        match (f, v) {
            (1, PbField::Bytes(b)) => set.param1.push(decode_param_desc(b)?),
            (2, PbField::Bytes(b)) => set.param2.push(decode_param_desc(b)?),
            _ => {}
        }
    }
    Ok(set)
}

fn decode_param_desc(bytes: &[u8]) -> Result<ParamValueDesc, String> {
    let mut r = PbReader::new(bytes);
    let mut name = String::new();
    let mut value_type = ParamValueType::Nil;
    while let Some((f, v)) = r.next_field()? {
        match (f, v) {
            (1, PbField::Bytes(b)) => name = String::from_utf8_lossy(b).into_owned(),
            (2, PbField::Bytes(_)) => value_type = ParamValueType::Nil,
            (3, PbField::Varint(c)) => value_type = ParamValueType::Constant(c as u32),
            (4, PbField::Bytes(rb)) => {
                let mut rr = PbReader::new(rb);
                let mut min = 0i32;
                let mut max = 0i32;
                while let Some((rf, rv)) = rr.next_field()? {
                    match (rf, rv) {
                        (1, PbField::Varint(n)) => min = n as i32,
                        (2, PbField::Varint(n)) => max = n as i32,
                        _ => {}
                    }
                }
                value_type = ParamValueType::Range { min, max };
            }
            (5, PbField::Bytes(hb)) => {
                let mut hr = PbReader::new(hb);
                let mut keyboard_max = 0u32;
                let mut consumer_max = 0u32;
                while let Some((hf, hv)) = hr.next_field()? {
                    match (hf, hv) {
                        (1, PbField::Varint(n)) => keyboard_max = n as u32,
                        (2, PbField::Varint(n)) => consumer_max = n as u32,
                        _ => {}
                    }
                }
                value_type = ParamValueType::HidUsage {
                    keyboard_max,
                    consumer_max,
                };
            }
            (6, PbField::Bytes(_)) => value_type = ParamValueType::LayerId,
            _ => {}
        }
    }
    Ok(ParamValueDesc { name, value_type })
}

fn decode_keymap_response(bytes: &[u8]) -> Result<StudioResponsePayload, String> {
    let mut r = PbReader::new(bytes);
    while let Some((f, v)) = r.next_field()? {
        match (f, v) {
            (1, PbField::Bytes(sub)) => return Ok(StudioResponsePayload::Keymap(decode_keymap(sub)?)),
            (2, PbField::Varint(code)) => {
                let st = match code {
                    0 => SetBindingStatus::Ok,
                    1 => SetBindingStatus::InvalidLocation,
                    2 => SetBindingStatus::InvalidBehavior,
                    _ => SetBindingStatus::InvalidParameters,
                };
                return Ok(StudioResponsePayload::SetLayerBinding(st));
            }
            (3, PbField::Varint(b)) => return Ok(StudioResponsePayload::UnsavedChanges(b != 0)),
            (4, PbField::Bytes(sub)) => {
                let mut sr = PbReader::new(sub);
                let mut res = Ok(());
                while let Some((sf, sv)) = sr.next_field()? {
                    match (sf, sv) {
                        (1, PbField::Varint(_)) => res = Ok(()),
                        (2, PbField::Varint(ec)) => {
                            res = Err(match ec {
                                2 => "Save not supported by firmware".into(),
                                3 => "No NVS flash space left".into(),
                                _ => format!("Save failed (code {ec})"),
                            });
                        }
                        _ => {}
                    }
                }
                return Ok(StudioResponsePayload::SaveChanges(res));
            }
            (5, PbField::Varint(b)) => return Ok(StudioResponsePayload::DiscardChanges(b != 0)),
            (8, PbField::Bytes(sub)) => {
                let mut mr = PbReader::new(sub);
                let mut res = Err("MoveLayer empty response".into());
                while let Some((mf, mv)) = mr.next_field()? {
                    match (mf, mv) {
                        (1, PbField::Bytes(kb)) => res = Ok(decode_keymap(kb)?),
                        (2, PbField::Varint(ec)) => res = Err(format!("Move layer failed (code {ec})")),
                        _ => {}
                    }
                }
                return Ok(StudioResponsePayload::MoveLayer(res));
            }
            (9, PbField::Bytes(sub)) => {
                let mut ar = PbReader::new(sub);
                let mut res = Err("AddLayer empty response".into());
                while let Some((af, av)) = ar.next_field()? {
                    match (af, av) {
                        (1, PbField::Bytes(db)) => {
                            let mut dr = PbReader::new(db);
                            let mut idx = 0u32;
                            let mut layer = ZmkLayer {
                                id: 0,
                                name: String::new(),
                                bindings: Vec::new(),
                            };
                            while let Some((df, dv)) = dr.next_field()? {
                                match (df, dv) {
                                    (1, PbField::Varint(n)) => idx = n as u32,
                                    (2, PbField::Bytes(lb)) => layer = decode_layer(lb)?,
                                    _ => {}
                                }
                            }
                            res = Ok((idx, layer));
                        }
                        (2, PbField::Varint(ec)) => {
                            res = Err(if ec == 2 {
                                "No free layer slots left in firmware".into()
                            } else {
                                format!("Add layer failed (code {ec})")
                            });
                        }
                        _ => {}
                    }
                }
                return Ok(StudioResponsePayload::AddLayer(res));
            }
            (10, PbField::Bytes(sub)) => {
                let mut rr = PbReader::new(sub);
                let mut res = Ok(());
                while let Some((rf, rv)) = rr.next_field()? {
                    if rf == 2 {
                        if let PbField::Varint(ec) = rv {
                            res = Err(format!("Remove layer failed (code {ec})"));
                        }
                    }
                }
                return Ok(StudioResponsePayload::RemoveLayer(res));
            }
            (12, PbField::Varint(ec)) => {
                let res = if ec == 0 {
                    Ok(())
                } else {
                    Err(format!("Rename layer failed (code {ec})"))
                };
                return Ok(StudioResponsePayload::SetLayerProps(res));
            }
            _ => {}
        }
    }
    Ok(StudioResponsePayload::Empty)
}

fn decode_keymap(bytes: &[u8]) -> Result<ZmkKeymap, String> {
    let mut r = PbReader::new(bytes);
    let mut layers = Vec::new();
    let mut available_layers = 0u32;
    let mut max_layer_name_length = 0u32;
    while let Some((f, v)) = r.next_field()? {
        match (f, v) {
            (1, PbField::Bytes(lb)) => layers.push(decode_layer(lb)?),
            (2, PbField::Varint(n)) => available_layers = n as u32,
            (3, PbField::Varint(n)) => max_layer_name_length = n as u32,
            _ => {}
        }
    }
    Ok(ZmkKeymap {
        layers,
        available_layers,
        max_layer_name_length,
    })
}

fn decode_layer(bytes: &[u8]) -> Result<ZmkLayer, String> {
    let mut r = PbReader::new(bytes);
    let mut id = 0u32;
    let mut name = String::new();
    let mut bindings = Vec::new();
    while let Some((f, v)) = r.next_field()? {
        match (f, v) {
            (1, PbField::Varint(n)) => id = n as u32,
            (2, PbField::Bytes(b)) => name = String::from_utf8_lossy(b).into_owned(),
            (3, PbField::Bytes(bb)) => bindings.push(decode_binding(bb)?),
            _ => {}
        }
    }
    Ok(ZmkLayer { id, name, bindings })
}

fn decode_binding(bytes: &[u8]) -> Result<ZmkBinding, String> {
    let mut r = PbReader::new(bytes);
    let mut behavior_id = 0i32;
    let mut param1 = 0u32;
    let mut param2 = 0u32;
    while let Some((f, v)) = r.next_field()? {
        match (f, v) {
            (1, PbField::Varint(n)) => behavior_id = pb_zigzag_decode(n),
            (2, PbField::Varint(n)) => param1 = n as u32,
            (3, PbField::Varint(n)) => param2 = n as u32,
            _ => {}
        }
    }
    Ok(ZmkBinding {
        behavior_id,
        param1,
        param2,
    })
}

// ============================================================================
// 4. ZMK HID Usage Tables (Page 0x07 Keyboard + Page 0x0C Consumer + Mods)
// ============================================================================

#[derive(Debug, Clone, Copy)]
pub struct HidKeyEntry {
    pub label: &'static str,
    pub category: &'static str,
    pub param: u32,
}

const fn k(id: u16) -> u32 {
    zmk_hid_usage(HID_PAGE_KEY, id, 0)
}
const fn ks(id: u16) -> u32 {
    zmk_hid_usage(HID_PAGE_KEY, id, MOD_LSFT)
}
const fn kc(id: u16) -> u32 {
    zmk_hid_usage(HID_PAGE_CONSUMER, id, 0)
}

/// Complete searchable HID keycode catalog for the live ZMK Studio keybinding editor.
pub fn hid_key_catalog() -> &'static [HidKeyEntry] {
    const CATALOG: &[HidKeyEntry] = &[
        // Letters
        HidKeyEntry { label: "A", category: "Alpha", param: k(0x04) },
        HidKeyEntry { label: "B", category: "Alpha", param: k(0x05) },
        HidKeyEntry { label: "C", category: "Alpha", param: k(0x06) },
        HidKeyEntry { label: "D", category: "Alpha", param: k(0x07) },
        HidKeyEntry { label: "E", category: "Alpha", param: k(0x08) },
        HidKeyEntry { label: "F", category: "Alpha", param: k(0x09) },
        HidKeyEntry { label: "G", category: "Alpha", param: k(0x0A) },
        HidKeyEntry { label: "H", category: "Alpha", param: k(0x0B) },
        HidKeyEntry { label: "I", category: "Alpha", param: k(0x0C) },
        HidKeyEntry { label: "J", category: "Alpha", param: k(0x0D) },
        HidKeyEntry { label: "K", category: "Alpha", param: k(0x0E) },
        HidKeyEntry { label: "L", category: "Alpha", param: k(0x0F) },
        HidKeyEntry { label: "M", category: "Alpha", param: k(0x10) },
        HidKeyEntry { label: "N", category: "Alpha", param: k(0x11) },
        HidKeyEntry { label: "O", category: "Alpha", param: k(0x12) },
        HidKeyEntry { label: "P", category: "Alpha", param: k(0x13) },
        HidKeyEntry { label: "Q", category: "Alpha", param: k(0x14) },
        HidKeyEntry { label: "R", category: "Alpha", param: k(0x15) },
        HidKeyEntry { label: "S", category: "Alpha", param: k(0x16) },
        HidKeyEntry { label: "T", category: "Alpha", param: k(0x17) },
        HidKeyEntry { label: "U", category: "Alpha", param: k(0x18) },
        HidKeyEntry { label: "V", category: "Alpha", param: k(0x19) },
        HidKeyEntry { label: "W", category: "Alpha", param: k(0x1A) },
        HidKeyEntry { label: "X", category: "Alpha", param: k(0x1B) },
        HidKeyEntry { label: "Y", category: "Alpha", param: k(0x1C) },
        HidKeyEntry { label: "Z", category: "Alpha", param: k(0x1D) },
        // Numbers
        HidKeyEntry { label: "1", category: "Num", param: k(0x1E) },
        HidKeyEntry { label: "2", category: "Num", param: k(0x1F) },
        HidKeyEntry { label: "3", category: "Num", param: k(0x20) },
        HidKeyEntry { label: "4", category: "Num", param: k(0x21) },
        HidKeyEntry { label: "5", category: "Num", param: k(0x22) },
        HidKeyEntry { label: "6", category: "Num", param: k(0x23) },
        HidKeyEntry { label: "7", category: "Num", param: k(0x24) },
        HidKeyEntry { label: "8", category: "Num", param: k(0x25) },
        HidKeyEntry { label: "9", category: "Num", param: k(0x26) },
        HidKeyEntry { label: "0", category: "Num", param: k(0x27) },
        // Core whitespace / editing
        HidKeyEntry { label: "SPACE", category: "Core", param: k(0x2C) },
        HidKeyEntry { label: "RET", category: "Core", param: k(0x28) },
        HidKeyEntry { label: "ESC", category: "Core", param: k(0x29) },
        HidKeyEntry { label: "BSPC", category: "Core", param: k(0x2A) },
        HidKeyEntry { label: "TAB", category: "Core", param: k(0x2B) },
        HidKeyEntry { label: "DEL", category: "Core", param: k(0x4C) },
        HidKeyEntry { label: "CAPS", category: "Core", param: k(0x39) },
        // Punctuation & symbols (unshifted)
        HidKeyEntry { label: "-", category: "Sym", param: k(0x2D) },
        HidKeyEntry { label: "=", category: "Sym", param: k(0x2E) },
        HidKeyEntry { label: "[", category: "Sym", param: k(0x2F) },
        HidKeyEntry { label: "]", category: "Sym", param: k(0x30) },
        HidKeyEntry { label: "\\", category: "Sym", param: k(0x31) },
        HidKeyEntry { label: ";", category: "Sym", param: k(0x33) },
        HidKeyEntry { label: "'", category: "Sym", param: k(0x34) },
        HidKeyEntry { label: "`", category: "Sym", param: k(0x35) },
        HidKeyEntry { label: ",", category: "Sym", param: k(0x36) },
        HidKeyEntry { label: ".", category: "Sym", param: k(0x37) },
        HidKeyEntry { label: "/", category: "Sym", param: k(0x38) },
        // Shifted symbols (LS(...))
        HidKeyEntry { label: "!", category: "Sym", param: ks(0x1E) },
        HidKeyEntry { label: "@", category: "Sym", param: ks(0x1F) },
        HidKeyEntry { label: "#", category: "Sym", param: ks(0x20) },
        HidKeyEntry { label: "$", category: "Sym", param: ks(0x21) },
        HidKeyEntry { label: "%", category: "Sym", param: ks(0x22) },
        HidKeyEntry { label: "^", category: "Sym", param: ks(0x23) },
        HidKeyEntry { label: "&", category: "Sym", param: ks(0x24) },
        HidKeyEntry { label: "*", category: "Sym", param: ks(0x25) },
        HidKeyEntry { label: "(", category: "Sym", param: ks(0x26) },
        HidKeyEntry { label: ")", category: "Sym", param: ks(0x27) },
        HidKeyEntry { label: "_", category: "Sym", param: ks(0x2D) },
        HidKeyEntry { label: "+", category: "Sym", param: ks(0x2E) },
        HidKeyEntry { label: "{", category: "Sym", param: ks(0x2F) },
        HidKeyEntry { label: "}", category: "Sym", param: ks(0x30) },
        HidKeyEntry { label: "|", category: "Sym", param: ks(0x31) },
        HidKeyEntry { label: ":", category: "Sym", param: ks(0x33) },
        HidKeyEntry { label: "\"", category: "Sym", param: ks(0x34) },
        HidKeyEntry { label: "~", category: "Sym", param: ks(0x35) },
        HidKeyEntry { label: "<", category: "Sym", param: ks(0x36) },
        HidKeyEntry { label: ">", category: "Sym", param: ks(0x37) },
        HidKeyEntry { label: "?", category: "Sym", param: ks(0x38) },
        // Modifiers
        HidKeyEntry { label: "LCtrl", category: "Mod", param: k(0xE0) },
        HidKeyEntry { label: "LShift", category: "Mod", param: k(0xE1) },
        HidKeyEntry { label: "LAlt", category: "Mod", param: k(0xE2) },
        HidKeyEntry { label: "LGUI", category: "Mod", param: k(0xE3) },
        HidKeyEntry { label: "RCtrl", category: "Mod", param: k(0xE4) },
        HidKeyEntry { label: "RShift", category: "Mod", param: k(0xE5) },
        HidKeyEntry { label: "AltGr", category: "Mod", param: k(0xE6) },
        HidKeyEntry { label: "RGUI", category: "Mod", param: k(0xE7) },
        // Navigation
        HidKeyEntry { label: "LEFT", category: "Nav", param: k(0x50) },
        HidKeyEntry { label: "DOWN", category: "Nav", param: k(0x51) },
        HidKeyEntry { label: "UP", category: "Nav", param: k(0x52) },
        HidKeyEntry { label: "RIGHT", category: "Nav", param: k(0x4F) },
        HidKeyEntry { label: "HOME", category: "Nav", param: k(0x4A) },
        HidKeyEntry { label: "END", category: "Nav", param: k(0x4D) },
        HidKeyEntry { label: "PG UP", category: "Nav", param: k(0x4B) },
        HidKeyEntry { label: "PG DN", category: "Nav", param: k(0x4E) },
        HidKeyEntry { label: "INS", category: "Nav", param: k(0x49) },
        // Keypad
        HidKeyEntry { label: "KP 0", category: "KP", param: k(0x62) },
        HidKeyEntry { label: "KP 1", category: "KP", param: k(0x59) },
        HidKeyEntry { label: "KP 2", category: "KP", param: k(0x5A) },
        HidKeyEntry { label: "KP 3", category: "KP", param: k(0x5B) },
        HidKeyEntry { label: "KP 4", category: "KP", param: k(0x5C) },
        HidKeyEntry { label: "KP 5", category: "KP", param: k(0x5D) },
        HidKeyEntry { label: "KP 6", category: "KP", param: k(0x5E) },
        HidKeyEntry { label: "KP 7", category: "KP", param: k(0x5F) },
        HidKeyEntry { label: "KP 8", category: "KP", param: k(0x60) },
        HidKeyEntry { label: "KP 9", category: "KP", param: k(0x61) },
        HidKeyEntry { label: "KP +", category: "KP", param: k(0x57) },
        HidKeyEntry { label: "KP -", category: "KP", param: k(0x56) },
        HidKeyEntry { label: "KP *", category: "KP", param: k(0x55) },
        HidKeyEntry { label: "KP /", category: "KP", param: k(0x54) },
        HidKeyEntry { label: "KP .", category: "KP", param: k(0x63) },
        // Function keys
        HidKeyEntry { label: "F1", category: "Fn", param: k(0x3A) },
        HidKeyEntry { label: "F2", category: "Fn", param: k(0x3B) },
        HidKeyEntry { label: "F3", category: "Fn", param: k(0x3C) },
        HidKeyEntry { label: "F4", category: "Fn", param: k(0x3D) },
        HidKeyEntry { label: "F5", category: "Fn", param: k(0x3E) },
        HidKeyEntry { label: "F6", category: "Fn", param: k(0x3F) },
        HidKeyEntry { label: "F7", category: "Fn", param: k(0x40) },
        HidKeyEntry { label: "F8", category: "Fn", param: k(0x41) },
        HidKeyEntry { label: "F9", category: "Fn", param: k(0x42) },
        HidKeyEntry { label: "F10", category: "Fn", param: k(0x43) },
        HidKeyEntry { label: "F11", category: "Fn", param: k(0x44) },
        HidKeyEntry { label: "F12", category: "Fn", param: k(0x45) },
        // Media / Consumer
        HidKeyEntry { label: "MUTE", category: "Media", param: kc(0xE2) },
        HidKeyEntry { label: "VOL UP", category: "Media", param: kc(0xE9) },
        HidKeyEntry { label: "VOL DN", category: "Media", param: kc(0xEA) },
        HidKeyEntry { label: "PLAY PAUSE", category: "Media", param: kc(0xCD) },
        HidKeyEntry { label: "NEXT", category: "Media", param: kc(0xB5) },
        HidKeyEntry { label: "PREV", category: "Media", param: kc(0xB6) },
        HidKeyEntry { label: "BRI+", category: "Media", param: kc(0x6F) },
        HidKeyEntry { label: "BRI-", category: "Media", param: kc(0x70) },
    ];
    CATALOG
}

/// Decode a ZMK 32-bit HID usage parameter (page + usage ID + implicit modifier bits) to a clean label.
pub fn hid_param_to_label(param: u32) -> String {
    let mods = zmk_hid_mods(param);
    let page = zmk_hid_page(param);
    let id = zmk_hid_usage_id(param);

    // Direct shifted ASCII symbols (`LS(1)` -> `!`, `LS([)` -> `{`, `LS(9)` -> `(`, etc.)
    if page == HID_PAGE_KEY && (mods == MOD_LSFT || mods == MOD_RSFT) {
        if let Some(sym) = shifted_hid_symbol(id) {
            return sym.to_string();
        }
    }

    let base = match page {
        HID_PAGE_KEY => hid_key_id_to_label(id),
        HID_PAGE_CONSUMER => hid_consumer_id_to_label(id),
        0 if id != 0 => hid_key_id_to_label(id), // some firmware hold-taps pass bare usage ID
        _ => format!("0x{param:X}"),
    };

    if mods == 0 {
        return base;
    }

    let mut prefix = String::new();
    if (mods & (MOD_LCTL | MOD_RCTL)) != 0 {
        prefix.push_str("Ctrl+");
    }
    if (mods & (MOD_LSFT | MOD_RSFT)) != 0 {
        prefix.push_str("Sft+");
    }
    if (mods & MOD_LALT) != 0 {
        prefix.push_str("Alt+");
    }
    if (mods & MOD_RALT) != 0 {
        prefix.push_str("AltGr+");
    }
    if (mods & (MOD_LGUI | MOD_RGUI)) != 0 {
        prefix.push_str("GUI+");
    }
    format!("{prefix}{base}")
}

fn shifted_hid_symbol(id: u16) -> Option<&'static str> {
    Some(match id {
        0x1E => "!",
        0x1F => "@",
        0x20 => "#",
        0x21 => "$",
        0x22 => "%",
        0x23 => "^",
        0x24 => "&",
        0x25 => "*",
        0x26 => "(",
        0x27 => ")",
        0x2D => "_",
        0x2E => "+",
        0x2F => "{",
        0x30 => "}",
        0x31 => "|",
        0x33 => ":",
        0x34 => "\"",
        0x35 => "~",
        0x36 => "<",
        0x37 => ">",
        0x38 => "?",
        _ => return None,
    })
}

fn hid_key_id_to_label(id: u16) -> String {
    match id {
        0x04..=0x1D => ((b'A' + (id - 0x04) as u8) as char).to_string(),
        0x1E..=0x26 => ((b'1' + (id - 0x1E) as u8) as char).to_string(),
        0x27 => "0".into(),
        0x28 => "RET".into(),
        0x29 => "ESC".into(),
        0x2A => "BSPC".into(),
        0x2B => "TAB".into(),
        0x2C => "SPACE".into(),
        0x2D => "-".into(),
        0x2E => "=".into(),
        0x2F => "[".into(),
        0x30 => "]".into(),
        0x31 | 0x32 => "\\".into(),
        0x33 => ";".into(),
        0x34 => "'".into(),
        0x35 => "`".into(),
        0x36 => ",".into(),
        0x37 => ".".into(),
        0x38 => "/".into(),
        0x39 => "CAPS".into(),
        0x3A..=0x45 => format!("F{}", id - 0x3A + 1),
        0x46 => "PSCR".into(),
        0x47 => "SLCK".into(),
        0x48 => "PAUSE".into(),
        0x49 => "INS".into(),
        0x4A => "HOME".into(),
        0x4B => "PG UP".into(),
        0x4C => "DEL".into(),
        0x4D => "END".into(),
        0x4E => "PG DN".into(),
        0x4F => "RIGHT".into(),
        0x50 => "LEFT".into(),
        0x51 => "DOWN".into(),
        0x52 => "UP".into(),
        0x53 => "NUM".into(),
        0x54 => "KP /".into(),
        0x55 => "KP *".into(),
        0x56 => "KP -".into(),
        0x57 => "KP +".into(),
        0x58 => "KP RET".into(),
        0x59..=0x61 => format!("KP {}", id - 0x59 + 1),
        0x62 => "KP 0".into(),
        0x63 => "KP .".into(),
        0x68..=0x73 => format!("F{}", id - 0x68 + 13),
        0xE0 | 0xE4 => "Ctrl".into(),
        0xE1 | 0xE5 => "Shift".into(),
        0xE2 => "Alt".into(),
        0xE3 | 0xE7 => "GUI".into(),
        0xE6 => "AltGr".into(),
        other => format!("K{other:02X}"),
    }
}

fn hid_consumer_id_to_label(id: u16) -> String {
    match id {
        0x6F => "BRI+".into(),
        0x70 => "BRI-".into(),
        0xB5 => "NEXT".into(),
        0xB6 => "PREV".into(),
        0xB7 => "STOP".into(),
        0xCD => "PLAY PAUSE".into(),
        0xE2 => "MUTE".into(),
        0xE9 => "VOL UP".into(),
        0xEA => "VOL DN".into(),
        other => format!("C{other:02X}"),
    }
}

// ============================================================================
// 5. Live ZMK Keymap -> CustomKeymap (for 3D Deck + Chord Guide + YAML Export)
// ============================================================================

/// Convert a live ZMK Studio `ZmkKeymap` + `BehaviorDetails` table into a `CustomKeymap`
/// consumable by `keybr-rs`'s 3D deck, chord guide, Layers drill mode, and YAML exporter.
pub fn zmk_to_custom_keymap(
    device_name: &str,
    zmk: &ZmkKeymap,
    behaviors: &HashMap<u32, BehaviorDetails>,
) -> CustomKeymap {
    let layer_names: HashMap<u32, String> = zmk
        .layers
        .iter()
        .enumerate()
        .map(|(idx, l)| {
            let clean = if l.name.trim().is_empty() {
                format!("L{idx}")
            } else {
                l.name.trim().to_string()
            };
            (l.id, clean)
        })
        .collect();
    let layer_names_by_idx: Vec<String> = zmk
        .layers
        .iter()
        .enumerate()
        .map(|(idx, l)| {
            if l.name.trim().is_empty() {
                format!("L{idx}")
            } else {
                l.name.trim().to_string()
            }
        })
        .collect();

    let lookup_layer_name = |v: u32| -> String {
        layer_names
            .get(&v)
            .or_else(|| layer_names_by_idx.get(v as usize))
            .cloned()
            .unwrap_or_else(|| format!("L{v}"))
    };

    let mut layers = Vec::with_capacity(zmk.layers.len());
    for (l_idx, zlayer) in zmk.layers.iter().enumerate() {
        let name = if zlayer.name.trim().is_empty() {
            format!("L{l_idx}")
        } else {
            zlayer.name.trim().to_string()
        };
        let short_name = name
            .split(|c: char| c.is_whitespace() || c == '(')
            .next()
            .unwrap_or(&name)
            .to_string();

        let keys: Vec<KeymapBinding> = zlayer
            .bindings
            .iter()
            .map(|b| decode_zmk_binding_to_keymap(b, behaviors, &lookup_layer_name))
            .collect();

        layers.push(KeymapLayer {
            name,
            short_name,
            keys,
        });
    }

    // Mark `{type: held}` triggers on non-base layers when the base layer activates that layer via hold-tap
    let base_keys = layers.first().map(|l| l.keys.clone()).unwrap_or_default();
    for layer in layers.iter_mut().skip(1) {
        let want = layer.short_name.to_ascii_uppercase();
        for (pos, base_b) in base_keys.iter().enumerate() {
            if base_b.kind == BindingKind::Normal
                && base_b
                    .hold
                    .as_deref()
                    .is_some_and(|h| h.eq_ignore_ascii_case(&want))
            {
                if let Some(slot) = layer.keys.get_mut(pos) {
                    if slot.kind == BindingKind::Trans {
                        *slot = KeymapBinding::held();
                    }
                }
            }
        }
    }

    let hint = device_name
        .to_ascii_lowercase()
        .contains("totem")
        .then(|| "totem".to_string());

    CustomKeymap {
        name: if device_name.trim().is_empty() {
            "ZMK LIVE".to_string()
        } else {
            device_name.trim().to_ascii_uppercase()
        },
        keyboard_hint: hint,
        layers,
    }
}

fn decode_zmk_binding_to_keymap<F: Fn(u32) -> String>(
    b: &ZmkBinding,
    behaviors: &HashMap<u32, BehaviorDetails>,
    layer_name: &F,
) -> KeymapBinding {
    let beh_opt = behaviors.get(&(b.behavior_id as u32));
    let raw_name = beh_opt
        .map(|d| d.display_name.as_str())
        .unwrap_or("Unknown");
    let low = raw_name.to_ascii_lowercase();

    if low.contains("transparent") || low == "trans" {
        return KeymapBinding::trans();
    }
    if low == "none" || low.contains("no-op") {
        return KeymapBinding::none();
    }
    if low.contains("studio unlock") {
        return KeymapBinding::normal("STUDIO UNLOCK", None);
    }
    if low.contains("bootloader") {
        return KeymapBinding::normal("BOOT LOADER", None);
    }
    if low.contains("reset") {
        return KeymapBinding::normal("RESET", None);
    }
    if low.contains("bluetooth") {
        let lbl = beh_opt
            .and_then(|d| {
                d.param1_constants()
                    .into_iter()
                    .find(|(_, v)| *v == b.param1)
                    .map(|(n, _)| n)
            })
            .unwrap_or_else(|| match b.param1 {
                0 => "BT CLR".into(),
                1 => "BT NXT".into(),
                2 => "BT PRV".into(),
                3 => format!("BT {}", b.param2),
                _ => "BT".into(),
            });
        return KeymapBinding::normal(compact_bt_name(&lbl, b.param2), None);
    }
    if low.contains("output") {
        let lbl = match b.param1 {
            0 => "OUT USB",
            1 => "OUT BLE",
            _ => "OUT TOG",
        };
        return KeymapBinding::normal(lbl, None);
    }

    // Layer-tap (`&lt layer key`): param1 = layer, param2 = HID usage
    if let Some(d) = beh_opt {
        if d.param1_expects_layer() && d.param2_expects_hid() {
            let l_lbl = layer_name(b.param1);
            let k_lbl = hid_param_to_label(b.param2);
            return KeymapBinding::normal(k_lbl, Some(l_lbl));
        }
        // Momentary / toggle / to layer (`&mo`, `&to`, `&tog`, `&sl`): param1 = layer, no param2
        if d.param1_expects_layer() {
            return KeymapBinding::normal(layer_name(b.param1), None);
        }
        // Hold-tap / mod-tap (`&mt`, `&hm`, etc.): param1 = hold HID, param2 = tap HID
        if d.param1_expects_hid() && d.param2_expects_hid() {
            let hold_lbl = hid_param_to_label(b.param1);
            let tap_lbl = if b.param2 == 0 {
                "?".to_string()
            } else {
                hid_param_to_label(b.param2)
            };
            return KeymapBinding::normal(tap_lbl, Some(hold_lbl));
        }
        // Standard Key Press (`&kp`): param1 = HID usage
        if d.param1_expects_hid() {
            return KeymapBinding::normal(hid_param_to_label(b.param1), None);
        }
        // Sticky key / caps word / macro / custom behavior
        if b.param1 != 0 && d.param1_constants().is_empty() && !d.takes_no_params() {
            return KeymapBinding::normal(format!("{} {}", raw_name, b.param1), None);
        }
    }

    KeymapBinding::normal(raw_name.to_string(), None)
}

fn compact_bt_name(name: &str, p2: u32) -> String {
    let low = name.to_ascii_lowercase();
    if low.contains("clear all") {
        "BT CLRA".into()
    } else if low.contains("clear") || low == "bt clr" {
        "BT CLR".into()
    } else if low.contains("next") || low == "bt nxt" {
        "BT NXT".into()
    } else if low.contains("prev") || low == "bt prv" {
        "BT PRV".into()
    } else if low.contains("select") {
        format!("BT {p2}")
    } else {
        name.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_escapes_and_decodes_control_bytes() {
        let payload = vec![0x01, FRAMING_SOF, 0x42, FRAMING_ESC, FRAMING_EOF, 0xFF];
        let framed = encode_frame(&payload);
        assert_eq!(framed[0], FRAMING_SOF);
        assert_eq!(*framed.last().unwrap(), FRAMING_EOF);

        let mut dec = FrameDecoder::default();
        // Feed byte-by-byte like fragmented BLE GATT indications
        let mut got = Vec::new();
        for chunk in framed.chunks(2) {
            got.extend(dec.push_bytes(chunk));
        }
        assert_eq!(got, vec![payload]);
    }

    #[test]
    fn decodes_real_totem_bluez_lock_notification_frame() {
        // Exact 8-byte frame captured live from user's connected TOTEM BLE GATT char!
        let live_bytes = [171u8, 18, 4, 18, 2, 8, 0, 173];
        let mut dec = FrameDecoder::default();
        let frames = dec.push_bytes(&live_bytes);
        assert_eq!(frames.len(), 1);
        let msg = decode_response(&frames[0]).expect("decode live notification");
        assert_eq!(
            msg,
            StudioMessage::Notification(StudioNotification::LockStateChanged(LockState::Locked))
        );
    }

    #[test]
    fn encodes_requests_and_decodes_keymap_with_zigzag_behavior_id() {
        let req_bytes = encode_request(
            7,
            &StudioRequest::SetLayerBinding {
                layer_id: 1,
                key_position: 4,
                binding: ZmkBinding {
                    behavior_id: 3,
                    param1: zmk_hid_usage(HID_PAGE_KEY, 0x2F, MOD_LSFT), // `{`
                    param2: 0,
                },
            },
        );
        assert!(!req_bytes.is_empty());
        assert_eq!(hid_param_to_label(zmk_hid_usage(HID_PAGE_KEY, 0x2F, MOD_LSFT)), "{");
        assert_eq!(hid_param_to_label(zmk_hid_usage(HID_PAGE_KEY, 0x5F, 0)), "KP 7");
        assert_eq!(hid_param_to_label(zmk_hid_usage(HID_PAGE_KEY, 0x18, MOD_RALT)), "AltGr+U");
        assert_eq!(hid_param_to_label(zmk_hid_usage(HID_PAGE_CONSUMER, 0xE2, 0)), "MUTE");

        // Build a synthetic Keymap response message with ZigZag behavior_id = 5
        let mut bmsg = Vec::new();
        pb_write_varint_field(&mut bmsg, 1, pb_zigzag_encode(5));
        pb_write_varint_field(&mut bmsg, 2, zmk_hid_usage(HID_PAGE_KEY, 0x14, 0) as u64); // Q
        let mut lmsg = Vec::new();
        pb_write_varint_field(&mut lmsg, 1, 0);
        pb_write_bytes_field(&mut lmsg, 2, b"BASE");
        pb_write_bytes_field(&mut lmsg, 3, &bmsg);
        let mut km_msg = Vec::new();
        pb_write_bytes_field(&mut km_msg, 1, &lmsg);
        let mut kresp = Vec::new();
        pb_write_bytes_field(&mut kresp, 1, &km_msg);
        let mut rr = Vec::new();
        pb_write_varint_field(&mut rr, 1, 42);
        pb_write_bytes_field(&mut rr, 5, &kresp);
        let mut top = Vec::new();
        pb_write_bytes_field(&mut top, 1, &rr);

        let decoded = decode_response(&top).expect("decode keymap response");
        match decoded {
            StudioMessage::Response {
                request_id: 42,
                payload: StudioResponsePayload::Keymap(km),
            } => {
                assert_eq!(km.layers.len(), 1);
                assert_eq!(km.layers[0].name, "BASE");
                assert_eq!(km.layers[0].bindings[0].behavior_id, 5);
                assert_eq!(hid_param_to_label(km.layers[0].bindings[0].param1), "Q");
            }
            other => panic!("unexpected: {other:?}"),
        }
    }
}
