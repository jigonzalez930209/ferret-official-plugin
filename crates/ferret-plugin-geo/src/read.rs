//! The routes and places of each kind of file.
use std::io::Cursor;

use ferret_plugin_sdk::read_limited;
use roxmltree::{Document, Node};
use serde_json::Value;

/// Of the file, and of what is packed inside.
pub const MOST: u64 = 128 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub lon: f64,
    pub lat: f64,
    /// Metres.
    pub height: Option<f64>,
    /// Seconds since 1970.
    pub time: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub name: String,
    /// Closed, as the border of a country.
    pub area: bool,
    pub points: Vec<Point>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub point: Point,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Map {
    pub name: String,
    pub lines: Vec<Line>,
    pub places: Vec<Place>,
}

pub fn read(bytes: &[u8], ext: &str) -> Result<Map, String> {
    let mut map = match ext {
        "geojson" => geojson(bytes)?,
        "fit" => fit(bytes)?,
        "kmz" => {
            let packed = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
            let name = packed
                .file_names()
                .filter_map(Result::ok)
                .filter(|n| n.to_lowercase().ends_with(".kml"))
                // The main one is at the top.
                .min_by_key(|n| (n.matches('/').count(), n.len()))
                .ok_or("There is no map inside")?
                .into_owned();
            let mut packed = packed;
            let file = packed.by_name(&name).map_err(|e| e.to_string())?;
            kml(&text(&read_limited(file, MOST, "The map")?))?
        }
        "kml" => kml(&text(bytes))?,
        "tcx" => tcx(&text(bytes))?,
        _ => gpx(&text(bytes))?,
    };
    let real = |p: &Point| {
        p.lat.is_finite() && p.lon.is_finite() && p.lat.abs() <= 90.0 && p.lon.abs() <= 360.0
    };
    for line in &mut map.lines {
        line.points.retain(real);
    }
    map.lines.retain(|l| l.points.len() > 1);
    map.places.retain(|p| real(&p.point));
    if map.lines.is_empty() && map.places.is_empty() {
        return Err("There are no routes or places in it".into());
    }
    Ok(map)
}

fn text(bytes: &[u8]) -> String {
    let wide = |little: bool| {
        let units = bytes[2..].as_chunks::<2>().0.iter().map(|b| {
            let b = *b;
            if little {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            }
        });
        String::from_utf16_lossy(&units.collect::<Vec<_>>())
    };
    match bytes {
        [0xff, 0xfe, ..] => wide(true),
        [0xfe, 0xff, ..] => wide(false),
        _ => String::from_utf8_lossy(bytes)
            .trim_start_matches('\u{feff}')
            .to_owned(),
    }
}

fn xml(source: &str) -> Result<Document<'_>, String> {
    Document::parse(source).map_err(|e| format!("The file is damaged: {e}"))
}

/// The first child with this name, whatever its namespace.
fn child<'a, 'b>(node: Node<'a, 'b>, name: &str) -> Option<Node<'a, 'b>> {
    node.children().find(|n| n.tag_name().name() == name)
}

