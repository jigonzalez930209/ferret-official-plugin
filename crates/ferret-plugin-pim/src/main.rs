#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Official Ferret plugin for iCalendar (`.ics`, `.ical`, `.vcs`) and vCard (`.vcf`, `.vcard`).

mod export;
mod parser;

use std::fs::File;
use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{
    Params, PreviewBlock, Response, StyledSpan, free_name, image_frame, read_limited, run_plugin,
    save_new, tr, trn,
};
use parser::{CalendarDoc, CalendarEvent, Contact, decode_text, describe_rrule};

const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PREVIEW_CARDS: usize = 5;
const MAX_TABLE_ROWS: usize = 400;

fn main() {
    run_plugin(&["preview/render", "action/run"], |method, params| {
        if method == "preview/render" {
            let path = params.path.as_deref().ok_or("Missing params.path")?;
            return preview(path, &params.ferret.language);
        }
        match params.action.as_str() {
            "export-xlsx" => run_export(params, true),
            "export-csv" => run_export(params, false),
            other => Err(format!("Unknown action: {other}")),
        }
    });
}

fn load_text(path: &Path) -> Result<String, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let bytes = read_limited(file, MAX_FILE_BYTES, &name)?;
    Ok(decode_text(&bytes))
}

fn is_vcard_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "vcf" | "vcard"))
}

fn preview(path: &Path, lang: &str) -> Result<Response, String> {
    let text = load_text(path)?;
    if is_vcard_ext(path) {
        let contacts = parser::parse_vcf(&text)?;
        render_contacts(&contacts, lang)
    } else {
        let cal = parser::parse_ics(&text)?;
        Ok(Response {
            blocks: render_calendar(&cal, lang),
            ..Default::default()
        })
    }
}

fn render_calendar(cal: &CalendarDoc, lang: &str) -> Vec<PreviewBlock> {
    let mut blocks = Vec::new();
    let title = if !cal.name.is_empty() {
        cal.name.clone()
    } else if cal.method == "REQUEST" {
        tr(lang, "Calendar invitation", "Invitación de calendario").to_owned()
    } else if cal.method == "CANCEL" {
        tr(lang, "Cancelled event", "Evento cancelado").to_owned()
    } else {
        tr(lang, "Calendar", "Calendario").to_owned()
    };
    blocks.push(PreviewBlock::heading(1, title));

    let mut meta = Vec::new();
    if !cal.events.is_empty() {
        meta.push(trn(
            lang,
            cal.events.len(),
            ("event", "events"),
            ("evento", "eventos"),
        ));
    }
    if !cal.tasks.is_empty() {
        meta.push(trn(
            lang,
            cal.tasks.len(),
            ("task", "tasks"),
            ("tarea", "tareas"),
        ));
    }
    if !cal.timezone.is_empty() {
        meta.push(cal.timezone.clone());
    }
    if !meta.is_empty() {
        blocks.push(PreviewBlock::note(meta.join(" · ")));
    }

    if cal.events.len() <= MAX_PREVIEW_CARDS {
        for (i, ev) in cal.events.iter().enumerate() {
            if i > 0 {
                blocks.push(PreviewBlock::Rule);
            }
            blocks.extend(event_card(ev, lang));
        }
    } else {
        let headers = [
            tr(lang, "Start", "Inicio").to_owned(),
            tr(lang, "End", "Fin").to_owned(),
            tr(lang, "Event", "Evento").to_owned(),
            tr(lang, "Location", "Lugar").to_owned(),
            tr(lang, "Recurrence", "Repetición").to_owned(),
        ];
        let rows: Vec<Vec<String>> = cal
            .events
            .iter()
            .take(MAX_TABLE_ROWS)
            .map(|ev| {
                vec![
                    ev.start.clone(),
                    ev.end.clone(),
                    ev.summary.clone(),
                    ev.location.clone(),
                    describe_rrule(&ev.rrule, lang),
                ]
            })
            .collect();
        blocks.push(PreviewBlock::Table {
            title: None,
            headers: headers.to_vec(),
            rows,
        });
        if cal.events.len() > MAX_TABLE_ROWS {
            blocks.push(PreviewBlock::note(format!(
                "+ {} {}",
                cal.events.len() - MAX_TABLE_ROWS,
                tr(lang, "more events", "eventos más")
            )));
        }
    }

    if !cal.tasks.is_empty() {
        blocks.push(PreviewBlock::heading(2, tr(lang, "Tasks", "Tareas")));
        for task in cal.tasks.iter().take(MAX_TABLE_ROWS) {
            let mut label = if task.summary.is_empty() {
                tr(lang, "(Untitled task)", "(Tarea sin título)").to_owned()
            } else {
                task.summary.clone()
            };
            if !task.due.is_empty() {
                label.push_str(&format!(" ({}: {})", tr(lang, "due", "vence"), task.due));
            }
            blocks.push(PreviewBlock::Item {
                ordered: false,
                index: None,
                checked: Some(task.completed),
                spans: vec![StyledSpan::plain(label)],
                depth: 0,
            });
        }
    }

    if cal.events.is_empty() && cal.tasks.is_empty() {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "This calendar contains no events or tasks.",
            "Este calendario no contiene eventos ni tareas.",
        )));
    }
    blocks
}

