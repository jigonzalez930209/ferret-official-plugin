#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! What is said in a video or a recording, written down on this computer by whisper.cpp:
//! subtitles, plain text, or subtitles in English. FFmpeg reads the files. The voice model
//! is downloaded once, and the recordings never leave the computer.
mod lines;
mod model;
mod sound;
mod voice;
mod who;

use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{
    Choice, Host, Params, PreviewBlock, Response, data_dir, free_name, human_size, run_plugin,
    save_new, tr,
};
use lines::{Line, clock, split, srt, talk, text};
use model::{EARS, MODELS, Model};

/// What is shown in the window; the file has it all.
const SHOWN: usize = 400;

fn main() {
    run_plugin(&["action/run"], |_, params| run(params));
}

#[derive(Clone, Copy, PartialEq)]
enum Task {
    Subtitles,
    Text,
    English,
    /// The text, with who says it.
    People,
}

impl Task {
    fn id(self) -> &'static str {
        match self {
            Self::Subtitles => "subtitles",
            Self::Text => "text",
            Self::English => "english",
            Self::People => "people",
        }
    }
}

fn run(params: &Params) -> Result<Response, String> {
    let host = &params.ferret;
    let lang = host.language.as_str();
    if !voice::runs_here() {
        return Err(tr(
            lang,
            "The processor of this computer is too old for this: it needs one with AVX2, of 2013 or later",
            "El procesador de este ordenador es demasiado antiguo para esto: necesita uno con AVX2, de 2013 o posterior",
        )
        .into());
    }
    let action = params.action.as_str();
    let folder = data_dir()?;
    let task = match action.strip_suffix("-with").unwrap_or(action) {
        "subtitles" => Task::Subtitles,
        "text" => Task::Text,
        "english" => Task::English,
        "people" => Task::People,
        "models" => return Ok(choose(None, &folder, lang)),
        other => return Err(format!("Unknown action: {other}")),
    };
    sound::present(lang)?;
    let model = if action.ends_with("-with") {
        let id = params.target.as_deref().unwrap_or_default();
        MODELS.iter().find(|m| m.id == id).ok_or("Unknown model")?
    } else {
        let last = model::last(&folder);
        match last.filter(|m| task != Task::English || m.translates) {
            Some(model) => model,
            None => return Ok(choose(Some(task), &folder, lang)),
        }
    };
    let file = model.ready(&folder, host)?;
    let ears = if task == Task::People {
        Some(who::Ears::open(&EARS.ready(&folder, host)?)?)
    } else {
        None
    };
    model::remember(&folder, model);
    each(&params.paths, task, model, (&file, ears), host)
}

/// The models, to pick one: for this task, or for any of them.
fn choose(task: Option<Task>, folder: &Path, lang: &str) -> Response {
    let mut blocks = vec![PreviewBlock::text(tr(
        lang,
        "Choose the model that listens. It is downloaded once, from Hugging Face, and stays on this computer. Your files are never sent anywhere.",
        "Elige el modelo que escucha. Se descarga una sola vez, de Hugging Face, y se queda en este ordenador. Tus archivos no se envían a ningún sitio.",
    ))];
    let tasks = match task {
        Some(task) => vec![task],
        None => vec![Task::Subtitles, Task::Text, Task::People, Task::English],
    };
    for one in &tasks {
        if task.is_none() {
            blocks.push(PreviewBlock::heading(
                3,
                match one {
                    Task::Subtitles => tr(lang, "Make subtitles with", "Crear subtítulos con"),
                    Task::Text => tr(
                        lang,
                        "Write down what is said with",
                        "Escribir lo que se dice con",
                    ),
                    Task::People => tr(
                        lang,
                        "Write down who says what with",
                        "Escribir quién dice cada cosa con",
                    ),
                    Task::English => tr(
                        lang,
                        "Subtitles in English with",
                        "Subtítulos en inglés con",
                    ),
                },
            ));
        }
        let able = MODELS
            .iter()
            .filter(|m| *one != Task::English || m.translates);
        let items = able.map(|m| {
            let state = if m.path(folder).is_file() {
                tr(lang, "already downloaded", "ya descargado").to_owned()
            } else {
                format!(
                    "{} {}",
                    tr(lang, "downloads", "descarga"),
                    human_size(m.size())
                )
            };
            Choice {
                id: m.id.into(),
                title: m.name(lang).into(),
                detail: format!("{} · {state}", m.about(lang)),
                action: format!("{}-with", one.id()),
            }
        });
        blocks.push(PreviewBlock::Choices {
            items: items.collect(),
        });
    }
    if task == Some(Task::English) {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "The best model does not translate, so it is not here.",
            "El mejor modelo no traduce, y por eso no está aquí.",
        )));
    }
    Response {
        blocks,
        ..Default::default()
    }
}