fn words(node: Node, name: &str) -> String {
    let text = child(node, name).and_then(|n| n.text()).unwrap_or("");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn number(node: Node, name: &str) -> Option<f64> {
    child(node, name)?.text()?.trim().parse().ok()
}

fn gpx(source: &str) -> Result<Map, String> {
    let doc = xml(source)?;
    let root = doc.root_element();
    if root.tag_name().name() != "gpx" {
        return Err("It is not a GPX file".into());
    }
    let point = |n: Node| {
        Some(Point {
            lon: n.attribute("lon")?.trim().parse().ok()?,
            lat: n.attribute("lat")?.trim().parse().ok()?,
            height: number(n, "ele"),
            time: child(n, "time").and_then(|t| t.text()).and_then(seconds),
        })
    };
    let mut map = Map {
        name: child(root, "metadata").map_or_else(|| words(root, "name"), |m| words(m, "name")),
        ..Default::default()
    };
    for n in root.children() {
        match n.tag_name().name() {
            "wpt" => map.places.extend(point(n).map(|point| Place {
                name: words(n, "name"),
                point,
            })),
            "rte" => map.lines.push(Line {
                name: words(n, "name"),
                area: false,
                points: n
                    .children()
                    .filter(|p| p.tag_name().name() == "rtept")
                    .filter_map(point)
                    .collect(),
            }),
            "trk" => {
                let parts = n.children().filter(|s| s.tag_name().name() == "trkseg");
                map.lines.extend(parts.map(|part| Line {
                    name: words(n, "name"),
                    area: false,
                    points: part.children().filter_map(point).collect(),
                }));
            }
            _ => {}
        }
    }
    Ok(map)
}

fn tcx(source: &str) -> Result<Map, String> {
    let doc = xml(source)?;
    let mut map = Map::default();
    for track in doc
        .descendants()
        .filter(|n| n.tag_name().name() == "Track" && n.is_element())
    {
        let sport = track
            .ancestors()
            .find_map(|a| a.attribute("Sport"))
            .unwrap_or("");
        let course = track.ancestors().find(|a| a.tag_name().name() == "Course");
        let points = track.children().filter_map(|p| {
            let place = child(p, "Position")?;
            Some(Point {
                lon: number(place, "LongitudeDegrees")?,
                lat: number(place, "LatitudeDegrees")?,
                height: number(p, "AltitudeMeters"),
                time: child(p, "Time").and_then(|t| t.text()).and_then(seconds),
            })
        });
        let points: Vec<Point> = points.collect();
        let name = course.map_or_else(|| sport.to_owned(), |c| words(c, "Name"));
        // Laps are one after another: they are the same route.
        match map.lines.last_mut() {
            Some(last) if last.name == name => last.points.extend(points),
            _ => map.lines.push(Line {
                name,
                area: false,
                points,
            }),
        }
    }
    Ok(map)
}

fn kml(source: &str) -> Result<Map, String> {
    let doc = xml(source)?;
    let root = doc.root_element();
    let mut map = Map {
        name: child(root, "Document").map_or_else(String::new, |d| words(d, "name")),
        ..Default::default()
    };
    let triple = |t: &str, by: char| {
        let mut n = t.split(by).map(|v| v.trim().parse::<f64>().ok());
        Some(Point {
            lon: n.next()??,
            lat: n.next()??,
            height: n.next().flatten(),
            time: None,
        })
    };
    for n in doc.descendants().filter(Node::is_element) {
        let name = || {
            let mark = n
                .ancestors()
                .find(|a| a.tag_name().name() == "Placemark" || a.tag_name().name() == "Document");
            mark.map_or_else(String::new, |m| words(m, "name"))
        };
        let points = || -> Vec<Point> {
            let text = child(n, "coordinates").and_then(|c| c.text()).unwrap_or("");
            text.split_whitespace()
                .filter_map(|t| triple(t, ','))
                .collect()
        };
        match n.tag_name().name() {
            "Point" => map.places.extend(points().first().map(|p| Place {
                name: name(),
                point: *p,
            })),
            kind @ ("LineString" | "LinearRing") => map.lines.push(Line {
                name: name(),
                area: kind == "LinearRing",
                points: points(),
            }),
            // The places and the moments, each in its own list.
            "Track" => {
                let list = |what: &'static str| {
                    n.children()
                        .filter(move |c| c.tag_name().name() == what)
                        .filter_map(|c| c.text())
                };
                let times: Vec<_> = list("when").map(seconds).collect();
                let places = list("coord").filter_map(|t| triple(t.trim(), ' '));
                map.lines.push(Line {
                    name: name(),
                    area: false,
                    points: places
                        .enumerate()
                        .map(|(i, p)| Point {
                            time: times.get(i).copied().flatten(),
                            ..p
                        })
                        .collect(),
                });
            }
            _ => {}
        }
    }
    Ok(map)
}

fn geojson(bytes: &[u8]) -> Result<Map, String> {
    let value: Value = serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
        .map_err(|e| format!("The file is damaged: {e}"))?;
    let mut map = Map {
        name: value["name"].as_str().unwrap_or("").to_owned(),
        ..Default::default()
    };
    shapes(&value, "", &mut map);
    Ok(map)
}

