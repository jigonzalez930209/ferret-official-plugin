//! Excel (`.xlsx`) and UTF-8 CSV exporters for calendar events and vCard contacts.

use ferret_plugin_sdk::tr;
use rust_xlsxwriter::{ExcelDateTime, Format, Workbook, Worksheet, XlsxError};

use crate::parser::{CalendarEvent, Contact, describe_rrule};

pub fn to_xlsx(
    events: &[(String, CalendarEvent)],
    contacts: &[(String, Contact)],
    lang: &str,
) -> Result<Vec<u8>, XlsxError> {
    let head_fmt = Format::new().set_bold();
    let date_fmt = Format::new().set_num_format("yyyy-mm-dd");
    let mut book = Workbook::new();

    if !events.is_empty() {
        let sheet = book.add_worksheet();
        sheet.set_name(tr(lang, "Events", "Eventos"))?;
        let heads = [
            ("Event", "Evento"),
            ("Date", "Fecha"),
            ("Start", "Inicio"),
            ("End", "Fin"),
            ("Recurrence", "Repetición"),
            ("Location", "Lugar"),
            ("Organizer", "Organizador"),
            ("Attendees", "Asistentes"),
            ("Status", "Estado"),
            ("URL", "Enlace"),
            ("Description", "Descripción"),
            ("File", "Archivo"),
        ];
        write_header(sheet, &heads, events.len(), lang, &head_fmt)?;
        for (row, (file, ev)) in (1..).zip(events) {
            write_cell(sheet, row, 0, &ev.summary)?;
            write_date(sheet, row, 1, &ev.start_date_iso, &date_fmt)?;
            write_cell(sheet, row, 2, &ev.start)?;
            write_cell(sheet, row, 3, &ev.end)?;
            write_cell(sheet, row, 4, &describe_rrule(&ev.rrule, lang))?;
            write_cell(sheet, row, 5, &ev.location)?;
            write_cell(sheet, row, 6, &ev.organizer)?;
            let attendees: Vec<String> = ev.attendees.iter().map(|(w, _)| w.clone()).collect();
            write_cell(sheet, row, 7, &attendees.join("; "))?;
            write_cell(sheet, row, 8, &ev.status)?;
            write_cell(sheet, row, 9, &ev.url)?;
            write_cell(sheet, row, 10, &ev.description)?;
            write_cell(sheet, row, 11, file)?;
        }
        sheet.autofit();
    }

    if !contacts.is_empty() {
        let sheet = book.add_worksheet();
        sheet.set_name(tr(lang, "Contacts", "Contactos"))?;
        let heads = [
            ("Name", "Nombre"),
            ("Organization", "Empresa"),
            ("Role", "Cargo"),
            ("Phones", "Teléfonos"),
            ("Emails", "Correos"),
            ("Addresses", "Direcciones"),
            ("Website", "Web"),
            ("Birthday", "Cumpleaños"),
            ("Notes", "Notas"),
            ("File", "Archivo"),
        ];
        write_header(sheet, &heads, contacts.len(), lang, &head_fmt)?;
        for (row, (file, c)) in (1..).zip(contacts) {
            write_cell(sheet, row, 0, &c.full_name)?;
            write_cell(sheet, row, 1, &c.organization)?;
            write_cell(sheet, row, 2, &c.title)?;
            let phones: Vec<&str> = c.phones.iter().map(|(_, v)| v.as_str()).collect();
            write_cell(sheet, row, 3, &phones.join("; "))?;
            let emails: Vec<&str> = c.emails.iter().map(|(_, v)| v.as_str()).collect();
            write_cell(sheet, row, 4, &emails.join("; "))?;
            let addrs: Vec<&str> = c.addresses.iter().map(|(_, v)| v.as_str()).collect();
            write_cell(sheet, row, 5, &addrs.join(" | "))?;
            write_cell(sheet, row, 6, &c.urls.join("; "))?;
            write_cell(sheet, row, 7, &c.birthday)?;
            write_cell(sheet, row, 8, &c.note)?;
            write_cell(sheet, row, 9, file)?;
        }
        sheet.autofit();
    }

    book.save_to_buffer()
}

