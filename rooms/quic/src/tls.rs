use anyhow::{Result, anyhow};
use aws_lc_rs::{aead, digest};
use quinn_proto::{
    ConnectionId, Side, TransportError, TransportErrorCode,
    crypto::{
        self, ExportKeyingMaterialError, HeaderKey, KeyPair, Keys, PacketKey, UnsupportedVersion,
    },
    transport_parameters::TransportParameters,
};
use rcgen::{CertificateParams, DistinguishedName, DnType, PKCS_ECDSA_P256_SHA256};
use rustls::{
    CipherSuiteCommon, SupportedCipherSuite, Tls13CipherSuite,
    crypto::{
        ActiveKeyExchange, CryptoProvider,
        cipher::{AeadKey, Iv},
        hmac,
        tls13::{Hkdf, HkdfExpander, OkmBlock},
    },
    quic::{self as rquic, KeyChange, Secrets, Suite, Version},
    server::NoServerSessionStorage,
};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, pem::PemObject};
use std::{
    any::Any,
    cell::RefCell,
    io,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

pub static LIVE_RUSTLS_CONNS: AtomicUsize = AtomicUsize::new(0);

const RETRY_INTEGRITY_KEY_V1: [u8; 16] = [
    0xbe, 0x0c, 0x69, 0x0b, 0x9f, 0x66, 0x57, 0x5a, 0x1d, 0x76, 0x6b, 0x54, 0xe3, 0x68, 0xc8, 0x4e,
];
const RETRY_INTEGRITY_NONCE_V1: [u8; 12] = [
    0x46, 0x15, 0x99, 0xd3, 0x5d, 0x63, 0x2b, 0xf2, 0x23, 0x98, 0x25, 0xbb,
];

pub struct CertIdentity {
    pub certs: Vec<CertificateDer<'static>>,
    pub key: PrivateKeyDer<'static>,
    pub sha256: [u8; 32],
}

impl CertIdentity {
    pub fn clone_identity(&self) -> Self {
        Self {
            certs: self.certs.clone(),
            key: self.key.clone_key(),
            sha256: self.sha256,
        }
    }
    pub fn self_signed(sans: &[&str]) -> Result<Self> {
        let mut dname = DistinguishedName::new();
        dname.push(DnType::CommonName, "kayber-rooms");
        let key_pair = rcgen::KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?;
        let now = time::OffsetDateTime::now_utc();
        let mut params = CertificateParams::new(sans.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())?;
        params.distinguished_name = dname;
        params.not_before = now - time::Duration::minutes(1);
        // Chromium WebTransport serverCertificateHashes enforces <= 14 days validity.
        params.not_after = now + time::Duration::days(13);
        let cert = params.self_signed(&key_pair)?;
        let der = cert.der().clone();
        let sha256 = sha256_der(der.as_ref());
        Ok(Self {
            certs: vec![der],
            key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_pair.serialize_der())),
            sha256,
        })
    }

    pub fn load_pem(cert_path: &str, key_path: &str) -> Result<Self> {
        let certs: Vec<CertificateDer<'static>> =
            CertificateDer::pem_file_iter(cert_path)?.collect::<Result<Vec<_>, _>>()?;
        let first = certs
            .first()
            .ok_or_else(|| anyhow!("No certificate found in {cert_path}"))?;
        let sha256 = sha256_der(first.as_ref());
        let key = PrivateKeyDer::from_pem_file(key_path)?;
        Ok(Self { certs, key, sha256 })
    }
}

pub fn sha256_der(der: &[u8]) -> [u8; 32] {
    let d = digest::digest(&digest::SHA256, der);
    let mut out = [0u8; 32];
    out.copy_from_slice(d.as_ref());
    out
}

#[derive(Clone, Copy)]
struct OneRttRawKeys {
    tx_key: [u8; 16],
    rx_key: [u8; 16],
    tx_iv: [u8; 12],
    rx_iv: [u8; 12],
    tx_hp: [u8; 16],
    rx_hp: [u8; 16],
    tx_secret: [u8; 32],
    rx_secret: [u8; 32],
}

/// Extracted 1-RTT QUIC AES-128-GCM keys, traffic secrets (for RFC 9001 §6 Key Update),
/// CIDs, and packet numbers ready for promoting a live connection from `quinn-proto`
/// into `SlimQuicConn`.
#[derive(Clone, Copy)]
pub struct CapturedOneRtt {
    pub local_cid: u64,
    pub peer_cid: [u8; 20],
    pub peer_cid_len: u8,
    pub tx_key: [u8; 16],
    pub rx_key: [u8; 16],
    pub tx_iv: [u8; 12],
    pub rx_iv: [u8; 12],
    pub tx_hp: [u8; 16],
    pub rx_hp: [u8; 16],
    pub tx_secret: [u8; 32],
    pub rx_secret: [u8; 32],
    pub tx_pn_next: u64,
    pub rx_max_pn: u64,
}

