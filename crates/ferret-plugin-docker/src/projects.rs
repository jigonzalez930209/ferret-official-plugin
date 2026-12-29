//! The card in My PC: the projects that have something running, or that have failed.
use std::collections::BTreeMap;

use ferret_plugin_sdk::{Response, tr, trn};
use serde::Deserialize;

use crate::{ask, podman};

/// More than these do not fit in a card.
const SHOWN: usize = 6;
const LABEL: &str = "com.docker.compose.project";
/// A tab in between: the names of the projects have none.
const LINE: &str = "{{.Label \"com.docker.compose.project\"}}\t{{.State}}\t{{.Status}}";

#[derive(Default)]
struct Project {
    running: usize,
    all: usize,
    /// It runs but says that it is not well.
    ill: bool,
}

/// It never fails: without Docker running there is nothing to be told in red every minute.
pub fn card(lang: &str) -> Response {
    let podman = podman::instead();
    let label = format!("label={LABEL}");
    let format = if podman { "json" } else { LINE };
    let args = ["ps", "--all", "--filter", &label, "--format", format];
    let told = ask(&args, None, podman, lang).and_then(|said| {
        if podman {
            of_podman(&said)
        } else {
            Ok(of_docker(&said))
        }
    });
    match told {
        Ok(projects) => shown(&projects, lang),
        Err(why) => Response {
            text: Some(why),
            ..Default::default()
        },
    }
}

fn add(to: &mut BTreeMap<String, Project>, name: &str, state: &str, status: &str) {
    if name.is_empty() {
        return;
    }
    let project = to.entry(name.to_owned()).or_default();
    project.all += 1;
    project.running += usize::from(state == "running");
    project.ill |= status.contains("(unhealthy") || state == "restarting";
}

fn of_docker(said: &str) -> BTreeMap<String, Project> {
    let mut out = BTreeMap::new();
    for line in said.lines() {
        let mut parts = line.splitn(3, '\t');
        let mut next = || parts.next().unwrap_or("");
        add(&mut out, next(), next(), next());
    }
    out
}

fn of_podman(json: &str) -> Result<BTreeMap<String, Project>, String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct One {
        #[serde(default)]
        state: String,
        #[serde(default)]
        status: String,
        labels: Option<BTreeMap<String, String>>,
    }
    let mut out = BTreeMap::new();
    if json.trim().is_empty() {
        return Ok(out);
    }
    let all: Vec<One> = serde_json::from_str(json).map_err(|e| format!("podman ps: {e}"))?;
    for one in all {
        let labels = one.labels.unwrap_or_default();
        let name = labels.get(LABEL).map_or("", String::as_str);
        add(&mut out, name, &one.state, &one.status);
    }
    Ok(out)
}

fn shown(projects: &BTreeMap<String, Project>, lang: &str) -> Response {
    let active: Vec<_> = projects.iter().filter(|(_, p)| p.running > 0).collect();
    if active.is_empty() {
        let none = tr(lang, "Nothing is running", "No hay nada en marcha");
        return Response {
            message: Some(none.into()),
            ..Default::default()
        };
    }
    let mut lines: Vec<String> = active
        .iter()
        .take(SHOWN)
        .map(|(name, p)| {
            let mark = match (p.ill, p.running == p.all) {
                (true, _) => "×",
                (_, true) => "●",
                _ => "…",
            };
            format!("{mark} {name}  {}/{}", p.running, p.all)
        })
        .collect();
    if active.len() > SHOWN {
        lines.push(format!("+{}", active.len() - SHOWN));
    }
    let count = trn(
        lang,
        active.len(),
        ("project running", "projects running"),
        ("proyecto en marcha", "proyectos en marcha"),
    );
    Response {
        message: Some(count),
        text: Some(lines.join("\n")),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_project_with_what_it_has_running() {
        let said = "shop\trunning\tUp 2 hours (healthy)\nshop\trunning\tUp 2 hours\nblog\trunning\tUp 1 minute (unhealthy)\nblog\texited\tExited (0)\nold\texited\tExited (0)\n\trunning\tUp\n";
        let r = shown(&of_docker(said), "en");
        assert_eq!(r.message.as_deref(), Some("2 projects running"));
        assert_eq!(r.text.as_deref(), Some("× blog  1/2\n● shop  2/2"));
        assert_eq!(
            shown(&BTreeMap::new(), "es").message.as_deref(),
            Some("No hay nada en marcha")
        );
        let many: String = (0..9).map(|i| format!("p{i}\trunning\tUp\n")).collect();
        assert!(
            shown(&of_docker(&many), "es")
                .text
                .unwrap()
                .ends_with("p5  1/1\n+3")
        );
    }

    #[test]
    fn podman_says_the_same_in_its_way() {
        let json = r#"[{"State":"running","Status":"Up 3 minutes","Labels":{"com.docker.compose.project":"shop"}},
            {"State":"running","Status":"Up","Labels":null}]"#;
        let r = shown(&of_podman(json).unwrap(), "es");
        assert_eq!(r.message.as_deref(), Some("1 proyecto en marcha"));
        assert_eq!(r.text.as_deref(), Some("● shop  1/1"));
        assert!(of_podman("").unwrap().is_empty());
        assert!(of_podman("no").is_err());
    }
}
