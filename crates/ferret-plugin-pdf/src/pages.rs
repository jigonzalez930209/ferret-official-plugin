//! Documents made with pages of others: to merge, extract, remove and split.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat, dictionary};

/// A new document, filled page by page. Only what its pages use is copied, so a page
/// taken from a large document is a small file.
pub struct Builder {
    doc: Document,
    pages: ObjectId,
    kids: Vec<Object>,
    /// Layers that can be hidden, and those that are.
    layers: Vec<Object>,
    hidden: Vec<Object>,
    fields: Vec<Object>,
    field_names: BTreeSet<Vec<u8>>,
    form: Option<Dictionary>,
    /// Title, first page and outline of each source.
    chapters: Vec<(String, ObjectId, Option<Outline>)>,
    /// The places with a name of the first source, where its links and bookmarks go.
    names: Option<Object>,
    old_names: Option<Object>,
}

struct Outline {
    root: ObjectId,
    first: ObjectId,
    last: ObjectId,
    count: i64,
}

/// Where each object of a source goes. Pages that are not taken have no place.
struct Copy<'a> {
    from: &'a Document,
    all_pages: BTreeSet<ObjectId>,
    places: HashMap<ObjectId, ObjectId>,
    pending: Vec<ObjectId>,
}

impl Copy<'_> {
    fn object(&mut self, to: &mut Document, object: &Object) -> Object {
        match object {
            Object::Reference(id) => {
                if let Some(place) = self.places.get(id) {
                    return Object::Reference(*place);
                }
                // A link to a page that stays behind leads nowhere.
                if self.all_pages.contains(id) || !self.from.has_object(*id) {
                    return Object::Null;
                }
                let place = to.new_object_id();
                self.places.insert(*id, place);
                self.pending.push(*id);
                Object::Reference(place)
            }
            Object::Array(items) => {
                Object::Array(items.iter().map(|o| self.object(to, o)).collect())
            }
            Object::Dictionary(d) => Object::Dictionary(self.dictionary(to, d)),
            Object::Stream(s) => {
                let mut s = s.clone();
                s.dict = self.dictionary(to, &s.dict);
                Object::Stream(s)
            }
            other => other.clone(),
        }
    }

    fn dictionary(&mut self, to: &mut Document, d: &Dictionary) -> Dictionary {
        let mut out = Dictionary::new();
        for (key, value) in d.iter() {
            out.set(key.clone(), self.object(to, value));
        }
        out
    }

    /// Copies what the objects copied so far refer to.
    fn finish(&mut self, to: &mut Document) {
        while let Some(id) = self.pending.pop() {
            if let (Ok(object), Some(place)) = (self.from.get_object(id), self.places.get(&id)) {
                let place = *place;
                let copy = self.object(to, object);
                to.objects.insert(place, copy);
            }
        }
    }
}

/// An attribute of a page, that may be in one of its parents.
pub fn inherited(doc: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
    let mut at = page;
    // A damaged file could go round in circles.
    for _ in 0..64 {
        let node = doc.get_dictionary(at).ok()?;
        match node.get(key) {
            Ok(value) if !matches!(value, Object::Null) => return Some(value.clone()),
            _ => at = node.get(b"Parent").and_then(Object::as_reference).ok()?,
        }
    }
    None
}

/// The dictionary a value is, itself or by reference.
pub fn dict_of<'a>(doc: &'a Document, value: Option<&'a Object>) -> Option<&'a Dictionary> {
    doc.dereference(value?).ok()?.1.as_dict().ok()
}

pub fn array_of<'a>(doc: &'a Document, value: Option<&'a Object>) -> &'a [Object] {
    value
        .and_then(|v| doc.dereference(v).ok())
        .and_then(|(_, v)| v.as_array().ok())
        .map_or(&[], Vec::as_slice)
}