/// Short-lived handshake/pre-promotion tap shared between `SlimTlsSession` and
/// its 1-RTT `TapPacketKey` pair. Dropped completely when the connection is
/// promoted to `SlimQuicConn`.
pub struct QuicTap {
    keys: Mutex<Option<OneRttRawKeys>>,
    keys_ready: AtomicBool,
    key_updated: AtomicBool,
    local_cid_set: AtomicBool,
    local_cid: AtomicU64,
    peer_cid_words: [AtomicU64; 3],
    peer_cid_len: AtomicU8, // 0xFF = unset, 0..=20 = valid
    tx_pn_next: AtomicU64,
    rx_max_pn_plus_1: AtomicU64,
    tx_unacked_bits: AtomicU64,
    high_unacked_pn_plus_1: AtomicU64,
    largest_acked_plus_1: AtomicU64,
}

impl QuicTap {
    fn new() -> Self {
        Self {
            keys: Mutex::new(None),
            keys_ready: AtomicBool::new(false),
            key_updated: AtomicBool::new(false),
            local_cid_set: AtomicBool::new(false),
            local_cid: AtomicU64::new(0),
            peer_cid_words: [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)],
            peer_cid_len: AtomicU8::new(0xFF),
            tx_pn_next: AtomicU64::new(0),
            rx_max_pn_plus_1: AtomicU64::new(0),
            tx_unacked_bits: AtomicU64::new(0),
            high_unacked_pn_plus_1: AtomicU64::new(0),
            largest_acked_plus_1: AtomicU64::new(0),
        }
    }

    fn set_one_rtt_keys(&self, raw: OneRttRawKeys) {
        *self.keys.lock().unwrap() = Some(raw);
        self.keys_ready.store(true, Relaxed);
    }

    fn mark_key_updated(&self) {
        self.key_updated.store(true, Relaxed);
    }

    fn record_local_cid(&self, cid: u64) {
        self.local_cid.store(cid, Relaxed);
        self.local_cid_set.store(true, Relaxed);
    }

    fn record_peer_cid(&self, cid: &[u8]) {
        let len = cid.len().min(20);
        let mut padded = [0u8; 24];
        padded[..len].copy_from_slice(&cid[..len]);
        self.peer_cid_words[0].store(u64::from_ne_bytes(padded[0..8].try_into().unwrap()), Relaxed);
        self.peer_cid_words[1].store(u64::from_ne_bytes(padded[8..16].try_into().unwrap()), Relaxed);
        self.peer_cid_words[2].store(u64::from_ne_bytes(padded[16..24].try_into().unwrap()), Relaxed);
        self.peer_cid_len.store(len as u8, Relaxed);
    }

    fn record_tx_packet(&self, pn: u64, ack_eliciting: bool) {
        self.tx_pn_next.fetch_max(pn.saturating_add(1), Relaxed);
        if ack_eliciting {
            if pn < 64 {
                self.tx_unacked_bits.fetch_or(1u64 << pn, Relaxed);
            } else {
                self.high_unacked_pn_plus_1
                    .fetch_max(pn.saturating_add(1), Relaxed);
            }
        }
    }

    fn record_rx_packet(&self, pn: u64, largest_acked: Option<u64>, acked_mask_64: u64) {
        self.rx_max_pn_plus_1
            .fetch_max(pn.saturating_add(1), Relaxed);
        if acked_mask_64 != 0 {
            self.tx_unacked_bits.fetch_and(!acked_mask_64, Relaxed);
        }
        if let Some(la) = largest_acked {
            self.largest_acked_plus_1
                .fetch_max(la.saturating_add(1), Relaxed);
        }
    }

    #[inline]
    pub fn tx_pn_next(&self) -> u64 {
        self.tx_pn_next.load(Relaxed)
    }

    /// True once 1-RTT AES-128-GCM keys, CIDs, and ACKs covering `init_last_tx_pn`
    /// have all been observed without key rotation.
    #[inline]
    pub fn ready_for_promotion(
        &self,
        init_last_tx_pn: u64,
        init_sent_at: Option<Instant>,
        now: Instant,
    ) -> bool {
        if !self.keys_ready.load(Relaxed)
            || self.key_updated.load(Relaxed)
            || !self.local_cid_set.load(Relaxed)
            || self.peer_cid_len.load(Relaxed) > 20
            || self.rx_max_pn_plus_1.load(Relaxed) == 0
        {
            return false;
        }
        let tx_next = self.tx_pn_next.load(Relaxed);
        let la_p1 = self.largest_acked_plus_1.load(Relaxed);
        if la_p1 <= init_last_tx_pn {
            return false;
        }
        let high_unacked = self.high_unacked_pn_plus_1.load(Relaxed);
        if high_unacked > la_p1 {
            return false;
        }
        if self.tx_unacked_bits.load(Relaxed) == 0 {
            return true;
        }
        // Fallback when an early packet was lost and retransmitted under a higher PN:
        // once the highest transmitted PN is ACKed and 200 ms have elapsed with no
        // pending retransmits in quinn-proto, promotion is safe.
        la_p1 >= tx_next
            && init_sent_at.is_some_and(|t| now.saturating_duration_since(t) >= Duration::from_millis(200))
    }

    pub fn snapshot(&self) -> Option<CapturedOneRtt> {
        if !self.keys_ready.load(Relaxed)
            || self.key_updated.load(Relaxed)
            || !self.local_cid_set.load(Relaxed)
        {
            return None;
        }
        let peer_cid_len = self.peer_cid_len.load(Relaxed);
        if peer_cid_len > 20 {
            return None;
        }
        let rx_p1 = self.rx_max_pn_plus_1.load(Relaxed);
        if rx_p1 == 0 {
            return None;
        }
        let raw = (*self.keys.lock().unwrap())?;
        let mut padded = [0u8; 24];
        padded[0..8].copy_from_slice(&self.peer_cid_words[0].load(Relaxed).to_ne_bytes());
        padded[8..16].copy_from_slice(&self.peer_cid_words[1].load(Relaxed).to_ne_bytes());
        padded[16..24].copy_from_slice(&self.peer_cid_words[2].load(Relaxed).to_ne_bytes());
        let mut peer_cid = [0u8; 20];
        peer_cid.copy_from_slice(&padded[..20]);
        Some(CapturedOneRtt {
            local_cid: self.local_cid.load(Relaxed),
            peer_cid,
            peer_cid_len,
            tx_key: raw.tx_key,
            rx_key: raw.rx_key,
            tx_iv: raw.tx_iv,
            rx_iv: raw.rx_iv,
            tx_hp: raw.tx_hp,
            rx_hp: raw.rx_hp,
            tx_secret: raw.tx_secret,
            rx_secret: raw.rx_secret,
            tx_pn_next: self.tx_pn_next.load(Relaxed),
            rx_max_pn: rx_p1 - 1,
        })
    }
}

