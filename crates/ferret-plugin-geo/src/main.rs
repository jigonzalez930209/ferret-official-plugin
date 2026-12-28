#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Routes and places of GPS devices and maps: how they are, how long and how high, and the
//! same in another kind of file.

mod about;
mod draw;
mod read;
mod write;

use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{
    Params, PreviewBlock, Response, free_name, image_frame, run_plugin, save_new, tr, trn,
};
use image::DynamicImage;

use read::Map;

/// Names in the list of routes and places.
const LISTED: usize = 200;

fn main() {
    run_plugin(
        &["preview/render", "action/run"],
        |method, params| match method {
            "action/run" => save(params),
            _ => show(
                params.path.as_deref().ok_or("Missing params.path")?,
                &params.ferret.language,
            ),
        },
    );
}

fn load(path: &Path, lang: &str) -> Result<Map, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > read::MOST {
        return Err(tr(
            lang,
            "The file is too large",
            "El archivo es demasiado grande",
        )
        .into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    read::read(&bytes, &ext.to_lowercase())
}

/// `1 h 02 min`, or `4 min 05 s`.
fn took(seconds: f64) -> String {
    let all = seconds.round() as u64;
    let (h, m, s) = (all / 3600, all / 60 % 60, all % 60);
    if h > 0 {
        format!("{h} h {m:02} min")
    } else {
        format!("{m} min {s:02} s")
    }
}

fn show(path: &Path, lang: &str) -> Result<Response, String> {
    let map = load(path, lang)?;
    let about = about::about(&map);
    let letters = draw::letters();
    let mut frames = Vec::new();
    let pictures = [
        (
            Some(draw::map(&map)),
            tr(
                lang,
                "The route, with the north up",
                "El recorrido, con el norte arriba",
            ),
        ),
        (
            draw::heights(&map),
            tr(lang, "Height along the way", "Altura a lo largo del camino"),
        ),
    ];
    for (i, (svg, label)) in pictures.into_iter().enumerate() {
        if let Some(svg) = svg {
            let picture = DynamicImage::ImageRgba8(draw::paint(&svg, &letters)?);
            frames.push(image_frame("geo", i, picture, Some(label.to_owned()))?);
        }
    }
    let mut blocks = Vec::new();
    if !map.name.is_empty() {
        blocks.push(PreviewBlock::heading(1, map.name.clone()));
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row = |en: &str, es: &str, value: String| {
        rows.push(vec![tr(lang, en, es).to_owned(), value]);
    };
    if about.metres > 0.0 {
        row("Distance", "Distancia", draw::far(about.metres));
    }
    if let Some((low, high)) = about.heights {
        row("Climb", "Subida", format!("{:.0} m", about.up));
        row("Descent", "Bajada", format!("{:.0} m", about.down));
        row("Height", "Altura", format!("{low:.0} – {high:.0} m"));
    }
    if let Some((first, last)) = about.times {
        let day = read::date(first);
        let day = day
            .replace('T', " ")
            .trim_end_matches(":00Z")
            .replace('Z', "");
        row("Begins (UTC)", "Empieza (UTC)", day);
        if last > first {
            row("Total time", "Tiempo total", took(last - first));
        }
    }
    if about.moving > 0.0 {
        row("Moving", "En movimiento", took(about.moving));
        let speed = about.metres / about.moving;
        row("Speed", "Velocidad", format!("{:.1} km/h", speed * 3.6));
        // Of who walks or runs: nobody measures a car like this.
        if speed < 7.0 {
            let each = (1000.0 / speed).round() as u64;
            row(
                "Pace",
                "Ritmo",
                format!("{}:{:02} min/km", each / 60, each % 60),
            );
        }
    }
    if !rows.is_empty() {
        blocks.push(PreviewBlock::Table {
            title: None,
            headers: vec![
                tr(lang, "Detail", "Dato").to_owned(),
                tr(lang, "Value", "Valor").to_owned(),
            ],
            rows,
        });
    }
    let named = |names: Vec<&str>, en: (&str, &str), es: (&str, &str)| {
        let total = names.len();
        let mut names: Vec<&str> = names.into_iter().filter(|n| !n.is_empty()).collect();
        names.dedup();
        if total == 0 || (total == 1 && names.is_empty()) {
            return None;
        }
        let more = names.len().saturating_sub(LISTED);
        names.truncate(LISTED);
        let mut text = names.join("\n");
        if more > 0 {
            text.push_str(&format!("\n+ {more}"));
        }
        Some((trn(lang, total, en, es), text))
    };
    let lines = named(
        map.lines.iter().map(|l| l.name.as_str()).collect(),
        ("route", "routes"),
        ("recorrido", "recorridos"),
    );
    let places = named(
        map.places.iter().map(|p| p.name.as_str()).collect(),
        ("place", "places"),
        ("lugar", "lugares"),
    );
    for (title, names) in [lines, places].into_iter().flatten() {
        blocks.push(PreviewBlock::heading(2, title));
        if !names.is_empty() {
            blocks.push(PreviewBlock::text(names));
        }
    }
    Ok(Response {
        frames,
        blocks,
        ..Default::default()
    })
}

fn save(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let [path] = params.paths.as_slice() else {
        return Err(tr(lang, "Choose one file", "Elige un archivo").into());
    };
    let mut map = load(path, lang)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let (name, text) = match params.action.as_str() {
        "gpx" => (format!("{stem}.gpx"), write::gpx(&map)),
        "kml" => (format!("{stem}.kml"), write::kml(&map)),
        "geojson" => (format!("{stem}.geojson"), write::geojson(&map)),
        "private" => {
            let points = map.lines.iter_mut().flat_map(|l| &mut l.points);
            for p in points.chain(map.places.iter_mut().map(|p| &mut p.point)) {
                p.time = None;
            }
            let word = tr(lang, "without dates", "sin fechas");
            (format!("{stem} ({word}).gpx"), write::gpx(&map))
        }
        other => return Err(format!("Unknown action: {other}")),
    };
    let file: PathBuf = free_name(&path.with_file_name(name));
    save_new(&file, text.as_bytes())?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    Ok(Response {
        message: Some(format!("{} {name}", tr(lang, "Saved as", "Guardado como"))),
        refresh: true,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use read::{Line, Place, Point, date, read, seconds};

    const GPX: &str = r#"<?xml version="1.0"?><gpx version="1.1" xmlns="http://www.topografix.com/GPX/1/1">
<metadata><name>Kiwi &amp; hill</name></metadata>
<wpt lat="-34.6" lon="-58.38"><ele>20</ele><name>Start</name></wpt>
<trk><name>Walk</name><trkseg>
<trkpt lat="-34.600" lon="-58.380"><ele>20</ele><time>2026-05-01T10:00:00Z</time></trkpt>
<trkpt lat="-34.609" lon="-58.380"><ele>50</ele><time>2026-05-01T10:15:00Z</time></trkpt>
<trkpt lat="-34.600" lon="-58.380"><ele>18</ele><time>2026-05-01T10:30:00.5Z</time></trkpt>
</trkseg></trk></gpx>"#;

    #[test]
    fn moments_are_read_and_written() {
        assert_eq!(seconds("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(
            seconds("2026-05-01T10:00:00+02:00"),
            seconds("2026-05-01T08:00:00Z")
        );
        assert_eq!(
            seconds("2026-05-01T10:00:00-0330"),
            seconds("2026-05-01T13:30:00Z")
        );
        for day in [
            "2024-02-29T23:59:59Z",
            "1969-12-31T00:00:01Z",
            "2100-03-01T00:00:00Z",
        ] {
            assert_eq!(date(seconds(day).unwrap()), day);
        }
        assert_eq!(seconds("2026-13-01"), None);
        assert_eq!(seconds("ayer"), None);
    }

    #[test]
    fn a_walk_is_measured() {
        let map = read(GPX.as_bytes(), "gpx").unwrap();
        assert_eq!((map.name.as_str(), map.places.len()), ("Kiwi & hill", 1));
        let a = about::about(&map);
        assert!((a.metres - 2001.5).abs() < 2.0, "{}", a.metres);
        assert_eq!((a.up, a.down, a.heights), (30.0, 32.0, Some((18.0, 50.0))));
        assert_eq!(a.moving, 1800.5);
    }

    #[test]
    fn each_kind_says_the_same() {
        let map = read(GPX.as_bytes(), "gpx").unwrap();
        assert_eq!(
            read(write::gpx(&map).as_bytes(), "gpx").unwrap().places,
            map.places
        );
        let mut still = map.clone();
        still.lines[0].points.iter_mut().for_each(|p| p.time = None);
        assert_eq!(read(write::kml(&map).as_bytes(), "kml").unwrap(), still);
        assert_eq!(
            read(write::geojson(&map).as_bytes(), "geojson").unwrap(),
            still
        );
    }

    #[test]
    fn garmin_and_google_earth() {
        let tcx = r#"<TrainingCenterDatabase xmlns="x"><Activities><Activity Sport="Running"><Lap><Track>
<Trackpoint><Time>2026-05-01T10:00:00Z</Time><Position><LatitudeDegrees>1</LatitudeDegrees><LongitudeDegrees>2</LongitudeDegrees></Position><AltitudeMeters>5</AltitudeMeters></Trackpoint>
<Trackpoint><Time>2026-05-01T10:00:01Z</Time></Trackpoint></Track></Lap><Lap><Track>
<Trackpoint><Position><LatitudeDegrees>1.1</LatitudeDegrees><LongitudeDegrees>2</LongitudeDegrees></Position></Trackpoint>
</Track></Lap></Activity></Activities></TrainingCenterDatabase>"#;
        let map = read(tcx.as_bytes(), "tcx").unwrap();
        assert_eq!((map.lines.len(), map.lines[0].points.len()), (1, 2));
        assert_eq!(map.lines[0].name, "Running");
        let kml = r#"<kml xmlns="http://www.opengis.net/kml/2.2" xmlns:gx="http://www.google.com/kml/ext/2.2"><Document>
<Placemark><name>Park</name><Polygon><outerBoundaryIs><LinearRing><coordinates>0,0 1,0,3 1,1 0,0</coordinates></LinearRing></outerBoundaryIs></Polygon></Placemark>
<Placemark><name>Fly</name><gx:Track><when>2026-05-01T10:00:00Z</when><when>2026-05-01T10:01:00Z</when><gx:coord>2 1 9</gx:coord><gx:coord>2 1.1 9</gx:coord></gx:Track></Placemark>
</Document></kml>"#;
        let map = read(kml.as_bytes(), "kml").unwrap();
        assert!(map.lines[0].area && map.lines[0].name == "Park");
        assert_eq!(map.lines[1].points[1].time, seconds("2026-05-01T10:01:00Z"));
    }

    /// Two places, the second one with only the last bits of its time.
    pub fn fit() -> Vec<u8> {
        let degrees = |v: f64| ((v / 180.0 * 2_147_483_648.0) as i32).to_le_bytes();
        let mut data = vec![
            0x40, 0, 0, 20, 0, 4, 253, 4, 134, 0, 4, 133, 1, 4, 133, 2, 2, 132,
        ];
        data.push(0);
        data.extend(1_000_000_030_u32.to_le_bytes());
        data.extend(degrees(-34.6));
        data.extend(degrees(-58.38));
        data.extend(2600_u16.to_le_bytes());
        data.extend([0x41, 0, 0, 20, 0, 2, 0, 4, 133, 1, 4, 133, 0xa0 | 5]);
        data.extend(degrees(-34.61));
        data.extend(degrees(-58.38));
        let mut out = vec![14, 0x10, 0, 0];
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(b".FIT\0\0");
        out.extend(data);
        out.extend([0, 0]);
        out
    }

    #[test]
    fn a_watch_that_saves_room() {
        let points = read(&fit(), "fit").unwrap().lines[0].points.clone();
        assert_eq!(points.len(), 2);
        assert!((points[0].lat + 34.6).abs() < 1e-6 && (points[1].lon + 58.38).abs() < 1e-6);
        assert_eq!((points[0].height, points[1].height), (Some(20.0), None));
        let first = 1_000_000_030.0 + 631_065_600.0;
        let last = f64::from((1_000_000_030_u32 & !31) | 5);
        let last = if last < 1_000_000_030.0 {
            last + 32.0
        } else {
            last
        };
        assert_eq!(points[0].time, Some(first));
        assert_eq!(points[1].time, Some(last + 631_065_600.0));
        // Cut anywhere, it says so or shows what there is.
        for n in 0..fit().len() {
            let _ = read(&fit()[..n], "fit");
        }
    }

    #[test]
    fn it_is_drawn_also_where_the_day_changes() {
        let at = |lon: f64, lat: f64| Point {
            lon,
            lat,
            ..Default::default()
        };
        let line = |points| Line {
            points,
            ..Default::default()
        };
        let map = Map {
            lines: vec![line(vec![at(179.0, -17.0), at(-179.0, -18.0)])],
            places: vec![Place {
                name: "<Fiji> & more".into(),
                point: at(180.0, -17.5),
            }],
            ..Default::default()
        };
        let svg = draw::map(&map);
        // Not from one side of the world to the other.
        assert!(svg.contains("200 km") || svg.contains("50 km"), "{svg}");
        assert!(draw::paint(&svg, &draw::letters()).unwrap().width() == 1400);
        assert!(draw::heights(&map).is_none());
        let alone = Map {
            lines: Vec::new(),
            ..map
        };
        assert!(draw::paint(&draw::map(&alone), &draw::letters()).is_ok());
    }

    #[test]
    fn a_copy_without_dates() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a.gpx");
        std::fs::write(&path, GPX).unwrap();
        let shown = show(&path, "es").unwrap();
        assert_eq!(shown.frames.len(), 2);
        let params = Params {
            action: "private".into(),
            paths: vec![path],
            ..Default::default()
        };
        save(&params).unwrap();
        let text = std::fs::read_to_string(tmp.path().join("a (without dates).gpx")).unwrap();
        assert!(!text.contains("<time>") && text.contains("<ele>50.0</ele>"));
    }
}