impl Builder {
    pub fn new() -> Self {
        let mut doc = Document::with_version("1.7");
        let pages = doc.new_object_id();
        Self {
            doc,
            pages,
            kids: Vec::new(),
            layers: Vec::new(),
            hidden: Vec::new(),
            fields: Vec::new(),
            field_names: BTreeSet::new(),
            form: None,
            chapters: Vec::new(),
            names: None,
            old_names: None,
        }
    }

    /// Adds these pages of a document, in this order. With a `title`, they are a chapter
    /// with the bookmarks they had.
    pub fn add(
        &mut self,
        from: &Document,
        pages: &[ObjectId],
        title: Option<&str>,
    ) -> Result<(), String> {
        let mut copy = Copy {
            from,
            all_pages: from.page_iter().collect(),
            places: HashMap::new(),
            pending: Vec::new(),
        };
        let mut places = Vec::new();
        for page in pages {
            let place = self.doc.new_object_id();
            copy.places.entry(*page).or_insert(place);
            places.push(place);
        }
        for (page, place) in pages.iter().zip(&places) {
            let source = from.get_dictionary(*page).map_err(|e| e.to_string())?;
            let mut own = source.clone();
            // The article threads and the tree of tags are of the whole document.
            for key in ["Parent", "B", "StructParents"] {
                own.remove(key.as_bytes());
            }
            for key in ["Resources", "MediaBox", "CropBox", "Rotate"] {
                if let Some(value) = inherited(from, *page, key.as_bytes()) {
                    own.set(key, value);
                }
            }
            if !own.has(b"Resources") {
                own.set("Resources", Dictionary::new());
            }
            let mut page = copy.dictionary(&mut self.doc, &own);
            page.set("Parent", self.pages);
            self.doc.objects.insert(*place, Object::Dictionary(page));
            self.kids.push(Object::Reference(*place));
        }
        self.form_of(&mut copy, pages);
        self.layers_of(&mut copy);
        let outline = match title {
            Some(_) => outline_of(&mut copy, &mut self.doc),
            None => None,
        };
        if title.is_some()
            && self.chapters.is_empty()
            && let Ok(catalog) = from.catalog()
        {
            let names =
                dict_of(from, catalog.get(b"Names").ok()).and_then(|n| n.get(b"Dests").ok());
            self.names = names.map(|n| copy.object(&mut self.doc, n));
            let old = catalog.get(b"Dests").ok();
            self.old_names = old.map(|n| copy.object(&mut self.doc, n));
        }
        copy.finish(&mut self.doc);
        if let (Some(title), Some(first)) = (title, places.first()) {
            self.chapters.push((title.to_owned(), *first, outline));
        }
        Ok(())
    }

    /// The fields of a form on these pages can still be filled in.
    fn form_of(&mut self, copy: &mut Copy, pages: &[ObjectId]) {
        let from = copy.from;
        let Some(form) = from
            .catalog()
            .ok()
            .and_then(|c| dict_of(from, c.get(b"AcroForm").ok()))
        else {
            return;
        };
        let mut tops = BTreeSet::new();
        for page in pages {
            let Ok(page) = from.get_dictionary(*page) else {
                continue;
            };
            for note in array_of(from, page.get(b"Annots").ok()) {
                let Ok(mut id) = note.as_reference() else {
                    continue;
                };
                let widget = from.get_dictionary(id).ok();
                if !widget.is_some_and(|d| {
                    d.get(b"Subtype")
                        .and_then(Object::as_name)
                        .is_ok_and(|n| n == b"Widget")
                }) {
                    continue;
                }
                for _ in 0..64 {
                    let parent = from.get_dictionary(id).ok();
                    match parent.and_then(|d| d.get(b"Parent").ok()?.as_reference().ok()) {
                        Some(parent) if from.has_object(parent) => id = parent,
                        _ => break,
                    }
                }
                tops.insert(id);
            }
        }
        if tops.is_empty() {
            return;
        }
        if self.form.is_none() {
            let mut own = form.clone();
            for key in ["Fields", "XFA", "SigFlags", "CO"] {
                own.remove(key.as_bytes());
            }
            self.form = Some(copy.dictionary(&mut self.doc, &own));
        }
        let mut names = Vec::new();
        for id in tops {
            let field = copy.object(&mut self.doc, &Object::Reference(id));
            let name = from
                .get_dictionary(id)
                .ok()
                .and_then(|d| d.get(b"T").ok()?.as_str().ok());
            if let (Some(name), Ok(place)) = (name, field.as_reference()) {
                names.push((place, name.to_vec()));
            }
            self.fields.push(field);
        }
        copy.finish(&mut self.doc);
        // Two fields with the same name would share what is written in them.
        for (place, name) in names {
            let mut own = name.clone();
            let mut n = 2;
            while !self.field_names.insert(own.clone()) {
                own = name.clone();
                let more = format!("_{n}");
                if name.starts_with(&[0xFE, 0xFF]) {
                    own.extend(more.encode_utf16().flat_map(u16::to_be_bytes));
                } else {
                    own.extend(more.bytes());
                }
                n += 1;
            }
            if own != name
                && let Ok(field) = self.doc.get_dictionary_mut(place)
            {
                field.set("T", Object::String(own, StringFormat::Literal));
            }
        }
    }

