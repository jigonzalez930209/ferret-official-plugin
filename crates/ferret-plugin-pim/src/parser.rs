//! RFC 5545 (iCalendar) and RFC 6350 / vCard 2.1–4.0 content-line parser.

use base64::Engine as _;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CalendarDoc {
    pub name: String,
    pub timezone: String,
    pub method: String,
    pub events: Vec<CalendarEvent>,
    pub tasks: Vec<CalendarTask>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CalendarEvent {
    pub summary: String,
    pub start: String,
    pub start_date_iso: String,
    pub end: String,
    pub timezone: String,
    pub all_day: bool,
    pub location: String,
    pub url: String,
    pub organizer: String,
    pub attendees: Vec<(String, String)>,
    pub rrule: String,
    pub status: String,
    pub description: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CalendarTask {
    pub summary: String,
    pub due: String,
    pub completed: bool,
    pub priority: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contact {
    pub full_name: String,
    pub organization: String,
    pub title: String,
    pub phones: Vec<(String, String)>,
    pub emails: Vec<(String, String)>,
    pub addresses: Vec<(String, String)>,
    pub urls: Vec<String>,
    pub birthday: String,
    pub note: String,
    pub photo: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
struct ContentLine {
    name: String,
    params: Vec<(String, String)>,
    raw_value: String,
}

impl ContentLine {
    fn param(&self, key: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }

    fn type_tags(&self) -> Vec<String> {
        let mut tags = Vec::new();
        for (k, v) in &self.params {
            if k.eq_ignore_ascii_case("TYPE") {
                for part in v.split(',') {
                    let t = part.trim().to_ascii_uppercase();
                    if !t.is_empty() && !matches!(t.as_str(), "PREF" | "INTERNET" | "VOICE") {
                        tags.push(t);
                    }
                }
            } else if k.is_empty() {
                let t = v.trim().to_ascii_uppercase();
                if !t.is_empty()
                    && !matches!(
                        t.as_str(),
                        "PREF" | "INTERNET" | "VOICE" | "QUOTED-PRINTABLE" | "BASE64"
                    )
                {
                    tags.push(t);
                }
            }
        }
        tags
    }

    fn is_quoted_printable(&self) -> bool {
        self.params.iter().any(|(k, v)| {
            (k.eq_ignore_ascii_case("ENCODING") && v.eq_ignore_ascii_case("QUOTED-PRINTABLE"))
                || (k.is_empty() && v.eq_ignore_ascii_case("QUOTED-PRINTABLE"))
        })
    }

    fn is_base64(&self) -> bool {
        self.params.iter().any(|(k, v)| {
            (k.eq_ignore_ascii_case("ENCODING")
                && (v.eq_ignore_ascii_case("B") || v.eq_ignore_ascii_case("BASE64")))
                || (k.is_empty()
                    && (v.eq_ignore_ascii_case("B") || v.eq_ignore_ascii_case("BASE64")))
        })
    }

    fn value(&self) -> String {
        let decoded = if self.is_quoted_printable() {
            decode_quoted_printable(&self.raw_value)
        } else {
            self.raw_value.clone()
        };
        unescape_value(&decoded)
    }
}

/// Decodes text bytes (UTF-8, UTF-16 BOM, or Latin-1/Windows-1252 fallback).
pub fn decode_text(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => {
            let u: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            return String::from_utf16_lossy(&u);
        }
        [0xFE, 0xFF, rest @ ..] => {
            let u: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c))
                .collect();
            return String::from_utf16_lossy(&u);
        }
        _ => {}
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

/// Unfolds RFC 5545 / vCard 2.1+ lines (handling both standard whitespace folding and
/// Quoted-Printable `=` soft line wraps).
fn unfold_lines(text: &str) -> Vec<ContentLine> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut logical: Vec<String> = Vec::new();
    // Known once for each line: a photo folded in thousands of them is not searched each time.
    let mut quoted = false;
    let mut qp_continue = false;

    for raw in normalized.split('\n') {
        if let Some(rest) = raw.strip_prefix(' ').or_else(|| raw.strip_prefix('\t'))
            && let Some(prev) = logical.last_mut()
        {
            if qp_continue && prev.ends_with('=') {
                prev.pop();
            }
            prev.push_str(rest);
            qp_continue = quoted && prev.ends_with('=');
            continue;
        }
        if qp_continue && let Some(prev) = logical.last_mut() {
            if prev.ends_with('=') {
                prev.pop();
            }
            prev.push_str(raw);
            qp_continue = raw.ends_with('=');
            continue;
        }
        let line = raw.to_owned();
        quoted = line.to_ascii_uppercase().contains("QUOTED-PRINTABLE");
        qp_continue = quoted && line.ends_with('=');
        if !line.trim().is_empty() {
            logical.push(line);
        }
    }

    logical.iter().filter_map(|l| parse_line(l)).collect()
}

fn parse_line(line: &str) -> Option<ContentLine> {
    let mut in_quotes = false;
    let mut colon_idx = None;
    for (i, ch) in line.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ':' if !in_quotes => {
                colon_idx = Some(i);
                break;
            }
            _ => {}
        }
    }
    let idx = colon_idx?;
    let (head, rest) = line.split_at(idx);
    let raw_value = rest[1..].to_owned();

    let parts = split_outside_quotes(head, ';');
    let first = parts.first()?.trim();
    if first.is_empty() {
        return None;
    }
    // Strip optional vCard group prefix (`item1.TEL` -> `TEL`).
    let prop_name = first
        .rsplit_once('.')
        .map_or(first, |(_, p)| p)
        .to_ascii_uppercase();

    let mut params = Vec::new();
    for p in parts.into_iter().skip(1) {
        let p = p.trim();
        if p.is_empty() {
            continue;
        }
        if let Some((k, v)) = p.split_once('=') {
            params.push((
                k.trim().to_ascii_uppercase(),
                v.trim().trim_matches('"').to_owned(),
            ));
        } else {
            params.push((String::new(), p.trim_matches('"').to_owned()));
        }
    }

    Some(ContentLine {
        name: prop_name,
        params,
        raw_value,
    })
}

