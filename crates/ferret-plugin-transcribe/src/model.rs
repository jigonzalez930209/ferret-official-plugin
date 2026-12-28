//! The voice models: which there are, and their download, checked to the last byte.
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ferret_plugin_sdk::{Host, human_size, tr};
use sha2::{Digest, Sha256};

/// This version of the repository, and no other: what it serves cannot change.
const FROM: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1";

/// Tells voices apart: ResNet34 of WeSpeaker (CC-BY-4.0), taught with the VoxCeleb voices.
pub const EARS: Model = Model {
    id: "voices",
    from: "https://huggingface.co/Wespeaker/wespeaker-voxceleb-resnet34-LM/resolve/f0c48c298fd835726c27956a5d617bad7115627e",
    file: "voxceleb_resnet34_LM.onnx",
    size: 26_530_309,
    sha256: "7bb2f06e9df17cdf1ef14ee8a15ab08ed28e8d0ef5054ee135741560df2ec068",
    translates: false,
    names: ("Voices", "Voces"),
    about: ("", ""),
};

pub struct Model {
    pub id: &'static str,
    from: &'static str,
    file: &'static str,
    pub size: u64,
    sha256: &'static str,
    /// To English. The large one was not taught to.
    pub translates: bool,
    names: (&'static str, &'static str),
    about: (&'static str, &'static str),
}

pub const MODELS: [Model; 4] = [
    Model {
        id: "small",
        from: FROM,
        file: "ggml-small-q5_1.bin",
        size: 190_085_487,
        sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
        translates: true,
        names: ("Balanced", "Equilibrado"),
        about: (
            "Good for most, and it does not take long",
            "Bueno para casi todo, y no tarda mucho",
        ),
    },
    Model {
        id: "turbo",
        from: FROM,
        file: "ggml-large-v3-turbo-q5_0.bin",
        size: 574_041_195,
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        translates: false,
        names: ("The best", "El mejor"),
        about: (
            "Makes the fewest mistakes. Slow on an old computer",
            "El que menos se equivoca. Lento en un ordenador antiguo",
        ),
    },
    Model {
        id: "base",
        from: FROM,
        file: "ggml-base-q5_1.bin",
        size: 59_707_625,
        sha256: "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
        translates: true,
        names: ("Quick", "Rápido"),
        about: (
            "For clear voices, or an old computer",
            "Para voces claras, o un ordenador antiguo",
        ),
    },
    Model {
        id: "tiny",
        from: FROM,
        file: "ggml-tiny-q5_1.bin",
        size: 32_152_673,
        sha256: "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7",
        translates: true,
        names: ("The smallest", "El más pequeño"),
        about: (
            "The fastest, and the one that makes the most mistakes",
            "El más veloz, y el que más se equivoca",
        ),
    },
];

impl Model {
    pub fn name(&self, lang: &str) -> &'static str {
        tr(lang, self.names.0, self.names.1)
    }

    pub fn about(&self, lang: &str) -> &'static str {
        tr(lang, self.about.0, self.about.1)
    }

    pub fn path(&self, folder: &Path) -> PathBuf {
        folder.join(self.file)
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
            format!("{why}: {e}")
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
        let mut file = File::create(to).map_err(|e| e.to_string())?;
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

/// The one used the last time, if it is still there.
pub fn last(folder: &Path) -> Option<&'static Model> {
    let id = std::fs::read_to_string(folder.join("model")).ok()?;
    let mut all = MODELS.iter();
    all.find(|m| m.id == id.trim() && m.path(folder).is_file())
}

pub fn remember(folder: &Path, model: &Model) {
    let _ = std::fs::write(folder.join("model"), model.id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_file_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("x.part");
        let model = Model {
            size: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ..MODELS[0]
        };
        assert!(model.save(&b"abc"[..], &to, |_| {}).is_ok());
        for bad in [&b"abd"[..], b"ab", b"abcd"] {
            assert!(model.save(bad, &to, |_| {}).is_err());
        }
        assert!(last(dir.path()).is_none());
        remember(dir.path(), &MODELS[1]);
        assert!(last(dir.path()).is_none(), "its file is not there");
        std::fs::write(MODELS[1].path(dir.path()), "x").unwrap();
        assert_eq!(last(dir.path()).unwrap().id, "turbo");
    }
}