    /// A layer that is hidden stays hidden.
    fn layers_of(&mut self, copy: &mut Copy) {
        let from = copy.from;
        let layers = from
            .catalog()
            .ok()
            .and_then(|c| dict_of(from, c.get(b"OCProperties").ok()));
        let Some(layers) = layers else { return };
        for layer in array_of(from, layers.get(b"OCGs").ok()) {
            self.layers.push(copy.object(&mut self.doc, layer));
        }
        let Some(shown) = dict_of(from, layers.get(b"D").ok()) else {
            return;
        };
        let off = shown
            .get(b"BaseState")
            .and_then(Object::as_name)
            .is_ok_and(|n| n == b"OFF");
        let on = array_of(from, shown.get(b"ON").ok());
        let hidden: Vec<&Object> = if off {
            let all = array_of(from, layers.get(b"OCGs").ok());
            all.iter().filter(|l| !on.contains(l)).collect()
        } else {
            array_of(from, shown.get(b"OFF").ok()).iter().collect()
        };
        for layer in hidden {
            self.hidden.push(copy.object(&mut self.doc, layer));
        }
    }

    pub fn finish(mut self) -> Document {
        let count = self.kids.len() as i64;
        let pages = dictionary! { "Type" => "Pages", "Kids" => self.kids, "Count" => count };
        self.doc
            .objects
            .insert(self.pages, Object::Dictionary(pages));
        let mut catalog = dictionary! { "Type" => "Catalog", "Pages" => self.pages };
        if !self.layers.is_empty() {
            let order = self.layers.clone();
            catalog.set(
                "OCProperties",
                dictionary! {
                    "OCGs" => self.layers,
                    "D" => dictionary! { "OFF" => self.hidden, "Order" => order },
                },
            );
        }
        if let Some(mut form) = self.form {
            form.set("Fields", self.fields);
            catalog.set("AcroForm", form);
        }
        if self.chapters.len() > 1 {
            catalog.set("Outlines", outlines(&mut self.doc, self.chapters));
            catalog.set("PageMode", "UseOutlines");
        } else if let Some((_, _, outline)) = self.chapters.pop() {
            // Of only one document, all is as it was.
            if let Some(outline) = outline {
                catalog.set("Outlines", outline.root);
            }
            if let Some(names) = self.names {
                catalog.set("Names", dictionary! { "Dests" => names });
            }
            if let Some(names) = self.old_names {
                catalog.set("Dests", names);
            }
        }
        let catalog = self.doc.add_object(catalog);
        self.doc.trailer.set("Root", catalog);
        self.doc
    }
}