fn split_outside_quotes(s: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let mut in_quotes = false;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        if c == '"' {
            in_quotes = !in_quotes;
        } else if c == sep && !in_quotes {
            out.push(&s[start..i]);
            start = i + c.len_utf8();
        }
    }
    out.push(&s[start..]);
    out
}

fn decode_quoted_printable(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'=' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(val) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(val);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| e.into_bytes().into_iter().map(char::from).collect())
}

fn unescape_value(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(',') => out.push(','),
                Some(';') => out.push(';'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out.trim().to_owned()
}

fn split_escaped_semicolons(raw: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') | Some('N') => cur.push('\n'),
                Some(other) => cur.push(other),
                None => cur.push('\\'),
            }
        } else if c == ';' {
            parts.push(cur.trim().to_owned());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    parts.push(cur.trim().to_owned());
    parts
}

/// Parses an `.ics` / `.vcs` file into events and tasks.
pub fn parse_ics(text: &str) -> Result<CalendarDoc, String> {
    let lines = unfold_lines(text);
    let has_vcal = lines
        .iter()
        .any(|l| l.name == "BEGIN" && l.raw_value.trim().eq_ignore_ascii_case("VCALENDAR"));
    if !has_vcal {
        return Err("Not a valid iCalendar file (missing BEGIN:VCALENDAR)".into());
    }

    let mut doc = CalendarDoc::default();
    let mut scope: Vec<String> = Vec::new();
    let mut cur_event: Option<CalendarEvent> = None;
    let mut cur_task: Option<CalendarTask> = None;

    for line in lines {
        if line.name == "BEGIN" {
            let kind = line.raw_value.trim().to_ascii_uppercase();
            if kind == "VEVENT" && scope.last().map(String::as_str) == Some("VCALENDAR") {
                cur_event = Some(CalendarEvent::default());
            } else if kind == "VTODO" && scope.last().map(String::as_str) == Some("VCALENDAR") {
                cur_task = Some(CalendarTask::default());
            }
            scope.push(kind);
            continue;
        }
        if line.name == "END" {
            let kind = line.raw_value.trim().to_ascii_uppercase();
            if scope.last().is_some_and(|s| *s == kind) {
                scope.pop();
            }
            if kind == "VEVENT"
                && scope.last().map(String::as_str) == Some("VCALENDAR")
                && let Some(ev) = cur_event.take()
            {
                doc.events.push(ev);
            } else if kind == "VTODO"
                && scope.last().map(String::as_str) == Some("VCALENDAR")
                && let Some(task) = cur_task.take()
            {
                doc.tasks.push(task);
            }
            continue;
        }

        match scope.last().map(String::as_str) {
            Some("VCALENDAR") => match line.name.as_str() {
                "X-WR-CALNAME" | "NAME" if doc.name.is_empty() => doc.name = line.value(),
                "X-WR-TIMEZONE" if doc.timezone.is_empty() => doc.timezone = line.value(),
                "METHOD" => doc.method = line.value().to_ascii_uppercase(),
                _ => {}
            },
            Some("VEVENT") => {
                if let Some(ev) = &mut cur_event {
                    apply_event_prop(ev, &line);
                }
            }
            Some("VTODO") => {
                if let Some(task) = &mut cur_task {
                    match line.name.as_str() {
                        "SUMMARY" => task.summary = line.value(),
                        "DUE" => {
                            task.due = format_ical_datetime(&line.raw_value, line.param("TZID")).0
                        }
                        "STATUS" => {
                            task.completed =
                                line.raw_value.trim().eq_ignore_ascii_case("COMPLETED");
                        }
                        "COMPLETED" => task.completed = true,
                        "PRIORITY" => {
                            task.priority = line.raw_value.trim().parse::<u8>().unwrap_or(0);
                        }
                        _ => {}
                    }
                }
            }
            // Ignore VALARM / VTIMEZONE sub-components cleanly.
            _ => {}
        }
    }

    doc.events.sort_by(|a, b| {
        a.start_date_iso
            .cmp(&b.start_date_iso)
            .then(a.start.cmp(&b.start))
    });
    Ok(doc)
}

