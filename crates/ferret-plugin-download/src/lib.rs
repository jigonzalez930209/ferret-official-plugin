#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! The models that a plugin downloads once, checked to the last byte.
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ferret_plugin_sdk::{Host, human_size, tr};
use sha2::{Digest, Sha256};

/// One file, as it is served, and no other.
#[derive(Clone, Copy)]
pub struct Model {
    /// The folder of one version, whose files cannot change.
    pub from: &'static str,
    pub file: &'static str,
    /// Its name on this computer.
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

impl Model {
    pub fn path(&self, folder: &Path) -> PathBuf {
        folder.join(self.name)
    }

    /// Its file, downloaded if it is not there yet.
    pub fn ready(&self, folder: &Path, host: &Host) -> Result<PathBuf, String> {
        let path = self.path(folder);
        if !path.is_file() {
            self.download(&path, host)?;
        }
        Ok(path)
    }

    fn download(&self, path: &Path, host: &Host) -> Result<(), String> {
        let lang = host.language.as_str();
        let what = tr(lang, "Downloading the model", "Descargando el modelo");
        host.progress(Some(0.0), what);
        let fail = |e: String| {
            let why = tr(
                lang,
                "The model cannot be downloaded",
                "No se puede descargar el modelo",
            );
            let may = tr(
                lang,
                "Check that you are online, and that this plugin may use the internet: Settings, Plugins.",
                "Comprueba que hay conexión y que este plugin puede usar internet: Ajustes, Plugins.",
            );
            format!("{why}. {may}\n\n{e}")
        };
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .https_only(true)
            .user_agent("ferret-plugin")
            .build()
            .into();
        let mut answer = agent
            .get(format!("{}/{}", self.from, self.file))
            .call()
            .map_err(|e| fail(e.to_string()))?;
        // Another call may be downloading it too.
        let part = path.with_extension(format!("{}.part", std::process::id()));
        clean(path);
        let from = answer.body_mut().as_reader();
        let done = self.save(from, &part, |n| {
            let of = format!("{what}: {} / {}", human_size(n), human_size(self.size));
            host.progress(Some(n as f32 / self.size as f32), &of);
        });
        let done = done.and_then(|()| std::fs::rename(&part, path).map_err(|e| e.to_string()));
        done.map_err(|e| {
            let _ = std::fs::remove_file(&part);
            fail(e)
        })
    }

    /// Writes what comes, and checks that it is the model and nothing else.
    fn save(&self, from: impl Read, to: &Path, tell: impl Fn(u64)) -> Result<(), String> {
        let mut from = from.take(self.size + 1);
        let mut file = std::fs::File::create(to).map_err(|e| e.to_string())?;
        let mut sum = Sha256::new();
        let (mut buf, mut n, mut told) = (vec![0; 1 << 17], 0, 0);
        loop {
            let read = from.read(&mut buf).map_err(|e| e.to_string())?;
            if read == 0 {
                break;
            }
            sum.update(&buf[..read]);
            file.write_all(&buf[..read]).map_err(|e| e.to_string())?;
            n += read as u64;
            if n - told > 1 << 20 {
                told = n;
                tell(n);
            }
        }
        let sum: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if sum != self.sha256 {
            return Err("SHA-256".into());
        }
        file.sync_all().map_err(|e| e.to_string())
    }
}

/// What downloads that were stopped left, if they are not going on.
fn clean(path: &Path) {
    let files = path.parent().and_then(|d| std::fs::read_dir(d).ok());
    for file in files.into_iter().flatten().flatten() {
        let old = file
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(600)));
        if old && file.path().extension().is_some_and(|e| e == "part") {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_file_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("x.part");
        let model = Model {
            from: "https://example.com",
            file: "x",
            name: "x",
            size: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        assert!(model.save(&b"abc"[..], &to, |_| {}).is_ok());
        for bad in [&b"abd"[..], b"ab", b"abcd"] {
            assert!(model.save(bad, &to, |_| {}).is_err());
        }
    }
}