/// The bookmarks of a document, to go under its chapter.
fn outline_of(copy: &mut Copy, to: &mut Document) -> Option<Outline> {
    let from = copy.from;
    let root = from
        .catalog()
        .ok()?
        .get(b"Outlines")
        .ok()?
        .as_reference()
        .ok()?;
    let d = from.get_dictionary(root).ok()?;
    let mut end = |key: &[u8]| {
        let end = d.get(key).ok()?;
        copy.object(to, end).as_reference().ok()
    };
    let (first, last) = (end(b"First")?, end(b"Last")?);
    let count = d.get(b"Count").and_then(Object::as_i64).unwrap_or(1).abs();
    let root = copy
        .object(to, &Object::Reference(root))
        .as_reference()
        .ok()?;
    Some(Outline {
        root,
        first,
        last,
        count,
    })
}

/// A bookmark for each document.
fn outlines(doc: &mut Document, chapters: Vec<(String, ObjectId, Option<Outline>)>) -> ObjectId {
    let root = doc.new_object_id();
    // A document that had bookmarks keeps their root as its chapter: they already say
    // it is what they hang from.
    let ids: Vec<ObjectId> = chapters
        .iter()
        .map(|(_, _, outline)| {
            outline
                .as_ref()
                .map_or_else(|| doc.new_object_id(), |o| o.root)
        })
        .collect();
    for (i, (title, page, outline)) in chapters.into_iter().enumerate() {
        let mut item = dictionary! {
            "Title" => text(&title),
            "Parent" => root,
            "Dest" => vec![page.into(), "Fit".into()],
        };
        if i > 0 {
            item.set("Prev", ids[i - 1]);
        }
        if let Some(next) = ids.get(i + 1) {
            item.set("Next", *next);
        }
        if let Some(outline) = outline {
            item.set("First", outline.first);
            item.set("Last", outline.last);
            // Folded.
            item.set("Count", -outline.count.max(1));
        }
        doc.objects.insert(ids[i], Object::Dictionary(item));
    }
    let mut own = dictionary! { "Type" => "Outlines", "Count" => ids.len() as i64 };
    if let (Some(first), Some(last)) = (ids.first(), ids.last()) {
        own.set("First", *first);
        own.set("Last", *last);
    }
    doc.objects.insert(root, Object::Dictionary(own));
    root
}

/// A text of any language.
pub fn text(s: &str) -> Object {
    let utf16 = std::iter::once(0xFEFF).chain(s.encode_utf16());
    Object::String(
        utf16.flat_map(u16::to_be_bytes).collect(),
        StringFormat::Hexadecimal,
    )
}

/// `1-3, 5, 8-` as page numbers, in the order they are written.
pub fn parse(input: &str, total: usize) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    for part in input
        .split([',', ';', ' '])
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let number = |s: &str| {
            s.trim()
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=total).contains(n))
        };
        match part.split_once(['-', '–']) {
            Some((a, b)) if !(a.is_empty() && b.is_empty()) => {
                let a = if a.is_empty() { 1 } else { number(a)? };
                let b = if b.is_empty() { total } else { number(b)? };
                if a <= b {
                    out.extend(a..=b);
                } else {
                    out.extend((b..=a).rev());
                }
            }
            _ => out.push(number(part)?),
        }
        if out.len() > 100_000 {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The pages by number, from 1.
pub fn pages(doc: &Document) -> Vec<ObjectId> {
    let numbered: BTreeMap<u32, ObjectId> = doc.get_pages();
    numbered.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_numbers() {
        assert_eq!(parse("1-3, 5", 9), Some(vec![1, 2, 3, 5]));
        assert_eq!(parse("8- 2", 9), Some(vec![8, 9, 2]));
        assert_eq!(parse("-2;3-1", 9), Some(vec![1, 2, 3, 2, 1]));
        for bad in ["", "0", "10", "a", "1-20", "-", "1--2"] {
            assert_eq!(parse(bad, 9), None, "{bad}");
        }
    }
}