/// Writes down every file. One that fails does not stop the others.
fn each(
    paths: &[PathBuf],
    task: Task,
    model: &Model,
    (file, mut ears): (&Path, Option<who::Ears>),
    host: &Host,
) -> Result<Response, String> {
    let lang = host.language.as_str();
    host.progress(None, tr(lang, "Opening the model", "Abriendo el modelo"));
    let mut voice = voice::Voice::open(file)?;
    let (mut blocks, mut saved, mut failed) = (Vec::new(), Vec::new(), Vec::new());
    for (n, path) in paths.iter().enumerate() {
        let tell = |done: f32| {
            let of = if paths.len() > 1 {
                format!("{} / {} · ", n + 1, paths.len())
            } else {
                String::new()
            };
            let all = (n as f32 + done) / paths.len() as f32;
            host.progress(Some(all), &format!("{of}{}", name(path)));
        };
        match one(path, task, (&mut voice, ears.as_mut()), &tell, lang) {
            Ok(Written {
                new,
                spoken,
                said,
                talk,
            }) => {
                blocks.push(PreviewBlock::heading(3, name(&new)));
                blocks.push(PreviewBlock::field(
                    tr(lang, "Language", "Idioma"),
                    language(&spoken, lang),
                ));
                show(&said, talk.as_deref(), task, lang, &mut blocks);
                saved.push(name(&new));
            }
            Err(why) => failed.push(format!("{}: {why}", name(path))),
        }
    }
    if saved.is_empty() {
        return Err(failed.join("\n"));
    }
    blocks.extend(failed.into_iter().map(PreviewBlock::note));
    blocks.push(PreviewBlock::note(format!(
        "{}: {}. {}",
        tr(lang, "Model", "Modelo"),
        model.name(lang),
        tr(
            lang,
            "It can mishear, above all names, numbers and long silences. Read it before you use it.",
            "Puede oír mal, sobre todo nombres, números y silencios largos. Léelo antes de usarlo.",
        )
    )));
    Ok(Response {
        message: Some(format!(
            "{} {}",
            tr(lang, "Saved", "Guardado"),
            saved.join(", ")
        )),
        refresh: true,
        blocks,
        actions: vec!["models".into()],
        ..Default::default()
    })
}

struct Written {
    new: PathBuf,
    /// The code of the language.
    spoken: String,
    said: Vec<Line>,
    /// The text with who says each thing, when that is what is wanted.
    talk: Option<String>,
}

fn one(
    path: &Path,
    task: Task,
    (voice, mut ears): (&mut voice::Voice, Option<&mut who::Ears>),
    tell: &dyn Fn(f32),
    lang: &str,
) -> Result<Written, String> {
    tell(0.0);
    let mut sound = sound::Sound::open(path, lang)?;
    if let Some(ears) = &mut ears {
        ears.forget();
    }
    let mut said = Vec::new();
    let mut spoken = String::new();
    while let Some((start, samples)) = sound.next_part()? {
        let length = samples.len() as f64 / f64::from(sound::RATE);
        let total = sound.seconds.unwrap_or(start + length).max(start + length);
        let at = (start / total) as f32;
        let share = (length / total) as f32;
        let part = voice.listen(&samples, start, &spoken, task, &|p| {
            tell(at + share * p);
        })?;
        if spoken.is_empty() && !part.lines.is_empty() {
            spoken = part.language;
        }
        if let Some(ears) = &mut ears {
            let now = at + share;
            ears.listen(&samples, start, &part.lines, &|| tell(now))?;
        }
        said.extend(part.lines);
    }
    if said.is_empty() {
        return Err(tr(lang, "nobody speaks in it", "no habla nadie").into());
    }
    if matches!(task, Task::Subtitles | Task::English) {
        said = said.into_iter().flat_map(split).collect();
    }
    let person = tr(lang, "Person", "Persona");
    let talk = ears.map(|e| talk(&said, &e.people(&said), person));
    let (body, end) = match task {
        Task::People => (talk.clone().unwrap_or_default(), "txt"),
        Task::Subtitles => (srt(&said), "srt"),
        Task::Text => (text(&said), "txt"),
        // So that players know which language it is.
        Task::English => (srt(&said), "en.srt"),
    };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let new = path.with_file_name(format!("{stem}.{end}"));
    let new = free_name(&new);
    save_new(&new, body.as_bytes())?;
    Ok(Written {
        new,
        spoken,
        said,
        talk,
    })
}

fn show(said: &[Line], talk: Option<&str>, task: Task, lang: &str, blocks: &mut Vec<PreviewBlock>) {
    if talk.is_some() || task == Task::Text {
        let all = talk.map_or_else(|| text(said), ToOwned::to_owned);
        let most = all.lines().take(SHOWN);
        blocks.extend(most.filter(|l| !l.is_empty()).map(PreviewBlock::text));
    } else {
        blocks.push(PreviewBlock::Table {
            title: None,
            headers: Vec::new(),
            rows: said
                .iter()
                .take(SHOWN)
                .map(|l| vec![clock(l.from), l.text.clone()])
                .collect(),
        });
    }
    if said.len() > SHOWN {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "The rest is in the file.",
            "El resto está en el archivo.",
        )));
    }
}

/// The usual ones by their name, and the others by their code.
fn language(code: &str, lang: &str) -> String {
    let (en, es) = match code {
        "en" => ("English", "Inglés"),
        "es" => ("Spanish", "Español"),
        "fr" => ("French", "Francés"),
        "de" => ("German", "Alemán"),
        "it" => ("Italian", "Italiano"),
        "pt" => ("Portuguese", "Portugués"),
        "ca" => ("Catalan", "Catalán"),
        "gl" => ("Galician", "Gallego"),
        "eu" => ("Basque", "Euskera"),
        "nl" => ("Dutch", "Neerlandés"),
        "pl" => ("Polish", "Polaco"),
        "ru" => ("Russian", "Ruso"),
        "uk" => ("Ukrainian", "Ucraniano"),
        "zh" => ("Chinese", "Chino"),
        "ja" => ("Japanese", "Japonés"),
        "ko" => ("Korean", "Coreano"),
        "ar" => ("Arabic", "Árabe"),
        other => return other.to_owned(),
    };
    tr(lang, en, es).to_owned()
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
