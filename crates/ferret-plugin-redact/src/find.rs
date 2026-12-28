//! What is private in a text.
use std::net::Ipv6Addr;
use std::ops::Range;
use std::sync::LazyLock;

use ferret_plugin_sdk::tr;
use regex::Regex;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Word,
    Secret,
    Card,
    Bank,
    Id,
    Email,
    Phone,
    Address,
    User,
}

impl Kind {
    pub fn text(self, lang: &str) -> &'static str {
        match self {
            Self::Word => tr(lang, "Your words", "Tus palabras"),
            Self::Secret => tr(lang, "Passwords and keys", "Contraseñas y claves"),
            Self::Card => tr(lang, "Cards", "Tarjetas"),
            Self::Bank => tr(lang, "Bank accounts", "Cuentas bancarias"),
            Self::Id => tr(lang, "Identity numbers", "Números de identidad"),
            Self::Email => tr(lang, "Emails", "Correos"),
            Self::Phone => tr(lang, "Phones", "Teléfonos"),
            Self::Address => tr(lang, "Network addresses", "Direcciones de red"),
            Self::User => tr(lang, "Name of the user", "Nombre del usuario"),
        }
    }

    /// What goes in its place. It has only letters, so that it breaks no kind of file.
    pub fn mark(self) -> &'static str {
        match self {
            Self::Word => "REMOVED",
            Self::Secret => "REMOVED-SECRET",
            Self::Card => "REMOVED-CARD",
            Self::Bank => "REMOVED-ACCOUNT",
            Self::Id => "REMOVED-ID",
            Self::Email => "REMOVED-EMAIL",
            Self::Phone => "REMOVED-PHONE",
            Self::Address => "REMOVED-ADDRESS",
            Self::User => "REMOVED-USER",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub kind: Kind,
    pub at: Range<usize>,
}

type Good = fn(&str) -> bool;

/// What it looks like, and whether it really is one.
type Rule = (Kind, Regex, Good);

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let any: Good = |_| true;
    let all: [(Kind, &str, Good); 20] = [
        (
            Kind::Secret,
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|\z)",
            any,
        ),
        (Kind::Secret, r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b", any),
        (
            Kind::Secret,
            r"\b(?:gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,}|glpat-[A-Za-z0-9_-]{20,})",
            any,
        ),
        (Kind::Secret, r"\bxox[abeoprs]-[A-Za-z0-9-]{10,}", any),
        (Kind::Secret, r"\bAIza[0-9A-Za-z_-]{35}", any),
        (
            Kind::Secret,
            r"\b(?:sk|pk|rk)[-_](?:live|test|proj|ant)[-_][A-Za-z0-9_-]{16,}",
            any,
        ),
        (
            Kind::Secret,
            r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]*",
            any,
        ),
        (
            Kind::Secret,
            r"(?i)\b(?:bearer|basic) +([A-Za-z0-9._~+/-]{12,}=*)",
            any,
        ),
        (
            Kind::Secret,
            r"\b[a-z][a-z0-9+.-]*://[^\s/:@]*:([^\s/@]+)@",
            any,
        ),
        (
            Kind::Secret,
            r#"(?i)(?:passw(?:or)?d|passwd|pwd|secret|token|api[_-]?key|access[_-]?key|private[_-]?key|contraseña|clave)["']?\s*[:=]\s*["']?([^\s"',;&<>]{4,})"#,
            |t| {
                !matches!(
                    t.to_lowercase().as_str(),
                    "true" | "false" | "null" | "none"
                )
            },
        ),
        (
            Kind::Bank,
            r"\b[A-Z]{2}\d{2}(?: ?[A-Z0-9]{4}){2,7}(?: ?[A-Z0-9]{1,3})?\b",
            iban,
        ),
        (
            Kind::Card,
            r"\b[2-6]\d{3}(?:[ -]?\d{4}){2}[ -]?\d{1,7}\b|\b3[47]\d{2}[ -]?\d{6}[ -]?\d{5}\b",
            card,
        ),
        (
            Kind::Id,
            r"(?i)\b(?:\d{8}|[xyz][ -]?\d{7})[ -]?[a-z]\b",
            spanish,
        ),
        (Kind::Id, r"\b(?:[0-8]\d{2})-\d{2}-\d{4}\b", |t| {
            !t.starts_with("000") && !t.starts_with("666")
        }),
        (
            Kind::Email,
            r"(?i)\b[a-z0-9._%+-]+@(?:[a-z0-9-]+\.)+[a-z]{2,24}\b",
            any,
        ),
        (Kind::Phone, r"\+\d(?:[ .()-]{0,2}\d){7,14}\b", any),
        (
            Kind::Phone,
            r"\b[6789]\d{2}(?:[ .-]?\d{3}){2}\b|\b[6789]\d{2}(?:[ .-]\d{2}){3}\b|\(\d{3}\) ?\d{3}[ .-]\d{4}\b|\b[2-9]\d{2}[.-]\d{3}[.-]\d{4}\b",
            any,
        ),
        (Kind::Address, r"\b(?:\d{1,3}\.){3}\d{1,3}\b", address),
        (
            Kind::Address,
            r"(?i)\b(?:[0-9a-f]{2}[:-]){5}[0-9a-f]{2}\b|(?:[0-9a-f]{0,4}:){2,7}[0-9a-f]{1,4}\b",
            hardware,
        ),
        (
            Kind::User,
            r#"(?:/home/|/Users/|[A-Za-z]:\\{1,2}Users\\{1,2})([^/\\\s"'<>:]+)"#,
            |t| !matches!(t, "Public" | "Shared" | "Default" | "user" | "username"),
        ),
    ];
    let made = all
        .into_iter()
        .filter_map(|(kind, text, good)| Some((kind, Regex::new(text).ok()?, good)));
    made.collect()
});

