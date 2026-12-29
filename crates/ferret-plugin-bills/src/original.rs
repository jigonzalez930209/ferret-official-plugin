//! The original string of a CFDI: its data in the order of the SAT, which is what its seal
//! signs. The order comes from the transformations that the SAT publishes, read by
//! `tests/original.py` into `original.txt`.
use std::collections::HashMap;
use std::sync::OnceLock;

use roxmltree::Node;

static RULES: &str = include_str!("original.txt");

enum Step {
    /// The value of an attribute; one that is not there leaves its mark only if it has to be.
    Value {
        path: Path,
        needed: bool,
    },
    /// Goes on with each of those elements.
    Apply(Path),
    Each(Path, Vec<Step>),
    If(Path, Vec<Step>),
}

#[derive(Default)]
struct Path {
    /// The elements on the way.
    parts: Vec<Part>,
    attribute: Option<&'static str>,
    equals: Option<&'static str>,
}

struct Part {
    /// At any depth, and not only the children.
    deep: bool,
    /// Its namespace and its name, or any.
    name: Option<(&'static str, &'static str)>,
}

#[derive(Default)]
struct Rules {
    spaces: Vec<&'static str>,
    templates: HashMap<(&'static str, &'static str), Vec<Step>>,
}

fn rules() -> &'static Rules {
    static READ: OnceLock<Rules> = OnceLock::new();
    READ.get_or_init(|| {
        let mut rules = Rules::default();
        let mut lines = RULES.lines().peekable();
        while let Some(line) = lines.next() {
            if let Some(space) = line.strip_prefix("# ") {
                rules.spaces.push(space);
            } else if let Some(name) = line.strip_prefix("= ").and_then(|n| rules.name(n)) {
                let steps = rules.steps(&mut lines);
                rules.templates.insert(name, steps);
            }
        }
        rules
    })
}

type Lines = std::iter::Peekable<std::str::Lines<'static>>;

impl Rules {
    fn name(&self, text: &'static str) -> Option<(&'static str, &'static str)> {
        let (space, name) = text.split_once(':')?;
        Some((self.spaces.get(space.parse::<usize>().ok()?)?, name))
    }

    /// Up to the next template, or to the end of what is inside another.
    fn steps(&self, lines: &mut Lines) -> Vec<Step> {
        let mut out = Vec::new();
        while let Some(line) = lines.next_if(|l| !l.starts_with('=')) {
            let Some((kind, path)) = line.split_once(' ') else {
                break;
            };
            let path = self.path(path);
            out.push(match kind {
                "R" => Step::Value { path, needed: true },
                "O" => Step::Value {
                    path,
                    needed: false,
                },
                "A" => Step::Apply(path),
                "F" => Step::Each(path, self.steps(lines)),
                _ => Step::If(path, self.steps(lines)),
            });
        }
        out
    }

    fn path(&self, text: &'static str) -> Path {
        let mut path = Path::default();
        let (text, equals) = match text.split_once('=') {
            Some((text, value)) => (text, Some(value)),
            None => (text, None),
        };
        path.equals = equals;
        let mut deep = false;
        for part in text.split('/') {
            match part {
                "." => continue,
                // Between two bars.
                "" => {
                    deep = true;
                    continue;
                }
                "*" => path.parts.push(Part { deep, name: None }),
                _ => match part.strip_prefix('@') {
                    Some(name) => path.attribute = Some(name),
                    None => path.parts.push(Part {
                        deep,
                        name: self.name(part),
                    }),
                },
            }
            deep = false;
        }
        path
    }
}

impl Path {
    fn nodes<'a, 'i>(&self, from: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
        let mut now = vec![from];
        for part in &self.parts {
            let mut next: Vec<Node<'a, 'i>> = Vec::new();
            for node in now {
                let inside: Vec<Node<'a, 'i>> = if part.deep {
                    node.descendants().skip(1).collect()
                } else {
                    node.children().collect()
                };
                next.extend(inside.into_iter().filter(|n| {
                    n.is_element() && part.name.is_none_or(|(space, name)| is(*n, space, name))
                }));
            }
            // As they are in the document, and each one once.
            next.sort_by_key(|n| n.range().start);
            next.dedup();
            now = next;
        }
        now
    }

    /// The first attribute that it leads to, or the text of the first element.
    fn value(&self, from: Node) -> Option<String> {
        let nodes = self.nodes(from);
        match self.attribute {
            Some(name) => nodes
                .into_iter()
                .find_map(|n| n.attribute(name))
                .map(ToOwned::to_owned),
            None => {
                let inside = nodes.first()?.descendants().filter(Node::is_text);
                Some(inside.filter_map(|n| n.text()).collect())
            }
        }
    }

    fn is_there(&self, from: Node) -> bool {
        match (self.attribute, self.equals) {
            (None, _) => !self.nodes(from).is_empty(),
            (_, None) => self.value(from).is_some(),
            (_, value) => self.value(from).as_deref() == value,
        }
    }
}

