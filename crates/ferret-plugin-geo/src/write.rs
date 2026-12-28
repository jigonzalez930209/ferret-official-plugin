//! The same routes and places in another kind of file.
use std::fmt::Write;

use serde_json::{Value, json};

use crate::read::{Map, Point, date};

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

fn name(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("<name>{}</name>", escape(text))
    }
}

pub fn gpx(map: &Map) -> String {
    let inside = |p: &Point| {
        let mut out = String::new();
        if let Some(h) = p.height {
            let _ = write!(out, "<ele>{h:.1}</ele>");
        }
        if let Some(t) = p.time {
            let _ = write!(out, "<time>{}</time>", date(t));
        }
        out
    };
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gpx version=\"1.1\" creator=\"Ferret\" \
         xmlns=\"http://www.topografix.com/GPX/1/1\">\n",
    );
    if !map.name.is_empty() {
        let _ = writeln!(out, "<metadata>{}</metadata>", name(&map.name));
    }
    for place in &map.places {
        let p = &place.point;
        // The order is that of the standard: the height, the time and the name.
        let _ = writeln!(
            out,
            "<wpt lat=\"{:.7}\" lon=\"{:.7}\">{}{}</wpt>",
            p.lat,
            p.lon,
            inside(p),
            name(&place.name)
        );
    }
    for line in &map.lines {
        let _ = writeln!(out, "<trk>{}<trkseg>", name(&line.name));
        for p in &line.points {
            let (lat, lon) = (p.lat, p.lon);
            let _ = writeln!(
                out,
                "<trkpt lat=\"{lat:.7}\" lon=\"{lon:.7}\">{}</trkpt>",
                inside(p)
            );
        }
        out.push_str("</trkseg></trk>\n");
    }
    out + "</gpx>\n"
}

pub fn kml(map: &Map) -> String {
    let place = |p: &Point| match p.height {
        Some(h) => format!("{:.7},{:.7},{h:.1}", p.lon, p.lat),
        None => format!("{:.7},{:.7}", p.lon, p.lat),
    };
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <kml xmlns=\"http://www.opengis.net/kml/2.2\"><Document>{}\n",
        name(&map.name)
    );
    for p in &map.places {
        let _ = writeln!(
            out,
            "<Placemark>{}<Point><coordinates>{}</coordinates></Point></Placemark>",
            name(&p.name),
            place(&p.point)
        );
    }
    for line in &map.lines {
        let all: Vec<_> = line.points.iter().map(place).collect();
        let list = format!("<coordinates>{}</coordinates>", all.join(" "));
        let shape = if line.area {
            format!(
                "<Polygon><outerBoundaryIs><LinearRing>{list}</LinearRing></outerBoundaryIs></Polygon>"
            )
        } else {
            format!("<LineString><tessellate>1</tessellate>{list}</LineString>")
        };
        let _ = writeln!(out, "<Placemark>{}{shape}</Placemark>", name(&line.name));
    }
    out + "</Document></kml>\n"
}

pub fn geojson(map: &Map) -> String {
    let round = |v: f64, by: f64| (v * by).round() / by;
    let place = |p: &Point| {
        let mut at = vec![round(p.lon, 1e7), round(p.lat, 1e7)];
        at.extend(p.height.map(|h| round(h, 10.0)));
        json!(at)
    };
    let feature = |name: &str, kind: &str, at: Value| {
        json!({"type": "Feature", "properties": {"name": name},
            "geometry": {"type": kind, "coordinates": at}})
    };
    let mut all: Vec<Value> = Vec::new();
    all.extend(
        map.places
            .iter()
            .map(|p| feature(&p.name, "Point", place(&p.point))),
    );
    all.extend(map.lines.iter().map(|line| {
        let points: Vec<_> = line.points.iter().map(place).collect();
        if line.area {
            feature(&line.name, "Polygon", json!([points]))
        } else {
            feature(&line.name, "LineString", json!(points))
        }
    }));
    json!({"type": "FeatureCollection", "name": map.name, "features": all}).to_string()
}
