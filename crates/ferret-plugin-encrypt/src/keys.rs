//! The keys of age and of SSH: a public one to encrypt for somebody, and the own to open.
use std::io::Cursor;
use std::path::PathBuf;

use age::secrecy::SecretString;
use age::{Callbacks, Identity, IdentityFile, Recipient};
use ferret_plugin_sdk::{read_limited, tr};

/// Those of the people it is for, with commas or lines between them.
pub fn people(text: &str, lang: &str) -> Result<Vec<Box<dyn Recipient>>, String> {
    let all = text
        .split([',', ';', '\n'])
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let out = all.map(|key| {
        if let Ok(key) = key.parse::<age::x25519::Recipient>() {
            return Ok(Box::new(key) as Box<dyn Recipient>);
        }
        match key.parse::<age::ssh::Recipient>() {
            Ok(key) => Ok(Box::new(key) as Box<dyn Recipient>),
            Err(_) => Err(format!(
                "{}: {}",
                tr(
                    lang,
                    "It is not a public key that can be used (age1…, ssh-ed25519 or ssh-rsa)",
                    "No es una clave pública que se pueda usar (age1…, ssh-ed25519 o ssh-rsa)",
                ),
                key.chars().take(40).collect::<String>()
            )),
        }
    });
    let out: Vec<_> = out.collect::<Result<_, _>>()?;
    if out.is_empty() {
        return Err(tr(lang, "Paste a public key", "Pega una clave pública").into());
    }
    Ok(out)
}

#[derive(Clone)]
struct Password(String);

impl Callbacks for Password {
    fn display_message(&self, _: &str) {}
    fn confirm(&self, _: &str, _: &str, _: Option<&str>) -> Option<bool> {
        None
    }
    fn request_public_string(&self, _: &str) -> Option<String> {
        None
    }
    fn request_passphrase(&self, _: &str) -> Option<SecretString> {
        (!self.0.is_empty()).then(|| SecretString::from(self.0.clone()))
    }
}

/// The keys of a file of the user.
pub fn mine(path: &str, password: &str, lang: &str) -> Result<Vec<Box<dyn Identity>>, String> {
    let path = path.trim().trim_matches('"');
    let path = match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => std::env::home_dir().unwrap_or_default().join(rest),
        None => PathBuf::from(path),
    };
    let fail = |e: String| format!("{}: {e}", path.display());
    let file = std::fs::File::open(&path).map_err(|e| fail(e.to_string()))?;
    let bytes = read_limited(file, 1024 * 1024, "This key")?;
    let text = String::from_utf8_lossy(&bytes);
    if text.starts_with("ssh-") || text.starts_with("age1") {
        return Err(fail(
            tr(
                lang,
                "This is the public key, to give away. The other one is needed, without .pub",
                "Esta es la clave pública, la que se reparte. Hace falta la otra, sin .pub",
            )
            .into(),
        ));
    }
    if text.contains("PRIVATE KEY-----") {
        use age::ssh::Identity as Ssh;
        let key = Ssh::from_buffer(Cursor::new(&bytes), None).map_err(|e| fail(e.to_string()))?;
        let locked = matches!(key, Ssh::Encrypted(_));
        if locked && password.is_empty() {
            return Err(fail(
                tr(
                    lang,
                    "This key has a password: write it too",
                    "Esta clave tiene contraseña: escríbela también",
                )
                .into(),
            ));
        }
        if matches!(key, Ssh::Unsupported(_)) {
            return Err(fail(
                tr(
                    lang,
                    "This kind of key cannot be used",
                    "Este tipo de clave no se puede usar",
                )
                .into(),
            ));
        }
        return Ok(vec![Box::new(
            key.with_callbacks(Password(password.into())),
        )]);
    }
    let keys = IdentityFile::from_buffer(Cursor::new(&bytes)).map_err(|_| {
        fail(
            tr(
                lang,
                "It is not a key of age or SSH",
                "No es una clave de age ni de SSH",
            )
            .into(),
        )
    })?;
    let keys = keys.into_identities().map_err(|e| fail(e.to_string()))?;
    Ok(keys.into_iter().map(|k| k as Box<dyn Identity>).collect())
}
