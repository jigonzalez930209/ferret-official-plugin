//! Who we are for the other devices: a certificate made here, and LocalSend asks for
//! one. It is kept, so that they recognise this computer the next time.
use std::path::Path;
use std::sync::OnceLock;

use ferret_plugin_sdk::data_dir;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use sha2::{Digest, Sha256};

pub struct Identity {
    pub cert: Vec<u8>,
    key: Vec<u8>,
}

/// The same during the whole call.
pub fn ours() -> Result<&'static Identity, String> {
    static OURS: OnceLock<Result<Identity, String>> = OnceLock::new();
    let ours = OURS.get_or_init(|| match data_dir() {
        Ok(folder) => kept(&folder.join("identity")),
        // Without a folder, one for this time.
        Err(_) => new(),
    });
    ours.as_ref().map_err(Clone::clone)
}

/// As LocalSend writes it: the SHA-256 of the certificate.
pub fn fingerprint(cert: &[u8]) -> String {
    let sum = Sha256::digest(cert);
    sum.iter().map(|b| format!("{b:02X}")).collect()
}

fn new() -> Result<Identity, String> {
    let key = rcgen::KeyPair::generate().map_err(|e| e.to_string())?;
    let mut params = rcgen::CertificateParams::default();
    params.distinguished_name = rcgen::DistinguishedName::new();
    // All of them say this: the name says nothing, and the fingerprint is what counts.
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "LocalSend User");
    let cert = params.self_signed(&key).map_err(|e| e.to_string())?;
    Ok(Identity {
        cert: cert.der().to_vec(),
        key: key.serialize_der(),
    })
}

/// In one file: the length of the key in two bytes, the key and the certificate.
fn kept(path: &Path) -> Result<Identity, String> {
    if let Some(old) = std::fs::read(path).ok().as_deref().and_then(split) {
        return Ok(old);
    }
    let new = new()?;
    let length = u16::try_from(new.key.len()).map_err(|e| e.to_string())?;
    let all = [&length.to_le_bytes()[..], &new.key, &new.cert].concat();
    write_private(path, &all).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(new)
}

fn split(all: &[u8]) -> Option<Identity> {
    let (length, rest) = all.split_first_chunk::<2>()?;
    let (key, cert) = rest.split_at_checked(usize::from(u16::from_le_bytes(*length)))?;
    (!key.is_empty() && !cert.is_empty()).then(|| Identity {
        cert: cert.to_vec(),
        key: key.to_vec(),
    })
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut options = std::fs::File::options();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(bytes)
}

impl Identity {
    pub fn chain(&self) -> Vec<CertificateDer<'static>> {
        vec![CertificateDer::from(self.cert.clone())]
    }

    pub fn key(&self) -> PrivateKeyDer<'static> {
        PrivatePkcs8KeyDer::from(self.key.clone()).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_the_same_the_next_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity");
        let one = kept(&path).unwrap();
        let two = kept(&path).unwrap();
        assert!(one.cert == two.cert && one.key == two.key);
        assert_eq!(fingerprint(&one.cert).len(), 64);
        // A damaged one is made again.
        std::fs::write(&path, [9, 9, 1]).unwrap();
        assert!(kept(&path).unwrap().cert != one.cert);
    }
}
