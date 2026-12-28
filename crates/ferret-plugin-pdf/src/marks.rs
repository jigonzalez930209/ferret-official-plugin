//! The bookmarks of a PDF, with their pages.
use std::collections::{HashMap, HashSet};

use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::object::{
    Array, Dict, MaybeRef, Name, ObjRef, Object, ObjectIdentifier, String as Text,
};
use ferret_plugin_sdk::OutlineItem;

const MOST: usize = 5000;
const DEEPEST: usize = 24;

struct Places<'a> {
    pages: HashMap<ObjectIdentifier, u32>,
    total: u32,
    /// The places with a name, as LaTeX makes them. Read only when a bookmark has one.
    names: Option<HashMap<Vec<u8>, Object<'a>>>,
    root: Dict<'a>,
}

/// The names of a tree, in all its branches.
fn names<'a>(tree: Dict<'a>, out: &mut HashMap<Vec<u8>, Object<'a>>) {
    let mut pending = vec![(tree, 0)];
    let mut left = 200_000_usize;
    while let Some((node, depth)) = pending.pop() {
        if let Some(pairs) = node.get::<Array<'_>>(b"Names") {
            let mut key = None;
            for object in pairs.iter::<Object<'_>>() {
                left = left.saturating_sub(1);
                match key.take() {
                    None => key = Some(object),
                    Some(Object::String(name)) => {
                        out.insert(name.as_bytes().to_vec(), object);
                    }
                    Some(_) => {}
                }
            }
        }
        if left == 0 || depth > DEEPEST {
            return;
        }
        if let Some(kids) = node.get::<Array<'_>>(b"Kids") {
            for kid in kids.iter::<Dict<'_>>() {
                left = left.saturating_sub(1);
                pending.push((kid, depth + 1));
            }
        }
    }
}

impl<'a> Places<'a> {
    /// The page where a place is, from 1.
    fn page(&mut self, place: Object<'a>, depth: usize) -> Option<u32> {
        match place {
            Object::Array(place) => match place.raw_iter().next()? {
                MaybeRef::Ref(page) => self.pages.get(&ObjectIdentifier::from(page)).copied(),
                // Some programs write the number of the page, from 0.
                MaybeRef::NotRef(Object::Number(n)) => {
                    let page = u32::try_from(n.as_i64()).ok()?.checked_add(1)?;
                    (page <= self.total).then_some(page)
                }
                MaybeRef::NotRef(_) => None,
            },
            Object::Dict(d) if depth < 4 => self.page(d.get(b"D")?, depth + 1),
            Object::String(name) if depth < 4 => self.named(name.as_bytes(), depth),
            Object::Name(name) if depth < 4 => self.named(&name, depth),
            _ => None,
        }
    }

    fn named(&mut self, name: &[u8], depth: usize) -> Option<u32> {
        let root = &self.root;
        let all = self.names.get_or_insert_with(|| {
            let mut out = HashMap::new();
            if let Some(old) = root.get::<Dict<'_>>(b"Dests") {
                for key in old.keys() {
                    if let Some(place) = old.get::<Object<'_>>(&*key) {
                        out.insert(key.to_vec(), place);
                    }
                }
            }
            let tree = root
                .get::<Dict<'_>>(b"Names")
                .and_then(|n| n.get::<Dict<'_>>(b"Dests"));
            if let Some(tree) = tree {
                names(tree, &mut out);
            }
            out
        });
        let place = all.get(name)?.clone();
        self.page(place, depth + 1)
    }
}