fn digits(text: &str) -> Vec<u32> {
    text.chars().filter_map(|c| c.to_digit(10)).collect()
}

/// The sum that every card number has (Luhn).
fn card(text: &str) -> bool {
    let all = digits(text);
    let sum: u32 = all
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| match i % 2 {
            0 => *d,
            _ if *d > 4 => d * 2 - 9,
            _ => d * 2,
        })
        .sum();
    (13..=19).contains(&all.len()) && sum.is_multiple_of(10) && all.iter().any(|d| *d != all[0])
}

/// The remainder that every account number has.
fn iban(text: &str) -> bool {
    let all: Vec<char> = text.chars().filter(|c| *c != ' ').collect();
    if !(15..=34).contains(&all.len()) {
        return false;
    }
    let rest = all[4..]
        .iter()
        .chain(&all[..4])
        .filter_map(|c| c.to_digit(36));
    rest.fold(0, |n, d| (n * if d > 9 { 100 } else { 10 } + d) % 97) == 1
}

/// The letter that every DNI and NIE has.
fn spanish(text: &str) -> bool {
    let all: Vec<char> = text
        .to_uppercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let Some((letter, rest)) = all.split_last() else {
        return false;
    };
    let number = rest.iter().fold(0u32, |n, c| {
        n * 10
            + c.to_digit(10).unwrap_or(match c {
                'Y' => 1,
                'Z' => 2,
                _ => 0,
            })
    });
    "TRWAGMYFPDXBNJZSQVHLCKE"
        .chars()
        .nth((number % 23) as usize)
        == Some(*letter)
}

/// Not that of the same computer, nor the version of a program.
fn address(text: &str) -> bool {
    let parts: Vec<Option<u8>> = text.split('.').map(|p| p.parse().ok()).collect();
    parts.iter().all(Option::is_some)
        && !text.starts_with("127.")
        && !text.starts_with("0.")
        && !text.starts_with("255.")
        && parts.iter().flatten().any(|p| *p > 9)
}

fn hardware(text: &str) -> bool {
    if text.len() == 17 && text.split([':', '-']).all(|p| p.len() == 2) {
        return true;
    }
    // An hour has colons too.
    text.contains(|c: char| c.is_ascii_alphabetic())
        && text.contains(|c: char| c.is_ascii_digit())
        && text.parse::<Ipv6Addr>().is_ok_and(|a| !a.is_loopback())
}

fn number(kind: Kind) -> bool {
    matches!(kind, Kind::Card | Kind::Phone | Kind::Id)
}

/// The end of `0.612345678` is not a phone.
fn in_decimal(text: &str, at: &Range<usize>) -> bool {
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let before = text[..at.start].strip_suffix('.');
    let after = text[at.end..].strip_prefix('.');
    before.is_some_and(|b| digit(b.chars().next_back()))
        || after.is_some_and(|a| digit(a.chars().next()))
}

/// Looks for all of it, and for the words of the user.
pub struct Finder {
    words: Option<Regex>,
}

impl Finder {
    pub fn new(words: &str) -> Self {
        let each = words
            .split([',', ';', '\n'])
            .map(str::trim)
            .filter(|w| w.chars().count() > 1);
        let mut each: Vec<String> = each
            .map(|w| {
                // However it is broken into lines, and not inside a longer word.
                let own: Vec<String> = w.split_whitespace().map(regex::escape).collect();
                let edge = |c: Option<char>| {
                    if c.is_some_and(char::is_alphanumeric) {
                        r"\b"
                    } else {
                        ""
                    }
                };
                format!(
                    "{}{}{}",
                    edge(w.chars().next()),
                    own.join(r"\s+"),
                    edge(w.chars().next_back())
                )
            })
            .collect();
        each.sort_by_key(|w| std::cmp::Reverse(w.len()));
        let one = format!("(?i){}", each.join("|"));
        Self {
            words: Regex::new(&one).ok().filter(|_| !each.is_empty()),
        }
    }

