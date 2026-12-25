//! The server's certificate, made on first use and kept: the other side learns
//! its fingerprint once. The private key is readable by its owner alone.

use rustix::process::getuid;
use std::{
    fs, io,
    io::Write as _,
    os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _},
    path::Path,
    sync::Arc,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    },
};
use x509_cert::der::Decode as _;

pub struct Identity {
    pub acceptor: TlsAcceptor,
    /// The public key, which Network Level Authentication binds to.
    pub public_key: Vec<u8>,
}

fn make(folder: &Path, name: &str) -> Result<(), String> {
    let made =
        rcgen::generate_simple_self_signed(vec![name.to_owned()]).map_err(|e| e.to_string())?;
    let save = |file: &str, bytes: &[u8]| -> io::Result<()> {
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(folder.join(file))?;
        out.write_all(bytes)?;
        out.sync_all()
    };
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
        .and_then(|()| save("key.der", &made.signing_key.serialize_der()))
        // Last: a certificate is there only when its key is.
        .and_then(|()| save("cert.der", made.cert.der()))
        .map_err(|e| e.to_string())
}

pub fn load(folder: &Path, name: &str) -> Result<Identity, String> {
    if !folder.join("cert.der").exists() {
        make(folder, name)?;
    }
    let key = folder.join("key.der");
    let meta = fs::metadata(&key).map_err(|e| e.to_string())?;
    if meta.uid() != getuid().as_raw() || meta.mode() & 0o077 != 0 {
        return Err("The private key can be read by others.".into());
    }
    let key = fs::read(key).map_err(|e| e.to_string())?;
    let cert = fs::read(folder.join("cert.der")).map_err(|e| e.to_string())?;
    let public_key = x509_cert::Certificate::from_der(&cert)
        .map_err(|e| e.to_string())?
        .tbs_certificate
        .subject_public_key_info
        .subject_public_key
        .as_bytes()
        .ok_or("the certificate's key is not readable")?
        .to_vec();
    // ring, as everywhere here: no C library of its own to build. It lacks the
    // post-quantum key exchange, which the other side's programs do without too.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        // TLS 1.2 and 1.3 are all there is.
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert)],
            PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key)),
        )
        .map_err(|e| e.to_string())?;
    Ok(Identity {
        acceptor: TlsAcceptor::from(Arc::new(config)),
        public_key,
    })
}