/// The bookmarks, in their order. Those that do not go to a page of this document are not there.
pub fn read(pdf: &Pdf) -> Vec<OutlineItem> {
    let mut out = Vec::new();
    let Some(root) = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id()) else {
        return out;
    };
    let Some(marks) = root.get::<Dict<'_>>(b"Outlines") else {
        return out;
    };
    let pages = pdf.pages().iter().zip(1..);
    let pages: HashMap<_, u32> = pages
        .filter_map(|(p, i)| Some((p.raw().obj_id()?, i)))
        .collect();
    let mut places = Places {
        total: pdf.pages().len() as u32,
        pages,
        names: None,
        root,
    };
    let mut seen: HashSet<ObjRef> = HashSet::new();
    let mut pending: Vec<(Dict<'_>, u8)> = Vec::new();
    if let Some(first) = marks.get_ref(b"First")
        && let Some(d) = pdf.xref().get(first.into())
    {
        seen.insert(first);
        pending.push((d, 1));
    }
    while let Some((mark, level)) = pending.pop() {
        if out.len() >= MOST {
            break;
        }
        // Each one only once: a damaged file could go round in circles.
        if let Some(next) = mark.get_ref(b"Next").filter(|r| seen.insert(*r))
            && let Some(d) = pdf.xref().get(next.into())
        {
            pending.push((d, level));
        }
        if usize::from(level) < DEEPEST
            && let Some(first) = mark.get_ref(b"First").filter(|r| seen.insert(*r))
            && let Some(d) = pdf.xref().get(first.into())
        {
            pending.push((d, level + 1));
        }
        let place = mark.get::<Object<'_>>(b"Dest").or_else(|| {
            let action = mark.get::<Dict<'_>>(b"A")?;
            let goes = action.get::<Name<'_>>(b"S")?;
            (&*goes == b"GoTo").then(|| action.get(b"D")).flatten()
        });
        let title = mark.get::<Text<'_>>(b"Title");
        if let (Some(title), Some(page)) = (title, place.and_then(|p| places.page(p, 0))) {
            out.push(OutlineItem {
                title: crate::fill::decode(title.as_bytes()),
                level,
                page,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Dictionary, Document, Object as Value, dictionary};

    #[test]
    fn bookmarks_go_to_their_pages() {
        let dir = tempfile::tempdir().unwrap();
        let path = crate::view::tests::sample(dir.path(), 5);
        let mut doc = Document::load(&path).unwrap();
        let pages: Vec<_> = doc.get_pages().into_values().collect();
        let marks = doc.new_object_id();
        let ids: Vec<_> = (0..6).map(|_| doc.new_object_id()).collect();
        let mut put = |i: usize, title: &str, more: Dictionary| {
            let mut mark =
                dictionary! { "Title" => Value::string_literal(title), "Parent" => marks };
            mark.extend(&more);
            doc.objects.insert(ids[i], mark.into());
        };
        let to = |page: usize| vec![pages[page].into(), "Fit".into()];
        put(
            0,
            "One",
            dictionary! { "Dest" => to(0), "Next" => ids[2], "First" => ids[1] },
        );
        let action = dictionary! { "S" => "GoTo", "D" => Value::string_literal("inside") };
        put(1, "By name", dictionary! { "A" => action });
        // A number, and then a circle.
        put(
            2,
            "By number",
            dictionary! { "Dest" => vec![3.into(), "Fit".into()], "Next" => ids[3] },
        );
        let web =
            dictionary! { "S" => "URI", "URI" => Value::string_literal("https://example.com") };
        put(3, "The web", dictionary! { "A" => web, "Next" => ids[4] });
        put(
            4,
            "Old name",
            dictionary! { "Dest" => "old", "Next" => ids[5] },
        );
        put(
            5,
            "Too far",
            dictionary! { "Dest" => vec![99.into(), "Fit".into()], "Next" => ids[0] },
        );
        doc.objects.insert(
            marks,
            dictionary! { "First" => ids[0], "Last" => ids[5] }.into(),
        );
        let named = vec![
            Value::string_literal("inside"),
            dictionary! { "D" => to(1) }.into(),
        ];
        let kid = doc.add_object(dictionary! { "Names" => named });
        let tree = dictionary! { "Dests" => dictionary! { "Kids" => vec![kid.into()] } };
        let root = doc.catalog_mut().unwrap();
        root.set("Outlines", marks);
        root.set("Names", tree);
        root.set("Dests", dictionary! { "old" => to(4) });
        doc.save(&path).unwrap();

        let open = crate::view::Open::new(&path, "en").unwrap();
        let found = read(open.pdf());
        let found: Vec<_> = found
            .iter()
            .map(|m| (m.title.as_str(), m.level, m.page))
            .collect();
        let expected = [
            ("One", 1, 1),
            ("By name", 2, 2),
            ("By number", 1, 4),
            ("Old name", 1, 5),
        ];
        assert_eq!(found, expected);
    }
}