/// Extract the `QuicTap` attached to a server `quinn_proto::Connection`, if any.
#[inline]
pub fn connection_tap(conn: &quinn_proto::Connection) -> Option<Arc<QuicTap>> {
    conn.crypto_session()
        .peer_identity()?
        .downcast::<Arc<QuicTap>>()
        .ok()
        .map(|b| *b)
}

struct CaptureBuf {
    tap: Arc<QuicTap>,
    hp: [[u8; 16]; 2],
    hp_n: usize,
    pkt_key: [[u8; 16]; 2],
    pkt_iv: [[u8; 12]; 2],
    pkt_n: usize,
    secrets: [[u8; 32]; 2],
    sec_n: usize,
}

thread_local! {
    static TLS_QUIC_CAPTURE: RefCell<Option<CaptureBuf>> = const { RefCell::new(None) };
}

struct TapPacketKey {
    inner: Box<dyn rquic::PacketKey>,
    tap: Arc<QuicTap>,
    is_tx: bool,
}

impl rquic::PacketKey for TapPacketKey {
    fn encrypt_in_place(
        &self,
        packet_number: u64,
        header: &[u8],
        payload: &mut [u8],
    ) -> Result<rquic::Tag, rustls::Error> {
        let is_short = self.is_tx && !header.is_empty() && (header[0] & 0x80) == 0;
        let ack_eliciting = if is_short {
            crate::slim_quic::is_ack_eliciting(payload)
        } else {
            false
        };
        let tag = self.inner.encrypt_in_place(packet_number, header, payload)?;
        if is_short {
            if (header[0] & 0x04) != 0 {
                self.tap.mark_key_updated();
            }
            let pn_len = ((header[0] & 0x03) as usize) + 1;
            if header.len() >= 1 + pn_len {
                let dcid = &header[1..header.len() - pn_len];
                if dcid.len() <= 20 {
                    self.tap.record_peer_cid(dcid);
                }
            }
            self.tap.record_tx_packet(packet_number, ack_eliciting);
        }
        Ok(tag)
    }

