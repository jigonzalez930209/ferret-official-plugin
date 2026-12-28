//! 3MF: a ZIP with the objects as XML, and where each one goes on the plate.
use std::collections::HashMap;
use std::io::{BufReader, Cursor, Read};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use crate::files::too_many;
use crate::mesh::{MAX_FACES, Material, Mesh, V3};

const MAX_PART: u64 = 2 << 30;
const MAX_PARTS: usize = 4096;

type Zip<'a> = ZipArchive<Cursor<&'a [u8]>>;
/// Three rows of axes and one of place.
type Move = [f32; 12];
const STILL: Move = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// Something placed: the file it is in (if another), its number and where.
struct Placed {
    part: Option<String>,
    id: u32,
    at: Move,
}

/// The group of colors of an object and its place in it.
type Paint = Option<(u32, usize)>;

#[derive(Default)]
struct Object {
    points: Vec<V3>,
    faces: Vec<([u32; 3], Option<u16>)>,
    parts: Vec<Placed>,
    name: Option<String>,
}

#[derive(Default)]
struct Model {
    unit: Option<String>,
    objects: HashMap<u32, Object>,
    build: Vec<Placed>,
}

fn attribute(e: &BytesStart, name: &str) -> Option<String> {
    // Whatever its prefix is: `p:path`.
    let found = e
        .attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == name.as_bytes())?;
    Some(
        found
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .ok()?
            .into_owned(),
    )
}

fn number<T: std::str::FromStr>(e: &BytesStart, name: &str) -> Option<T> {
    attribute(e, name)?.trim().parse().ok()
}

fn placed(e: &BytesStart) -> Option<Placed> {
    let at = attribute(e, "transform").and_then(|t| {
        let n: Vec<f32> = t
            .split_ascii_whitespace()
            .filter_map(|w| w.parse().ok())
            .collect();
        n.try_into().ok()
    });
    Some(Placed {
        part: attribute(e, "path"),
        id: number(e, "objectid")?,
        at: at.unwrap_or(STILL),
    })
}

/// `#RRGGBB`, with or without how see-through it is.
fn color(s: &str) -> Option<V3> {
    let s = s.trim().strip_prefix('#')?;
    let part = |i: usize| {
        u8::from_str_radix(s.get(i..i + 2)?, 16)
            .ok()
            .map(|c| f32::from(c) / 255.0)
    };
    Some([part(0)?, part(2)?, part(4)?])
}

fn read(source: impl Read, materials: &mut Vec<Material>) -> Result<Model, String> {
    let mut xml = Reader::from_reader(BufReader::new(source));
    let mut model = Model::default();
    let mut buf = Vec::new();
    let mut object: Option<(u32, Object, Paint)> = None;
    // Where the colors of each group begin.
    let mut groups: HashMap<u32, usize> = HashMap::new();
    let mut total = 0;
    loop {
        match xml.read_event_into(&mut buf) {
            Err(e) => return Err(format!("This 3MF is damaged: {e}")),
            Ok(Event::Eof) => break,
            Ok(Event::End(e)) if e.local_name().as_ref() == b"object" => {
                if let Some((id, o, _)) = object.take() {
                    model.objects.insert(id, o);
                }
            }
            Ok(Event::Start(e) | Event::Empty(e)) => match (e.local_name().as_ref(), &mut object) {
                (b"model", _) => model.unit = attribute(&e, "unit"),
                (b"basematerials" | b"colorgroup", _) => {
                    if let Some(id) = number(&e, "id") {
                        groups.insert(id, materials.len());
                    }
                }
                (b"base" | b"color", _) => {
                    let c = attribute(&e, "displaycolor").or_else(|| attribute(&e, "color"));
                    let c = c.and_then(|c| color(&c)).unwrap_or([0.8; 3]);
                    materials.push(Material {
                        color: c,
                        texture: None,
                    });
                }
                (b"object", _) => {
                    // Supports and the like are not part of it.
                    let kind = attribute(&e, "type").unwrap_or_default();
                    if let Some(id) = number(&e, "id")
                        .filter(|_| matches!(kind.as_str(), "" | "model" | "surface"))
                    {
                        let paint =
                            number(&e, "pid").map(|p| (p, number(&e, "pindex").unwrap_or(0)));
                        let new = Object {
                            name: attribute(&e, "name").filter(|n| !n.trim().is_empty()),
                            ..Default::default()
                        };
                        object = Some((id, new, paint));
                    }
                }
                (b"vertex", Some((_, o, _))) => {
                    let c = |n| number(&e, n).unwrap_or(f32::NAN);
                    o.points.push([c("x"), c("y"), c("z")]);
                }
                (b"triangle", Some((_, o, usual))) => {
                    let (Some(a), Some(b), Some(c)) =
                        (number(&e, "v1"), number(&e, "v2"), number(&e, "v3"))
                    else {
                        continue;
                    };
                    let own =
                        number(&e, "p1").map(|i| (number(&e, "pid").or(usual.map(|u| u.0)), i));
                    let own = own.and_then(|(g, i)| Some((g?, i))).or(*usual);
                    let paint = own.and_then(|(g, i)| u16::try_from(groups.get(&g)? + i).ok());
                    o.faces.push(([a, b, c], paint));
                    total += 1;
                    if total > MAX_FACES {
                        return Err(too_many());
                    }
                }
                (b"component", Some((_, o, _))) => o.parts.extend(placed(&e)),
                (b"item", _) => model.build.extend(placed(&e)),
                _ => {}
            },
            Ok(_) => {}
        }
        buf.clear();
    }
    Ok(model)
}

