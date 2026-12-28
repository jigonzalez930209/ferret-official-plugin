//! Podman, for those who have it and not Docker. Its Compose is another program, and what
//! is running is known from Podman itself.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ferret_plugin_sdk::tr;
use serde::Deserialize;

use crate::{Container, Port};

pub const LIST: [&str; 6] = [
    "ps",
    "--all",
    "--filter",
    "label=com.docker.compose.service",
    "--format",
    "json",
];

/// Whether Podman is the one to use. Some systems have it with the name of Docker too.
pub fn instead() -> bool {
    let version = |name: &str| {
        let out = Command::new(name)
            .arg("--version")
            .stdin(Stdio::null())
            .output();
        let out = out.ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).to_lowercase())
    };
    match version("docker") {
        Some(said) => said.contains("podman"),
        None => version("podman").is_some(),
    }
}

/// On Linux it goes through its service: from inside the sandbox of Ferret, Podman cannot
/// make containers by itself.
pub fn program() -> Command {
    let mut podman = Command::new("podman");
    podman.env("PODMAN_COMPOSE_WARNING_LOGS", "false");
    #[cfg(target_os = "linux")]
    if std::env::var_os("CONTAINER_HOST").is_none()
        && let Some(run) = std::env::var_os("XDG_RUNTIME_DIR")
    {
        let socket = PathBuf::from(run).join("podman/podman.sock");
        let address = format!("unix://{}", socket.display());
        podman.env("CONTAINER_HOST", &address);
        // For when its Compose is the one of Docker.
        podman.env("DOCKER_HOST", address);
    }
    podman
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Listed {
    names: Vec<String>,
    image: String,
    state: String,
    status: String,
    exit_code: i64,
    labels: Option<BTreeMap<String, String>>,
    ports: Option<Vec<ListedPort>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ListedPort {
    container_port: u32,
    host_port: u32,
    range: u32,
}

/// Those of the project in `folder`.
pub fn containers(json: &str, folder: &Path) -> Result<Vec<Container>, String> {
    let all: Vec<Listed> = if json.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(json).map_err(|e| format!("podman ps: {e}"))?
    };
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    let folder = real(folder);
    let mut out = Vec::new();
    for one in all {
        let labels = one.labels.unwrap_or_default();
        let label = |name: &str| labels.get(&format!("com.docker.compose.{name}"));
        let here = label("project.working_dir").is_some_and(|d| real(Path::new(d)) == folder);
        let Some(service) = label("service").filter(|_| here) else {
            continue;
        };
        let ports = one.ports.unwrap_or_default().into_iter().flat_map(|p| {
            (0..p.range.clamp(1, 100)).map(move |n| Port {
                published_port: if p.host_port == 0 { 0 } else { p.host_port + n },
                target_port: p.container_port + n,
            })
        });
        // It says how it is only in its sentence: `Up 3 minutes (healthy)`.
        let health = ["unhealthy", "starting", "healthy"]
            .into_iter()
            .find(|h| one.status.contains(&format!("({h}")));
        out.push(Container {
            name: one.names.into_iter().next().unwrap_or_default(),
            service: service.clone(),
            image: one.image,
            state: one.state,
            health: health.unwrap_or_default().into(),
            exit_code: one.exit_code,
            publishers: Some(ports.collect()),
            status: one.status,
        });
    }
    Ok(out)
}

pub fn explain(said: &str, lang: &str) -> Option<String> {
    let low = said.to_lowercase();
    let (en, es) = if low.contains("connect to podman") {
        if cfg!(target_os = "linux") {
            (
                "The Podman service is not running. Run  systemctl --user enable --now podman.socket  and try again",
                "El servicio de Podman no está en marcha. Ejecuta  systemctl --user enable --now podman.socket  y vuelve a probar",
            )
        } else {
            (
                "Podman is not running. Start it with  podman machine start  and try again",
                "Podman no está en marcha. Inícialo con  podman machine start  y vuelve a probar",
            )
        }
    } else if low.contains("compose provider") && low.contains("fail") {
        (
            "This Podman does not have Compose. Install the podman-compose package",
            "Este Podman no tiene Compose. Instala el paquete podman-compose",
        )
    } else {
        return None;
    };
    Some(tr(lang, en, es).into())
}

/// Without the colours that its Compose writes also when it is told not to.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.chars();
    while let Some(c) = rest.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if rest.next() == Some('[') {
            // Up to the letter that ends it.
            let _ = rest.by_ref().find(|c| ('@'..='~').contains(c));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn podman_tells_what_is_in_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let one = |folder: &Path, state: &str, status: &str| {
            serde_json::json!({
                "Names": ["p_web_1"], "Image": "busybox", "State": state, "Status": status,
                "ExitCode": 3,
                "Labels": {
                    "com.docker.compose.service": "web",
                    "com.docker.compose.project.working_dir": folder,
                },
                "Ports": [{"host_ip":"","container_port":80,"host_port":8088,"range":2,"protocol":"tcp"}],
            })
        };
        let other = tempfile::tempdir().unwrap();
        let all = serde_json::json!([
            one(dir.path(), "running", "Up 3 minutes (unhealthy)"),
            one(other.path(), "running", "Up 3 minutes"),
            one(dir.path(), "exited", "Exited (3) 2 minutes ago"),
            {"Names": ["x"], "Labels": null, "Ports": null},
        ]);
        let found = containers(&all.to_string(), dir.path()).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].shown("es"), "× En marcha, pero falla");
        assert_eq!(found[0].ports(), "localhost:8088 → 80, localhost:8089 → 81");
        assert_eq!(found[1].shown("en"), "× Failed (3)");
        assert!(containers("", dir.path()).unwrap().is_empty());
    }

    #[test]
    fn what_podman_says_is_explained_and_without_colours() {
        let no = "Error: unable to connect to Podman socket: Get \"http://d/_ping\": dial unix";
        assert!(explain(no, "es").unwrap().contains("podman"));
        let none = "Error: looking up compose provider failed\n7 errors occurred";
        assert!(explain(none, "en").unwrap().contains("podman-compose"));
        assert!(explain("no such image", "en").is_none());
        assert_eq!(plain("\u{1b}[0m[web] |\u{1b}[0m niño\n"), "[web] | niño\n");
    }
}