pub fn events_to_csv(events: &[(String, CalendarEvent)], lang: &str) -> Result<Vec<u8>, String> {
    let mut wtr = csv::Writer::from_writer(Vec::new());
    let heads = [
        tr(lang, "Event", "Evento"),
        tr(lang, "Start", "Inicio"),
        tr(lang, "End", "Fin"),
        tr(lang, "Recurrence", "Repetición"),
        tr(lang, "Location", "Lugar"),
        tr(lang, "Organizer", "Organizador"),
        tr(lang, "Attendees", "Asistentes"),
        tr(lang, "Status", "Estado"),
        tr(lang, "URL", "Enlace"),
        tr(lang, "Description", "Descripción"),
        tr(lang, "File", "Archivo"),
    ];
    wtr.write_record(heads).map_err(|e| e.to_string())?;
    for (file, ev) in events {
        let attendees: Vec<&str> = ev.attendees.iter().map(|(w, _)| w.as_str()).collect();
        wtr.write_record([
            ev.summary.as_str(),
            ev.start.as_str(),
            ev.end.as_str(),
            &describe_rrule(&ev.rrule, lang),
            ev.location.as_str(),
            ev.organizer.as_str(),
            &attendees.join("; "),
            ev.status.as_str(),
            ev.url.as_str(),
            ev.description.as_str(),
            file.as_str(),
        ])
        .map_err(|e| e.to_string())?;
    }
    wtr.into_inner().map_err(|e| e.to_string())
}

pub fn contacts_to_csv(contacts: &[(String, Contact)], lang: &str) -> Result<Vec<u8>, String> {
    let mut wtr = csv::Writer::from_writer(Vec::new());
    let heads = [
        tr(lang, "Name", "Nombre"),
        tr(lang, "Organization", "Empresa"),
        tr(lang, "Role", "Cargo"),
        tr(lang, "Phones", "Teléfonos"),
        tr(lang, "Emails", "Correos"),
        tr(lang, "Addresses", "Direcciones"),
        tr(lang, "Website", "Web"),
        tr(lang, "Birthday", "Cumpleaños"),
        tr(lang, "Notes", "Notas"),
        tr(lang, "File", "Archivo"),
    ];
    wtr.write_record(heads).map_err(|e| e.to_string())?;
    for (file, c) in contacts {
        let phones: Vec<&str> = c.phones.iter().map(|(_, v)| v.as_str()).collect();
        let emails: Vec<&str> = c.emails.iter().map(|(_, v)| v.as_str()).collect();
        let addrs: Vec<&str> = c.addresses.iter().map(|(_, v)| v.as_str()).collect();
        wtr.write_record([
            c.full_name.as_str(),
            c.organization.as_str(),
            c.title.as_str(),
            &phones.join("; "),
            &emails.join("; "),
            &addrs.join(" | "),
            &c.urls.join("; "),
            c.birthday.as_str(),
            c.note.as_str(),
            file.as_str(),
        ])
        .map_err(|e| e.to_string())?;
    }
    wtr.into_inner().map_err(|e| e.to_string())
}

fn write_header(
    sheet: &mut Worksheet,
    heads: &[(&str, &str)],
    rows: usize,
    lang: &str,
    fmt: &Format,
) -> Result<(), XlsxError> {
    for (col, (en, es)) in (0..).zip(heads) {
        sheet.write_string_with_format(0, col, tr(lang, en, es), fmt)?;
    }
    sheet.set_freeze_panes(1, 0)?;
    let last = u32::try_from(rows).unwrap_or(u32::MAX).min(1_048_575);
    sheet.autofilter(0, 0, last, heads.len() as u16 - 1)?;
    Ok(())
}

/// Writes plain text safely (leading `=` is never treated as a formula).
fn write_cell(sheet: &mut Worksheet, row: u32, col: u16, val: &str) -> Result<(), XlsxError> {
    if !val.is_empty() {
        let s: String = val.chars().take(32_000).collect();
        sheet.write_string(row, col, s)?;
    }
    Ok(())
}

fn write_date(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    iso: &str,
    fmt: &Format,
) -> Result<(), XlsxError> {
    match ExcelDateTime::parse_from_str(iso) {
        Ok(dt) => sheet
            .write_datetime_with_format(row, col, &dt, fmt)
            .map(|_| ()),
        Err(_) => write_cell(sheet, row, col, iso),
    }
}
