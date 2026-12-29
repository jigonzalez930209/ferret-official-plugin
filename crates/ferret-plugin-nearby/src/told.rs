//! What has happened, for Ferret to show it and for the user to find out why something failed.
use std::io::Write;
use std::path::PathBuf;
use std::time::SystemTime;

use ferret_plugin_sdk::{Event, Host, data_dir, tr, trn};

/// The oldest is forgotten when there is more than this.
const MOST: usize = 48 * 1024;

pub fn now() -> u64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.map_or(0, |d| d.as_secs())
}

fn file() -> Option<PathBuf> {
    Some(data_dir().ok()?.join("log.txt"))
}

/// A line of the log. The same thing over and over is written once.
pub fn note(text: &str) {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock();
    let Some(file) = file() else { return };
    let mut all = std::fs::read_to_string(&file).unwrap_or_default();
    let text: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(400)
        .collect();
    let last = all.lines().last().and_then(|l| l.split_once('\t'));
    if last.is_some_and(|(_, before)| before == text) {
        return;
    }
    if all.len() > MOST {
        let half = all.char_indices().map(|(i, _)| i).find(|i| *i > MOST / 2);
        let half = half.and_then(|i| all[i..].find('\n').map(|n| i + n + 1));
        all = all[half.unwrap_or_default()..].to_owned();
    }
    all.push_str(&format!("{}\t{text}\n", now()));
    let _ = std::fs::write(file, all);
}

/// The last lines, the newest first, each with how long ago it was.
pub fn lately(most: usize, lang: &str) -> Vec<String> {
    let all = file().and_then(|f| std::fs::read_to_string(f).ok());
    let all = all.unwrap_or_default();
    let lines = all.lines().rev().filter_map(|l| l.split_once('\t'));
    let told = lines.filter_map(|(at, text)| {
        let ago = now().saturating_sub(at.parse().ok()?);
        Some(format!("{}: {text}", since(ago, lang)))
    });
    told.take(most).collect()
}

fn since(secs: u64, lang: &str) -> String {
    let n = |by: u64| usize::try_from(secs / by).unwrap_or_default();
    let ago = match secs {
        0..60 => return tr(lang, "Just now", "Ahora mismo").into(),
        60..3600 => trn(lang, n(60), ("minute", "minutes"), ("minuto", "minutos")),
        3600..86_400 => trn(lang, n(3600), ("hour", "hours"), ("hora", "horas")),
        _ => trn(lang, n(86_400), ("day", "days"), ("día", "días")),
    };
    if lang.starts_with("es") {
        format!("Hace {ago}")
    } else {
        format!("{ago} ago")
    }
}

fn tell(method: &str, params: &serde_json::Value) {
    let line = serde_json::json!({"jsonrpc": "2.0", "method": method, "params": params});
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

/// Ferret shows how far it is and where it was saved, from 0.40.
fn cards(host: &Host) -> bool {
    host.can("listener-cards")
}

pub fn progress(host: &Host, id: &str, title: &str, text: &str, done: f32) {
    if cards(host) {
        let told = serde_json::json!({"id": id, "title": title, "text": text, "progress": done});
        tell("listener/event", &told);
    }
}

/// It is over: `saved` is one of the things that came.
pub fn over(host: &Host, id: &str, title: &str, text: &str, saved: Option<&PathBuf>) {
    note(&format!("{title}: {text}"));
    let event = Event {
        id: id.into(),
        title: title.into(),
        text: text.into(),
        ..Default::default()
    };
    let mut told = serde_json::json!(event);
    if let Some(saved) = saved.filter(|_| cards(host)) {
        told["saved"] = serde_json::json!(saved);
    }
    tell("listener/event", &told);
}

/// Where it waits, and whether a firewall stops what comes, if it is known.
pub fn ports(host: &Host, tcp: u16, blocked: Option<bool>) {
    if cards(host) {
        let udp = crate::devices::PORT;
        let told = serde_json::json!({"tcp": [tcp], "udp": [udp], "blocked": blocked});
        tell("listener/ports", &told);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn how_long_ago_it_was() {
        assert_eq!(since(5, "en"), "Just now");
        assert_eq!(since(61, "en"), "1 minute ago");
        assert_eq!(since(7300, "es"), "Hace 2 horas");
        assert_eq!(since(200_000, "es"), "Hace 2 días");
    }
}
