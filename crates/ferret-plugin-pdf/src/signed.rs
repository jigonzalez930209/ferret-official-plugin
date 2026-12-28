//! Who signed a PDF, and whether it is still as it was then.
use craft_pkcs7::cms::SignedData;
use craft_pkcs7::timestamp::parse_token;
use craft_pkcs7::{Certificate, DigestAlg, Error, Time};
use ferret_plugin_sdk::{PreviewBlock, tr};
use lopdf::{Dictionary, Document, Object};

/// What is known of a signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// What was signed is as it was.
    Good,
    /// It has been changed, or the signature is of another document.
    Changed,
    /// It is made in a way that this program does not know.
    Unknown,
}

#[derive(Debug)]
struct Signature {
    state: State,
    /// Where what was signed ends, and whether that is the whole file.
    end: usize,
    whole: bool,
    who: Option<Certificate>,
    when: Option<Time>,
    /// The time was said by a third party, and not by the computer that signed.
    sealed: bool,
    /// It only says when: nobody signs.
    only_time: bool,
    weak: bool,
    reason: String,
    place: String,
}

/// The two parts of the file that are signed. Between them there is only the signature:
/// anything else there would be seen as signed without being so.
fn covered<'a>(file: &'a [u8], range: &[i64], contents: &[u8]) -> Option<([&'a [u8]; 2], usize)> {
    let [a, b, c, d] = *range else { return None };
    let [a, b, c, d] = [a, b, c, d].map(|n| usize::try_from(n).ok());
    let (a, b, c, end) = (a?, b?, c?, c?.checked_add(d?)?);
    let gap = file.get(b..c)?;
    let hex = gap.strip_prefix(b"<")?.strip_suffix(b">")?;
    let digits: Vec<u8> = hex
        .iter()
        .filter(|b| !b.is_ascii_whitespace())
        .map(|b| char::from(*b).to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()?;
    let (pairs, rest) = digits.as_chunks::<2>();
    let same = pairs
        .iter()
        .map(|[x, y]| x * 16 + y)
        .eq(contents.iter().copied());
    let first = file.get(a..b)?;
    let second = file.get(c..end)?;
    (a == 0 && same && rest.is_empty()).then_some(([first, second], end))
}

fn text(d: &Dictionary, key: &[u8]) -> String {
    match d.get(key) {
        Ok(Object::String(bytes, _)) => crate::fill::decode(bytes),
        _ => String::new(),
    }
}

fn read(doc: &Document, file: &[u8], d: &Dictionary) -> Option<Signature> {
    let range = crate::pages::array_of(doc, d.get(b"ByteRange").ok());
    let range: Vec<i64> = range.iter().filter_map(|n| n.as_i64().ok()).collect();
    let contents = d.get(b"Contents").ok()?.as_str().ok()?;
    let kind = d.get(b"SubFilter").and_then(Object::as_name).unwrap_or(b"");
    let mut out = Signature {
        state: State::Changed,
        end: 0,
        whole: false,
        who: None,
        when: Time::from_pdf(&text(d, b"M")),
        sealed: false,
        only_time: kind == b"ETSI.RFC3161",
        weak: false,
        reason: text(d, b"Reason"),
        place: text(d, b"Location"),
    };
    let Some((parts, end)) = covered(file, &range, contents) else {
        return Some(out);
    };
    out.end = end;
    out.whole = file[end..].iter().all(u8::is_ascii_whitespace);
    out.state = match verify(&mut out, kind, contents, &parts) {
        Ok(true) => State::Good,
        Ok(false) => State::Changed,
        Err(_) => State::Unknown,
    };
    Some(out)
}

fn verify(
    out: &mut Signature,
    kind: &[u8],
    contents: &[u8],
    parts: &[&[u8]],
) -> Result<bool, Error> {
    if out.only_time {
        let token = parse_token(contents)?;
        out.who = token.signer_certificate();
        out.when = Some(token.gen_time);
        out.sealed = true;
        return Ok(token.digest.digest(parts) == token.imprint);
    }
    let data = SignedData::parse(contents)?;
    let who = data.signer_certificate();
    let who = who.ok_or_else(|| Error::Malformed("no certificate".into()))?;
    out.who = Some(who.clone());
    out.when = data.signer.signing_time.or(out.when);
    let digest = data.signer.digest;
    out.weak = digest.weakness().is_some() || who.public_key.weakness().is_some();
    let content = if kind == b"adbe.pkcs7.sha1" {
        // What is signed is the digest of the document, inside the signature.
        let inside = data.content.as_deref().unwrap_or_default();
        if inside != DigestAlg::Sha1.digest(parts) {
            return Ok(false);
        }
        digest.digest(&[inside])
    } else {
        digest.digest(parts)
    };
    if data.signer.signed_attrs.is_some() && data.signer.message_digest.as_ref() != Some(&content) {
        return Ok(false);
    }
    let good = data.verify_signature(who, &content)?;
    // The seal is of this signature, and not of another one.
    if let Some(token) = data
        .signer
        .timestamp_token
        .as_deref()
        .and_then(|t| parse_token(t).ok())
        && token.digest.digest(&[&data.signer.signature]) == token.imprint
    {
        out.when = Some(token.gen_time);
        out.sealed = true;
    }
    Ok(good)
}

fn day(t: Time) -> String {
    format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)
}

fn moment(t: Time) -> String {
    format!("{} {:02}:{:02} UTC", day(t), t.hour, t.minute)
}

/// What to say of each signature, from the first to the last. None when nobody signed it.
pub fn report(doc: &Document, file: &[u8], lang: &str) -> Option<Vec<PreviewBlock>> {
    let mut all: Vec<Signature> = doc
        .objects
        .values()
        .filter_map(|o| o.as_dict().ok())
        .filter(|d| d.has(b"ByteRange") && d.has(b"Contents"))
        .filter_map(|d| read(doc, file, d))
        .collect();
    if all.is_empty() {
        return None;
    }
    all.sort_by_key(|s| s.end);
    let last = all.len() - 1;
    let mut out = Vec::new();
    for (i, s) in all.iter().enumerate() {
        let who = s.who.as_ref();
        let name = who.map_or_else(
            || tr(lang, "Unknown", "Desconocido").to_owned(),
            Certificate::display_name,
        );
        out.push(PreviewBlock::heading(
            2,
            if s.only_time {
                format!("{}: {name}", tr(lang, "Seal of time", "Sello de tiempo"))
            } else {
                format!("{}: {name}", tr(lang, "Signed by", "Firmado por"))
            },
        ));
        out.push(PreviewBlock::text(match s.state {
            State::Good if s.whole => tr(
                lang,
                "The document has not changed since it was signed.",
                "El documento no ha cambiado desde que se firmó.",
            ),
            State::Good if i < last => tr(
                lang,
                "What was signed has not changed. After it, more was added: at least another signature.",
                "Lo que se firmó no ha cambiado. Después se añadió algo más: al menos otra firma.",
            ),
            State::Good => tr(
                lang,
                "Careful: what was signed is still inside, but something was added after signing it, and it can change what you see.",
                "Cuidado: lo que se firmó sigue dentro, pero después de firmarlo se añadió algo, y eso puede cambiar lo que ves.",
            ),
            State::Changed => tr(
                lang,
                "The signature is not valid: the document was changed after it was signed, or it is damaged.",
                "La firma no es válida: el documento se cambió después de firmarlo, o está dañado.",
            ),
            State::Unknown => tr(
                lang,
                "It could not be checked: this kind of signature is not known.",
                "No se ha podido comprobar: este tipo de firma no se conoce.",
            ),
        }));
        let mut rows: Vec<Vec<String>> = Vec::new();
        let mut row = |en: &str, es: &str, value: String| {
            if !value.trim().is_empty() {
                rows.push(vec![tr(lang, en, es).to_owned(), value]);
            }
        };
        if let Some(when) = s.when {
            let how = if s.sealed {
                tr(
                    lang,
                    "certified by a third party",
                    "certificada por un tercero",
                )
            } else {
                tr(
                    lang,
                    "as the signer's computer said",
                    "según el ordenador de quien firmó",
                )
            };
            row("Date", "Fecha", format!("{} ({how})", moment(when)));
        }
        row("Reason", "Motivo", s.reason.clone());
        row("Place", "Lugar", s.place.clone());
        if let Some(who) = who {
            row(
                "Organization",
                "Organización",
                who.subject.organization().unwrap_or("").to_owned(),
            );
            row(
                "Email",
                "Correo",
                who.subject.email().unwrap_or("").to_owned(),
            );
            let issuer = if who.is_self_signed() {
                tr(
                    lang,
                    "by itself: nobody else vouches for the name",
                    "por sí mismo: nadie más responde del nombre",
                )
                .to_owned()
            } else {
                who.issuer.display_name()
            };
            row("Certificate issued", "Certificado emitido", issuer);
            let mut valid = format!("{} – {}", day(who.not_before), day(who.not_after));
            if s.when.is_some_and(|t| !who.valid_at(t)) {
                valid.push_str(tr(
                    lang,
                    " (not valid when it was signed)",
                    " (no valía cuando se firmó)",
                ));
            }
            row("Valid", "Validez", valid);
        }
        if s.weak {
            let why = tr(
                lang,
                "old and easy to forge",
                "antiguo y fácil de falsificar",
            );
            row("Method", "Método", why.to_owned());
        }
        out.push(PreviewBlock::Table {
            title: None,
            headers: [tr(lang, "Detail", "Dato"), tr(lang, "Value", "Valor")]
                .map(str::to_owned)
                .to_vec(),
            rows,
        });
    }
    out.push(PreviewBlock::note(tr(
        lang,
        "This says whether the document is as it was signed. It does not say whether the signer is who they claim to be: for that, check who issued the certificate. It is not known either whether it was revoked.",
        "Esto dice si el documento está como se firmó. No dice si quien firma es quien afirma ser: para eso, mira quién emitió el certificado. Tampoco se sabe si fue revocado.",
    )));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_pkcs7::cms::sign_detached;
    use craft_pkcs7::{Name, PrivateKey};
    use lopdf::dictionary;

    const ROOM: usize = 8192;

    /// Signs a small document as another program would: a hole for the signature, and then
    /// the signature in it.
    fn sign(text: &str) -> Vec<u8> {
        let mut doc = Document::with_version("1.7");
        let tree = doc.new_object_id();
        let mark = Object::Integer(9_999_999_999);
        let signature = doc.add_object(dictionary! { "Type" => "Sig", "Filter" => "Adobe.PPKLite",
        "SubFilter" => "ETSI.CAdES.detached", "Reason" => Object::string_literal(text),
        "ByteRange" => vec![0.into(), mark.clone(), mark.clone(), mark],
        "Contents" => Object::String(vec![0; ROOM], lopdf::StringFormat::Hexadecimal) });
        let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => tree,
        "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()] });
        doc.objects.insert(
            tree,
            dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }.into(),
        );
        let field = doc.add_object(
            dictionary! { "FT" => "Sig", "T" => Object::string_literal("s"), "V" => signature },
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree,
        "AcroForm" => dictionary! { "Fields" => vec![field.into()] } });
        doc.trailer.set("Root", catalog);
        let mut file = Vec::new();
        doc.save_to(&mut file).unwrap();
        let find =
            |file: &[u8], what: &[u8]| file.windows(what.len()).position(|w| w == what).unwrap();
        let hole = find(&file, &[b'0'; ROOM * 2]);
        let (start, end) = (hole - 1, hole + ROOM * 2 + 1);
        let range = [start, end, file.len() - end].map(|n| format!("{n:010}"));
        let range = range.join(" ");
        let at = find(&file, b"9999999999");
        file[at..at + range.len()].copy_from_slice(range.as_bytes());

        let now = Time::from_pdf("D:20261227120000Z").unwrap();
        let key = PrivateKey::generate_p256().unwrap();
        let name = Name::build("Ana Pérez", "", "Kiwi", "", "ES");
        let cert = Certificate::self_signed(&name, &key, now, 2, &[7]).unwrap();
        let digest = DigestAlg::Sha256.digest(&[&file[..start], &file[end..]]);
        let made = sign_detached(&key, &cert, &[], DigestAlg::Sha256, &digest).unwrap();
        let hex: String = made.iter().map(|b| format!("{b:02x}")).collect();
        file[hole..hole + hex.len()].copy_from_slice(hex.as_bytes());
        file
    }

    fn said(file: &[u8]) -> String {
        let doc = Document::load_mem(file).unwrap();
        format!("{:?}", report(&doc, file, "en").unwrap())
    }

    #[test]
    fn a_change_after_signing_is_seen() {
        let file = sign("Agreed");
        let good = said(&file);
        assert!(
            good.contains("Signed by: Ana Pérez") && good.contains("Agreed"),
            "{good}"
        );
        assert!(
            good.contains("has not changed since") && good.contains("nobody else vouches"),
            "{good}"
        );

        let mut other = file.clone();
        let at = other.windows(6).position(|w| w == b"Agreed").unwrap();
        other[at] = b'a';
        assert!(said(&other).contains("not valid"));

        // More at the end, as programs do to change a document without writing it whole.
        let more = [&file, &b"% something\n"[..]].concat();
        assert!(said(&more).contains("Careful"));

        // The hole is larger than the signature: what is in it is not signed.
        let doc = Document::load_mem(&file).unwrap();
        let mut trick = doc.clone();
        for o in trick.objects.values_mut() {
            if let Ok(range) = o.as_dict_mut().and_then(|d| d.get_mut(b"ByteRange")) {
                let first = range.as_array().unwrap()[1].as_i64().unwrap();
                range.as_array_mut().unwrap()[1] = (first - 10).into();
            }
        }
        assert!(format!("{:?}", report(&trick, &file, "en").unwrap()).contains("not valid"));

        let mut plain = Document::with_version("1.7");
        plain.add_object(dictionary! { "Type" => "Page" });
        assert!(report(&plain, b"", "en").is_none());
    }
}