fn apply_event_prop(ev: &mut CalendarEvent, line: &ContentLine) {
    match line.name.as_str() {
        "SUMMARY" => ev.summary = line.value(),
        "DTSTART" => {
            let tz = line.param("TZID");
            let (pretty, iso, all_day) = format_ical_datetime(&line.raw_value, tz);
            ev.start = pretty;
            ev.start_date_iso = iso;
            ev.all_day = all_day
                || line
                    .param("VALUE")
                    .is_some_and(|v| v.eq_ignore_ascii_case("DATE"));
            if let Some(tz) = tz {
                ev.timezone = tz.to_owned();
            }
        }
        "DTEND" => {
            let (pretty, _, all_day) = format_ical_datetime(&line.raw_value, line.param("TZID"));
            // The end of a whole day is the day after the last one.
            ev.end = if all_day { day_before(&pretty) } else { pretty };
        }
        "LOCATION" => ev.location = line.value(),
        "URL" | "CONFERENCE" | "X-GOOGLE-CONFERENCE" if ev.url.is_empty() => {
            ev.url = line.value();
        }
        "DESCRIPTION" => ev.description = line.value(),
        "STATUS" => ev.status = line.value().to_ascii_uppercase(),
        "RRULE" => ev.rrule = line.raw_value.trim().to_owned(),
        "ORGANIZER" => ev.organizer = format_person(line),
        "ATTENDEE" => {
            let who = format_person(line);
            let status = line.param("PARTSTAT").unwrap_or("").to_ascii_uppercase();
            if !who.is_empty() {
                ev.attendees.push((who, status));
            }
        }
        _ => {}
    }
}