struct Package<'a> {
    zip: Zip<'a>,
    models: HashMap<String, Model>,
    mesh: Mesh,
    parts: usize,
    /// What the slicer calls each object.
    names: HashMap<u32, String>,
}

impl Package<'_> {
    fn model(&mut self, name: &str) -> Result<(), String> {
        if self.models.contains_key(name) {
            return Ok(());
        }
        let part = self
            .zip
            .by_name(name)
            .map_err(|_| format!("This 3MF is damaged: {name} is missing"))?;
        let model = read(part.take(MAX_PART), &mut self.mesh.materials)?;
        self.models.insert(name.to_owned(), model);
        Ok(())
    }

    fn place(
        &mut self,
        from: &str,
        id: u32,
        at: Move,
        depth: u8,
        group: Option<u32>,
    ) -> Result<(), String> {
        self.parts += 1;
        // A damaged file could go round in circles.
        if depth > 16 || self.parts > MAX_PARTS {
            return Ok(());
        }
        self.model(from)?;
        let Some(o) = self.models.get(from).and_then(|m| m.objects.get(&id)) else {
            return Ok(());
        };
        let name = o.name.clone().or_else(|| self.names.get(&id).cloned());
        let part = self
            .mesh
            .begin(&name.unwrap_or_else(|| format!("#{id}")), group);
        let first = self.mesh.points.len() as u32;
        self.mesh
            .points
            .extend(o.points.iter().map(|p| moved(at, *p)));
        for (face, paint) in &o.faces {
            self.mesh.faces.push(face.map(|i| first.saturating_add(i)));
            self.mesh.paint.push(*paint);
        }
        self.mesh.give(part);
        if self.mesh.faces.len() > MAX_FACES {
            return Err(too_many());
        }
        let parts: Vec<(String, u32, Move)> = o
            .parts
            .iter()
            .map(|p| (part_name(p.part.as_deref(), from), p.id, then(p.at, at)))
            .collect();
        for (name, id, at) in parts {
            self.place(&name, id, at, depth + 1, Some(part))?;
        }
        Ok(())
    }
}

fn part_name(part: Option<&str>, from: &str) -> String {
    part.unwrap_or(from).trim_start_matches('/').to_owned()
}

fn moved(m: Move, p: V3) -> V3 {
    std::array::from_fn(|c| p[0] * m[c] + p[1] * m[3 + c] + p[2] * m[6 + c] + m[9 + c])
}

/// First `a` and then `b`.
fn then(a: Move, b: Move) -> Move {
    std::array::from_fn(|i| {
        let (row, c) = (i / 3, i % 3);
        let sum: f32 = (0..3).map(|k| a[row * 3 + k] * b[k * 3 + c]).sum();
        if row == 3 { sum + b[9 + c] } else { sum }
    })
}

pub fn load(bytes: &[u8]) -> Result<Mesh, String> {
    let mut zip =
        ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("This 3MF is damaged: {e}"))?;
    let root = root(&mut zip).unwrap_or_else(|| "3D/3dmodel.model".into());
    let notes = sliced(&mut zip);
    let names = names(&mut zip);
    let mut package = Package {
        zip,
        models: HashMap::new(),
        mesh: Mesh::default(),
        parts: 0,
        names,
    };
    package.model(&root)?;
    let model = package.models.get(&root);
    let unit = model.and_then(|m| m.unit.clone());
    let build: Vec<(String, u32, Move)> = model
        .map(|m| {
            m.build
                .iter()
                .map(|p| (part_name(p.part.as_deref(), &root), p.id, p.at))
                .collect()
        })
        .unwrap_or_default();
    for (part, id, at) in build {
        package.place(&part, id, at, 0, None)?;
    }
    let mut mesh = package.mesh;
    mesh.notes = notes;
    mesh.unit_mm = Some(match unit.as_deref() {
        Some("micron") => 0.001,
        Some("centimeter") => 10.0,
        Some("inch") => 25.4,
        Some("foot") => 304.8,
        Some("meter") => 1000.0,
        _ => 1.0,
    });
    Ok(mesh)
}

