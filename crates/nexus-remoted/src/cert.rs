//! This computer's own certificate, made at first use by `openssl`. The private
//! key is readable by its owner alone. Settings shows the fingerprint, which
//! the other side can compare.

use std::{
    error::Error,
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::Path,
    process::{Command, Stdio},
};

use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use sha2::{Digest, Sha256};
use tokio_rustls::TlsAcceptor;
use x509_cert::der::Decode;

pub struct Identity {
    pub acceptor: TlsAcceptor,
    /// What Network Level Authentication ties the sign-in to.
    pub public_key: Vec<u8>,
}

pub fn fingerprint(der: &[u8]) -> String {
    Sha256::digest(der)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn make(dir: &Path) -> Result<(), Box<dyn Error>> {
    let (key, cert) = (dir.join("key.new"), dir.join("cert.new"));
    let done = Command::new("/usr/bin/openssl")
        .args(["req", "-x509", "-newkey", "rsa:3072", "-nodes", "-sha256"])
        .args(["-days", "3650", "-subj", "/CN=NexusOS remote desktop"])
        // A server's certificate: Windows insists.
        .args(["-addext", "extendedKeyUsage=serverAuth"])
        .args(["-addext", "basicConstraints=critical,CA:FALSE"])
        .arg("-keyout")
        .arg(&key)
        .arg("-out")
        .arg(&cert)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !done.success() {
        return Err("openssl could not make a certificate".into());
    }
    fs::set_permissions(&key, fs::Permissions::from_mode(0o600))?;
    fs::rename(key, dir.join("key.pem"))?;
    fs::rename(cert, dir.join("cert.pem"))?;
    Ok(())
}

pub fn load(dir: &Path) -> Result<Identity, Box<dyn Error>> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    if !dir.join("key.pem").exists() || !dir.join("cert.pem").exists() {
        make(dir)?;
    }
    fs::set_permissions(dir.join("key.pem"), fs::Permissions::from_mode(0o600))?;
    let cert = CertificateDer::from_pem_file(dir.join("cert.pem"))?;
    let key = PrivateKeyDer::from_pem_file(dir.join("key.pem"))?;
    fs::write(dir.join("fingerprint"), fingerprint(&cert))?;
    let public_key = x509_cert::Certificate::from_der(&cert)?
        .tbs_certificate
        .subject_public_key_info
        .subject_public_key
        .as_bytes()
        .ok_or("the certificate has no key")?
        .to_vec();
    // ring, as in nexus-remote: no C library to build and keep current.
    #[allow(deprecated)]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)?;
    Ok(Identity {
        acceptor: TlsAcceptor::from(std::sync::Arc::new(config)),
        public_key,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn made_once_with_a_private_key_only_its_owner_reads() {
        let dir = std::env::temp_dir().join(format!("nexus-remoted-cert-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let first = load(&dir).unwrap();
        let mode = fs::metadata(dir.join("key.pem")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(load(&dir).unwrap().public_key, first.public_key);
        assert_eq!(fs::read_to_string(dir.join("fingerprint")).unwrap().len(), 95);
        fs::remove_dir_all(dir).unwrap();
    }
}
