//! What can be done with PDFs. The originals are never touched: each tool writes a new
//! file next to them.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ferret_plugin_sdk::{Params, PreviewBlock, Response, free_name, human_size, save_new, tr, trn};
use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{
    Document, EncryptionState, EncryptionVersion, Object, Permissions, SaveOptions, Stream,
    dictionary,
};
use rand::RngExt as _;

use crate::fill::Wrong;
use crate::pages::{self, Builder, inherited};
use crate::shrink;

/// The buttons, as they are in the manifest.
const FOR_ONE: &[&str] = &[
    "signatures",
    "comments",
    "highlight",
    "comment",
    "extract",
    "remove",
    "split",
    "rotate-right",
    "rotate-left",
    "pictures",
    "compress",
    "protect",
    "unlock",
];
const FOR_MANY: &[&str] = &["merge", "rotate-right", "rotate-left", "compress"];
const MAX_SPLIT: usize = 2000;
/// A4, in points.
const PAPER: f32 = 842.0;

pub fn run(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let mut paths = params.paths.clone();
    paths.sort_by(|a, b| natural(&name(a), &name(b)));
    let input = params.input.as_deref().unwrap_or("").trim();
    let one = || match paths.as_slice() {
        [one] => Ok(one.as_path()),
        _ => Err(tr(lang, "Select only one PDF", "Selecciona un solo PDF").to_owned()),
    };
    match params.action.as_str() {
        "tools" => Ok(tools(&paths, params.ferret.can("forms"), lang)),
        "merge" => merge(&paths, lang),
        "extract" => take(one()?, input, true, lang),
        "remove" => take(one()?, input, false, lang),
        "arrange" => arrange(one()?, input, lang),
        "signatures" => signatures(one()?, lang),
        "comments" => {
            let doc = load(one()?, lang)?;
            Ok(Response {
                blocks: crate::comments::list(&doc, lang),
                ..Default::default()
            })
        }
        "highlight" | "comment" => {
            let path = one()?;
            let mut doc = load(path, lang)?;
            let what = if params.action == "comment" {
                crate::comments::note(&mut doc, input, lang)?;
                tr(lang, "with a comment", "con un comentario")
            } else {
                crate::comments::highlight(path, &mut doc, input, lang)?;
                tr(lang, "highlighted", "subrayado")
            };
            let file = beside(path, what);
            write(&mut doc, &file)?;
            Ok(saved(&file, lang))
        }
        "pictures" => pictures(one()?, params),
        "fill" => fill_in(one()?, &params.form, lang),
        "split" => split(one()?, lang),
        "rotate-right" => each(&paths, lang, |p| rotate(p, 90, lang)),
        "rotate-left" => each(&paths, lang, |p| rotate(p, 270, lang)),
        "compress" => compress(&paths, lang),
        "protect" => protect(one()?, input, lang),
        "unlock" => unlock(one()?, input, lang),
        "from-images" => from_images(&paths, lang),
        other => Err(format!("Unknown action: {other}")),
    }
}

/// The documents chosen, in the order they would be merged, and what can be done.
fn tools(paths: &[PathBuf], forms: bool, lang: &str) -> Response {
    let (mut locked, mut signed, mut commented) = (false, false, false);
    let rows = paths.iter().map(|p| {
        let size = std::fs::metadata(p).map_or(0, |m| m.len());
        let pages = match load(p, lang) {
            Ok(doc) => {
                signed = crate::fill::is_signed(&doc);
                commented = crate::comments::any(&doc);
                pages::pages(&doc).len().to_string()
            }
            Err(Failure::Locked(_)) => {
                locked = true;
                tr(lang, "password", "con contraseña").to_owned()
            }
            Err(Failure::Other(_)) => tr(lang, "damaged", "dañado").to_owned(),
        };
        vec![name(p), pages, human_size(size)]
    });
    let rows: Vec<Vec<String>> = rows.collect();
    let many = paths.len() > 1;
    let table = PreviewBlock::Table {
        title: None,
        headers: [
            ("Document", "Documento"),
            ("Pages", "Páginas"),
            ("Size", "Tamaño"),
        ]
        .map(|(en, es)| tr(lang, en, es).to_owned())
        .to_vec(),
        rows,
    };
    let note = if many {
        tr(
            lang,
            "They are merged in this order, by name. Each tool saves a new file next to the original, which is not changed.",
            "Se unen en este orden, por nombre. Cada herramienta guarda un archivo nuevo junto al original, que no cambia.",
        )
    } else {
        tr(
            lang,
            "Each tool saves a new file next to the original, which is not changed. To merge, select several PDFs first.",
            "Cada herramienta guarda un archivo nuevo junto al original, que no cambia. Para unir, selecciona antes varios PDF.",
        )
    };
    let actions = match (many, locked) {
        (true, _) => FOR_MANY.to_vec(),
        (false, true) => vec!["unlock"],
        (false, false) => FOR_ONE
            .iter()
            .copied()
            .filter(|a| match *a {
                "unlock" => false,
                "signatures" => signed,
                "comments" => commented,
                // It asks with a form.
                "pictures" => forms,
                _ => true,
            })
            .collect(),
    };
    Response {
        blocks: vec![table, PreviewBlock::note(note)],
        actions: actions.into_iter().map(ToOwned::to_owned).collect(),
        ..Default::default()
    }
}

enum Failure {
    Locked(String),
    Other(String),
}

