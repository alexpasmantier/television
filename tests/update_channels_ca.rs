//! `tv update-channels` should trust certificate authorities installed in the
//! system trust store, e.g. the CA of a corporate TLS-inspecting proxy (#1007).
//!
//! Only these platforms read extra roots from `SSL_CERT_FILE`; on macOS and
//! Windows the platform verifier uses the OS trust store instead.
#![cfg(all(unix, not(target_vendor = "apple"), not(target_os = "android")))]

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    process::Command,
    sync::Arc,
    thread,
};

use rcgen::{
    BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair,
};
use rustls::{
    ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
};

/// Creates a CA and a server certificate for the GitHub hosts, signed by it.
/// Returns the CA certificate in PEM form, plus the server certificate and
/// key in DER form.
fn generate_certs() -> (String, CertificateDer<'static>, PrivateKeyDer<'static>)
{
    let ca_key = KeyPair::generate().unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params
        .distinguished_name
        .push(DnType::CommonName, "television test CA");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca_params, ca_key);

    let server_key = KeyPair::generate().unwrap();
    let mut server_params = CertificateParams::new(vec![
        "api.github.com".to_string(),
        "raw.githubusercontent.com".to_string(),
    ])
    .unwrap();
    server_params
        .distinguished_name
        .push(DnType::CommonName, "api.github.com");
    let server_cert = server_params.signed_by(&server_key, &issuer).unwrap();

    (
        ca_cert.pem(),
        server_cert.der().clone(),
        PrivatePkcs8KeyDer::from(server_key.serialize_der()).into(),
    )
}

/// Starts an HTTP CONNECT proxy that answers every tunneled request with an
/// empty JSON list over TLS, using the given server certificate and key.
fn start_tls_proxy(
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
) -> String {
    let config = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![cert], key)
    .unwrap();
    let config = Arc::new(config);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let config = Arc::clone(&config);
            thread::spawn(move || handle_client(stream, config));
        }
    });
    format!("http://{addr}")
}

fn handle_client(mut stream: TcpStream, config: Arc<ServerConfig>) {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => buf.push(byte[0]),
            _ => return,
        }
    }
    if !buf.starts_with(b"CONNECT ") {
        return;
    }
    if stream
        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .is_err()
    {
        return;
    }

    let Ok(conn) = ServerConnection::new(config) else {
        return;
    };
    let mut tls = StreamOwned::new(conn, stream);
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        match tls.read(&mut byte) {
            Ok(1) => request.push(byte[0]),
            _ => return,
        }
    }
    let body = b"[]";
    let _ = write!(
        tls,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = tls.write_all(body);
    tls.conn.send_close_notify();
    let _ = tls.flush();
}

#[test]
fn update_channels_trusts_ca_from_ssl_cert_file() {
    let (ca_pem, cert, key) = generate_certs();
    let proxy = start_tls_proxy(cert, key);
    let dir = tempfile::tempdir().unwrap();
    let ca_file = dir.path().join("ca.pem");
    std::fs::write(&ca_file, ca_pem).unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_tv"))
        .args(["update-channels", "--force"])
        .env("TELEVISION_CONFIG", dir.path().join("config"))
        .env("HTTPS_PROXY", &proxy)
        .env("https_proxy", &proxy)
        .env_remove("HTTP_PROXY")
        .env_remove("http_proxy")
        .env_remove("ALL_PROXY")
        .env_remove("all_proxy")
        .env_remove("NO_PROXY")
        .env_remove("no_proxy")
        .env("NO_COLOR", "1")
        // Replaces the default trust store with the test CA.
        .env("SSL_CERT_FILE", &ca_file)
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "update-channels failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("Cable channels updated successfully."),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
}
