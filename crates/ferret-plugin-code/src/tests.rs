use std::fs;

use ferret_plugin_sdk::Host;

use super::*;

fn show(path: &Path, part: &str) -> Response {
    let mut params = Params {
        path: Some(path.to_owned()),
        dark: true,
        ferret: Host {
            capabilities: vec!["controls".into()],
            ..Default::default()
        },
        ..Default::default()
    };
    let part = OptionValue::Text(part.into());
    params.options.insert("part".into(), part);
    render(&params).unwrap()
}

fn lines(r: &Response) -> Vec<String> {
    let code = r.blocks.iter().find_map(|b| match b {
        PreviewBlock::Code { lines, .. } => Some(lines),
        _ => None,
    });
    let text = |l: &Vec<StyledSpan>| l.iter().map(|s| s.text.as_str()).collect();
    code.unwrap().iter().map(text).collect()
}

#[test]
fn highlights_rust_and_python() {
    let dir = tempfile::tempdir().unwrap();
    for (name, body, language) in [
        (
            "main.rs",
            "pub fn hi() {\n    println!(\"hi\");\n}\n",
            "Rust",
        ),
        ("app.py", "def add(a, b):\n    return a + b\n", "Python"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, body).unwrap();
        let r = show(&path, "0");
        let PreviewBlock::Code { language: l, lines } = &r.blocks[0] else {
            panic!("expected code block");
        };
        assert_eq!(l.as_deref(), Some(language));
        assert_eq!(lines.len(), body.lines().count());
        assert!(lines[0].iter().any(|s| s.color.is_some()));
        assert!(r.controls.is_empty());
    }
}

#[test]
fn long_files_go_by_parts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.c");
    // A comment that begins before the second part and ends in it.
    let body: String = (1..=5000)
        .map(|n| match n {
            1990 => "/* open\n".to_owned(),
            2010 => "close */\n".to_owned(),
            _ => format!("int kiwi{n};\n"),
        })
        .collect();
    fs::write(&path, &body).unwrap();
    let labels = |r: &Response| -> Vec<String> {
        let options = r.controls[0].options.iter();
        options.map(|o| o.label.clone()).collect()
    };
    let first = show(&path, "0");
    assert_eq!(labels(&first), ["1 – 2000", "2001 – 4000", "4001 – 5000"]);
    assert_eq!(lines(&first).len(), 2000);
    let second = show(&path, "1");
    assert_eq!(lines(&second)[0], "int kiwi2001;");
    assert_eq!(lines(&second).len(), 2000);
    let PreviewBlock::Code { lines: painted, .. } = &second.blocks[0] else {
        panic!();
    };
    assert_ne!(painted[0][0].color, painted[100][0].color);
    let last = show(&path, "2");
    assert_eq!(lines(&last).last().unwrap(), "int kiwi5000;");
    assert_eq!(lines(&last).len(), 1000);
    // Just as many lines as a part, with an end and without it.
    let two: String = (0..2000).map(|_| "a\n").collect();
    for body in [two.as_str(), two.trim_end()] {
        fs::write(&path, body).unwrap();
        let r = show(&path, "0");
        assert!(r.controls.is_empty());
        assert_eq!(lines(&r).len(), 2000);
    }
    fs::write(&path, "").unwrap();
    assert!(lines(&show(&path, "0")).is_empty());
}

#[test]
fn a_line_without_end_is_cut() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("min.js");
    fs::write(&path, "ñ=1;".repeat(300_000)).unwrap();
    let r = show(&path, "0");
    assert!(lines(&r)[0].len() < LONGEST + 10);
    assert_eq!(r.blocks.len(), 3);
}

#[test]
fn says_the_line_that_is_wrong() {
    let dir = tempfile::tempdir().unwrap();
    for (name, good, bad, place) in [
        (
            "a.json",
            "{\"a\": [1, 2]}",
            "{\n  \"a\": 1,\n  \"b\" 2\n}",
            (3, 7),
        ),
        ("a.toml", "a = 1\n", "a = 1\nñb = \n", (2, 1)),
        (
            "a.yaml",
            "a: 1\nb:\n  - x\n---\nc: 2\n",
            "a: 1\nb: [1, 2\nc: 3\n",
            (3, 2),
        ),
        ("a.xml", "<a><b/></a>", "<a>\n  <b>\n</a>", (3, 1)),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, good).unwrap();
        assert_eq!(show(&path, "0").blocks.len(), 1, "{name}");
        fs::write(&path, bad).unwrap();
        let r = show(&path, "0");
        let said = format!("Line {}, column {}: ", place.0, place.1);
        assert!(
            format!("{:?}", r.blocks[0]).contains(&said),
            "{:?}",
            r.blocks[0]
        );
        let PreviewBlock::Code { lines, .. } = &r.blocks[1] else {
            panic!();
        };
        for (i, line) in lines.iter().enumerate() {
            assert_eq!(
                line.iter().any(|s| s.highlight),
                i + 1 == place.0,
                "{name} {i}"
            );
        }
    }
}

