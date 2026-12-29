//! The voice models: which there are, and their download, checked to the last byte.
use std::path::{Path, PathBuf};

use ferret_plugin_download::Model as File;
use ferret_plugin_sdk::{Host, tr};

/// This version of the repository, and no other: what it serves cannot change.
const FROM: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1";

/// Tells voices apart: ResNet34 of WeSpeaker (CC-BY-4.0), taught with the VoxCeleb voices.
pub const EARS: Model = Model {
    id: "voices",
    get: File {
        from: "https://huggingface.co/Wespeaker/wespeaker-voxceleb-resnet34-LM/resolve/f0c48c298fd835726c27956a5d617bad7115627e",
        file: "voxceleb_resnet34_LM.onnx",
        name: "voxceleb_resnet34_LM.onnx",
        size: 26_530_309,
        sha256: "7bb2f06e9df17cdf1ef14ee8a15ab08ed28e8d0ef5054ee135741560df2ec068",
    },
    translates: false,
    names: ("Voices", "Voces"),
    about: ("", ""),
};

pub struct Model {
    pub id: &'static str,
    get: File,
    /// To English. The large one was not taught to.
    pub translates: bool,
    names: (&'static str, &'static str),
    about: (&'static str, &'static str),
}

pub const MODELS: [Model; 4] = [
    Model {
        id: "small",
        get: File {
            from: FROM,
            file: "ggml-small-q5_1.bin",
            name: "ggml-small-q5_1.bin",
            size: 190_085_487,
            sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
        },
        translates: true,
        names: ("Balanced", "Equilibrado"),
        about: (
            "Good for most, and it does not take long",
            "Bueno para casi todo, y no tarda mucho",
        ),
    },
    Model {
        id: "turbo",
        get: File {
            from: FROM,
            file: "ggml-large-v3-turbo-q5_0.bin",
            name: "ggml-large-v3-turbo-q5_0.bin",
            size: 574_041_195,
            sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        },
        translates: false,
        names: ("The best", "El mejor"),
        about: (
            "Makes the fewest mistakes. Slow on an old computer",
            "El que menos se equivoca. Lento en un ordenador antiguo",
        ),
    },
    Model {
        id: "base",
        get: File {
            from: FROM,
            file: "ggml-base-q5_1.bin",
            name: "ggml-base-q5_1.bin",
            size: 59_707_625,
            sha256: "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
        },
        translates: true,
        names: ("Quick", "Rápido"),
        about: (
            "For clear voices, or an old computer",
            "Para voces claras, o un ordenador antiguo",
        ),
    },
    Model {
        id: "tiny",
        get: File {
            from: FROM,
            file: "ggml-tiny-q5_1.bin",
            name: "ggml-tiny-q5_1.bin",
            size: 32_152_673,
            sha256: "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7",
        },
        translates: true,
        names: ("The smallest", "El más pequeño"),
        about: (
            "The fastest, and the one that makes the most mistakes",
            "El más veloz, y el que más se equivoca",
        ),
    },
];

impl Model {
    pub fn size(&self) -> u64 {
        self.get.size
    }

    pub fn name(&self, lang: &str) -> &'static str {
        tr(lang, self.names.0, self.names.1)
    }

    pub fn about(&self, lang: &str) -> &'static str {
        tr(lang, self.about.0, self.about.1)
    }

    pub fn path(&self, folder: &Path) -> PathBuf {
        self.get.path(folder)
    }

    /// Its file, downloaded if it is not there yet.
    pub fn ready(&self, folder: &Path, host: &Host) -> Result<PathBuf, String> {
        self.get.ready(folder, host)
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
    fn the_last_one_is_used_again() {
        let dir = tempfile::tempdir().unwrap();
        assert!(last(dir.path()).is_none());
        remember(dir.path(), &MODELS[1]);
        assert!(last(dir.path()).is_none(), "its file is not there");
        std::fs::write(MODELS[1].path(dir.path()), "x").unwrap();
        assert_eq!(last(dir.path()).unwrap().id, "turbo");
    }
}
