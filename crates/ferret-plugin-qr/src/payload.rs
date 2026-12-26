//! Structured QR / barcode payload recognizer (Wi-Fi, URLs, vCard/MECARD, OTP, EAN/ISBN, Geo).

use ferret_plugin_sdk::{PreviewBlock, StyledSpan, tr};

pub fn describe_payload(format_name: &str, text: &str, lang: &str) -> Vec<PreviewBlock> {
    let trimmed = text.trim();
    let mut out = Vec::new();

    if let Some(wifi) = parse_wifi(trimmed) {
        out.push(PreviewBlock::field(
            tr(lang, "Kind", "Tipo"),
            format!("{format_name} · {}", tr(lang, "Wi-Fi network", "Red Wi-Fi")),
        ));
        out.push(PreviewBlock::field(
            tr(lang, "Network (SSID)", "Red (SSID)"),
            wifi.ssid,
        ));
        if !wifi.security.is_empty() {
            out.push(PreviewBlock::field(
                tr(lang, "Security", "Seguridad"),
                wifi.security,
            ));
        }
        if !wifi.password.is_empty() {
            out.push(PreviewBlock::field(
                tr(lang, "Password", "Contraseña"),
                wifi.password,
            ));
        }
        if wifi.hidden {
            out.push(PreviewBlock::note(tr(lang, "Hidden network", "Red oculta")));
        }
    } else if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        out.push(PreviewBlock::field(
            tr(lang, "Kind", "Tipo"),
            format!("{format_name} · {}", tr(lang, "Web link", "Enlace web")),
        ));
        out.push(PreviewBlock::Paragraph {
            spans: vec![
                StyledSpan {
                    text: format!("{}: ", tr(lang, "URL", "Dirección")),
                    bold: true,
                    ..Default::default()
                },
                StyledSpan {
                    text: trimmed.to_owned(),
                    url: Some(trimmed.to_owned()),
                    ..Default::default()
                },
            ],
        });
    } else if trimmed.to_ascii_lowercase().starts_with("otpauth://") {
        out.push(PreviewBlock::field(
            tr(lang, "Kind", "Tipo"),
            format!(
                "{format_name} · {}",
                tr(
                    lang,
                    "Two-factor authentication key",
                    "Clave de autenticación 2FA"
                )
            ),
        ));
        if let Some(account) = extract_otp_account(trimmed) {
            out.push(PreviewBlock::field(tr(lang, "Account", "Cuenta"), account));
        }
        out.push(PreviewBlock::note(tr(
            lang,
            "Contains a secret login token: keep it private.",
            "Contiene una clave secreta de acceso: mantenla en privado.",
        )));
    } else if trimmed.starts_with("BEGIN:VCARD") || trimmed.starts_with("MECARD:") {
        out.push(PreviewBlock::field(
            tr(lang, "Kind", "Tipo"),
            format!(
                "{format_name} · {}",
                tr(lang, "Contact card", "Tarjeta de contacto")
            ),
        ));
    } else if trimmed.starts_with("BEGIN:VEVENT") || trimmed.starts_with("BEGIN:VCALENDAR") {
        out.push(PreviewBlock::field(
            tr(lang, "Kind", "Tipo"),
            format!(
                "{format_name} · {}",
                tr(lang, "Calendar event", "Evento de calendario")
            ),
        ));
    } else if let Some(rest) = trimmed
        .strip_prefix("mailto:")
        .or_else(|| trimmed.strip_prefix("MAILTO:"))
    {
        out.push(PreviewBlock::field(
            tr(lang, "Kind", "Tipo"),
            format!(
                "{format_name} · {}",
                tr(lang, "Email", "Correo electrónico")
            ),
        ));
        out.push(PreviewBlock::field(tr(lang, "Address", "Dirección"), rest));
    } else if let Some(rest) = trimmed
        .strip_prefix("tel:")
        .or_else(|| trimmed.strip_prefix("TEL:"))
    {
        out.push(PreviewBlock::field(
            tr(lang, "Kind", "Tipo"),
            format!("{format_name} · {}", tr(lang, "Phone number", "Teléfono")),
        ));
        out.push(PreviewBlock::field(tr(lang, "Phone", "Teléfono"), rest));
    } else if let Some(rest) = trimmed
        .strip_prefix("geo:")
        .or_else(|| trimmed.strip_prefix("GEO:"))
    {
        out.push(PreviewBlock::field(
            tr(lang, "Kind", "Tipo"),
            format!(
                "{format_name} · {}",
                tr(lang, "Geographic coordinates", "Coordenadas geográficas")
            ),
        ));
        out.push(PreviewBlock::field(
            tr(lang, "Coordinates", "Coordenadas"),
            rest,
        ));
    } else if trimmed.len() == 13
        && trimmed.chars().all(|c| c.is_ascii_digit())
        && (trimmed.starts_with("978") || trimmed.starts_with("979"))
    {
        out.push(PreviewBlock::field(
            tr(lang, "Kind", "Tipo"),
            format!("{format_name} · ISBN-13"),
        ));
    } else {
        out.push(PreviewBlock::field(
            tr(lang, "Format", "Formato"),
            format_name,
        ));
    }

    out.push(PreviewBlock::code(None, text.lines()));
    out
}

pub struct WifiInfo {
    pub ssid: String,
    pub security: String,
    pub password: String,
    pub hidden: bool,
}

pub fn parse_wifi(s: &str) -> Option<WifiInfo> {
    let body = s
        .strip_prefix("WIFI:")
        .or_else(|| s.strip_prefix("wifi:"))?;
    let mut ssid = String::new();
    let mut security = String::new();
    let mut password = String::new();
    let mut hidden = false;

    for field in split_wifi_fields(body) {
        if let Some((k, v)) = field.split_once(':') {
            match k.to_ascii_uppercase().as_str() {
                "S" => ssid = v.to_owned(),
                "T" => security = v.to_owned(),
                "P" => password = v.to_owned(),
                "H" => hidden = v.eq_ignore_ascii_case("true") || v == "1",
                _ => {}
            }
        }
    }
    (!ssid.is_empty()).then_some(WifiInfo {
        ssid,
        security,
        password,
        hidden,
    })
}

fn split_wifi_fields(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                cur.push(next);
            }
        } else if c == ';' {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn encode_wifi(ssid: &str, password: &str, security: &str, hidden: bool) -> String {
    let esc = |s: &str| {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            if matches!(c, '\\' | ';' | ',' | ':' | '"') {
                out.push('\\');
            }
            out.push(c);
        }
        out
    };
    let sec = if password.is_empty() || security.eq_ignore_ascii_case("nopass") {
        "nopass"
    } else {
        security
    };
    let mut out = format!("WIFI:T:{};S:{};", esc(sec), esc(ssid));
    if sec != "nopass" && !password.is_empty() {
        out.push_str(&format!("P:{};", esc(password)));
    }
    if hidden {
        out.push_str("H:true;");
    }
    out.push(';');
    out
}

fn extract_otp_account(uri: &str) -> Option<String> {
    let after = uri.split_once("://")?.1;
    let path = after.split_once('/')?.1;
    let label = path.split('?').next()?.trim();
    (!label.is_empty()).then(|| percent_decode(label))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
