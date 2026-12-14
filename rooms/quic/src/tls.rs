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
    crypto::CryptoProvider,
    quic::{self as rquic, KeyChange, Secrets, Suite, Version},
    server::NoServerSessionStorage,
};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, pem::PemObject};
use std::{
    any::Any,
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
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

pub fn slim_crypto_provider() -> Arc<CryptoProvider> {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.cipher_suites = vec![
        rustls::crypto::aws_lc_rs::cipher_suite::TLS13_AES_128_GCM_SHA256,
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
            inner: Mutex::new(Some(rquic::Connection::Server(conn))),
            suite: self.initial,
        })
    }
}

struct SlimTlsSession {
    side: Side,
    version: Version,
    got_handshake_data: bool,
    params_read: AtomicBool,
    next_secrets: Option<Secrets>,
    // Dropped once handshake finishes and transport parameters have been read.
    // Never touched on the 1-RTT hot path.
    inner: Mutex<Option<rquic::Connection>>,
    suite: Suite,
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
        None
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
        let key_change = {
            let mut guard = self.inner.lock().unwrap();
            let kc = guard.as_mut()?.write_hs(buf);
            kc
        };
        let keys = match key_change {
            Some(KeyChange::Handshake { keys }) => Some(keys),
            Some(KeyChange::OneRtt { keys, next }) => {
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
                inner: Mutex::new(Some(rquic::Connection::Client(conn))),
                suite: self.initial,
            }))
        }
    }
}