    fn decrypt_in_place<'a>(
        &self,
        packet_number: u64,
        header: &[u8],
        payload: &'a mut [u8],
    ) -> Result<&'a [u8], rustls::Error> {
        let plain = self.inner.decrypt_in_place(packet_number, header, payload)?;
        if !self.is_tx && !header.is_empty() && (header[0] & 0x80) == 0 {
            if (header[0] & 0x04) != 0 {
                self.tap.mark_key_updated();
            }
            let pn_len = ((header[0] & 0x03) as usize) + 1;
            if header.len() == 1 + 8 + pn_len {
                let dcid = u64::from_ne_bytes(header[1..9].try_into().unwrap());
                self.tap.record_local_cid(dcid);
            }
            let (largest_acked, acked_mask_64) = crate::slim_quic::scan_rx_acks(plain);
            self.tap
                .record_rx_packet(packet_number, largest_acked, acked_mask_64);
        }
        Ok(plain)
    }

    fn tag_len(&self) -> usize {
        self.inner.tag_len()
    }

    fn confidentiality_limit(&self) -> u64 {
        self.inner.confidentiality_limit()
    }

    fn integrity_limit(&self) -> u64 {
        self.inner.integrity_limit()
    }
}

struct TapQuicAes128Alg {
    inner: &'static dyn rquic::Algorithm,
}

impl rquic::Algorithm for TapQuicAes128Alg {
    fn packet_key(&self, key: AeadKey, iv: Iv) -> Box<dyn rquic::PacketKey> {
        let mut attach: Option<(Arc<QuicTap>, bool)> = None;
        TLS_QUIC_CAPTURE.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut() {
                if let Some(ref mut cap) = *guard {
                    if cap.pkt_n < 2 && key.as_ref().len() == 16 && iv.as_ref().len() == 12 {
                        let idx = cap.pkt_n;
                        cap.pkt_key[idx].copy_from_slice(key.as_ref());
                        cap.pkt_iv[idx].copy_from_slice(iv.as_ref());
                        cap.pkt_n += 1;
                        attach = Some((cap.tap.clone(), idx == 0));
                    }
                }
            }
        });
        let inner = self.inner.packet_key(key, iv);
        match attach {
            Some((tap, is_tx)) => Box::new(TapPacketKey { inner, tap, is_tx }),
            None => inner,
        }
    }

    fn header_protection_key(&self, key: AeadKey) -> Box<dyn rquic::HeaderProtectionKey> {
        TLS_QUIC_CAPTURE.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut() {
                if let Some(ref mut cap) = *guard {
                    if cap.hp_n < 2 && key.as_ref().len() == 16 {
                        let idx = cap.hp_n;
                        cap.hp[idx].copy_from_slice(key.as_ref());
                        cap.hp_n += 1;
                    }
                }
            }
        });
        self.inner.header_protection_key(key)
    }

    fn aead_key_len(&self) -> usize {
        self.inner.aead_key_len()
    }

    fn fips(&self) -> bool {
        self.inner.fips()
    }
}

struct TapHkdf {
    inner: &'static dyn Hkdf,
}

impl Hkdf for TapHkdf {
    fn extract_from_zero_ikm(&self, salt: Option<&[u8]>) -> Box<dyn HkdfExpander> {
        self.inner.extract_from_zero_ikm(salt)
    }

    fn extract_from_secret(&self, salt: Option<&[u8]>, secret: &[u8]) -> Box<dyn HkdfExpander> {
        self.inner.extract_from_secret(salt, secret)
    }

    fn extract_from_kx_shared_secret(
        &self,
        salt: Option<&[u8]>,
        kx: Box<dyn ActiveKeyExchange>,
        peer_pub_key: &[u8],
    ) -> Result<Box<dyn HkdfExpander>, rustls::Error> {
        self.inner
            .extract_from_kx_shared_secret(salt, kx, peer_pub_key)
    }

    fn expander_for_okm(&self, okm: &OkmBlock) -> Box<dyn HkdfExpander> {
        TLS_QUIC_CAPTURE.with(|slot| {
            if let Ok(mut guard) = slot.try_borrow_mut() {
                if let Some(ref mut cap) = *guard {
                    if cap.sec_n < 2 && okm.as_ref().len() == 32 {
                        let idx = cap.sec_n;
                        cap.secrets[idx].copy_from_slice(okm.as_ref());
                        cap.sec_n += 1;
                    }
                }
            }
        });
        self.inner.expander_for_okm(okm)
    }

    fn hmac_sign(&self, key: &OkmBlock, message: &[u8]) -> hmac::Tag {
        self.inner.hmac_sign(key, message)
    }

    fn fips(&self) -> bool {
        self.inner.fips()
    }
}

