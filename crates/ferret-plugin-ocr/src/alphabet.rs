//! The alphabets that can be read. The Latin one is inside the program, and each of the
//! others is downloaded the first time that it is chosen.
use std::path::{Path, PathBuf};

use ferret_plugin_download::Model;
use ferret_plugin_sdk::{Choice, Host, PreviewBlock, Response, human_size, tr};

pub struct Alphabet {
    pub id: &'static str,
    get: Option<Model>,
    /// The letters that its model knows, one in each line, in its order.
    pub chars: &'static str,
    pub from_the_right: bool,
    names: (&'static str, &'static str),
    /// Its languages, as they call themselves.
    own: &'static str,
}

pub const ALL: [Alphabet; 5] = [
    Alphabet {
        id: "latin",
        get: None,
        chars: include_str!("../models/chars.txt"),
        from_the_right: false,
        names: ("Latin letters", "Letras latinas"),
        own: "English · Español · Français · Deutsch · Português · Italiano",
    },
    Alphabet {
        id: "chinese",
        get: Some(Model {
            from: "https://huggingface.co/PaddlePaddle/PP-OCRv5_mobile_rec_onnx/resolve/ed152b8b495f84de93cda5709d768548a9127622",
            file: "inference.onnx",
            name: "chinese.onnx",
            size: 16_534_782,
            sha256: "da72dc72ca4dc220df0dfde68c1dedc31c58d3e76a25871122e5056227d50092",
        }),
        chars: include_str!("../models/chinese.txt"),
        from_the_right: false,
        names: ("Chinese and Japanese", "Chino y japonés"),
        own: "中文 · 日本語",
    },
    Alphabet {
        id: "cyrillic",
        get: Some(Model {
            from: "https://huggingface.co/PaddlePaddle/cyrillic_PP-OCRv5_mobile_rec_onnx/resolve/2cef88145434beb8afa9dd82d77d799eb1ad7b29",
            file: "inference.onnx",
            name: "cyrillic.onnx",
            size: 8_048_799,
            sha256: "5371ee1ddaa7983cc62d0818d99e982b6804638c85e4f960d59a574094e172e5",
        }),
        chars: include_str!("../models/cyrillic.txt"),
        from_the_right: false,
        names: (
            "Cyrillic: Russian, Ukrainian, Bulgarian…",
            "Cirílico: ruso, ucraniano, búlgaro…",
        ),
        own: "Русский · Українська · Български",
    },
    Alphabet {
        id: "korean",
        get: Some(Model {
            from: "https://huggingface.co/PaddlePaddle/korean_PP-OCRv5_mobile_rec_onnx/resolve/5c6f574b8e2230adf4287b33e736d71b9fabd28e",
            file: "inference.onnx",
            name: "korean.onnx",
            size: 13_418_787,
            sha256: "92f0b7785e64fc9090106a241cf4c1eb97472824558272751b88a2a4476d3a08",
        }),
        chars: include_str!("../models/korean.txt"),
        from_the_right: false,
        names: ("Korean", "Coreano"),
        own: "한국어",
    },
    Alphabet {
        id: "arabic",
        get: Some(Model {
            from: "https://huggingface.co/PaddlePaddle/arabic_PP-OCRv5_mobile_rec_onnx/resolve/14aaedcd75825982689ecf5cd64ab33ee083215a",
            file: "inference.onnx",
            name: "arabic.onnx",
            size: 7_998_947,
            sha256: "799113ebf267fbe742deb99eb36e8d42c9ddc5291ceacf92add41b4d52a59110",
        }),
        chars: include_str!("../models/arabic.txt"),
        from_the_right: true,
        names: ("Arabic, Persian, Urdu", "Árabe, persa, urdu"),
        own: "العربية · فارسی · اردو",
    },
];

impl Alphabet {
    pub fn latin() -> &'static Self {
        &ALL[0]
    }

    pub fn of(id: &str) -> Option<&'static Self> {
        ALL.iter().find(|a| a.id == id)
    }

    /// Where its model is, downloaded if it is not there yet. The Latin one has no file.
    pub fn ready(&self, folder: &Path, host: &Host) -> Result<Option<PathBuf>, String> {
        self.get.map(|m| m.ready(folder, host)).transpose()
    }

    fn is_here(&self, folder: &Path) -> bool {
        self.get.is_none_or(|m| m.path(folder).is_file())
    }
}

/// The last one chosen, and the files it was chosen for.
const LAST: &str = "alphabet";

pub fn remember(folder: &Path, alphabet: &Alphabet, paths: &[PathBuf]) {
    let mut text = alphabet.id.to_owned();
    for path in paths {
        text.push('\0');
        text.push_str(&path.to_string_lossy());
    }
    let _ = std::fs::write(folder.join(LAST), text);
}