    /// In order, and none over another.
    pub fn find(&self, text: &str) -> Vec<Found> {
        let mut all = Vec::new();
        if let Some(words) = &self.words {
            all.extend(words.find_iter(text).map(|m| Found {
                kind: Kind::Word,
                at: m.range(),
            }));
        }
        for (kind, rule, good) in RULES.iter() {
            for one in rule.captures_iter(text) {
                let Some(m) = one.get(1).or(one.get(0)) else {
                    continue;
                };
                if good(m.as_str())
                    && !(number(*kind) && in_decimal(text, &m.range()))
                    && !m.as_str().starts_with("REMOVED")
                {
                    all.push(Found {
                        kind: *kind,
                        at: m.range(),
                    });
                }
            }
        }
        all.sort_by_key(|f| (f.at.start, std::cmp::Reverse(f.at.end)));
        let mut out: Vec<Found> = Vec::new();
        for one in all {
            match out.last_mut() {
                // Both are removed as one.
                Some(last) if one.at.start < last.at.end => {
                    last.at.end = last.at.end.max(one.at.end)
                }
                _ => out.push(one),
            }
        }
        out
    }
}

/// So that who looks knows which one it is, and nobody else.
pub fn half(text: &str) -> String {
    let all: Vec<char> = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    match all.len() {
        0..=3 => "•••".into(),
        4..=7 => format!("{}•••", all[0]),
        n => format!("{}{}•••{}", all[0], all[1], all[n - 1]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(Kind, String)> {
        let found = Finder::new("Ana Pérez, melón").find(text);
        found
            .into_iter()
            .map(|f| (f.kind, text[f.at].to_owned()))
            .collect()
    }

    #[test]
    fn finds_what_is_private_and_nothing_else() {
        for (text, kind, what) in [
            (
                "write to ana.p@example.com.",
                Kind::Email,
                "ana.p@example.com",
            ),
            ("tel 612 34 56 78 now", Kind::Phone, "612 34 56 78"),
            ("call +44 20 7946 0958", Kind::Phone, "+44 20 7946 0958"),
            ("call (212) 555-0142", Kind::Phone, "(212) 555-0142"),
            (
                "IBAN ES91 2100 0418 4502 0005 1332",
                Kind::Bank,
                "ES91 2100 0418 4502 0005 1332",
            ),
            (
                "card 4111 1111 1111 1111",
                Kind::Card,
                "4111 1111 1111 1111",
            ),
            ("DNI 12345678Z", Kind::Id, "12345678Z"),
            ("NIE X1234567L", Kind::Id, "X1234567L"),
            ("SSN 078-05-1120", Kind::Id, "078-05-1120"),
            ("password = \"kiwi1234\"", Kind::Secret, "kiwi1234"),
            ("postgres://ana:s3cr3t@db/x", Kind::Secret, "s3cr3t"),
            ("from 192.168.1.20 at", Kind::Address, "192.168.1.20"),
            ("mac 3c:22:fb:01:9a:7e", Kind::Address, "3c:22:fb:01:9a:7e"),
            ("on fe80::1c2a:9bff ok", Kind::Address, "fe80::1c2a:9bff"),
            ("open /home/ana/x.txt", Kind::User, "ana"),
            (r"open C:\Users\ana\x.txt", Kind::User, "ana"),
            ("a banana, a MELÓN, melones", Kind::Word, "MELÓN"),
            ("says ANA\n PÉREZ here", Kind::Word, "ANA\n PÉREZ"),
        ] {
            assert_eq!(kinds(text), [(kind, what.to_owned())], "{text}");
        }
        for text in [
            "2026-12-28 12:30:45 done in 1234567 ms",
            "card 4111 1111 1111 1112",
            "DNI 12345678A",
            "version 1.2.3.4 on 127.0.0.1",
            "ES91 2100 0418 4502 0005 1333",
            "id 1234567890123456789012",
            "token: null",
            "at 40.712776123 and 612345678.25",
            "a::b and std::fs::read",
            "see REMOVED-EMAIL and password=REMOVED-SECRET",
        ] {
            assert_eq!(kinds(text), [], "{text}");
        }
    }

    #[test]
    fn a_key_goes_whole() {
        let key = "-----BEGIN RSA PRIVATE KEY-----\nabc\ndef\n-----END RSA PRIVATE KEY-----";
        assert_eq!(
            kinds(&format!("x {key} y")),
            [(Kind::Secret, key.to_owned())]
        );
    }
}
