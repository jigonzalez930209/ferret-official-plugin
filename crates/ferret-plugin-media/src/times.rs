//! The moments of a video, as people write them.
use ferret_plugin_sdk::tr;

/// `90`, `1:30`, `1:02:03.5`, in seconds.
fn parse(text: &str) -> Option<f64> {
    let parts: Vec<_> = text.trim().split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let mut total = 0.0;
    for part in parts {
        let part = part.trim().replace(',', ".");
        // Neither `-5` nor `inf`, which are numbers too.
        if !part.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        total = total * 60.0 + part.parse::<f64>().ok()?;
    }
    Some(total)
}

pub fn moment(text: &str, lang: &str) -> Result<f64, String> {
    parse(text).ok_or_else(|| {
        tr(
            lang,
            "Write the moment as minutes and seconds, for example 1:20",
            "Escribe el momento en minutos y segundos, por ejemplo 1:20",
        )
        .into()
    })
}

/// `0:10-0:45`. Without an end, up to the end.
pub fn range(text: &str, lang: &str) -> Result<(f64, f64), String> {
    let (from, to) = text.split_once(['-', '–', '—']).unwrap_or((text, ""));
    let from = parse(from);
    let to = if to.trim().is_empty() {
        Some(f64::INFINITY)
    } else {
        parse(to)
    };
    match (from, to) {
        (Some(from), Some(to)) if to > from => Ok((from, to)),
        _ => Err(tr(
            lang,
            "Write from when to when, for example 0:10-0:45",
            "Escribe desde cuándo hasta cuándo, por ejemplo 0:10-0:45",
        )
        .into()),
    }
}

/// `1:05`, or `1:02:03`.
pub fn show(seconds: Option<f64>) -> String {
    let Some(s) = seconds.filter(|s| s.is_finite()) else {
        return "—".into();
    };
    let s = s.round() as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_are_read_as_people_write_them() {
        assert_eq!(range("0:10-0:45", "en"), Ok((10.0, 45.0)));
        assert_eq!(range(" 1:02:03,5 – 1:02:05 ", "en"), Ok((3723.5, 3725.0)));
        assert_eq!(range("90", "en"), Ok((90.0, f64::INFINITY)));
        assert_eq!(moment("1:20", "en"), Ok(80.0));
        for bad in ["", "a", "0:45-0:10", "5-5", "-5", "1:2:3:4", "inf", "nan-3"] {
            assert!(range(bad, "es").is_err(), "{bad}");
        }
        assert_eq!(show(Some(3723.4)), "1:02:03");
        assert_eq!(show(Some(65.0)), "1:05");
    }
}