impl From<Failure> for String {
    fn from(f: Failure) -> Self {
        match f {
            Failure::Locked(e) | Failure::Other(e) => e,
        }
    }
}

fn load(path: &Path, lang: &str) -> Result<Document, Failure> {
    let doc = Document::load(path).map_err(|e| Failure::Other(format!("{}: {e}", name(path))))?;
    // One that opens but whose author does not let it be changed counts too.
    if doc.is_encrypted() || doc.was_encrypted() {
        let why = tr(
            lang,
            "it is protected. Remove its password first",
            "está protegido. Quítale antes la contraseña",
        );
        return Err(Failure::Locked(format!("{}: {why}", name(path))));
    }
    if doc.page_iter().next().is_none() {
        let why = tr(
            lang,
            "it has no pages, or is damaged",
            "no tiene páginas, o está dañado",
        );
        return Err(Failure::Other(format!("{}: {why}", name(path))));
    }
    Ok(doc)
}

/// `folder/name (what).pdf`, not taken.
fn beside(path: &Path, what: &str) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    free_name(&path.with_file_name(format!("{stem} ({what}).pdf")))
}

fn write(doc: &mut Document, path: &Path) -> Result<u64, String> {
    // Without it, some readers show the old title of another file.
    let options = SaveOptions::builder()
        .use_object_streams(true)
        .use_xref_streams(true)
        .compression_level(9)
        .build();
    let mut bytes = Vec::new();
    doc.save_with_options(&mut bytes, options)
        .map_err(|e| format!("{}: {e}", name(path)))?;
    save_new(path, &bytes)?;
    Ok(bytes.len() as u64)
}

fn saved(path: &Path, lang: &str) -> Response {
    done(format!(
        "{} {}",
        tr(lang, "Saved as", "Guardado como"),
        name(path)
    ))
}

fn done(message: String) -> Response {
    Response {
        message: Some(message),
        refresh: true,
        ..Default::default()
    }
}

/// Does the same to each one, and says how many.
fn each(
    paths: &[PathBuf],
    lang: &str,
    act: impl Fn(&Path) -> Result<PathBuf, String>,
) -> Result<Response, String> {
    let mut last = None;
    for path in paths {
        last = Some(act(path)?);
    }
    match (paths.len(), last) {
        (1, Some(path)) => Ok(saved(&path, lang)),
        (n, _) => Ok(done(trn(
            lang,
            n,
            ("new PDF", "new PDFs"),
            ("PDF nuevo", "PDF nuevos"),
        ))),
    }
}

fn merge(paths: &[PathBuf], lang: &str) -> Result<Response, String> {
    let [first, _, ..] = paths else {
        return Err(tr(lang, "Select two or more PDFs", "Selecciona dos PDF o más").into());
    };
    let mut out = Builder::new();
    let mut count = 0;
    for path in paths {
        let doc = load(path, lang)?;
        let pages = pages::pages(&doc);
        count += pages.len();
        let title = path.file_stem().unwrap_or_default().to_string_lossy();
        out.add(&doc, &pages, Some(&title))?;
    }
    let file = beside(first, tr(lang, "merged", "unido"));
    write(&mut out.finish(), &file)?;
    let pages = trn(lang, count, ("page", "pages"), ("página", "páginas"));
    Ok(done(format!(
        "{} {} ({pages})",
        tr(lang, "Saved as", "Guardado como"),
        name(&file)
    )))
}

/// Keeps the pages written, or all but them.
fn take(path: &Path, input: &str, keep: bool, lang: &str) -> Result<Response, String> {
    let doc = load(path, lang)?;
    let all = pages::pages(&doc);
    let total = all.len();
    let numbers = pages::parse(input, total).ok_or_else(|| match lang {
        "es" => format!("Páginas no válidas. Escribe algo como 1-3, 5 (hay {total})"),
        _ => format!("Those pages are not valid. Write something like 1-3, 5 (there are {total})"),
    })?;
    let chosen: Vec<_> = if keep {
        numbers.iter().map(|n| all[n - 1]).collect()
    } else {
        let rest = (1..=total).filter(|n| !numbers.contains(n));
        rest.map(|n| all[n - 1]).collect()
    };
    if chosen.is_empty() {
        return Err(tr(lang, "No page would be left", "No quedaría ninguna página").into());
    }
    let mut out = Builder::new();
    out.add(&doc, &chosen, None)?;
    let what = if keep {
        let numbers: String = input
            .chars()
            .filter(|c| !c.is_whitespace())
            .take(30)
            .collect();
        format!(
            "{} {}",
            tr(lang, "pages", "páginas"),
            numbers.replace(';', ",")
        )
    } else {
        tr(lang, "fewer pages", "sin páginas").to_owned()
    };
    let file = beside(path, &what);
    write(&mut out.finish(), &file)?;
    Ok(saved(&file, lang))
}

