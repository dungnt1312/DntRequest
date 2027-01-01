//! A local https server with a certificate no system trusts, signed by an authority made for this
//! test run. The files are in the temp folder and worth nothing outside of it.

#![allow(dead_code)]

use pkcs8::pkcs5::pbes2::Parameters;
use pkcs8::{LineEnding, PrivateKeyInfo};
use rcgen::{BasicConstraints, Certificate, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig, ServerConnection, StreamOwned};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

/// Opens `client-encrypted.key`.
pub const KEY_PASSWORD: &str = "test-pass";

/// `ca.pem`, `server.pem`, `server.key`, `client.pem`, `client.key` or `client-encrypted.key`.
pub fn fixture(name: &str) -> PathBuf {
    static FOLDER: LazyLock<PathBuf> = LazyLock::new(|| {
        let folder = std::env::temp_dir().join(format!("req-tls-{}-{}", std::process::id(), env!("CARGO_CRATE_NAME")));
        std::fs::create_dir_all(&folder).unwrap();
        write_certificates(&folder);
        folder
    });
    FOLDER.join(name)
}

fn named(name: &str, hosts: &[&str]) -> CertificateParams {
    let mut params = CertificateParams::new(hosts.iter().map(|h| h.to_string()).collect::<Vec<_>>()).unwrap();
    params.distinguished_name.push(DnType::CommonName, name);
    params
}

fn write_certificates(folder: &Path) {
    let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
    let authority_key = KeyPair::generate().unwrap();
    let mut authority = named("Req Studio test authority", &[]);
    authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    authority.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::DigitalSignature];
    let authority: Certificate = authority.self_signed(&authority_key).unwrap();
    write("ca.pem", &authority.pem());

    let issue = |file: &str, mut params: CertificateParams, usage: ExtendedKeyUsagePurpose| {
        let key = KeyPair::generate().unwrap();
        params.extended_key_usages = vec![usage];
        write(&format!("{file}.pem"), &params.signed_by(&key, &authority, &authority_key).unwrap().pem());
        write(&format!("{file}.key"), &key.serialize_pem());
        key
    };
    issue("server", named("localhost", &["localhost"]), ExtendedKeyUsagePurpose::ServerAuth);
    let client = issue("client", named("Req Studio test client", &[]), ExtendedKeyUsagePurpose::ClientAuth).serialize_der();
    // As `openssl pkcs8 -topk8` writes it. A fixed salt is fine for a key that lives for one run.
    let scheme = Parameters::pbkdf2_sha256_aes256cbc(2048, b"req-studio-salt!", b"req-studio-iv-16").unwrap();
    let encrypted = PrivateKeyInfo::try_from(client.as_slice()).unwrap().encrypt_with_params(scheme, KEY_PASSWORD).unwrap();
    write("client-encrypted.key", &encrypted.to_pem("ENCRYPTED PRIVATE KEY", LineEnding::LF).unwrap());
}

/// TLS with the certificate of `localhost`; with `client_certificate` only for clients the test CA signed.
pub fn server_config(client_certificate: bool) -> Arc<ServerConfig> {
    #[allow(deprecated)] // The provider reqwest brings along.
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let chain = vec![CertificateDer::from_pem_file(fixture("server.pem")).unwrap()];
    let key = PrivateKeyDer::from_pem_file(fixture("server.key")).unwrap();
    let builder = ServerConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions().unwrap();
    let builder = if client_certificate {
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from_pem_file(fixture("ca.pem")).unwrap()).unwrap();
        builder.with_client_cert_verifier(WebPkiClientVerifier::builder_with_provider(roots.into(), provider).build().unwrap())
    } else {
        builder.with_no_client_auth()
    };
    Arc::new(builder.with_single_cert(chain, key).unwrap())
}

/// Answers "hello" to every request; see `server_config`.
pub fn https_server(client_certificate: bool) -> String {
    let config = server_config(client_certificate);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("https://localhost:{}", listener.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let config = config.clone();
            std::thread::spawn(move || {
                let mut tls = StreamOwned::new(ServerConnection::new(config).unwrap(), stream);
                let mut buffer = [0; 8192];
                // A failed handshake ends here.
                if tls.read(&mut buffer).is_ok_and(|read| read > 0) {
                    let _ = tls.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\nSet-Cookie: safe=secure-value; Secure\r\n\r\nhello");
                    tls.conn.send_close_notify();
                    let _ = tls.flush();
                }
            });
        }
    });
    base
}