fn format_person(line: &ContentLine) -> String {
    let raw = line.value();
    let email = raw
        .strip_prefix("mailto:")
        .or_else(|| raw.strip_prefix("MAILTO:"))
        .unwrap_or(&raw)
        .trim();
    match line.param("CN").map(str::trim).filter(|s| !s.is_empty()) {
        Some(cn) if !email.is_empty() && !cn.eq_ignore_ascii_case(email) => {
            format!("{cn} <{email}>")
        }
        Some(cn) => cn.to_owned(),
        None => email.to_owned(),
    }
}

/// Returns `(human_display, yyyy_mm_dd, is_all_day)`.
fn format_ical_datetime(raw: &str, tzid: Option<&str>) -> (String, String, bool) {
    let s = raw.trim();
    let digits_date: String = s.chars().take(8).collect();
    if digits_date.len() == 8 && digits_date.chars().all(|c| c.is_ascii_digit()) {
        let iso = format!(
            "{}-{}-{}",
            &digits_date[0..4],
            &digits_date[4..6],
            &digits_date[6..8]
        );
        if let Some(rest) = s.get(8..).and_then(|r| r.strip_prefix('T'))
            && let (Some(hh), Some(mm)) = (rest.get(..2), rest.get(2..4))
            && [hh, mm].concat().bytes().all(|b| b.is_ascii_digit())
        {
            let utc = rest.ends_with('Z');
            let suffix = if utc {
                " UTC".to_owned()
            } else if let Some(tz) = tzid.filter(|t| !t.is_empty()) {
                format!(" ({tz})")
            } else {
                String::new()
            };
            return (format!("{iso} {hh}:{mm}{suffix}"), iso, false);
        }
        return (iso.clone(), iso, true);
    }
    (s.to_owned(), String::new(), false)
}