fn slim_aes128_cipher_suite() -> SupportedCipherSuite {
    static SUITE: OnceLock<&'static Tls13CipherSuite> = OnceLock::new();
    let suite = *SUITE.get_or_init(|| {
        let base = rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256
            .tls13()
            .expect("TLS13_AES_128_GCM_SHA256 is TLS 1.3");
        let inner_quic = base.quic.expect("TLS13_AES_128_GCM_SHA256 has QUIC alg");
        let tap_alg: &'static TapQuicAes128Alg = Box::leak(Box::new(TapQuicAes128Alg {
            inner: inner_quic,
        }));
        let tap_hkdf: &'static TapHkdf = Box::leak(Box::new(TapHkdf {
            inner: base.hkdf_provider,
        }));
        Box::leak(Box::new(Tls13CipherSuite {
            common: CipherSuiteCommon {
                suite: base.common.suite,
                hash_provider: base.common.hash_provider,
                confidentiality_limit: base.common.confidentiality_limit,
            },
            hkdf_provider: tap_hkdf,
            aead_alg: base.aead_alg,
            quic: Some(tap_alg),
        }))
    });
    SupportedCipherSuite::Tls13(suite)
}

pub fn slim_crypto_provider() -> Arc<CryptoProvider> {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.cipher_suites = vec![
        slim_aes128_cipher_suite(),
        rustls::crypto::aws_lc_rs::cipher_suite::TLS13_CHACHA20_POLY1305_SHA256,
        rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_256_GCM_SHA384,
    ];
    provider.kx_groups = vec![
        rustls::crypto::aws_lc_rs::kx_group::X25519,
        rustls::crypto::aws_lc_rs::kx_group::SECP256R1,
    ];
    Arc::new(provider)
}

fn initial_suite(provider: &CryptoProvider) -> Result<Suite> {
    provider
        .cipher_suites
        .iter()
        .find_map(|cs| match (cs.suite(), cs.tls13()) {
            (rustls::CipherSuite::TLS13_AES_128_GCM_SHA256, Some(suite)) => suite.quic_suite(),
            _ => None,
        })
        .ok_or_else(|| anyhow!("TLS13_AES_128_GCM_SHA256 QUIC suite unavailable"))
}

fn interpret_version(version: u32) -> Result<Version, UnsupportedVersion> {
    match version {
        0x0000_0001 => Ok(Version::V1),
        0xff00_001d..=0xff00_0020 => Ok(Version::V1Draft),
        _ => Err(UnsupportedVersion),
    }
}

fn make_initial_keys(version: Version, dst_cid: ConnectionId, side: Side, suite: &Suite) -> Keys {
    let rside = match side {
        Side::Client => rustls::Side::Client,
        Side::Server => rustls::Side::Server,
    };
    let keys = suite.keys(&dst_cid, rside, version);
    Keys {
        header: KeyPair {
            local: Box::new(keys.local.header),
            remote: Box::new(keys.remote.header),
        },
        packet: KeyPair {
            local: Box::new(keys.local.packet),
            remote: Box::new(keys.remote.packet),
        },
    }
}

fn encode_params(params: &TransportParameters) -> Vec<u8> {
    let mut buf = Vec::with_capacity(64);
    params.write(&mut buf);
    buf
}

/// QUIC server TLS config that drops the rustls ServerConnection state machine
/// immediately after the TLS 1.3 handshake finishes, keeping only the tiny 1-RTT
/// key-update secrets (~100 bytes instead of kilobytes of TLS state per player).
pub struct SlimServerConfig {
    inner: Arc<rustls::ServerConfig>,
    initial: Suite,
}

impl SlimServerConfig {
    pub fn new(identity: CertIdentity) -> Result<Arc<Self>> {
        let provider = slim_crypto_provider();
        let initial = initial_suite(&provider)?;
        let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_no_client_auth()
            .with_single_cert(identity.certs, identity.key)?;
        cfg.alpn_protocols = vec![b"h3".to_vec()];
        cfg.max_early_data_size = 0;
        // Skip encrypting/sending 2 unused TLS 1.3 NewSessionTickets per join.
        cfg.send_tls13_tickets = 0;
        cfg.session_storage = Arc::new(NoServerSessionStorage {});
        Ok(Arc::new(Self {
            inner: Arc::new(cfg),
            initial,
        }))
    }
}

impl crypto::ServerConfig for SlimServerConfig {
    fn initial_keys(
        &self,
        version: u32,
        dst_cid: &ConnectionId,
    ) -> Result<Keys, UnsupportedVersion> {
        let version = interpret_version(version)?;
        Ok(make_initial_keys(version, *dst_cid, Side::Server, &self.initial))
    }