/// Those to read these files with: the one that was chosen for them, or else the Latin one
/// and the last chosen for others, to keep the one that reads them better.
pub fn for_these(folder: &Path, paths: &[PathBuf]) -> Vec<&'static Alphabet> {
    let latin = Alphabet::latin();
    let Ok(text) = std::fs::read_to_string(folder.join(LAST)) else {
        return vec![latin];
    };
    let mut parts = text.split('\0');
    let last = parts.next().and_then(Alphabet::of);
    let Some(last) = last.filter(|a| a.is_here(folder)) else {
        return vec![latin];
    };
    let same = parts.eq(paths.iter().map(|p| p.to_string_lossy()));
    if same || last.id == latin.id {
        vec![last]
    } else {
        vec![latin, last]
    }
}

pub fn choose(folder: &Path, nothing: bool, lang: &str) -> Response {
    let mut intro = String::new();
    if nothing {
        intro += tr(
            lang,
            "No text was found. Perhaps it has another alphabet. ",
            "No se ha encontrado texto. Quizá tiene otro alfabeto. ",
        );
    }
    intro += tr(
        lang,
        "Each alphabet is downloaded once, from Hugging Face, and stays on this computer. Your pictures are never sent anywhere.",
        "Cada alfabeto se descarga una sola vez, de Hugging Face, y se queda en este ordenador. Tus imágenes no se envían a ningún sitio.",
    );
    let items = ALL.iter().map(|a| {
        let state = match a.get {
            None => tr(lang, "always here", "siempre está").to_owned(),
            Some(_) if a.is_here(folder) => {
                tr(lang, "already downloaded", "ya descargado").to_owned()
            }
            Some(m) => human_size(m.size),
        };
        Choice {
            id: a.id.into(),
            title: tr(lang, a.names.0, a.names.1).into(),
            detail: format!("{} · {state}", a.own),
            action: "show-with".into(),
        }
    });
    Response {
        blocks: vec![
            PreviewBlock::text(intro),
            PreviewBlock::Choices {
                items: items.collect(),
            },
        ],
        ..Default::default()
    }
}

/// The model reads as it is seen, from the left. A line that is written from the right is
/// turned round, but for each number and for the words in Latin letters. Twice, it is as it was.
pub fn turned(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut words: Vec<&str> = text.split(' ').collect();
    // Several words in Latin letters are a phrase, which goes in its own order.
    let latin = |w: &&str| w.chars().any(|c| c.is_ascii_alphabetic());
    while let Some(word) = words.pop() {
        if !latin(&word) {
            out.push(turned_word(word));
            continue;
        }
        let mut phrase = vec![word];
        while let Some(before) = words.pop_if(|w| latin(&&**w)) {
            phrase.push(before);
        }
        phrase.reverse();
        out.push(phrase.join(" "));
    }
    out.join(" ")
}

fn turned_word(word: &str) -> String {
    let straight = |c: char| c.is_ascii_alphanumeric() || "*·,./:%+-".contains(c);
    let chars: Vec<char> = word.chars().collect();
    let parts = chars.chunk_by(|a, b| straight(*a) && straight(*b));
    parts.rev().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_one_chosen_is_for_its_files_and_is_tried_with_others() {
        let dir = tempfile::tempdir().unwrap();
        let ids = |paths: &[PathBuf]| -> Vec<&str> {
            for_these(dir.path(), paths).iter().map(|a| a.id).collect()
        };
        let (one, two) = ([PathBuf::from("/a ñ.png")], [PathBuf::from("/b.png")]);
        assert_eq!(ids(&one), ["latin"]);
        remember(dir.path(), &ALL[2], &one);
        assert_eq!(ids(&one), ["latin"], "its model is not there");
        std::fs::write(dir.path().join("cyrillic.onnx"), "x").unwrap();
        assert_eq!(ids(&one), ["cyrillic"]);
        assert_eq!(ids(&two), ["latin", "cyrillic"]);
        remember(dir.path(), &ALL[0], &two);
        assert_eq!(ids(&two), ["latin"]);
    }

    #[test]
    fn numbers_and_names_keep_their_order_in_arabic() {
        assert_eq!(turned("אבג 12,50 New Kiwi"), "New Kiwi 12,50 גבא");
        // Three numbers are read from the right too.
        assert_eq!(turned("678 345 0912 ב"), "ב 0912 345 678");
        assert_eq!(
            turned(&turned("أحمد 2026/12/29 نعم")),
            "أحمد 2026/12/29 نعم"
        );
    }

    #[test]
    fn the_lists_have_a_letter_in_each_line() {
        for a in &ALL {
            assert!(a.chars.lines().all(|l| !l.is_empty()), "{}", a.id);
            assert!(!a.chars.contains('\r'), "{}", a.id);
        }
        let count = |id: &str| Alphabet::of(id).unwrap().chars.lines().count();
        assert_eq!(
            ["chinese", "korean", "cyrillic", "arabic"].map(count),
            [18383, 11945, 850, 747]
        );
    }
}