#[test]
fn json_keeps_each_number_and_text() {
    let text = "{\"b\":1.10,\"a\": [ ],\"a\":{ },\"n\":12345678901234567890.123,\n\"t\":\"a, \\\"b\\\": {ñ\",\"l\":[1,{\"x\":null}]}";
    let ordered = order::json(text, true);
    assert_eq!(
        ordered,
        "{\n  \"b\": 1.10,\n  \"a\": [],\n  \"a\": {},\n  \"n\": 12345678901234567890.123,\n  \
         \"t\": \"a, \\\"b\\\": {ñ\",\n  \"l\": [\n    1,\n    {\n      \"x\": null\n    }\n  ]\n}\n"
    );
    let small = order::json(&ordered, false);
    assert_eq!(
        small,
        text.replace("[ ]", "[]")
            .replace("{ }", "{}")
            .replace('\n', "")
            .replace("\"a\": ", "\"a\":")
    );
    assert_eq!(order::json(&small, true), ordered);
}

#[test]
fn xml_keeps_the_spaces_that_say_something() {
    let text = "<?xml version=\"1.0\"?><!-- n --><a x='1'><b>one <i>two</i> </b><c/><d> </d>\
                <e xml:space=\"preserve\"> <f/> </e><g><![CDATA[ ]]><h/></g><!-- k --><j><k>1</k></j></a>";
    let ordered = order::xml(text, true).unwrap();
    assert_eq!(
        ordered,
        "<?xml version=\"1.0\"?><!-- n -->\n<a x='1'>\n  <b>one <i>two</i> </b>\n  <c/>\n  <d> </d>\n  \
         <e xml:space=\"preserve\"> <f/> </e>\n  <g><![CDATA[ ]]><h/></g>\n  <!-- k -->\n  <j>\n    <k>1</k>\n  </j>\n</a>\n"
    );
    assert_eq!(order::xml(&ordered, false).unwrap(), text);
    assert!(order::xml("<!DOCTYPE a [<!ENTITY b '<c/>'>]><a>&b;</a>", true).is_err());
}

#[test]
fn copies_have_their_own_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.json");
    fs::write(&path, "\u{feff}[1,2]").unwrap();
    save(&path, "format", "es").unwrap();
    let copy = fs::read_to_string(dir.path().join("a - ordenado.json")).unwrap();
    assert_eq!(copy, "[\n  1,\n  2\n]\n");
    fs::write(&path, "[1,,2]").unwrap();
    assert!(
        save(&path, "minify", "es")
            .unwrap_err()
            .starts_with("Línea 1, columna 4")
    );
}

/// A format that is said to be shown has its colors.
#[test]
fn every_format_has_its_language() {
    #[derive(serde::Deserialize)]
    struct Manifest {
        previewers: Vec<Formats>,
    }
    #[derive(serde::Deserialize)]
    struct Formats {
        extensions: Vec<String>,
    }
    let manifest: Manifest = toml::from_str(include_str!("../plugin.toml")).unwrap();
    let set = two_face::syntax::extra_newlines();
    let plain = &set.find_syntax_plain_text().name;
    let without: Vec<_> = manifest.previewers[0]
        .extensions
        .iter()
        // Logs have the colors of their levels. The set has no PowerShell nor Visual Basic:
        // they are shown as plain text.
        .filter(|e| !matches!(e.as_str(), "log" | "ps1" | "psm1" | "psd1" | "vb"))
        .filter(|e| {
            let named = matches!(e.as_str(), "dockerfile" | "makefile");
            let name = if named {
                e.to_string()
            } else {
                format!("a.{e}")
            };
            &syntax(&set, Path::new(&name), "").name == plain
        })
        .collect();
    assert!(without.is_empty(), "shown without colors: {without:?}");
}
