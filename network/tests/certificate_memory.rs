//! What this computer's check of certificates remembers from one tab to the next. Any site
//! can name addresses in its certificate and see whether they are asked, so whatever is
//! remembered could tell two sites that the same person visits both. In a program of its
//! own, because Windows remembers for a whole process.
#![cfg(windows)]

use page_bridge::windows::retrieve_for_certificates;
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, CrlDistributionPoint, CustomExtension,
    DnType, IsCa, KeyPair, KeyUsagePurpose,
};
use rustls::{
    client::danger::ServerCertVerifier,
    crypto::aws_lc_rs,
    pki_types::{ServerName, UnixTime},
};
use rustls_platform_verifier::Verifier;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// What the site's server has at every address.
static THERE: Mutex<Option<Vec<u8>>> = Mutex::new(None);

fn retrieve(address: &str, _: usize, _: Duration) -> Option<Vec<u8>> {
    ASKED.lock().unwrap().push(address.to_owned());
    THERE.lock().unwrap().clone()
}

fn issuer(name: &str) -> CertifiedIssuer<'static, KeyPair> {
    let mut params = CertificateParams::default();
    let name = format!("{name} {:?}", Instant::now());
    params.distinguished_name.push(DnType::CommonName, name);
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap()
}

/// The extension that names where an issuer's certificate is (RFC 5280, 4.2.2.1).
fn issuer_at(address: &str) -> CustomExtension {
    let tagged = |tag: u8, contents: &[u8]| {
        [&[tag, u8::try_from(contents.len()).unwrap()], contents].concat()
    };
    let ca_issuers = tagged(0x06, &[0x2B, 6, 1, 5, 5, 7, 48, 2]);
    let place = tagged(0x86, address.as_bytes());
    let description = tagged(0x30, &[ca_issuers, place].concat());
    CustomExtension::from_oid_content(&[1, 3, 6, 1, 5, 5, 7, 1, 1], tagged(0x30, &description))
}

/// Whether `address` is asked when a tab of its own checks a new certificate of a site.
fn asks(address: &str, issuer: &CertifiedIssuer<'static, KeyPair>, is_list: bool) -> bool {
    let mut params = CertificateParams::new(vec!["page.example".to_owned()]).unwrap();
    params.use_authority_key_identifier_extension = true;
    let mut sent = Vec::new();
    if is_list {
        let uris = vec![address.to_owned()];
        params.crl_distribution_points = vec![CrlDistributionPoint { uris }];
        sent.push(issuer.der().clone());
    } else {
        params.custom_extensions = vec![issuer_at(address)];
    }
    let key = KeyPair::generate().unwrap();
    let certificate = params.signed_by(&key, issuer).unwrap();
    let tab = Verifier::new(Arc::new(aws_lc_rs::default_provider())).unwrap();
    ASKED.lock().unwrap().clear();
    let name = ServerName::try_from("page.example").unwrap();
    let checked = tab.verify_server_cert(certificate.der(), &sent, &name, &[], UnixTime::now());
    let error = checked.unwrap_err().to_string();
    assert!(error.contains("UnknownIssuer"), "{error}");
    ASKED.lock().unwrap().iter().any(|asked| asked == address)
}

/// A site can only name addresses in a certificate whose issuer nobody knows: no other
/// issuer would write there what the site wants.
#[test]
fn whatever_a_tab_found_the_next_one_asks_for_the_same_again() {
    retrieve_for_certificates(retrieve).unwrap();
    let mut remembered = Vec::new();
    for there in ["nothing", "no certificate", "the issuer"] {
        let issuer = issuer(there);
        *THERE.lock().unwrap() = match there {
            "nothing" => None,
            "no certificate" => Some(b"<html>".to_vec()),
            _ => Some(issuer.der().to_vec()),
        };
        let address = format!("http://site.example/{}", there.replace(' ', "-"));
        assert!(asks(&address, &issuer, false), "{there}: not at first");
        if !asks(&address, &issuer, false) {
            remembered.push(there);
        }
        let list = format!("{address}/list");
        assert!(!asks(&list, &issuer, true), "a list of an unknown issuer");
    }
    assert!(remembered.is_empty(), "remembered: {remembered:?}");
}