    fn retry_tag(&self, version: u32, orig_dst_cid: &ConnectionId, packet: &[u8]) -> [u8; 16] {
        let _ = interpret_version(version).unwrap();
        let mut pseudo = Vec::with_capacity(orig_dst_cid.len() + 1 + packet.len());
        pseudo.push(orig_dst_cid.len() as u8);
        pseudo.extend_from_slice(orig_dst_cid);
        pseudo.extend_from_slice(packet);
        let nonce = aead::Nonce::assume_unique_for_key(RETRY_INTEGRITY_NONCE_V1);
        let key = aead::LessSafeKey::new(
            aead::UnboundKey::new(&aead::AES_128_GCM, &RETRY_INTEGRITY_KEY_V1).unwrap(),
        );
        let tag = key
            .seal_in_place_separate_tag(nonce, aead::Aad::from(pseudo), &mut [])
            .unwrap();
        let mut out = [0u8; 16];
        out.copy_from_slice(tag.as_ref());
        out
    }

    fn start_session(
        self: Arc<Self>,
        version: u32,
        params: &TransportParameters,
    ) -> Box<dyn crypto::Session> {
        let version = interpret_version(version).unwrap();
        let conn = rquic::ServerConnection::new(self.inner.clone(), version, encode_params(params))
            .expect("valid rustls QUIC server connection");
        LIVE_RUSTLS_CONNS.fetch_add(1, Relaxed);
        Box::new(SlimTlsSession {
            side: Side::Server,
            version,
            got_handshake_data: false,
            params_read: AtomicBool::new(false),
            next_secrets: None,
            next_keys_calls: 0,
            inner: Mutex::new(Some(rquic::Connection::Server(conn))),
            suite: self.initial,
            tap: Some(Arc::new(QuicTap::new())),
        })
    }
}

struct SlimTlsSession {
    side: Side,
    version: Version,
    got_handshake_data: bool,
    params_read: AtomicBool,
    next_secrets: Option<Secrets>,
    next_keys_calls: u8,
    // Dropped once handshake finishes and transport parameters have been read.
    // Never touched on the 1-RTT hot path.
    inner: Mutex<Option<rquic::Connection>>,
    suite: Suite,
    // Short-lived tap for extracting 1-RTT AES-128-GCM keys into SlimQuicConn.
    tap: Option<Arc<QuicTap>>,
}

impl SlimTlsSession {
    fn maybe_evict(&self, guard: &mut Option<rquic::Connection>) {
        if let Some(ref conn) = *guard {
            if !conn.is_handshaking()
                && self.next_secrets.is_some()
                && self.params_read.load(Relaxed)
            {
                *guard = None;
                if self.side == Side::Server {
                    LIVE_RUSTLS_CONNS.fetch_sub(1, Relaxed);
                }
            }
        }
    }
}

impl Drop for SlimTlsSession {
    fn drop(&mut self) {
        if self.side == Side::Server && self.inner.get_mut().unwrap().is_some() {
            LIVE_RUSTLS_CONNS.fetch_sub(1, Relaxed);
        }
    }
}

impl crypto::Session for SlimTlsSession {
    fn initial_keys(&self, dst_cid: &ConnectionId, side: Side) -> Keys {
        make_initial_keys(self.version, *dst_cid, side, &self.suite)
    }

    fn handshake_data(&self) -> Option<Box<dyn Any>> {
        if !self.got_handshake_data {
            return None;
        }
        Some(Box::new(()))
    }

    fn peer_identity(&self) -> Option<Box<dyn Any>> {
        self.tap
            .as_ref()
            .map(|t| -> Box<dyn Any> { Box::new(t.clone()) })
    }

    fn early_crypto(&self) -> Option<(Box<dyn HeaderKey>, Box<dyn PacketKey>)> {
        None
    }

    fn early_data_accepted(&self) -> Option<bool> {
        None
    }

