//! The few values worth showing from an APK's binary `AndroidManifest.xml`.

#[derive(Debug, Default, PartialEq)]
pub struct App {
    pub package: String,
    pub version_name: String,
    pub version_code: String,
    pub min_sdk: String,
    pub target_sdk: String,
    pub permissions: Vec<String>,
}

const STRING_POOL: u16 = 0x0001;
const START_ELEMENT: u16 = 0x0102;
const UTF8: u32 = 1 << 8;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk()?) as usize)
}

/// Reads the chunks one after another: a string pool, then the elements that use it.
pub fn parse(data: &[u8]) -> Option<App> {
    let mut app = App::default();
    let mut strings = Vec::new();
    let mut at = usize::from(u16_at(data, 2)?);
    while let (Some(kind), Some(size)) = (u16_at(data, at), u32_at(data, at + 4)) {
        let Some(chunk) = data.get(at..at.checked_add(size)?).filter(|c| c.len() >= 8) else {
            break;
        };
        match kind {
            STRING_POOL => strings = pool(chunk)?,
            START_ELEMENT => element(chunk, &strings, &mut app)?,
            _ => {}
        }
        at += size;
    }
    (!app.package.is_empty()).then_some(app)
}

fn pool(chunk: &[u8]) -> Option<Vec<String>> {
    let count = u32_at(chunk, 8)?;
    let utf8 = u32_at(chunk, 16)? as u32 & UTF8 != 0;
    let start = u32_at(chunk, 20)?;
    let mut out = Vec::new();
    for i in 0..count {
        let at = start.checked_add(u32_at(chunk, 28 + i * 4)?)?;
        out.push(string(chunk, at, utf8).unwrap_or_default());
    }
    Some(out)
}

fn string(chunk: &[u8], mut at: usize, utf8: bool) -> Option<String> {
    if utf8 {
        // Two lengths (characters, then bytes) of one or two bytes each.
        let mut len = 0;
        for _ in 0..2 {
            len = usize::from(*chunk.get(at)?);
            at += 1;
            if len & 0x80 != 0 {
                len = (len & 0x7F) << 8 | usize::from(*chunk.get(at)?);
                at += 1;
            }
        }
        return Some(String::from_utf8_lossy(chunk.get(at..at + len)?).into_owned());
    }
    let mut len = usize::from(u16_at(chunk, at)?);
    at += 2;
    if len & 0x8000 != 0 {
        len = (len & 0x7FFF) << 16 | usize::from(u16_at(chunk, at)?);
        at += 2;
    }
    let units: Vec<u16> = chunk
        .get(at..at.checked_add(len * 2)?)?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some(String::from_utf16_lossy(&units))
}

fn element(chunk: &[u8], strings: &[String], app: &mut App) -> Option<()> {
    let text = |i: usize| strings.get(i).cloned().unwrap_or_default();
    let name = text(u32_at(chunk, 20)?);
    let first = 16 + usize::from(u16_at(chunk, 24)?);
    let size = usize::from(u16_at(chunk, 26)?);
    let count = usize::from(u16_at(chunk, 28)?);
    for i in 0..count {
        let at = first + i * size;
        let key = text(u32_at(chunk, at + 4)?);
        let data = u32_at(chunk, at + 16)?;
        // 3 is a string; the numbers shown here are plain integers.
        let value = if *chunk.get(at + 15)? == 3 {
            text(data)
        } else {
            data.to_string()
        };
        match (name.as_str(), key.as_str()) {
            ("manifest", "package") => app.package = value,
            ("manifest", "versionName") => app.version_name = value,
            ("manifest", "versionCode") => app.version_code = value,
            ("uses-sdk", "minSdkVersion") => app.min_sdk = value,
            ("uses-sdk", "targetSdkVersion") => app.target_sdk = value,
            ("uses-permission", "name") if app.permissions.len() < 60 => {
                let short = value.strip_prefix("android.permission.").unwrap_or(&value);
                app.permissions.push(short.to_owned());
            }
            _ => {}
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_package_and_version() {
        let words = ["manifest", "package", "org.demo", "versionCode"];
        let mut body = Vec::new();
        let mut offsets = Vec::new();
        for w in words {
            offsets.extend((body.len() as u32).to_le_bytes());
            body.extend((w.len() as u16).to_le_bytes());
            body.extend(w.encode_utf16().flat_map(u16::to_le_bytes));
            body.extend([0, 0]);
        }
        let mut pool = vec![1, 0, 28, 0];
        for v in [28 + 16 + body.len() as u32, 4, 0, 0, 28 + 16, 0] {
            pool.extend(v.to_le_bytes());
        }
        pool.extend(offsets);
        pool.extend(body);
        let mut start = vec![2, 1, 16, 0];
        for v in [36 + 40u32, 1, u32::MAX, u32::MAX, 0] {
            start.extend(v.to_le_bytes());
        }
        for v in [20u16, 20, 2, 0, 0, 0] {
            start.extend(v.to_le_bytes());
        }
        for (key, kind, value) in [(1u32, 3u8, 2u32), (3, 16, 42)] {
            start.extend(u32::MAX.to_le_bytes());
            start.extend(key.to_le_bytes());
            start.extend(u32::MAX.to_le_bytes());
            start.extend([8, 0, 0, kind]);
            start.extend(value.to_le_bytes());
        }
        let mut xml = vec![3, 0, 8, 0, 0, 0, 0, 0];
        xml.extend(pool);
        xml.extend(start);
        let app = parse(&xml).unwrap();
        assert_eq!(app.package, "org.demo");
        assert_eq!(app.version_code, "42");
        for len in 0..xml.len() {
            let _ = parse(&xml[..len]);
        }
    }
}