fn is(node: Node, space: &str, name: &str) -> bool {
    let tag = node.tag_name();
    tag.name() == name && tag.namespace() == Some(space)
}

/// The string that the seal of `root` signs. `None` when it is of a version, or has a
/// complement, whose order is not known here.
pub fn string(root: Node) -> Option<String> {
    let rules = rules();
    let known = |n: Node| {
        let tag = n.tag_name();
        let key = (tag.namespace().unwrap_or(""), tag.name());
        rules.templates.contains_key(&key) || tag.name() == "TimbreFiscalDigital"
    };
    let extras = root
        .descendants()
        .filter(|n| matches!(n.tag_name().name(), "Complemento" | "ComplementoConcepto"))
        .flat_map(|n| n.children().filter(Node::is_element));
    if !known(root) || !extras.into_iter().all(known) {
        return None;
    }
    let mut out = String::from("|");
    apply(rules, root, &mut out);
    out.push_str("||");
    Some(out)
}

fn apply(rules: &Rules, node: Node, out: &mut String) {
    let tag = node.tag_name();
    match rules
        .templates
        .get(&(tag.namespace().unwrap_or(""), tag.name()))
    {
        Some(steps) => run(rules, steps, node, out),
        // What a transformation does with what it does not know.
        None => {
            for child in node.children() {
                if child.is_element() {
                    apply(rules, child, out);
                } else if child.is_text() {
                    out.push_str(child.text().unwrap_or(""));
                }
            }
        }
    }
}

fn run(rules: &Rules, steps: &[Step], node: Node, out: &mut String) {
    for step in steps {
        match step {
            Step::Value { path, needed } => {
                let value = path.value(node);
                if value.is_some() || *needed {
                    out.push('|');
                    let words = value
                        .as_deref()
                        .unwrap_or("")
                        .split([' ', '\t', '\r', '\n']);
                    let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
                    out.push_str(&words.join(" "));
                }
            }
            Step::Apply(path) => {
                for n in path.nodes(node) {
                    apply(rules, n, out);
                }
            }
            Step::Each(path, steps) => {
                for n in path.nodes(node) {
                    run(rules, steps, n, out);
                }
            }
            Step::If(path, steps) => {
                if path.is_there(node) {
                    run(rules, steps, node, out);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::sign::{SignatureState, inspect};

    fn state(xml: &str) -> (SignatureState, Option<&'static str>) {
        let doc = roxmltree::Document::parse(xml).unwrap();
        let told = inspect(&doc, "2026-03-02").unwrap();
        (told.state, told.reason)
    }

    /// Signed in `tests/sign.py`, where its string is written by hand.
    #[test]
    fn the_seal_of_a_cfdi() {
        let xml = include_str!("../tests/signed-cfdi.xml");
        assert_eq!(state(xml), (SignatureState::Verified, None));
        // Spaces and the order in which the data is written do not matter.
        let same = xml.replace(r#"Serie="F""#, r#"Serie=" F  ""#);
        assert_eq!(state(&same), (SignatureState::Verified, None));
        for (from, to) in [
            ("116.00", "916.00"),
            ("Silla ", "Sillas "),
            ("Fierro 1", "Fierro 2"),
        ] {
            assert!(xml.contains(from));
            let told = state(&xml.replace(from, to));
            assert_eq!(
                told,
                (SignatureState::Invalid, Some("digest-mismatch")),
                "{from}"
            );
        }
        // One with a complement that is not known is not called wrong.
        let other = xml.replace("http://www.sat.gob.mx/leyendasFiscales", "urn:other");
        assert_eq!(state(&other), (SignatureState::Sealed, None));
        let old = xml.replace("http://www.sat.gob.mx/cfd/4", "http://www.sat.gob.mx/cfd/2");
        assert_eq!(state(&old), (SignatureState::Sealed, None));
    }

    /// All that the transformations have is understood, in all their templates.
    #[test]
    fn every_rule_is_read() {
        let rules = super::rules();
        assert!(rules.templates.len() > 150, "{}", rules.templates.len());
        let lines = super::RULES.lines().filter(|l| l.starts_with("= "));
        assert_eq!(lines.count(), rules.templates.len());
        let ends = super::RULES.lines().filter(|l| *l == ".").count();
        let opens = super::RULES
            .lines()
            .filter(|l| l.starts_with("F ") || l.starts_with("I "));
        assert_eq!(opens.count(), ends);
        // The text of an element, as a complement for schools and shops has it.
        let xml = r#"<d:detallista xmlns:d="http://www.sat.gob.mx/detallista" documentStructureVersion="A" documentStatus="B">
            <d:orderIdentification><d:referenceIdentification type="ON">  12
            3 </d:referenceIdentification></d:orderIdentification></d:detallista>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let mut out = String::new();
        super::apply(rules, doc.root_element(), &mut out);
        assert!(out.contains("|12 3|"), "{out}");
    }
}