fn shapes(value: &Value, name: &str, map: &mut Map) {
    let point = |v: &Value| {
        Some(Point {
            lon: v.get(0)?.as_f64()?,
            lat: v.get(1)?.as_f64()?,
            height: v.get(2).and_then(Value::as_f64),
            time: None,
        })
    };
    let points = |v: &Value| -> Vec<Point> {
        let all = v.as_array().into_iter().flatten();
        all.filter_map(point).collect()
    };
    let many = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let at = &value["coordinates"];
    let mut line = |v: &Value, area: bool| {
        map.lines.push(Line {
            name: name.to_owned(),
            area,
            points: points(v),
        });
    };
    match value["type"].as_str().unwrap_or("") {
        "FeatureCollection" => {
            for f in value["features"].as_array().into_iter().flatten() {
                shapes(f, "", map);
            }
        }
        "Feature" => {
            let about = &value["properties"];
            let keys = ["name", "Name", "NAME", "title", "id"];
            let name = keys.iter().find_map(|k| match &about[*k] {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            });
            shapes(&value["geometry"], &name.unwrap_or_default(), map);
        }
        "GeometryCollection" => {
            for g in value["geometries"].as_array().into_iter().flatten() {
                shapes(g, name, map);
            }
        }
        "Point" => map.places.extend(point(at).map(|point| Place {
            name: name.to_owned(),
            point,
        })),
        "MultiPoint" => map.places.extend(points(at).into_iter().map(|point| Place {
            name: name.to_owned(),
            point,
        })),
        "LineString" => line(at, false),
        "MultiLineString" => many(at).iter().for_each(|l| line(l, false)),
        "Polygon" => many(at).iter().for_each(|l| line(l, true)),
        "MultiPolygon" => many(at).iter().flat_map(&many).for_each(|l| line(&l, true)),
        _ => {}
    }
}

/// What a kind of message has: its number, and the number, size and kind of each field.
struct Shape {
    message: u16,
    big: bool,
    fields: Vec<(u8, usize)>,
}

/// The files of Garmin watches and others: messages that first say how they are.
fn fit(bytes: &[u8]) -> Result<Map, String> {
    let damaged = "The file is damaged";
    let head = usize::from(*bytes.first().ok_or(damaged)?);
    if head < 12 || bytes.get(8..12) != Some(b".FIT") {
        return Err("It is not a FIT file".into());
    }
    let size = bytes[4..8].try_into().map_or(0, u32::from_le_bytes) as usize;
    let end = head.saturating_add(size).min(bytes.len());
    let mut rest = bytes.get(head..end).ok_or(damaged)?;
    let mut shapes: [Option<Shape>; 16] = Default::default();
    let mut points = Vec::new();
    let mut now = None;
    // One that was cut, as when the battery ends, shows as far as it goes.
    while let Some(message) = next(&mut rest, &mut shapes, &mut now) {
        points.extend(message);
    }
    Ok(Map {
        lines: vec![Line {
            points,
            ..Default::default()
        }],
        ..Default::default()
    })
}

fn take<'a>(rest: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (first, after) = rest.split_at_checked(n)?;
    *rest = after;
    Some(first)
}