/// The main file, as the package says.
fn root(zip: &mut Zip) -> Option<String> {
    let mut text = String::new();
    zip.by_name("_rels/.rels")
        .ok()?
        .take(1 << 20)
        .read_to_string(&mut text)
        .ok()?;
    let mut xml = Reader::from_str(&text);
    loop {
        match xml.read_event().ok()? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == b"Relationship" => {
                if attribute(&e, "Type")?.ends_with("/3dmodel") {
                    return Some(attribute(&e, "Target")?.trim_start_matches('/').to_owned());
                }
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}

/// What a slicer of the Bambu Studio family calls each object and each of its parts.
fn names(zip: &mut Zip) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    let mut text = String::new();
    let read = zip
        .by_name("Metadata/model_settings.config")
        .map(|f| f.take(16 << 20).read_to_string(&mut text));
    if !matches!(read, Ok(Ok(_))) {
        return out;
    }
    let mut id = None;
    let mut xml = Reader::from_str(&text);
    while let Ok(event) = xml.read_event() {
        match event {
            Event::Start(e) | Event::Empty(e) => match e.local_name().as_ref() {
                b"object" | b"part" => id = number(&e, "id"),
                b"metadata" if attribute(&e, "key").as_deref() == Some("name") => {
                    let name = attribute(&e, "value").filter(|n| !n.trim().is_empty());
                    if let (Some(id), Some(name)) = (id, name) {
                        out.entry(id).or_insert(name);
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

/// What a slicer of the Bambu Studio family says about printing it.
fn sliced(zip: &mut Zip) -> Vec<(&'static str, &'static str, String)> {
    let mut text = String::new();
    let read = zip
        .by_name("Metadata/slice_info.config")
        .map(|f| f.take(1 << 20).read_to_string(&mut text));
    if !matches!(read, Ok(Ok(_))) {
        return Vec::new();
    }
    let (mut seconds, mut grams) = (0.0, 0.0);
    let mut xml = Reader::from_str(&text);
    while let Ok(event) = xml.read_event() {
        match event {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == b"metadata" => {
                let value: f64 = number(&e, "value").unwrap_or(0.0);
                match attribute(&e, "key").as_deref() {
                    Some("prediction") => seconds += value,
                    Some("weight") => grams += value,
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let mut out = Vec::new();
    if seconds > 0.0 {
        let minutes = (seconds / 60.0).round() as u64;
        out.push((
            "Printing time",
            "Tiempo de impresión",
            format!("{} h {} min", minutes / 60, minutes % 60),
        ));
    }
    if grams > 0.0 {
        out.push(("Filament", "Filamento", format!("{grams:.1} g")));
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::mesh::tests::cube;
    use std::io::Write;

    /// Two boxes, one of them in another file and moved twice, as Bambu Studio does.
    pub fn sample() -> Vec<u8> {
        let mesh = cube();
        let points: String = mesh
            .points
            .iter()
            .map(|[x, y, z]| format!(r#"<vertex x="{x}" y="{y}" z="{z}"/>"#))
            .collect();
        let faces: String = mesh
            .faces
            .iter()
            .map(|[a, b, c]| format!(r#"<triangle v1="{a}" v2="{b}" v3="{c}" pid="5" p1="1"/>"#))
            .collect();
        let object = |id| {
            format!(
                r#"<object id="{id}" type="model"><mesh><vertices>{points}</vertices><triangles>{faces}</triangles></mesh></object>"#
            )
        };
        let main = format!(
            r##"<?xml version="1.0"?><model unit="centimeter" xmlns:p="urn:p"><resources>
            <basematerials id="5"><base name="a" displaycolor="#FFFFFF"/><base name="b" displaycolor="#FF0000FF"/></basematerials>
            {}<object id="2"><components><component p:path="/3D/Objects/o.model" objectid="1" transform="1 0 0 0 1 0 0 0 1 0 100 0"/></components></object>
            </resources><build><item objectid="1"/><item objectid="2" transform="0 1 0 -1 0 0 0 0 1 0 0 5"/></build></model>"##,
            object(1)
        );
        let other = format!("<model><resources>{}</resources></model>", object(1));
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in [
            ("3D/3dmodel.model", main.as_str()),
            ("3D/Objects/o.model", &other),
            (
                "Metadata/model_settings.config",
                r#"<config><object id="2"><metadata key="name" value="Moved"/></object></config>"#,
            ),
            (
                "Metadata/slice_info.config",
                r#"<config><plate><metadata key="prediction" value="5400"/><metadata key="weight" value="12.34"/></plate></config>"#,
            ),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn two_boxes_in_their_place() {
        let mesh = load(&sample()).unwrap().check().unwrap();
        assert_eq!((mesh.faces.len(), mesh.unit_mm), (24, Some(10.0)));
        // The second: 100 along Y, then a quarter of a turn, then up.
        assert_eq!(mesh.points[8], [-100.0, 0.0, 5.0]);
        assert_eq!(mesh.measures().size, [130.0, 20.0, 35.0]);
        assert_eq!(
            mesh.materials[usize::from(mesh.paint[0].unwrap())].color,
            [1.0, 0.0, 0.0]
        );
        // The materials are of the first file only.
        assert_eq!(mesh.paint[12], None);
        assert_eq!(mesh.notes[0].2, "1 h 30 min");
        let parts: Vec<_> = mesh
            .parts
            .iter()
            .map(|p| (p.name.as_str(), p.parent))
            .collect();
        assert_eq!(parts, [("#1", None), ("Moved", None), ("#1", Some(1))]);
        assert_eq!((mesh.part_of[0], mesh.part_of[12]), (0, 2));
        assert!(load(b"PK").is_err());
    }
}