/// The pages in the order chosen in the window of Ferret: `3,1-2@90` is the third page, and
/// the first two turned to the right.
fn arrange(path: &Path, input: &str, lang: &str) -> Result<Response, String> {
    let doc = load(path, lang)?;
    let all = pages::pages(&doc);
    let mut chosen = Vec::new();
    let mut turns = Vec::new();
    for item in input.split(',') {
        let (numbers, turn) = item.split_once('@').unwrap_or((item, "0"));
        let turn = turn.parse().ok().filter(|t: &i64| t % 90 == 0);
        let numbers = pages::parse(numbers, all.len());
        let (Some(numbers), Some(turn)) = (numbers, turn) else {
            let why = tr(
                lang,
                "The document has changed. Open it again",
                "El documento ha cambiado. Ábrelo otra vez",
            );
            return Err(why.into());
        };
        turns.resize(turns.len() + numbers.len(), turn);
        chosen.extend(numbers.iter().map(|n| all[n - 1]));
    }
    let mut out = Builder::new();
    out.add(&doc, &chosen, Some(""))?;
    let mut new = out.finish();
    for (page, turn) in pages::pages(&new).into_iter().zip(turns) {
        turn_page(&mut new, page, turn);
    }
    let file = beside(path, tr(lang, "arranged", "ordenado"));
    write(&mut new, &file)?;
    Ok(saved(&file, lang))
}

fn signatures(path: &Path, lang: &str) -> Result<Response, String> {
    let doc = load(path, lang)?;
    let file = std::fs::read(path).map_err(|e| format!("{}: {e}", name(path)))?;
    let blocks = crate::signed::report(&doc, &file, lang);
    let none = || tr(lang, "Nobody has signed it", "Nadie lo ha firmado");
    Ok(Response {
        blocks: blocks.unwrap_or_else(|| vec![PreviewBlock::text(none())]),
        ..Default::default()
    })
}

/// The pages as pictures: a file, or a folder with several.
fn pictures(path: &Path, params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let doc = crate::view::Open::new(path, lang)?;
    let total = doc.len();
    let ranges = params.form.get("pages").and_then(|p| p.as_array());
    let mut pages: Vec<usize> = Vec::new();
    for range in ranges.into_iter().flatten() {
        let end = |i: usize| range.get(i).and_then(serde_json::Value::as_u64);
        let first = end(0).unwrap_or(1) as usize;
        let last = end(1).map_or(total, |n| n as usize);
        if first < 1 || last > total || first > last {
            return Err(match lang {
                "es" => format!("Páginas no válidas: hay {total}"),
                _ => format!("Those pages are not valid: there are {total}"),
            });
        }
        pages.extend(first..=last);
    }
    if pages.is_empty() {
        pages = (1..=total).collect();
    }
    pages.sort_unstable();
    pages.dedup();
    if pages.len() > MAX_SPLIT {
        return Err(match lang {
            "es" => format!("Son más de {MAX_SPLIT} páginas: elige menos"),
            _ => format!("There are more than {MAX_SPLIT} pages: choose fewer"),
        });
    }
    let text = |key: &str| params.form.get(key).and_then(|v| v.as_str());
    let jpeg = text("format") == Some("jpg");
    let dpi: f32 = text("size").and_then(|s| s.parse().ok()).unwrap_or(150.0);
    let extension = if jpeg { "jpg" } else { "png" };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let word = tr(lang, "page", "página");
    let digits = total.to_string().len();
    let file_of = |page: usize| format!("{stem} {word} {page:0digits$}.{extension}");
    let draw = |page: usize| -> Result<Vec<u8>, String> {
        let picture = doc.at_dpi(page, dpi.clamp(20.0, 600.0))?;
        let mut out = std::io::Cursor::new(Vec::new());
        let done = if jpeg {
            let rgb = image::DynamicImage::ImageRgba8(picture).into_rgb8();
            rgb.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut out, 90,
            ))
        } else {
            picture.write_to(&mut out, image::ImageFormat::Png)
        };
        done.map_err(|e| e.to_string())?;
        Ok(out.into_inner())
    };
    if let [one] = pages[..] {
        let file = free_name(&path.with_file_name(file_of(one)));
        save_new(&file, &draw(one)?)?;
        return Ok(saved(&file, lang));
    }
    let what = tr(lang, "pictures", "imágenes");
    let folder = free_name(&path.with_file_name(format!("{stem} ({what})")));
    std::fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    // Several at once, without filling the memory.
    let workers = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .clamp(1, 4);
    let many = pages.len();
    for (i, some) in pages.chunks(workers).enumerate() {
        let done = i * workers;
        params
            .ferret
            .progress(Some(done as f32 / many as f32), &format!("{done} / {many}"));
        std::thread::scope(|scope| {
            let (draw, file_of, folder) = (&draw, &file_of, &folder);
            let jobs: Vec<_> = some
                .iter()
                .map(|page| {
                    scope.spawn(move || save_new(&folder.join(file_of(*page)), &draw(*page)?))
                })
                .collect();
            jobs.into_iter()
                .try_for_each(|j| j.join().map_err(|_| "Cannot draw a page".to_owned())?)
        })?;
    }
    let files = trn(lang, many, ("picture", "pictures"), ("imagen", "imágenes"));
    Ok(done(format!(
        "{files} {} {}",
        tr(lang, "in", "en"),
        name(&folder)
    )))
}