    fn is_handshaking(&self) -> bool {
        self.inner
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|c| c.is_handshaking())
    }

    fn read_handshake(&mut self, buf: &[u8]) -> Result<bool, TransportError> {
        let mut guard = self.inner.lock().unwrap();
        let Some(ref mut inner) = *guard else {
            if self.side == Side::Client {
                return Ok(false);
            }
            return Err(TransportError {
                code: TransportErrorCode::PROTOCOL_VIOLATION,
                frame: None,
                reason: "unexpected post-handshake CRYPTO frame".into(),
            });
        };
        #[allow(deprecated)]
        inner.read_hs(buf).map_err(|e| {
            if let Some(alert) = inner.alert() {
                TransportError {
                    code: TransportErrorCode::crypto(alert.into()),
                    frame: None,
                    reason: e.to_string(),
                }
            } else {
                TransportError {
                    code: TransportErrorCode::PROTOCOL_VIOLATION,
                    frame: None,
                    reason: format!("TLS error: {e}"),
                }
            }
        })?;
        if !self.got_handshake_data {
            let has_sni = match inner {
                rquic::Connection::Client(_) => false,
                rquic::Connection::Server(s) => s.server_name().is_some(),
            };
            if inner.alpn_protocol().is_some() || has_sni || !inner.is_handshaking() {
                self.got_handshake_data = true;
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn transport_parameters(&self) -> Result<Option<TransportParameters>, TransportError> {
        let mut guard = self.inner.lock().unwrap();
        let Some(ref inner) = *guard else {
            return Ok(None);
        };
        let res = match inner.quic_transport_parameters() {
            None => Ok(None),
            Some(buf) => match TransportParameters::read(self.side, &mut io::Cursor::new(buf)) {
                Ok(params) => {
                    self.params_read.store(true, Relaxed);
                    Ok(Some(params))
                }
                Err(e) => Err(e.into()),
            },
        };
        self.maybe_evict(&mut guard);
        res
    }

    fn write_handshake(&mut self, buf: &mut Vec<u8>) -> Option<Keys> {
        let before = buf.len();
        let mut captured_buf: Option<CaptureBuf> = None;
        let key_change = {
            let mut guard = self.inner.lock().unwrap();
            let conn = guard.as_mut()?;
            if let Some(ref tap) = self.tap {
                TLS_QUIC_CAPTURE.with(|slot| {
                    *slot.borrow_mut() = Some(CaptureBuf {
                        tap: tap.clone(),
                        hp: [[0; 16]; 2],
                        hp_n: 0,
                        pkt_key: [[0; 16]; 2],
                        pkt_iv: [[0; 12]; 2],
                        pkt_n: 0,
                        secrets: [[0; 32]; 2],
                        sec_n: 0,
                    });
                });
                let kc = conn.write_hs(buf);
                captured_buf = TLS_QUIC_CAPTURE.with(|slot| slot.borrow_mut().take());
                kc
            } else {
                conn.write_hs(buf)
            }
        };
        let keys = match key_change {
            Some(KeyChange::Handshake { keys }) => Some(keys),
            Some(KeyChange::OneRtt { keys, next }) => {
                if let (Some(tap), Some(cap)) = (&self.tap, captured_buf) {
                    if cap.hp_n == 2 && cap.pkt_n == 2 && cap.sec_n == 2 {
                        tap.set_one_rtt_keys(OneRttRawKeys {
                            tx_key: cap.pkt_key[0],
                            rx_key: cap.pkt_key[1],
                            tx_iv: cap.pkt_iv[0],
                            rx_iv: cap.pkt_iv[1],
                            tx_hp: cap.hp[0],
                            rx_hp: cap.hp[1],
                            tx_secret: cap.secrets[0],
                            rx_secret: cap.secrets[1],
                        });
                    }
                }
                self.next_secrets = Some(next);
                Some(keys)
            }
            None => None,
        };
        if keys.is_none() && buf.len() == before {
            let mut guard = self.inner.lock().unwrap();
            self.maybe_evict(&mut guard);
        }
        keys.map(|keys| Keys {
            header: KeyPair {
                local: Box::new(keys.local.header),
                remote: Box::new(keys.remote.header),
            },
            packet: KeyPair {
                local: Box::new(keys.local.packet),
                remote: Box::new(keys.remote.packet),
            },
        })
    }

    fn next_1rtt_keys(&mut self) -> Option<KeyPair<Box<dyn PacketKey>>> {
        // quinn-proto precomputes the first future key update immediately upon
        // receiving 1-RTT keys (call #1); a real key update only occurs on call #2+
        // or when the Short Header key phase bit flips.
        self.next_keys_calls = self.next_keys_calls.saturating_add(1);
        if self.next_keys_calls > 1 {
            if let Some(ref tap) = self.tap {
                tap.mark_key_updated();
            }
        }
        let secrets = self.next_secrets.as_mut()?;
        let keys = secrets.next_packet_keys();
        Some(KeyPair {
            local: Box::new(keys.local),
            remote: Box::new(keys.remote),
        })
    }

    fn is_valid_retry(&self, orig_dst_cid: &ConnectionId, header: &[u8], payload: &[u8]) -> bool {
        let Some(tag_start) = payload.len().checked_sub(16) else {
            return false;
        };
        let mut pseudo = Vec::with_capacity(header.len() + payload.len() + orig_dst_cid.len() + 1);
        pseudo.push(orig_dst_cid.len() as u8);
        pseudo.extend_from_slice(orig_dst_cid);
        pseudo.extend_from_slice(header);
        let tag_pos = pseudo.len() + tag_start;
        pseudo.extend_from_slice(payload);
        let nonce = aead::Nonce::assume_unique_for_key(RETRY_INTEGRITY_NONCE_V1);
        let key = aead::LessSafeKey::new(
            aead::UnboundKey::new(&aead::AES_128_GCM, &RETRY_INTEGRITY_KEY_V1).unwrap(),
        );
        let (aad, tag) = pseudo.split_at_mut(tag_pos);
        key.open_in_place(nonce, aead::Aad::from(aad), tag).is_ok()
    }

    fn export_keying_material(
        &self,
        output: &mut [u8],
        label: &[u8],
        context: &[u8],
    ) -> Result<(), ExportKeyingMaterialError> {
        let guard = self.inner.lock().unwrap();
        let Some(ref inner) = *guard else {
            return Err(ExportKeyingMaterialError);
        };
        inner
            .export_keying_material(output, label, Some(context))
            .map(|_| ())
            .map_err(|_| ExportKeyingMaterialError)
    }
}

#[cfg(test)]
pub mod client {
    use super::*;
    use quinn_proto::ConnectError;
    use rustls::{
        DigitallySignedStruct, SignatureScheme,
        client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        crypto::verify_tls13_signature,
    };
    use rustls_pki_types::{ServerName, UnixTime};

    #[derive(Debug)]
    struct PinnedCertVerifier {
        pin: [u8; 32],
        provider: Arc<CryptoProvider>,
    }

    impl ServerCertVerifier for PinnedCertVerifier {
        fn verify_server_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            _intermediates: &[CertificateDer<'_>],
            _server_name: &ServerName<'_>,
            _ocsp: &[u8],
            _now: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            if sha256_der(end_entity.as_ref()) == self.pin {
                Ok(ServerCertVerified::assertion())
            } else {
                Err(rustls::Error::InvalidCertificate(
                    rustls::CertificateError::UnknownIssuer,
                ))
            }
        }

        fn verify_tls12_signature(
            &self,
            _message: &[u8],
            _cert: &CertificateDer<'_>,
            _dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            Err(rustls::Error::PeerIncompatible(
                rustls::PeerIncompatible::Tls12NotOfferedOrEnabled,
            ))
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            verify_tls13_signature(
                message,
                cert,
                dss,
                &self.provider.signature_verification_algorithms,
            )
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.provider
                .signature_verification_algorithms
                .supported_schemes()
        }
    }

    pub struct SlimClientConfig {
        inner: Arc<rustls::ClientConfig>,
        initial: Suite,
    }

    impl SlimClientConfig {
        pub fn pinned(pin: [u8; 32]) -> Result<Arc<Self>> {
            let provider = slim_crypto_provider();
            let initial = initial_suite(&provider)?;
            let verifier = Arc::new(PinnedCertVerifier {
                pin,
                provider: provider.clone(),
            });
            let mut cfg = rustls::ClientConfig::builder_with_provider(provider)
                .with_protocol_versions(&[&rustls::version::TLS13])?
                .dangerous()
                .with_custom_certificate_verifier(verifier)
                .with_no_client_auth();
            cfg.alpn_protocols = vec![b"h3".to_vec()];
            cfg.enable_early_data = false;
            Ok(Arc::new(Self {
                inner: Arc::new(cfg),
                initial,
            }))
        }
    }

    impl crypto::ClientConfig for SlimClientConfig {
        fn start_session(
            self: Arc<Self>,
            version: u32,
            server_name: &str,
            params: &TransportParameters,
        ) -> Result<Box<dyn crypto::Session>, ConnectError> {
            let version = interpret_version(version).map_err(|_| ConnectError::UnsupportedVersion)?;
            let server_name = ServerName::try_from(server_name)
                .map_err(|_| ConnectError::InvalidServerName(server_name.to_owned()))?
                .to_owned();
            let conn = rquic::ClientConnection::new(
                self.inner.clone(),
                version,
                server_name,
                encode_params(params),
            )
            .map_err(|_| ConnectError::InvalidServerName("tls init failed".into()))?;
            Ok(Box::new(SlimTlsSession {
                side: Side::Client,
                version,
                got_handshake_data: false,
                params_read: AtomicBool::new(false),
                next_secrets: None,
                next_keys_calls: 0,
                inner: Mutex::new(Some(rquic::Connection::Client(conn))),
                suite: self.initial,
                tap: None,
            }))
        }
    }
}