fn event_card(ev: &CalendarEvent, lang: &str) -> Vec<PreviewBlock> {
    let summary = if ev.summary.is_empty() {
        tr(lang, "(Untitled event)", "(Evento sin título)")
    } else {
        ev.summary.as_str()
    };
    let mut out = vec![PreviewBlock::heading(2, summary)];
    let when = match (ev.start.is_empty(), ev.end.is_empty(), ev.all_day) {
        (false, false, true) if ev.start != ev.end => format!(
            "{} — {} ({})",
            ev.start,
            ev.end,
            tr(lang, "all day", "todo el día")
        ),
        (false, _, true) => format!("{} ({})", ev.start, tr(lang, "all day", "todo el día")),
        (false, false, false) => format!("{} — {}", ev.start, ev.end),
        (false, true, false) => ev.start.clone(),
        _ => String::new(),
    };
    if !when.is_empty() {
        out.push(PreviewBlock::field(tr(lang, "When", "Cuándo"), when));
    }
    if !ev.rrule.is_empty() {
        out.push(PreviewBlock::field(
            tr(lang, "Repeats", "Se repite"),
            describe_rrule(&ev.rrule, lang),
        ));
    }
    if !ev.location.is_empty() {
        out.push(PreviewBlock::field(
            tr(lang, "Location", "Lugar"),
            &ev.location,
        ));
    }
    if !ev.url.is_empty() {
        let safe_url = (ev.url.starts_with("https://") || ev.url.starts_with("http://"))
            .then(|| ev.url.clone());
        out.push(PreviewBlock::Paragraph {
            spans: vec![
                StyledSpan {
                    text: format!("{}: ", tr(lang, "Link", "Enlace")),
                    bold: true,
                    ..Default::default()
                },
                StyledSpan {
                    text: ev.url.clone(),
                    url: safe_url,
                    ..Default::default()
                },
            ],
        });
    }
    if !ev.organizer.is_empty() {
        out.push(PreviewBlock::field(
            tr(lang, "Organizer", "Organizador"),
            &ev.organizer,
        ));
    }
    if !ev.status.is_empty() {
        out.push(PreviewBlock::field(
            tr(lang, "Status", "Estado"),
            &ev.status,
        ));
    }
    if !ev.attendees.is_empty() {
        let rows: Vec<Vec<String>> = ev
            .attendees
            .iter()
            .take(50)
            .map(|(who, st)| vec![who.clone(), translate_partstat(st, lang).to_owned()])
            .collect();
        out.push(PreviewBlock::Table {
            title: Some(trn(
                lang,
                ev.attendees.len(),
                ("attendee", "attendees"),
                ("asistente", "asistentes"),
            )),
            headers: vec![
                tr(lang, "Attendee", "Asistente").into(),
                tr(lang, "Reply", "Respuesta").into(),
            ],
            rows,
        });
    }
    if !ev.description.is_empty() {
        out.push(PreviewBlock::text(&ev.description));
    }
    out
}