/// `2026-03-01` gives `2026-02-28`.
fn day_before(iso: &str) -> String {
    let parts: Vec<u32> = iso.split('-').filter_map(|p| p.parse().ok()).collect();
    let [year, month, day] = parts[..] else {
        return iso.to_owned();
    };
    let (year, month, day) = match (month, day) {
        (_, 2..) => (year, month, day - 1),
        (2..=12, 1) => {
            let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
            let last = match month - 1 {
                2 if leap => 29,
                2 => 28,
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            (year, month - 1, last)
        }
        (1, 1) if year > 0 => (year - 1, 12, 31),
        _ => return iso.to_owned(),
    };
    format!("{year:04}-{month:02}-{day:02}")
}

/// `FR` is `Fri`, and `-1FR` the last one of the month.
fn weekday(code: &str, lang: &str) -> String {
    let split = code.len().saturating_sub(2);
    let (Some(which), Some(day)) = (code.get(..split), code.get(split..)) else {
        return code.to_owned();
    };
    let (en, es) = match day.to_ascii_uppercase().as_str() {
        "MO" => ("Mon", "lun"),
        "TU" => ("Tue", "mar"),
        "WE" => ("Wed", "mié"),
        "TH" => ("Thu", "jue"),
        "FR" => ("Fri", "vie"),
        "SA" => ("Sat", "sáb"),
        "SU" => ("Sun", "dom"),
        _ => return code.to_owned(),
    };
    let name = if lang == "es" { es } else { en };
    match (which.trim_start_matches('+').parse::<i32>(), lang) {
        _ if which.is_empty() => name.to_owned(),
        (Ok(-1), "es") => format!("último {name}"),
        (Ok(-1), _) => format!("last {name}"),
        (Ok(n @ 1..), "es") => format!("{n}.º {name}"),
        (Ok(1), _) => format!("1st {name}"),
        (Ok(2), _) => format!("2nd {name}"),
        (Ok(3), _) => format!("3rd {name}"),
        (Ok(n @ 4..), _) => format!("{n}th {name}"),
        _ => code.to_owned(),
    }
}

/// Human-readable recurrence summary in English or Spanish.
pub fn describe_rrule(rrule: &str, lang: &str) -> String {
    if rrule.is_empty() {
        return String::new();
    }
    let mut freq = "";
    let mut interval = 1u32;
    let mut byday = "";
    let mut count = "";
    let mut until = "";
    for part in rrule.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            match k.trim().to_ascii_uppercase().as_str() {
                "FREQ" => freq = v.trim(),
                "INTERVAL" => interval = v.trim().parse().unwrap_or(1).max(1),
                "BYDAY" => byday = v.trim(),
                "COUNT" => count = v.trim(),
                "UNTIL" => until = v.trim(),
                _ => {}
            }
        }
    }
    let base = match (freq.to_ascii_uppercase().as_str(), interval, lang) {
        ("DAILY", 1, "es") => "Diario".into(),
        ("DAILY", 1, _) => "Daily".into(),
        ("DAILY", n, "es") => format!("Cada {n} días"),
        ("DAILY", n, _) => format!("Every {n} days"),
        ("WEEKLY", 1, "es") => "Semanal".into(),
        ("WEEKLY", 1, _) => "Weekly".into(),
        ("WEEKLY", n, "es") => format!("Cada {n} semanas"),
        ("WEEKLY", n, _) => format!("Every {n} weeks"),
        ("MONTHLY", 1, "es") => "Mensual".into(),
        ("MONTHLY", 1, _) => "Monthly".into(),
        ("MONTHLY", n, "es") => format!("Cada {n} meses"),
        ("MONTHLY", n, _) => format!("Every {n} months"),
        ("YEARLY", 1, "es") => "Anual".into(),
        ("YEARLY", 1, _) => "Yearly".into(),
        ("YEARLY", n, "es") => format!("Cada {n} años"),
        ("YEARLY", n, _) => format!("Every {n} years"),
        _ => return rrule.to_owned(),
    };
    let mut details = Vec::new();
    if !byday.is_empty() {
        let days: Vec<String> = byday.split(',').map(|d| weekday(d.trim(), lang)).collect();
        details.push(days.join(", "));
    }
    if !count.is_empty() {
        details.push(if lang == "es" {
            format!("{count} veces")
        } else {
            format!("{count} times")
        });
    }
    if !until.is_empty() {
        let d = format_ical_datetime(until, None).1;
        if !d.is_empty() {
            details.push(if lang == "es" {
                format!("hasta {d}")
            } else {
                format!("until {d}")
            });
        }
    }
    if details.is_empty() {
        base
    } else {
        format!("{base} ({})", details.join(", "))
    }
}

