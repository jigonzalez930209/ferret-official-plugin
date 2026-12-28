#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! Files and folders under a password or for the key of somebody, in the `age` format: the new file can also be
//! opened without Ferret. The originals are never touched.
mod keys;

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use age::armor::ArmoredReader;
use age::secrecy::SecretString;
use age::{DecryptError, Decryptor, Encryptor};
use ferret_plugin_sdk::{
    Params, PreviewBlock, Response, free_name, human_size, run_plugin, tr, trn,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Shorter ones are found by trying.
const SHORTEST: usize = 8;
const MAX_ROWS: usize = 500;

fn main() {
    run_plugin(&["action/run"], |_, params| run(params));
}

fn run(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    // As it is: a space can be part of it.
    let input = params.input.clone().unwrap_or_default();
    let missing = |text: &str| {
        if input.is_empty() {
            Err(text.to_owned())
        } else {
            Ok(())
        }
    };
    let password = || missing(tr(lang, "Write a password", "Escribe una contraseña"));
    let one = || match params.paths.as_slice() {
        [path] => Ok(path),
        _ => Err(tr(lang, "Select only one file", "Selecciona un solo archivo").to_owned()),
    };
    let saved = |new: &Path| format!("{} {}", tr(lang, "Saved", "Guardado"), name(new));
    let message = match params.action.as_str() {
        action @ ("encrypt" | "encrypt-for") => {
            let (how, note) = if action == "encrypt" {
                password()?;
                if input.chars().count() < SHORTEST {
                    return Err(tr(
                        lang,
                        "That password is too short: use 8 characters or more, better several words",
                        "Esa contraseña es muy corta: usa 8 caracteres o más, mejor varias palabras",
                    )
                    .into());
                }
                (
                    Encryptor::with_user_passphrase(SecretString::from(input.clone())),
                    None,
                )
            } else {
                let people = keys::people(&input, lang)?;
                let how =
                    Encryptor::with_recipients(people.iter().map(|p| &**p as &dyn age::Recipient));
                let who = trn(
                    lang,
                    people.len(),
                    (
                        "key opens it, and yours does not unless you wrote it too",
                        "keys open it, and yours does not unless you wrote it too",
                    ),
                    (
                        "clave lo abre, y la tuya no si no la has escrito también",
                        "claves lo abren, y la tuya no si no la has escrito también",
                    ),
                );
                (how.map_err(|e| e.to_string())?, Some(who))
            };
            let (new, links) = encrypt(&params.paths, how, lang)?;
            let mut text = format!(
                "{}. {}",
                saved(&new),
                tr(
                    lang,
                    "The original is still there, not encrypted",
                    "El original sigue ahí, sin cifrar"
                )
            );
            if let Some(note) = note {
                text = format!("{text}. {note}");
            }
            if links > 0 {
                text += tr(
                    lang,
                    ". The links in it were left out",
                    ". Los enlaces que contiene no se han incluido",
                );
            }
            text
        }
        "decrypt" => {
            password()?;
            let path = one()?;
            saved(&decrypt(
                path,
                unlock(path, SecretString::from(input.clone()), lang)?,
                lang,
            )?)
        }
        "decrypt-key" => {
            let path = one()?;
            let text = |id: &str| {
                params
                    .form
                    .get(id)
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
            };
            let identities = keys::mine(text("key"), text("password"), lang)?;
            let input = opened(path, lang)?;
            if input.is_scrypt() {
                return Err(tr(
                    lang,
                    "It was encrypted with a password: choose «Open with its Password…»",
                    "Se cifró con una contraseña: elige «Abrir con su contraseña…»",
                )
                .into());
            }
            let reader = input
                .decrypt(identities.iter().map(|i| &**i as &dyn age::Identity))
                .map_err(|e| match e {
                    DecryptError::NoMatchingKeys => {
                        tr(lang, "It is not for that key", "No es para esa clave").into()
                    }
                    e => explain(e, lang),
                })?;
            saved(&decrypt(path, reader, lang)?)
        }
        "look" => {
            password()?;
            let path = one()?;
            return look(
                path,
                unlock(path, SecretString::from(input.clone()), lang)?,
                lang,
            );
        }
        other => return Err(format!("Unknown action: {other}")),
    };
    Ok(Response {
        message: Some(message),
        refresh: true,
        ..Default::default()
    })
}

/// A new file that is not left behind half made.
struct Part {
    path: PathBuf,
    whole: bool,
}

impl Part {
    fn new(last: &Path) -> io::Result<(Self, File)> {
        let mut path = last.as_os_str().to_owned();
        path.push(".part");
        let path = free_name(Path::new(&path));
        let file = File::create_new(&path)?;
        Ok((Self { path, whole: false }, file))
    }

    fn done(mut self, last: PathBuf) -> io::Result<PathBuf> {
        let last = free_name(&last);
        std::fs::rename(&self.path, &last)?;
        self.whole = true;
        Ok(last)
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if !self.whole {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// One file as it is; a folder, or several things, inside a ZIP. Also gives how many
/// links were left out.
fn encrypt(paths: &[PathBuf], how: Encryptor, lang: &str) -> Result<(PathBuf, usize), String> {
    let first = paths.first().ok_or("Missing params.paths")?;
    let folder = first.parent().unwrap_or(Path::new("."));
    let alone = paths.len() == 1;
    let bundle = !alone || first.is_dir();
    let mut last = match (alone, bundle) {
        (true, false) => first.clone().into_os_string(),
        (true, true) => {
            let mut n = first.clone().into_os_string();
            n.push(".zip");
            n
        }
        (false, _) => folder
            .join(tr(lang, "Encrypted.zip", "Cifrado.zip"))
            .into_os_string(),
    };
    last.push(".age");
    let fail = |e: io::Error| e.to_string();
    let (part, file) = Part::new(Path::new(&last)).map_err(fail)?;
    let mut out = how.wrap_output(BufWriter::new(file)).map_err(fail)?;
    let mut links = 0;
    if bundle {
        let mut zip = ZipWriter::new_stream(&mut out);
        for path in paths {
            add(&mut zip, path, &name(path), &mut links)
                .map_err(|e| format!("{}: {e}", name(path)))?;
        }
        zip.finish().map_err(|e| e.to_string())?;
    } else {
        io::copy(&mut File::open(first).map_err(fail)?, &mut out).map_err(fail)?;
    }
    let mut file = out.finish().map_err(fail)?;
    file.flush().map_err(fail)?;
    // On the disk before saying that it is saved: the original may be deleted next.
    file.get_ref().sync_all().map_err(fail)?;
    drop(file);
    Ok((part.done(last.into()).map_err(fail)?, links))
}

fn add<W: Write>(
    zip: &mut ZipWriter<zip::write::StreamWriter<W>>,
    path: &Path,
    inside: &str,
    links: &mut usize,
) -> io::Result<()> {
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);
    let kind = path.symlink_metadata()?.file_type();
    if kind.is_symlink() {
        // It could lead anywhere, and even back here.
        *links += 1;
    } else if kind.is_dir() {
        zip.add_directory(inside, options)?;
        let mut items: Vec<_> = path.read_dir()?.collect::<io::Result<_>>()?;
        items.sort_by_key(std::fs::DirEntry::file_name);
        for item in items {
            let inside = format!("{inside}/{}", item.file_name().to_string_lossy());
            add(zip, &item.path(), &inside, links)?;
        }
    } else if kind.is_file() {
        zip.start_file(inside, options)?;
        io::copy(&mut File::open(path)?, zip)?;
    }
    Ok(())
}

type Open = age::stream::StreamReader<ArmoredReader<BufReader<File>>>;

fn explain(e: DecryptError, lang: &str) -> String {
    match e {
        DecryptError::DecryptionFailed | DecryptError::NoMatchingKeys => {
            tr(lang, "That is not the password", "Esa no es la contraseña").into()
        }
        DecryptError::InvalidHeader | DecryptError::UnknownFormat | DecryptError::Io(_) => tr(
            lang,
            "It is not an age file, or it is damaged",
            "No es un archivo age, o está dañado",
        )
        .into(),
        other => other.to_string(),
    }
}

fn opened(path: &Path, lang: &str) -> Result<Decryptor<ArmoredReader<BufReader<File>>>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    Decryptor::new_buffered(ArmoredReader::new(file)).map_err(|e| explain(e, lang))
}

fn unlock(path: &Path, password: SecretString, lang: &str) -> Result<Open, String> {
    let input = opened(path, lang)?;
    if !input.is_scrypt() {
        return Err(tr(
            lang,
            "It was not encrypted with a password but for a key: choose «Open with My Key…»",
            "No se cifró con una contraseña sino para una clave: elige «Abrir con mi clave…»",
        )
        .into());
    }
    let identity = age::scrypt::Identity::new(password);
    input
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(|e| explain(e, lang))
}

/// What is inside, without saving it anywhere.
fn look(path: &Path, input: Open, lang: &str) -> Result<Response, String> {
    let inside = name(&path.with_extension(""));
    let mut blocks = vec![PreviewBlock::heading(1, &inside)];
    let mut input = input;
    let size = input.seek(SeekFrom::End(0)).map_err(|_| broken(lang))?;
    blocks.push(PreviewBlock::field(
        tr(lang, "Size", "Tamaño"),
        human_size(size),
    ));
    input.rewind().map_err(|_| broken(lang))?;
    if let Ok(mut zip) = ZipArchive::new(input) {
        let (mut rows, mut total) = (Vec::new(), 0);
        for i in 0..zip.len() {
            let Ok(entry) = zip.by_index_raw(i) else {
                continue;
            };
            if entry.is_dir() {
                continue;
            }
            total += 1;
            if rows.len() < MAX_ROWS {
                let name = entry.name().map(|n| n.into_owned()).unwrap_or_default();
                rows.push(vec![name, human_size(entry.size())]);
            }
        }
        let files = trn(lang, total, ("file", "files"), ("archivo", "archivos"));
        blocks.push(PreviewBlock::Table {
            title: Some(match rows.len() {
                n if n < total => {
                    format!("{files} ({} {n})", tr(lang, "the first", "los primeros"))
                }
                _ => files,
            }),
            headers: vec![
                tr(lang, "File", "Archivo").into(),
                tr(lang, "Size", "Tamaño").into(),
            ],
            rows,
        });
    }
    blocks.push(PreviewBlock::note(tr(
        lang,
        "Nothing was saved: it is still encrypted.",
        "No se ha guardado nada: sigue cifrado.",
    )));
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

fn broken(lang: &str) -> String {
    tr(
        lang,
        "The file is damaged or not whole: nothing was saved",
        "El archivo está dañado o incompleto: no se ha guardado nada",
    )
    .into()
}

fn decrypt(path: &Path, mut input: Open, lang: &str) -> Result<PathBuf, String> {
    let fail = |e: io::Error| e.to_string();
    // `letter.pdf.age` gives `letter.pdf`.
    let last = path.with_extension("");
    let (part, file) = Part::new(&last).map_err(fail)?;
    let mut file = BufWriter::new(file);
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = input.read(&mut buf).map_err(|_| broken(lang))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(fail)?;
    }
    file.flush().map_err(fail)?;
    drop(file);
    part.done(last).map_err(fail)
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn act(action: &str, paths: &[PathBuf], password: &str) -> Result<Response, String> {
        run(&Params {
            action: action.into(),
            paths: paths.to_vec(),
            input: Some(password.into()),
            ..Default::default()
        })
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut all: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| name(&e.unwrap().path()))
            .collect();
        all.sort();
        all
    }

    #[test]
    fn a_file_goes_and_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("letter.txt");
        let body = "secret ".repeat(30_000);
        std::fs::write(&file, &body).unwrap();
        assert!(act("encrypt", std::slice::from_ref(&file), "short").is_err());
        act("encrypt", std::slice::from_ref(&file), "a long password").unwrap();
        let locked = dir.path().join("letter.txt.age");
        let bytes = std::fs::read(&locked).unwrap();
        assert!(bytes.starts_with(b"age-encryption.org/v1\n-> scrypt "));
        assert!(!bytes.windows(7).any(|w| w == b"secret "));

        let wrong = act("decrypt", std::slice::from_ref(&locked), "another password").unwrap_err();
        assert_eq!(wrong, "That is not the password");
        act("decrypt", std::slice::from_ref(&locked), "a long password").unwrap();
        // The first one was there, and is not replaced.
        assert_eq!(
            files(dir.path()),
            ["letter (2).txt", "letter.txt", "letter.txt.age"]
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("letter (2).txt")).unwrap(),
            body
        );

        // Cut short, it leaves nothing.
        std::fs::write(&locked, &bytes[..bytes.len() - 100]).unwrap();
        assert!(
            act("decrypt", &[locked], "a long password")
                .unwrap_err()
                .contains("damaged")
        );
        assert_eq!(files(dir.path()).len(), 3);
    }

    #[test]
    fn a_folder_goes_in_a_zip() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("My papers");
        std::fs::create_dir_all(folder.join("in")).unwrap();
        std::fs::write(folder.join("in/a.txt"), "A").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/", folder.join("link")).unwrap();
        let shown = act("encrypt", &[folder], "a long password").unwrap();
        assert_eq!(cfg!(unix), shown.message.unwrap().contains("links"));
        act(
            "decrypt",
            &[dir.path().join("My papers.zip.age")],
            "a long password",
        )
        .unwrap();
        let zip = File::open(dir.path().join("My papers.zip")).unwrap();
        let mut zip = zip::ZipArchive::new(zip).unwrap();
        let mut body = String::new();
        zip.by_name("My papers/in/a.txt")
            .unwrap()
            .read_to_string(&mut body)
            .unwrap();
        assert_eq!(body, "A");
        assert!(zip.by_name("My papers/link").is_err());
    }

    #[test]
    fn what_is_not_age_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.age");
        std::fs::write(&file, "hello").unwrap();
        assert!(
            act("decrypt", &[file], "a long password")
                .unwrap_err()
                .contains("age")
        );
    }

    #[test]
    fn looking_inside_saves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Papers");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("ñ.txt"), "A").unwrap();
        act("encrypt", &[folder], "a long password").unwrap();
        let locked = [dir.path().join("Papers.zip.age")];
        let before = files(dir.path());
        let shown = format!(
            "{:?}",
            act("look", &locked, "a long password").unwrap().blocks
        );
        assert!(
            shown.contains("Papers/ñ.txt") && shown.contains("1 file"),
            "{shown}"
        );
        assert!(act("look", &locked, "another password").is_err());
        assert_eq!(files(dir.path()), before);
    }

    #[test]
    fn only_the_key_it_is_for_opens_it() {
        use age::secrecy::ExposeSecret;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "kiwi").unwrap();
        let with = |key: &str, password: &str| {
            let form = [
                ("key", dir.path().join(key).display().to_string()),
                ("password", password.into()),
            ];
            run(&Params {
                action: "decrypt-key".into(),
                paths: vec![dir.path().join("a.txt.age")],
                form: form
                    .into_iter()
                    .map(|(k, v)| (k.to_owned(), v.into()))
                    .collect(),
                ..Default::default()
            })
        };
        let (mine, other) = (
            age::x25519::Identity::generate(),
            age::x25519::Identity::generate(),
        );
        for (name, id) in [("mine", &mine), ("other", &other)] {
            std::fs::write(dir.path().join(name), id.to_string().expose_secret()).unwrap();
        }
        std::fs::write(
            dir.path().join("ssh"),
            include_str!("../../../e2e/fixtures/ssh.key"),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("ssh.pub"),
            include_str!("../../../e2e/fixtures/ssh.key.pub"),
        )
        .unwrap();
        let people = format!(
            "{}, {}",
            mine.to_public(),
            include_str!("../../../e2e/fixtures/ssh.key.pub")
        );
        assert!(
            act(
                "encrypt-for",
                std::slice::from_ref(&file),
                "ana@example.com"
            )
            .is_err()
        );
        act("encrypt-for", std::slice::from_ref(&file), &people).unwrap();
        with("mine", "").unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a (2).txt")).unwrap(),
            "kiwi"
        );
        with("ssh", "kiwi").unwrap();
        assert!(with("ssh", "").unwrap_err().contains("password"));
        assert!(with("ssh", "lime").is_err());
        assert_eq!(with("other", "").unwrap_err(), "It is not for that key");
        assert!(with("ssh.pub", "").unwrap_err().contains("public"));
        assert!(with("nothing", "").is_err());
        assert!(
            act(
                "decrypt",
                &[dir.path().join("a.txt.age")],
                "a long password"
            )
            .is_err()
        );
    }
}