/// What was written in the form, in a copy.
fn fill_in(
    path: &Path,
    values: &std::collections::BTreeMap<String, serde_json::Value>,
    lang: &str,
) -> Result<Response, String> {
    let mut doc = load(path, lang)?;
    let signed = crate::fill::is_signed(&doc);
    let foreign = crate::fill::write(&mut doc, values).map_err(|e| match (e, lang) {
        (Wrong::Gone, _) => tr(
            lang,
            "The document has changed. Open it again",
            "El documento ha cambiado. Ábrelo otra vez",
        )
        .to_owned(),
        (Wrong::Value(label), "es") => format!("«{label}» no admite eso"),
        (Wrong::Value(label), _) => format!("\"{label}\" does not take that"),
    })?;
    let file = beside(path, tr(lang, "filled in", "rellenado"));
    write(&mut doc, &file)?;
    let mut done = saved(&file, lang);
    let more = [
        (
            signed,
            "The copy is not signed any more",
            "La copia ya no está firmada",
        ),
        (
            foreign,
            "Some letters are only seen in other PDF readers",
            "Algunas letras solo se ven en otros lectores de PDF",
        ),
    ];
    for (_, en, es) in more.into_iter().filter(|(on, ..)| *on) {
        if let Some(message) = &mut done.message {
            message.push_str(". ");
            message.push_str(tr(lang, en, es));
        }
    }
    Ok(done)
}

/// A folder with a file for each page.
fn split(path: &Path, lang: &str) -> Result<Response, String> {
    let doc = load(path, lang)?;
    let all = pages::pages(&doc);
    if all.len() < 2 {
        return Err(tr(lang, "It has only one page", "Solo tiene una página").into());
    }
    if all.len() > MAX_SPLIT {
        return Err(match lang {
            "es" => format!("Tiene más de {MAX_SPLIT} páginas"),
            _ => format!("It has more than {MAX_SPLIT} pages"),
        });
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let folder =
        free_name(&path.with_file_name(format!("{stem} ({})", tr(lang, "pages", "páginas"))));
    std::fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let digits = all.len().to_string().len();
    for (i, page) in all.iter().enumerate() {
        let mut out = Builder::new();
        out.add(&doc, &[*page], None)?;
        write(
            &mut out.finish(),
            &folder.join(format!("{stem} {:0digits$}.pdf", i + 1)),
        )?;
    }
    let files = trn(lang, all.len(), ("file", "files"), ("archivo", "archivos"));
    Ok(done(format!(
        "{files} {} {}",
        tr(lang, "in", "en"),
        name(&folder)
    )))
}

fn rotate(path: &Path, degrees: i64, lang: &str) -> Result<PathBuf, String> {
    let mut doc = load(path, lang)?;
    for page in pages::pages(&doc) {
        turn_page(&mut doc, page, degrees);
    }
    let file = beside(path, tr(lang, "rotated", "girado"));
    write(&mut doc, &file)?;
    Ok(file)
}

/// More to the right than it was.
fn turn_page(doc: &mut Document, page: lopdf::ObjectId, degrees: i64) {
    let now = inherited(doc, page, b"Rotate")
        .and_then(|r| doc.dereference(&r).ok()?.1.as_i64().ok())
        .unwrap_or(0);
    if degrees != 0
        && let Ok(page) = doc.get_dictionary_mut(page)
    {
        page.set("Rotate", (now + degrees).rem_euclid(360));
    }
}

fn compress(paths: &[PathBuf], lang: &str) -> Result<Response, String> {
    let (mut before, mut after, mut count) = (0, 0, 0);
    let mut last = PathBuf::new();
    for path in paths {
        let mut doc = load(path, lang)?;
        shrink::shrink(&mut doc);
        let file = beside(path, tr(lang, "compressed", "comprimido"));
        let old = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
        let new = write(&mut doc, &file)?;
        if new * 100 > old * 97 {
            // The file just written, which is of no use.
            let _ = std::fs::remove_file(&file);
            continue;
        }
        (before, after, count, last) = (before + old, after + new, count + 1, file);
    }
    if count == 0 {
        let why = tr(
            lang,
            "Already as small as it can be: nothing was saved",
            "Ya ocupa lo mínimo: no se ha guardado nada",
        );
        return Ok(done(why.into()));
    }
    let less = 100 - after * 100 / before.max(1);
    let files = match count {
        1 => name(&last),
        n => trn(
            lang,
            n,
            ("new PDF", "new PDFs"),
            ("PDF nuevo", "PDF nuevos"),
        ),
    };
    Ok(done(format!(
        "{files}: {} → {} (−{less} %)",
        human_size(before),
        human_size(after)
    )))
}

fn protect(path: &Path, password: &str, lang: &str) -> Result<Response, String> {
    let mut doc = load(path, lang)?;
    let fail = |e: lopdf::Error| format!("{}: {e}", name(path));
    let mut rng = rand::rng();
    let key: [u8; 32] = rng.random();
    // Only the password chosen opens it. The owner's, that nobody asks for, is random:
    // it must not be an easier way in.
    let owner: [u8; 24] = rng.random();
    let owner: String = owner.iter().map(|b| format!("{b:02x}")).collect();
    let id = || {
        Object::String(
            rand::rng().random::<[u8; 16]>().to_vec(),
            lopdf::StringFormat::Hexadecimal,
        )
    };
    if !doc.trailer.has(b"ID") {
        doc.trailer.set("ID", vec![id(), id()]);
    }
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: [(b"StdCF".to_vec(), filter)].into(),
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: &owner,
        user_password: password,
        permissions: Permissions::all(),
    })
    .map_err(fail)?;
    doc.version = "1.7".into();
    doc.encrypt(&state).map_err(fail)?;
    let file = beside(path, tr(lang, "protected", "protegido"));
    let mut bytes = Vec::new();
    // Packed objects would have to be encrypted in another way.
    doc.save_to(&mut bytes)
        .map_err(|e| format!("{}: {e}", name(path)))?;
    save_new(&file, &bytes)?;
    Ok(saved(&file, lang))
}