/// The next message, with its place if it has one. Nothing at the end.
fn next(
    rest: &mut &[u8],
    shapes: &mut [Option<Shape>; 16],
    now: &mut Option<u32>,
) -> Option<Option<Point>> {
    let head = take(rest, 1)?[0];
    let short = head & 0x80 != 0;
    if !short && head & 0x40 != 0 {
        let about = take(rest, 5)?;
        let big = about[1] == 1;
        let number = [about[2], about[3]];
        let mut fields = Vec::new();
        for f in take(rest, usize::from(about[4]) * 3)?.as_chunks::<3>().0 {
            fields.push((f[0], usize::from(f[1])));
        }
        // Those of the maker, which are only skipped.
        if head & 0x20 != 0 {
            let n = usize::from(take(rest, 1)?[0]);
            for f in take(rest, n * 3)?.as_chunks::<3>().0 {
                fields.push((u8::MAX, usize::from(f[1])));
            }
        }
        shapes[usize::from(head & 15)] = Some(Shape {
            message: if big {
                u16::from_be_bytes(number)
            } else {
                u16::from_le_bytes(number)
            },
            big,
            fields,
        });
        return Some(None);
    }
    let kind = if short { (head >> 5) & 3 } else { head & 15 };
    let shape = shapes[usize::from(kind)].as_ref()?;
    if let (true, Some(before)) = (short, *now) {
        // Only the last bits of the time.
        let last = u32::from(head & 31);
        let next = (before & !31) | last;
        *now = Some(if last < before & 31 {
            next.wrapping_add(32)
        } else {
            next
        });
    }
    let (mut lat, mut lon, mut height) = (None, None, None);
    for &(field, size) in &shape.fields {
        let raw = take(rest, size)?;
        let value = raw.iter().enumerate().fold(0_u32, |all, (i, b)| {
            let place = if shape.big { size - 1 - i } else { i };
            if place < 4 {
                all | u32::from(*b) << (8 * place)
            } else {
                all
            }
        });
        let there = match size {
            4 => value != u32::MAX && value != 0x7fff_ffff,
            2 => value != 0xffff,
            _ => false,
        };
        if !there {
            continue;
        }
        if field == 253 {
            *now = Some(value);
        }
        if shape.message == 20 {
            let degrees = f64::from(value as i32) * 180.0 / 2_147_483_648.0;
            let metres = f64::from(value) / 5.0 - 500.0;
            match (field, size) {
                (0, 4) => lat = Some(degrees),
                (1, 4) => lon = Some(degrees),
                (78, 4) => height = Some(metres),
                (2, 2) => height = height.or(Some(metres)),
                _ => {}
            }
        }
    }
    // Its years begin at the end of 1989.
    let time = now.map(|t| f64::from(t) + 631_065_600.0);
    Some(match (lon, lat) {
        (Some(lon), Some(lat)) => Some(Point {
            lon,
            lat,
            height,
            time,
        }),
        _ => None,
    })
}

/// `2026-05-01T10:20:30.5Z` or with its hours of difference, in seconds since 1970.
pub fn seconds(text: &str) -> Option<f64> {
    let text = text.trim();
    let (day, hour) = text.split_once(['T', ' ']).unwrap_or((text, "0:0:0"));
    let mut d = day.splitn(3, '-').map(|v| v.parse::<i64>().ok());
    let (y, m, d) = (d.next()??, d.next()??, d.next()??);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(1800..3000).contains(&y) {
        return None;
    }
    let (hour, ahead) = match hour.find(['Z', 'z', '+', '-']) {
        Some(i) => {
            let zone = hour[i..].trim_start_matches(['Z', 'z']);
            let (h, m) = zone
                .get(1..)
                .map(|z| {
                    z.split_once(':')
                        .unwrap_or(z.split_at_checked(2).unwrap_or((z, "0")))
                })
                .unwrap_or(("0", "0"));
            let ahead =
                h.parse::<f64>().unwrap_or(0.0) * 3600.0 + m.parse::<f64>().unwrap_or(0.0) * 60.0;
            (
                &hour[..i],
                if zone.starts_with('-') { -ahead } else { ahead },
            )
        }
        None => (hour, 0.0),
    };
    let mut h = hour.splitn(3, ':').map(|v| v.parse::<f64>().ok());
    let (h, min, s) = (h.next()??, h.next()??, h.next().flatten().unwrap_or(0.0));
    // Days from 1970, with the year beginning in March.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719_468;
    Some(days as f64 * 86_400.0 + h * 3600.0 + min * 60.0 + s - ahead)
}

/// The other way round, in universal time.
pub fn date(seconds: f64) -> String {
    let whole = seconds.floor() as i64;
    let (days, rest) = (whole.div_euclid(86_400) + 719_468, whole.rem_euclid(86_400));
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let y = yoe + era * 400 + i64::from(m <= 2);
    let (h, min, s) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}Z")
}