/// Parses a `.vcf` / `.vcard` file into one or more contacts.
pub fn parse_vcf(text: &str) -> Result<Vec<Contact>, String> {
    let lines = unfold_lines(text);
    let mut contacts = Vec::new();
    let mut cur: Option<Contact> = None;
    let mut structured_name = String::new();

    for line in lines {
        if line.name == "BEGIN" && line.raw_value.trim().eq_ignore_ascii_case("VCARD") {
            cur = Some(Contact::default());
            structured_name.clear();
            continue;
        }
        if line.name == "END" && line.raw_value.trim().eq_ignore_ascii_case("VCARD") {
            if let Some(mut c) = cur.take() {
                if c.full_name.is_empty() {
                    c.full_name = structured_name.clone();
                }
                if !c.full_name.is_empty()
                    || !c.emails.is_empty()
                    || !c.phones.is_empty()
                    || !c.organization.is_empty()
                {
                    contacts.push(c);
                }
            }
            continue;
        }

        let Some(c) = &mut cur else {
            continue;
        };

        match line.name.as_str() {
            "FN" => c.full_name = line.value(),
            "N" => {
                let raw = if line.is_quoted_printable() {
                    decode_quoted_printable(&line.raw_value)
                } else {
                    line.raw_value.clone()
                };
                let parts = split_escaped_semicolons(&raw);
                // Family;Given;Additional;Prefix;Suffix
                let family = parts.first().map(String::as_str).unwrap_or("");
                let given = parts.get(1).map(String::as_str).unwrap_or("");
                let middle = parts.get(2).map(String::as_str).unwrap_or("");
                let prefix = parts.get(3).map(String::as_str).unwrap_or("");
                let suffix = parts.get(4).map(String::as_str).unwrap_or("");
                structured_name = [prefix, given, middle, family, suffix]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
            }
            "ORG" => {
                let raw = if line.is_quoted_printable() {
                    decode_quoted_printable(&line.raw_value)
                } else {
                    line.raw_value.clone()
                };
                let parts: Vec<String> = split_escaped_semicolons(&raw)
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect();
                c.organization = parts.join(" · ");
            }
            "TITLE" | "ROLE" if c.title.is_empty() => c.title = line.value(),
            "TEL" => {
                let val = line.value();
                let val = val.strip_prefix("tel:").unwrap_or(&val).trim().to_owned();
                if !val.is_empty() {
                    c.phones.push((line.type_tags().join(", "), val));
                }
            }
            "EMAIL" => {
                let val = line.value();
                let val = val
                    .strip_prefix("mailto:")
                    .unwrap_or(&val)
                    .trim()
                    .to_owned();
                if !val.is_empty() {
                    c.emails.push((line.type_tags().join(", "), val));
                }
            }
            "ADR" => {
                let raw = if line.is_quoted_printable() {
                    decode_quoted_printable(&line.raw_value)
                } else {
                    line.raw_value.clone()
                };
                let parts = split_escaped_semicolons(&raw);
                // PO Box;Extended;Street;Locality;Region;PostalCode;Country
                let street = parts.get(2).map(String::as_str).unwrap_or("");
                let city = parts.get(3).map(String::as_str).unwrap_or("");
                let region = parts.get(4).map(String::as_str).unwrap_or("");
                let zip = parts.get(5).map(String::as_str).unwrap_or("");
                let country = parts.get(6).map(String::as_str).unwrap_or("");
                let city_zip = [zip, city]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                let formatted = [street, city_zip.as_str(), region, country]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
                if !formatted.is_empty() {
                    c.addresses.push((line.type_tags().join(", "), formatted));
                }
            }
            "URL" => {
                let val = line.value();
                if !val.is_empty() && !c.urls.contains(&val) {
                    c.urls.push(val);
                }
            }
            "BDAY" => {
                let raw = line.value();
                let (_, iso, _) = format_ical_datetime(&raw.replace('-', ""), None);
                // Without its year, `--0821`, it stays as it is.
                c.birthday = if iso.is_empty() { raw } else { iso };
            }
            "NOTE" => c.note = line.value(),
            "PHOTO" if c.photo.is_none() => {
                c.photo = decode_photo(&line);
            }
            _ => {}
        }
    }

    if contacts.is_empty() {
        return Err("Not a valid vCard file (no contacts found)".into());
    }
    Ok(contacts)
}

fn decode_photo(line: &ContentLine) -> Option<Vec<u8>> {
    let raw = line.raw_value.trim();
    let b64 = if let Some((_, after)) = raw.split_once(";base64,") {
        after
    } else if line.is_base64() {
        raw
    } else {
        return None;
    };
    let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.len() > 8 * 1024 * 1024 {
        return None;
    }
    base64::engine::general_purpose::STANDARD
        .decode(&clean)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&clean))
        .ok()
}