fn unlock(path: &Path, password: &str, lang: &str) -> Result<Response, String> {
    let wrong = || tr(lang, "That is not the password", "Esa no es la contraseña").to_owned();
    let mut doc = Document::load_with_password(path, password).map_err(|_| wrong())?;
    if doc.is_encrypted() {
        return Err(wrong());
    }
    let Some(state) = doc.encryption_state.take() else {
        return Err(tr(lang, "It has no password", "No tiene contraseña").into());
    };
    // One that opens without a password was opened whatever was written. Only the one of
    // its author lifts what it forbids.
    let mut lock = Document::new();
    let encrypted = state.encode().map_err(|_| wrong())?;
    let encrypted = lock.add_object(encrypted);
    lock.trailer.set("Encrypt", encrypted);
    if let Ok(id) = doc.trailer.get(b"ID") {
        lock.trailer.set("ID", id.clone());
    }
    lock.authenticate_password(password).map_err(|_| wrong())?;
    let file = beside(path, tr(lang, "no password", "sin contraseña"));
    write(&mut doc, &file)?;
    Ok(saved(&file, lang))
}

/// A page for each picture, as large as an A4 allows.
fn from_images(paths: &[PathBuf], lang: &str) -> Result<Response, String> {
    let first = paths.first().ok_or("No files")?;
    let mut doc = Document::with_version("1.7");
    let pages = doc.new_object_id();
    let mut kids = Vec::new();
    for path in paths {
        let (picture, turned) = picture(path)?;
        let size = |key: &[u8]| picture.dict.get(key).and_then(Object::as_i64).unwrap_or(1) as f32;
        let (w, h) = (size(b"Width"), size(b"Height"));
        let scale = PAPER / w.max(h);
        let (w, h) = (w * scale, h * scale);
        let picture = doc.add_object(picture);
        let draw = format!("q {w} 0 0 {h} 0 0 cm /P Do Q");
        let draw = doc.add_object(Stream::new(dictionary! {}, draw.into_bytes()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages,
            "MediaBox" => vec![0.into(), 0.into(), w.into(), h.into()],
            "Rotate" => turned,
            "Resources" => dictionary! { "XObject" => dictionary! { "P" => picture } },
            "Contents" => draw,
        });
        kids.push(Object::Reference(page));
    }
    let count = kids.len() as i64;
    let all = dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count };
    doc.objects.insert(pages, Object::Dictionary(all));
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    doc.trailer.set("Root", catalog);
    doc.compress();
    let file = free_name(&first.with_extension("pdf"));
    write(&mut doc, &file)?;
    Ok(saved(&file, lang))
}

/// A picture to put in a page, and how much the page has to be turned. A photo goes in
/// as it is, without losing anything.
fn picture(path: &Path) -> Result<(Stream, i64), String> {
    use image::metadata::Orientation;
    use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageFormat, ImageReader};
    let fail = |e: String| format!("{}: {e}", name(path));
    let bytes = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
    let reader = ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| fail(e.to_string()))?;
    let format = reader.format();
    let mut decoder = reader.into_decoder().map_err(|e| fail(e.to_string()))?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > 120_000_000 {
        return Err(fail("the picture is too large".into()));
    }
    let orientation = decoder.orientation().map_err(|e| fail(e.to_string()))?;
    let turned = match orientation {
        Orientation::NoTransforms => Some(0),
        Orientation::Rotate90 => Some(90),
        Orientation::Rotate180 => Some(180),
        Orientation::Rotate270 => Some(270),
        _ => None,
    };
    let dict = |w: u32, h: u32, space: &str| {
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => i64::from(w),
            "Height" => i64::from(h),
            "ColorSpace" => space,
            "BitsPerComponent" => 8,
        }
    };
    let space = match decoder.original_color_type() {
        ExtendedColorType::Rgb8 => Some("DeviceRGB"),
        ExtendedColorType::L8 => Some("DeviceGray"),
        _ => None,
    };
    if let (Some(ImageFormat::Jpeg), Some(turned), Some(space)) = (format, turned, space) {
        let mut dict = dict(w, h, space);
        dict.set("Filter", "DCTDecode");
        drop(decoder);
        return Ok((Stream::new(dict, bytes).with_compression(false), turned));
    }
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| fail(e.to_string()))?;
    img.apply_orientation(orientation);
    let gray = !img.color().has_color() && !img.color().has_alpha();
    let (w, h) = (img.width(), img.height());
    if gray {
        return Ok((
            Stream::new(dict(w, h, "DeviceGray"), img.into_luma8().into_raw()),
            0,
        ));
    }
    // What is see-through is the white of the paper.
    let rgba = img.into_rgba8();
    let rgb = rgba.pixels().flat_map(|p| {
        let [r, g, b, a] = p.0.map(u32::from);
        [r, g, b].map(|c| ((c * a + 255 * (255 - a)) / 255) as u8)
    });
    let rgb = rgb.collect();
    Ok((Stream::new(dict(w, h, "DeviceRGB"), rgb), 0))
}

pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// `2.pdf` before `10.pdf`.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |s: &str| {
        let mut out: Vec<(u8, u64, String)> = Vec::new();
        for c in s.to_lowercase().chars() {
            match (c.to_digit(10), out.last_mut()) {
                (Some(d), Some((0, n, _))) => {
                    *n = n.saturating_mul(10).saturating_add(u64::from(d))
                }
                (Some(d), _) => out.push((0, u64::from(d), String::new())),
                (None, Some((1, _, text))) => text.push(c),
                (None, _) => out.push((1, 0, c.to_string())),
            }
        }
        out
    };
    key(a).cmp(&key(b)).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::StringFormat;

    /// Pages 100, 101… points wide, with a link from each one to the first.
    fn sample(dir: &Path, file: &str, pages: i64) -> PathBuf {
        let mut doc = Document::with_version("1.4");
        let tree = doc.new_object_id();
        let ids: Vec<_> = (0..pages).map(|_| doc.new_object_id()).collect();
        let field = doc.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "V" => Object::string_literal("hi"),
            "T" => Object::string_literal("name"), "Rect" => vec![0.into(), 0.into(), 9.into(), 9.into()],
        });
        for (i, id) in ids.iter().enumerate() {
            let draw = Stream::new(dictionary! {}, b"0 0 1 rg 0 0 50 50 re f".to_vec());
            let draw = doc.add_object(draw);
            let link = dictionary! {
                "Type" => "Annot", "Subtype" => "Link", "Dest" => vec![ids[0].into(), "Fit".into()],
                "Rect" => vec![0.into(), 0.into(), 9.into(), 9.into()],
            };
            let page = dictionary! {
                "Type" => "Page", "Parent" => tree, "Contents" => draw,
                "MediaBox" => vec![0.into(), 0.into(), (100 + i as i64).into(), 200.into()],
                "Annots" => vec![link.into(), field.into()],
            };
            doc.objects.insert(*id, page.into());
        }
        let kids: Vec<Object> = ids.iter().map(|i| (*i).into()).collect();
        // Inherited by all.
        let all =
            dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => pages, "Rotate" => 90 };
        doc.objects.insert(tree, all.into());
        let root = doc.new_object_id();
        let mark = doc.add_object(dictionary! {
            "Title" => Object::string_literal("Start"), "Parent" => root, "Dest" => vec![ids[0].into(), "Fit".into()],
        });
        let outline = dictionary! { "First" => mark, "Last" => mark, "Count" => 1 };
        doc.objects.insert(root, outline.into());
        let catalog = doc.add_object(dictionary! {
            "Type" => "Catalog", "Pages" => tree, "Outlines" => root,
            "AcroForm" => dictionary! { "Fields" => vec![field.into()] },
        });
        doc.trailer.set("Root", catalog);
        let path = dir.join(file);
        doc.save(&path).unwrap();
        path
    }

    fn act(action: &str, paths: &[&Path], input: &str) -> Result<Response, String> {
        let mut params = Params {
            action: action.into(),
            paths: paths.iter().map(|p| p.to_path_buf()).collect(),
            input: Some(input.into()),
            ..Default::default()
        };
        params.ferret.language = "en".into();
        run(&params)
    }

    #[test]
    fn what_can_be_done_with_a_signed_one() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = sample(dir.path(), "a.pdf", 1);
        let has = |r: &Response, what: &str| r.actions.iter().any(|a| a == what);
        let tools = act("tools", &[&pdf], "").unwrap();
        assert!(!has(&tools, "signatures") && !has(&tools, "pictures"));
        let none = act("signatures", &[&pdf], "").unwrap();
        assert!(format!("{:?}", none.blocks).contains("Nobody"));
    }

    /// Width and turn of each page, as another program reads them.
    fn widths(path: &Path) -> Vec<i64> {
        // It can be shown, too.
        let shown = crate::render(path, "en").unwrap();
        for f in &shown.frames {
            std::fs::remove_file(&f.path).unwrap();
        }
        let doc = Document::load(path).unwrap();
        let ids = pages::pages(&doc);
        assert_eq!(ids.len(), shown.total_pages.unwrap() as usize);
        let width = |p| {
            inherited(&doc, p, b"MediaBox").unwrap().as_array().unwrap()[2]
                .as_i64()
                .unwrap()
        };
        ids.into_iter().map(width).collect()
    }

    #[test]
    fn merge_in_order_with_bookmarks_and_forms() {
        let dir = tempfile::tempdir().unwrap();
        let ten = sample(dir.path(), "part 10.pdf", 2);
        let two = sample(dir.path(), "part 2.pdf", 3);
        assert!(act("merge", &[&two], "").is_err());
        let before = std::fs::read(&ten).unwrap();
        let r = act("merge", &[&ten, &two], "").unwrap();
        assert_eq!(r.message.unwrap(), "Saved as part 2 (merged).pdf (5 pages)");
        assert_eq!(std::fs::read(&ten).unwrap(), before);
        let file = dir.path().join("part 2 (merged).pdf");
        assert_eq!(widths(&file), [100, 101, 102, 100, 101]);
        let doc = Document::load(&file).unwrap();
        let catalog = doc.catalog().unwrap();
        let root = doc
            .get_dictionary(catalog.get(b"Outlines").unwrap().as_reference().unwrap())
            .unwrap();
        let chapter = doc
            .get_dictionary(root.get(b"First").unwrap().as_reference().unwrap())
            .unwrap();
        let mark = doc
            .get_dictionary(chapter.get(b"First").unwrap().as_reference().unwrap())
            .unwrap();
        assert_eq!(mark.get(b"Title").unwrap().as_str().unwrap(), b"Start");
        assert_eq!(mark.get(b"Parent").unwrap(), root.get(b"First").unwrap());
        let form = catalog.get(b"AcroForm").unwrap().as_dict().unwrap();
        let fields = form.get(b"Fields").unwrap().as_array().unwrap();
        let names: Vec<_> = fields
            .iter()
            .map(|f| {
                doc.get_dictionary(f.as_reference().unwrap())
                    .unwrap()
                    .get(b"T")
                    .unwrap()
                    .clone()
            })
            .collect();
        let name = |s: &str| Object::String(s.into(), StringFormat::Literal);
        assert_eq!(names, [name("name"), name("name_2")]);
    }

    #[test]
    fn extract_remove_and_split() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = sample(dir.path(), "a.pdf", 12);
        act("extract", &[&pdf], "3, 1-2").unwrap();
        let file = dir.path().join("a (pages 3,1-2).pdf");
        assert_eq!(widths(&file), [102, 100, 101]);
        // They were turned by their parent.
        let doc = Document::load(&file).unwrap();
        let page = doc.get_dictionary(pages::pages(&doc)[0]).unwrap();
        assert_eq!(page.get(b"Rotate").unwrap().as_i64().unwrap(), 90);
        act("extract", &[&pdf], "2").unwrap();
        // Its link was to a page that is not there, and nothing of the others is.
        let one = Document::load(dir.path().join("a (pages 2).pdf")).unwrap();
        assert!(one.objects.len() < 9, "{}", one.objects.len());
        act("remove", &[&pdf], "2-").unwrap();
        assert_eq!(widths(&dir.path().join("a (fewer pages).pdf")), [100]);
        assert!(
            act("remove", &[&pdf], "1-12")
                .unwrap_err()
                .contains("No page")
        );
        assert!(
            act("extract", &[&pdf], "13")
                .unwrap_err()
                .contains("there are 12")
        );
        act("split", &[&pdf], "").unwrap();
        let folder = dir.path().join("a (pages)");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 12);
        assert_eq!(widths(&folder.join("a 03.pdf")), [102]);
    }

    #[test]
    fn pages_as_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = sample(dir.path(), "a.pdf", 12);
        let act = |form: serde_json::Value| {
            let mut params = Params {
                action: "pictures".into(),
                paths: vec![pdf.clone()],
                form: serde_json::from_value(form).unwrap(),
                ..Default::default()
            };
            params.ferret.language = "en".into();
            run(&params).map(|r| r.message.unwrap())
        };
        let one = act(serde_json::json!({"pages": [[2, 2]], "format": "jpg", "size": "72"}));
        assert_eq!(one.unwrap(), "Saved as a page 02.jpg");
        // The page is turned.
        let size = image::image_dimensions(dir.path().join("a page 02.jpg")).unwrap();
        assert_eq!(size, (200, 101));
        let some =
            act(serde_json::json!({"pages": [[11, null], [1, 1]], "format": "png", "size": "144"}));
        assert_eq!(some.unwrap(), "3 pictures in a (pictures)");
        let made = dir.path().join("a (pictures)");
        assert_eq!(std::fs::read_dir(&made).unwrap().count(), 3);
        let size = image::image_dimensions(made.join("a page 12.png")).unwrap();
        assert_eq!(size, (400, 222));
        assert!(act(serde_json::json!({"pages": [[13, 13]]})).is_err());
    }

    #[test]
    fn pages_in_the_order_of_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = sample(dir.path(), "a.pdf", 5);
        // A link by name, as those of LaTeX, and a bookmark: they go on going to their page.
        let mut doc = Document::load(&pdf).unwrap();
        let first = pages::pages(&doc)[0];
        let names = dictionary! { "Names" => vec![
            Object::string_literal("start"), vec![first.into(), "Fit".into()].into(),
        ] };
        let names = dictionary! { "Dests" => names };
        doc.catalog_mut().unwrap().set("Names", names);
        doc.save(&pdf).unwrap();
        let r = act("arrange", &[&pdf], "5,1-2@90,4").unwrap();
        assert_eq!(r.message.unwrap(), "Saved as a (arranged).pdf");
        let file = dir.path().join("a (arranged).pdf");
        assert_eq!(widths(&file), [104, 100, 101, 103]);
        let doc = Document::load(&file).unwrap();
        let ids = pages::pages(&doc);
        let turn = |i: usize| {
            inherited(&doc, ids[i], b"Rotate")
                .unwrap()
                .as_i64()
                .unwrap()
        };
        // All of them were turned 90 by their parent.
        assert_eq!([turn(0), turn(1), turn(2), turn(3)], [90, 180, 180, 90]);
        let catalog = doc.catalog().unwrap();
        let place = catalog.get(b"Names").unwrap().as_dict().unwrap();
        let place = place.get(b"Dests").unwrap().as_dict().unwrap();
        let place = place.get(b"Names").unwrap().as_array().unwrap()[1]
            .as_array()
            .unwrap();
        assert_eq!(place[0].as_reference().unwrap(), ids[1]);
        let marks = catalog.get(b"Outlines").unwrap().as_reference().unwrap();
        let mark = doc.get_dictionary(marks).unwrap().get(b"First").unwrap();
        let mark = doc.get_dictionary(mark.as_reference().unwrap()).unwrap();
        assert_eq!(mark.get(b"Title").unwrap().as_str().unwrap(), b"Start");
        for bad in ["", "6", "1@45", "1@x"] {
            assert!(act("arrange", &[&pdf], bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn turn() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = sample(dir.path(), "a.pdf", 1);
        for (action, file, turn) in [
            ("rotate-right", "a (rotated).pdf", 180),
            ("rotate-left", "a (rotated) (2).pdf", 0),
        ] {
            act(action, &[&pdf], "").unwrap();
            let doc = Document::load(dir.path().join(file)).unwrap();
            let page = doc.get_dictionary(pages::pages(&doc)[0]).unwrap();
            assert_eq!(page.get(b"Rotate").unwrap().as_i64().unwrap(), turn);
        }
    }

    #[test]
    fn a_password_and_back() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = sample(dir.path(), "a.pdf", 2);
        act("protect", &[&pdf], "señal 1").unwrap();
        let file = dir.path().join("a (protected).pdf");
        assert!(crate::render(&file, "en").unwrap_err().contains("password"));
        assert!(
            act("rotate-left", &[&file], "")
                .unwrap_err()
                .contains("protected")
        );
        let window = act("tools", &[&file], "").unwrap();
        assert_eq!(window.actions, ["unlock"]);
        assert!(
            act("unlock", &[&file], "other")
                .unwrap_err()
                .contains("not the password")
        );
        assert!(
            act("unlock", &[&pdf], "x")
                .unwrap_err()
                .contains("has no password")
        );
        act("unlock", &[&file], "señal 1").unwrap();
        assert_eq!(
            widths(&dir.path().join("a (protected) (no password).pdf")),
            [100, 101]
        );
    }

    #[test]
    fn only_its_author_lifts_what_it_forbids() {
        let dir = tempfile::tempdir().unwrap();
        let mut doc = Document::load(sample(dir.path(), "a.pdf", 1)).unwrap();
        let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
        let state = EncryptionState::try_from(EncryptionVersion::V5 {
            encrypt_metadata: true,
            crypt_filters: [(b"StdCF".to_vec(), filter)].into(),
            file_encryption_key: &[7; 32],
            stream_filter: b"StdCF".to_vec(),
            string_filter: b"StdCF".to_vec(),
            owner_password: "boss",
            user_password: "",
            permissions: Permissions::empty(),
        });
        doc.trailer.set(
            "ID",
            vec![Object::string_literal("a"), Object::string_literal("a")],
        );
        doc.encrypt(&state.unwrap()).unwrap();
        let file = dir.path().join("b.pdf");
        doc.save(&file).unwrap();
        assert!(
            act("compress", &[&file], "")
                .unwrap_err()
                .contains("protected")
        );
        assert!(act("unlock", &[&file], "guess").is_err());
        act("unlock", &[&file], "boss").unwrap();
    }

    #[test]
    fn pictures_to_pdf_and_smaller() {
        let dir = tempfile::tempdir().unwrap();
        // A photo of 3000 × 2000: noise over a gradient.
        let photo = image::RgbImage::from_fn(3000, 2000, |x, y| {
            let n = (x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)) % 23;
            image::Rgb([(x / 12) as u8, (y / 8) as u8, (90 + n) as u8])
        });
        let jpg = dir.path().join("b.jpg");
        photo.save(&jpg).unwrap();
        let png = dir.path().join("a.png");
        image::RgbaImage::from_pixel(20, 40, image::Rgba([255, 0, 0, 0]))
            .save(&png)
            .unwrap();
        act("from-images", &[&jpg, &png], "").unwrap();
        let pdf = dir.path().join("a.pdf");
        let shown = crate::render(&pdf, "en").unwrap();
        // The one that is see-through is white, and each page is as its picture.
        let first = image::open(&shown.frames[0].path).unwrap().into_rgb8();
        assert_eq!(first.get_pixel(50, 50).0, [255; 3]);
        assert!(first.height() > first.width());
        let second = image::open(&shown.frames[1].path).unwrap().into_rgb8();
        assert!(second.width() > second.height());
        let r = act("compress", &[&pdf], "").unwrap();
        assert!(r.message.unwrap().contains("a (compressed).pdf: "));
        let small = dir.path().join("a (compressed).pdf");
        assert!(small.metadata().unwrap().len() * 2 < pdf.metadata().unwrap().len());
        let again = crate::render(&small, "en").unwrap();
        let after = image::open(&again.frames[1].path).unwrap().into_rgb8();
        let (w, h) = (after.width(), after.height());
        for (x, y) in [(w / 5, h / 5), (w / 2, h / 2), (w - 9, h - 9)] {
            let (a, b) = (second.get_pixel(x, y).0, after.get_pixel(x, y).0);
            assert!(
                a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 25),
                "{a:?} {b:?}"
            );
        }
        for f in shown.frames.iter().chain(&again.frames) {
            std::fs::remove_file(&f.path).unwrap();
        }
        // Nothing is left when there is nothing to gain.
        let r = act("compress", &[&small], "").unwrap();
        assert!(r.message.unwrap().starts_with("Already"));
        assert!(!dir.path().join("a (compressed) (compressed).pdf").exists());
    }

    #[test]
    fn numbers_in_names() {
        let mut names = ["b", "Page 10", "page 2", "page 2b", "a"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["a", "b", "page 2", "page 2b", "Page 10"]);
    }
}
