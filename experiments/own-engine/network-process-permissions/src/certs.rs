//! One HTTPS page with the decided libraries, and beside the platform
//! verifier's answer what Windows itself says about revocation.
use super::{Talk, err};
use rustls::{
    DigitallySignedStruct, Error, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use std::{
    io::{Read, Write},
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use windows_sys::Win32::Security::Cryptography::*;

/// The flags `rustls-platform-verifier` 0.7.1 uses.
const FLAGS: u32 = CERT_CHAIN_REVOCATION_CHECK_END_CERT | CERT_CHAIN_REVOCATION_ACCUMULATIVE_TIMEOUT | CERT_CHAIN_CACHE_END_CERT;

#[derive(Debug)]
struct Both {
    inner: rustls_platform_verifier::Verifier,
    before: bool,
    log: Arc<Mutex<Vec<String>>>,
}
fn chain(certs: &[&[u8]], flags: u32) -> String {
    unsafe {
        let store = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, CERT_STORE_DEFER_CLOSE_UNTIL_LAST_FREE_FLAG, null());
        let mut leaf = null_mut();
        for (i, c) in certs.iter().enumerate() {
            let mut x = null_mut();
            CertAddEncodedCertificateToStore(store, X509_ASN_ENCODING, c.as_ptr(), c.len() as u32, CERT_STORE_ADD_ALWAYS, &mut x);
            if i == 0 {
                leaf = x
            } else {
                CertFreeCertificateContext(x);
            }
        }
        let mut p: CERT_CHAIN_PARA = std::mem::zeroed();
        p.cbSize = size_of::<CERT_CHAIN_PARA>() as u32;
        let mut c = null_mut();
        let t = Instant::now();
        if CertGetCertificateChain(null_mut(), leaf, null(), store, &p, flags, null(), &mut c) == 0 {
            return format!("failed {:#x}", err());
        }
        let e = (*c).TrustStatus.dwErrorStatus;
        let first = *(**(*c).rgpChain).rgpElement;
        let rev = if (*first).pRevocationInfo.is_null() {
            "not asked".into()
        } else {
            format!("{:#x}", (*(*first).pRevocationInfo).dwRevocationResult)
        };
        let word = if e & CERT_TRUST_IS_REVOKED != 0 {
            "REVOKED"
        } else if e & (CERT_TRUST_REVOCATION_STATUS_UNKNOWN | CERT_TRUST_IS_OFFLINE_REVOCATION) != 0 {
            "COULD NOT CHECK"
        } else {
            "NOT REVOKED"
        };
        CertFreeCertificateChain(c);
        CertFreeCertificateContext(leaf);
        CertCloseStore(store, 0);
        format!("{word} (status {e:#x}, revocation {rev}, {} ms)", t.elapsed().as_millis())
    }
}
impl ServerCertVerifier for Both {
    fn verify_server_cert(&self, e: &CertificateDer<'_>, i: &[CertificateDer<'_>], n: &ServerName<'_>, o: &[u8], now: UnixTime) -> Result<ServerCertVerified, Error> {
        let all: Vec<&[u8]> = std::iter::once(e).chain(i).map(|c| c.as_ref()).collect();
        if self.before {
            let s = chain(&all, FLAGS | CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY);
            self.log.lock().unwrap().push(format!("only what is cached: {s}"));
        }
        let t = Instant::now();
        let r = self.inner.verify_server_cert(e, i, n, o, now);
        let said = match &r {
            Ok(_) => "accepted".into(),
            Err(e) => format!("{e:?}"),
        };
        let mut l = self.log.lock().unwrap();
        l.push(format!("server's stapled answer: {} bytes; platform verifier: {said} ({} ms)", o.len(), t.elapsed().as_millis()));
        l.push(format!("Windows, asked after it: {}", chain(&all, FLAGS)));
        r
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        self.inner.verify_tls12_signature(m, c, d)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        self.inner.verify_tls13_signature(m, c, d)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// `how`: `plain` is `ureq` with its own platform verifier setting and nothing
/// of ours; `look` also asks Windows after it; `before` first asks what
/// Windows has cached already.
pub fn fetch(t: &mut Talk, host: &str, how: &str) {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let start = Instant::now();
    let log = Arc::new(Mutex::new(vec![]));
    let r = if how == "plain" {
        use ureq::tls::*;
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let tls = TlsConfig::builder().provider(TlsProvider::Rustls).root_certs(RootCerts::PlatformVerifier).build();
        let a: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent("Mozilla/5.0")
            .timeout_global(Some(Duration::from_secs(40)))
            .build()
            .into();
        a.get(format!("https://{host}/")).call().map(|r| r.status().as_u16()).map_err(|e| format!("{e:?}"))
    } else {
        (|| {
            let inner = rustls_platform_verifier::Verifier::new(provider.clone()).map_err(|e| format!("{e:?}"))?;
            let v = Both { inner, before: how == "before", log: log.clone() };
            let c = rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(|e| e.to_string())?
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(v))
                .with_no_client_auth();
            let mut s = std::net::TcpStream::connect((host, 443)).map_err(|e| format!("no connection: {e:?}"))?;
            let _ = s.set_read_timeout(Some(Duration::from_secs(20)));
            let name = host.to_string().try_into().map_err(|_| "name")?;
            let mut c = rustls::ClientConnection::new(Arc::new(c), name).map_err(|e| e.to_string())?;
            let mut tls = rustls::Stream::new(&mut c, &mut s);
            write!(tls, "GET / HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Mozilla/5.0\r\nConnection: close\r\n\r\n").map_err(|e| e.to_string())?;
            let mut b = [0; 12];
            tls.read_exact(&mut b).map_err(|e| e.to_string())?;
            Ok(String::from_utf8_lossy(&b[9..]).parse().unwrap_or(0))
        })()
    };
    for l in log.lock().unwrap().iter() {
        t.say(format!("  {l}"));
    }
    let r = match r {
        Ok(s) => format!("OPENED, status {s}"),
        Err(e) => format!("REFUSED {}", e.chars().take(200).collect::<String>()),
    };
    t.say(format!("  page: {r} ({} ms)", start.elapsed().as_millis()));
}