fn translate_partstat<'a>(st: &'a str, lang: &str) -> &'a str {
    match (st, lang) {
        ("ACCEPTED", "es") => "Aceptado",
        ("ACCEPTED", _) => "Accepted",
        ("DECLINED", "es") => "Rechazado",
        ("DECLINED", _) => "Declined",
        ("TENTATIVE", "es") => "Provisional",
        ("TENTATIVE", _) => "Tentative",
        ("NEEDS-ACTION", "es") => "Pendiente",
        ("NEEDS-ACTION", _) => "Pending",
        ("", _) => "—",
        (other, _) => other,
    }
}

fn render_contacts(contacts: &[Contact], lang: &str) -> Result<Response, String> {
    let mut frames = Vec::new();
    let mut blocks = Vec::new();

    if let [one] = contacts
        && let Some(photo_bytes) = &one.photo
        && let Ok(img) = image::load_from_memory(photo_bytes)
        && let Ok(frame) = image_frame("vcard", 0, img, Some(one.full_name.clone()))
    {
        frames.push(frame);
    }

    if contacts.len() <= MAX_PREVIEW_CARDS {
        if contacts.len() > 1 {
            blocks.push(PreviewBlock::note(trn(
                lang,
                contacts.len(),
                ("contact", "contacts"),
                ("contacto", "contactos"),
            )));
        }
        for (i, c) in contacts.iter().enumerate() {
            if i > 0 {
                blocks.push(PreviewBlock::Rule);
            }
            blocks.extend(contact_card(c, lang));
        }
    } else {
        blocks.push(PreviewBlock::heading(
            1,
            trn(
                lang,
                contacts.len(),
                ("contact", "contacts"),
                ("contacto", "contactos"),
            ),
        ));
        let headers = vec![
            tr(lang, "Name", "Nombre").into(),
            tr(lang, "Organization", "Empresa").into(),
            tr(lang, "Phone", "Teléfono").into(),
            tr(lang, "Email", "Correo").into(),
        ];
        let rows: Vec<Vec<String>> = contacts
            .iter()
            .take(MAX_TABLE_ROWS)
            .map(|c| {
                vec![
                    c.full_name.clone(),
                    c.organization.clone(),
                    c.phones.first().map(|(_, v)| v.clone()).unwrap_or_default(),
                    c.emails.first().map(|(_, v)| v.clone()).unwrap_or_default(),
                ]
            })
            .collect();
        blocks.push(PreviewBlock::Table {
            title: None,
            headers,
            rows,
        });
        if contacts.len() > MAX_TABLE_ROWS {
            blocks.push(PreviewBlock::note(format!(
                "+ {} {}",
                contacts.len() - MAX_TABLE_ROWS,
                tr(lang, "more contacts", "contactos más")
            )));
        }
    }

    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

fn contact_card(c: &Contact, lang: &str) -> Vec<PreviewBlock> {
    let name = if c.full_name.is_empty() {
        tr(lang, "(Unnamed contact)", "(Contacto sin nombre)")
    } else {
        c.full_name.as_str()
    };
    let mut out = vec![PreviewBlock::heading(1, name)];
    match (!c.title.is_empty(), !c.organization.is_empty()) {
        (true, true) => out.push(PreviewBlock::note(format!(
            "{} · {}",
            c.title, c.organization
        ))),
        (true, false) => out.push(PreviewBlock::note(&c.title)),
        (false, true) => out.push(PreviewBlock::note(&c.organization)),
        (false, false) => {}
    }
    for (kind, num) in &c.phones {
        let label = tagged_label(tr(lang, "Phone", "Teléfono"), kind);
        out.push(PreviewBlock::field(&label, num));
    }
    for (kind, mail) in &c.emails {
        let label = tagged_label(tr(lang, "Email", "Correo"), kind);
        out.push(PreviewBlock::Paragraph {
            spans: vec![
                StyledSpan {
                    text: format!("{label}: "),
                    bold: true,
                    ..Default::default()
                },
                StyledSpan {
                    text: mail.clone(),
                    url: Some(format!("mailto:{mail}")),
                    ..Default::default()
                },
            ],
        });
    }
    for (kind, addr) in &c.addresses {
        let label = tagged_label(tr(lang, "Address", "Dirección"), kind);
        out.push(PreviewBlock::field(&label, addr));
    }
    for url in &c.urls {
        let link = (url.starts_with("https://") || url.starts_with("http://")).then(|| url.clone());
        out.push(PreviewBlock::Paragraph {
            spans: vec![
                StyledSpan {
                    text: format!("{}: ", tr(lang, "Website", "Web")),
                    bold: true,
                    ..Default::default()
                },
                StyledSpan {
                    text: url.clone(),
                    url: link,
                    ..Default::default()
                },
            ],
        });
    }
    if !c.birthday.is_empty() {
        out.push(PreviewBlock::field(
            tr(lang, "Birthday", "Cumpleaños"),
            &c.birthday,
        ));
    }
    if !c.note.is_empty() {
        out.push(PreviewBlock::text(&c.note));
    }
    out
}

fn tagged_label(base: &str, tag: &str) -> String {
    if tag.is_empty() {
        base.to_owned()
    } else {
        format!("{base} ({})", tag.to_ascii_lowercase())
    }
}

type NamedEvents = Vec<(String, CalendarEvent)>;
type NamedContacts = Vec<(String, Contact)>;

/// What there is in the files, and how many could not be read.
fn collect_all(paths: &[PathBuf]) -> Result<(NamedEvents, NamedContacts, usize), String> {
    let mut events = Vec::new();
    let mut contacts = Vec::new();
    let mut last_err = None;
    let mut failed = 0;
    for path in paths {
        let file_name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let text = match load_text(path) {
            Ok(t) => t,
            Err(e) => {
                last_err = Some(e);
                failed += 1;
                continue;
            }
        };
        if is_vcard_ext(path) {
            match parser::parse_vcf(&text) {
                Ok(list) => contacts.extend(list.into_iter().map(|c| (file_name.clone(), c))),
                Err(e) => {
                    last_err = Some(e);
                    failed += 1;
                }
            }
        } else {
            match parser::parse_ics(&text) {
                Ok(cal) => events.extend(cal.events.into_iter().map(|ev| (file_name.clone(), ev))),
                Err(e) => {
                    last_err = Some(e);
                    failed += 1;
                }
            }
        }
    }
    if events.is_empty() && contacts.is_empty() {
        return Err(last_err.unwrap_or_else(|| "No events or contacts found".into()));
    }
    Ok((events, contacts, failed))
}

fn run_export(params: &Params, xlsx: bool) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let first = params.paths.first().ok_or("No files selected")?;
    let (events, contacts, failed) = collect_all(&params.paths)?;

    let outputs = if xlsx {
        let base = match (!events.is_empty(), !contacts.is_empty()) {
            (true, false) => tr(lang, "Agenda.xlsx", "Agenda.xlsx"),
            (false, true) => tr(lang, "Contacts.xlsx", "Contactos.xlsx"),
            _ => tr(lang, "Agenda-Contacts.xlsx", "Agenda-Contactos.xlsx"),
        };
        let buf = export::to_xlsx(&events, &contacts, lang).map_err(|e| e.to_string())?;
        vec![(base, buf)]
    } else {
        // A CSV has only one table, so events and contacts go in their own files.
        let mut list = Vec::new();
        if !events.is_empty() {
            list.push(("Agenda.csv", export::events_to_csv(&events, lang)?));
        }
        if !contacts.is_empty() {
            let base = tr(lang, "Contacts.csv", "Contactos.csv");
            list.push((base, export::contacts_to_csv(&contacts, lang)?));
        }
        list
    };

    let mut names = Vec::new();
    for (base_name, bytes) in outputs {
        let out_path = free_name(&first.with_file_name(base_name));
        save_new(&out_path, &bytes)?;
        let name = out_path.file_name().unwrap_or_default();
        names.push(name.to_string_lossy().into_owned());
    }
    let out_name = names.join(tr(lang, " and ", " y "));

    let summary = match (!events.is_empty(), !contacts.is_empty()) {
        (true, true) => format!(
            "{}, {}",
            trn(
                lang,
                events.len(),
                ("event", "events"),
                ("evento", "eventos")
            ),
            trn(
                lang,
                contacts.len(),
                ("contact", "contacts"),
                ("contacto", "contactos")
            )
        ),
        (true, false) => trn(
            lang,
            events.len(),
            ("event", "events"),
            ("evento", "eventos"),
        ),
        _ => trn(
            lang,
            contacts.len(),
            ("contact", "contacts"),
            ("contacto", "contactos"),
        ),
    };
    let mut message = format!("{summary} {} {out_name}", tr(lang, "in", "en"));
    if failed > 0 {
        let files = trn(
            lang,
            failed,
            ("file could not be read", "files could not be read"),
            ("archivo no se pudo leer", "archivos no se pudieron leer"),
        );
        message.push_str(&format!(" · {files}"));
    }
    Ok(Response {
        message: Some(message),
        refresh: true,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_plugin_sdk::Host;

    const SAMPLE_ICS: &str = "BEGIN:VCALENDAR\r\n\
VERSION:2.0\r\n\
X-WR-CALNAME:Kiwi Harvest\r\n\
X-WR-TIMEZONE:Europe/Madrid\r\n\
BEGIN:VEVENT\r\n\
SUMMARY:Kiwi tasting & review\r\n\
DTSTART;TZID=Europe/Madrid:20260515T100000\r\n\
DTEND;TZID=Europe/Madrid:20260515T113000\r\n\
RRULE:FREQ=WEEKLY;BYDAY=FR;COUNT=4\r\n\
LOCATION:Sala Norte\r\n\
ORGANIZER;CN=\"Ana García\":mailto:ana@example.com\r\n\
ATTENDEE;CN=\"Luis Pérez\";PARTSTAT=ACCEPTED:mailto:luis@example.com\r\n\
DESCRIPTION:Bring fresh kiwi samples\\nand notes.\r\n\
END:VEVENT\r\n\
BEGIN:VTODO\r\n\
SUMMARY:Order boxes\r\n\
DUE:20260514\r\n\
STATUS:NEEDS-ACTION\r\n\
END:VTODO\r\n\
END:VCALENDAR\r\n";

    const SAMPLE_VCF: &str = "BEGIN:VCARD\r\n\
VERSION:3.0\r\n\
N:García;Ana;;;\r\n\
FN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Ana Garc=C3=ADa\r\n\
ORG:Kiwi Orchard SL\r\n\
TITLE:Agronomist\r\n\
TEL;TYPE=CELL:+34 600 123 456\r\n\
EMAIL;TYPE=WORK:ana@kiwi.example\r\n\
ADR;TYPE=WORK:;;Calle Mayor 5;Madrid;;28013;Spain\r\n\
BDAY:1992-08-21\r\n\
NOTE:Speaks Spanish and English.\r\n\
END:VCARD\r\n";

    #[test]
    fn parses_and_exports_ics_and_vcf() {
        let dir = tempfile::tempdir().unwrap();
        let ics = dir.path().join("agenda.ics");
        let vcf = dir.path().join("contact.vcf");
        std::fs::write(&ics, SAMPLE_ICS).unwrap();
        std::fs::write(&vcf, SAMPLE_VCF).unwrap();

        let cal_resp = preview(&ics, "es").unwrap();
        let cal_str = format!("{cal_resp:?}");
        assert!(cal_str.contains("Kiwi tasting & review"));
        assert!(cal_str.contains("Semanal (vie, 4 veces)"));
        assert!(cal_str.contains("Order boxes"));

        let vcf_resp = preview(&vcf, "en").unwrap();
        let vcf_str = format!("{vcf_resp:?}");
        assert!(vcf_str.contains("Ana García"));
        assert!(vcf_str.contains("Kiwi Orchard SL"));
        assert!(vcf_str.contains("28013 Madrid"));

        let params = Params {
            paths: vec![ics.clone(), vcf.clone()],
            ferret: Host {
                language: "en".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let xlsx_resp = run_export(&params, true).unwrap();
        assert!(xlsx_resp.refresh);
        let xlsx_path = dir.path().join("Agenda-Contacts.xlsx");
        assert!(xlsx_path.is_file());
        let zip = zip::ZipArchive::new(File::open(xlsx_path).unwrap()).unwrap();
        assert!(zip.len() >= 4);

        let csv_params = Params {
            paths: vec![vcf],
            ..params
        };
        run_export(&csv_params, false).unwrap();
        let csv_text = std::fs::read_to_string(dir.path().join("Contacts.csv")).unwrap();
        assert!(csv_text.contains("Ana García") && csv_text.contains("Kiwi Orchard SL"));
    }

    #[test]
    fn a_csv_of_both_kinds_loses_nothing_and_tells_what_failed() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, text).unwrap();
            path
        };
        let params = Params {
            paths: vec![
                write("a.ics", SAMPLE_ICS),
                write("c.vcf", SAMPLE_VCF),
                write("bad.ics", "hello"),
            ],
            ..Default::default()
        };
        let said = run_export(&params, false).unwrap().message.unwrap();
        assert!(said.contains("Agenda.csv and Contacts.csv"), "{said}");
        assert!(said.contains("1 file could not be read"), "{said}");
        let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
        assert!(read("Agenda.csv").contains("Kiwi tasting"));
        assert!(read("Contacts.csv").contains("Ana García"));
    }

    #[test]
    fn whole_days_and_repetitions_are_told_as_people_do() {
        let event = |lines: &str| {
            let text = format!(
                "BEGIN:VCALENDAR\nBEGIN:VEVENT\nSUMMARY:x\n{lines}\nEND:VEVENT\nEND:VCALENDAR\n"
            );
            let cal = parser::parse_ics(&text).unwrap();
            format!("{:?}", render_calendar(&cal, "en"))
        };
        let one = event("DTSTART;VALUE=DATE:20260301\nDTEND;VALUE=DATE:20260302");
        assert!(one.contains("2026-03-01 (all day)"), "{one}");
        let three = event("DTSTART;VALUE=DATE:20280227\nDTEND;VALUE=DATE:20280301");
        assert!(
            three.contains("2028-02-27 — 2028-02-29 (all day)"),
            "{three}"
        );
        let last = event("DTSTART:20260327T100000\nRRULE:FREQ=MONTHLY;BYDAY=-1FR");
        assert!(last.contains("Monthly (last Fri)"), "{last}");
        // Damaged dates are shown as they are.
        assert!(event("DTSTART:20260327T10é00").contains("2026-03-27"));
    }

    #[test]
    fn a_photo_in_many_lines_is_read_at_once() {
        let fold = "\n ".to_owned() + &"A".repeat(74);
        let photo = fold.repeat(60_000);
        let text = format!(
            "BEGIN:VCARD\nFN:Ana\nBDAY:--0821\nPHOTO;ENCODING=b;TYPE=JPEG:{photo}\nEND:VCARD\n"
        );
        let start = std::time::Instant::now();
        let contacts = parser::parse_vcf(&text).unwrap();
        assert!(start.elapsed().as_secs() < 5);
        assert!(contacts[0].photo.is_some());
        assert_eq!(contacts[0].birthday, "--0821");
    }
}
