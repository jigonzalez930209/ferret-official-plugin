#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! The services of a Docker Compose project: how they are, start, stop and their logs.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ferret_plugin_sdk::{Params, PreviewBlock, Response, run_plugin, tr};
use serde::Deserialize;

/// The names Docker looks for, in its order. The manifest has them too.
const NAMES: [&str; 4] = [
    "compose.yaml",
    "compose.yml",
    "docker-compose.yml",
    "docker-compose.yaml",
];
const LOG_LINES: &str = "300";

fn main() {
    run_plugin(&["action/run"], |_, params| run(params));
}

fn run(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let path = params.paths.first().ok_or("Missing params.paths")?;
    let project = Project::of(path, lang)?;
    let after = |message: &str| {
        let mut shown = project.state()?;
        shown.message = Some(message.into());
        Ok(shown)
    };
    match params.action.as_str() {
        "state" | "state-file" => project.state(),
        "start" => {
            project.compose(&["up", "--detach", "--quiet-pull"])?;
            after(tr(lang, "Started", "Iniciado"))
        }
        "stop" => {
            project.compose(&["stop"])?;
            after(tr(lang, "Stopped", "Detenido"))
        }
        "restart" => {
            project.compose(&["restart"])?;
            after(tr(lang, "Restarted", "Reiniciado"))
        }
        "logs" => project.logs(),
        other => Err(format!("Unknown action: {other}")),
    }
}

struct Project<'a> {
    folder: PathBuf,
    lang: &'a str,
}

/// One container, as `docker compose ps` tells it.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Container {
    service: String,
    image: String,
    state: String,
    status: String,
    health: String,
    exit_code: i64,
    publishers: Option<Vec<Port>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Port {
    published_port: u32,
    target_port: u32,
}

impl<'a> Project<'a> {
    /// Of a folder or of its file.
    fn of(path: &Path, lang: &'a str) -> Result<Self, String> {
        let folder = if path.is_dir() {
            Some(path)
        } else {
            path.parent()
        };
        let folder = folder.filter(|f| NAMES.iter().any(|n| f.join(n).is_file()));
        let folder = folder.ok_or_else(|| {
            tr(
                lang,
                "There is no Docker Compose project here",
                "Aquí no hay ningún proyecto de Docker Compose",
            )
        })?;
        Ok(Self {
            folder: folder.to_owned(),
            lang,
        })
    }

    fn compose(&self, args: &[&str]) -> Result<String, String> {
        let lang = self.lang;
        let out = Command::new("docker")
            .args(["compose", "--ansi", "never", "--progress", "quiet"])
            .args(args)
            .current_dir(&self.folder)
            .stdin(Stdio::null())
            // The personal folder can only be read from here.
            .env("BUILDX_CONFIG", std::env::temp_dir().join("ferret-buildx"))
            .output()
            .map_err(|_| {
                tr(
                    lang,
                    "Docker is not installed. You can get it at docs.docker.com/get-docker",
                    "Docker no está instalado. Lo tienes en docs.docker.com/get-docker",
                )
                .to_owned()
            })?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        Err(explain(&String::from_utf8_lossy(&out.stderr), lang))
    }

    fn state(&self) -> Result<Response, String> {
        let lang = self.lang;
        // All of them, also those never started.
        let services = self.compose(&["config", "--services"])?;
        let mut services: Vec<_> = services.lines().filter(|l| !l.is_empty()).collect();
        services.sort_unstable();
        let containers = containers(&self.compose(&["ps", "--all", "--format", "json"])?)?;
        let mut rows = Vec::new();
        for service in &services {
            let own: Vec<_> = containers
                .iter()
                .filter(|c| c.service == *service)
                .collect();
            if own.is_empty() {
                let never = tr(lang, "○ Not created", "○ Sin crear").to_owned();
                rows.push(vec![
                    (*service).to_owned(),
                    never,
                    String::new(),
                    String::new(),
                ]);
            }
            for c in own {
                rows.push(vec![
                    c.service.clone(),
                    c.shown(lang),
                    c.ports(),
                    c.image.clone(),
                ]);
            }
        }
        let running = containers.iter().filter(|c| c.state == "running").count();
        let any = !containers.is_empty();
        let mut actions = Vec::new();
        if running < services.len() {
            actions.push("start");
        }
        if running > 0 {
            actions.extend(["stop", "restart"]);
        }
        if any {
            actions.push("logs");
        }
        let headers = [
            ("Service", "Servicio"),
            ("State", "Estado"),
            ("Address", "Dirección"),
            ("Image", "Imagen"),
        ];
        Ok(Response {
            blocks: vec![PreviewBlock::Table {
                title: self
                    .folder
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned()),
                headers: headers.map(|(en, es)| tr(lang, en, es).to_owned()).to_vec(),
                rows,
            }],
            actions: actions.into_iter().map(ToOwned::to_owned).collect(),
            ..Default::default()
        })
    }

    fn logs(&self) -> Result<Response, String> {
        let text = self.compose(&["logs", "--no-color", "--tail", LOG_LINES])?;
        let text = if text.trim().is_empty() {
            tr(
                self.lang,
                "They have written nothing yet",
                "Todavía no han escrito nada",
            )
            .into()
        } else {
            text
        };
        Ok(Response {
            text: Some(text),
            actions: vec!["state".into(), "logs".into()],
            ..Default::default()
        })
    }
}

/// A list in older versions, and one object per line since Compose 2.21.
fn containers(json: &str) -> Result<Vec<Container>, String> {
    let bad = |e: serde_json::Error| format!("docker compose ps: {e}");
    if json.trim_start().starts_with('[') {
        return serde_json::from_str(json).map_err(bad);
    }
    let lines = json.lines().filter(|l| !l.trim().is_empty());
    lines
        .map(|l| serde_json::from_str(l).map_err(bad))
        .collect()
}

impl Container {
    /// With marks that every font has: the letters of Ferret have no emoji.
    fn shown(&self, lang: &str) -> String {
        let (mark, en, es) = match (self.state.as_str(), self.health.as_str()) {
            ("running", "unhealthy") => ("×", "Running, but failing", "En marcha, pero falla"),
            ("running", "starting") => ("…", "Starting", "Iniciando"),
            ("running", _) => ("●", "Running", "En marcha"),
            ("restarting", _) => ("…", "Restarting", "Reiniciándose"),
            ("paused", _) => ("…", "Paused", "En pausa"),
            ("created", _) => ("○", "Not started", "Sin iniciar"),
            // Stopped when asked, here or on Windows, or done with its work.
            ("exited", _) if matches!(self.exit_code, 0 | 137 | 143 | 1067 | 0xC000_013A) => {
                ("○", "Stopped", "Detenido")
            }
            ("exited" | "dead", _) => ("×", "Failed", "Ha fallado"),
            _ => ("○", self.state.as_str(), self.state.as_str()),
        };
        let text = tr(lang, en, es);
        if self.state == "exited" && mark == "×" {
            return format!("{mark} {text} ({})", self.exit_code);
        }
        format!("{mark} {text}")
    }

    /// Where to open it from this computer.
    fn ports(&self) -> String {
        let ports = self.publishers.as_deref().unwrap_or_default();
        let mut all: Vec<_> = ports
            .iter()
            .filter(|p| p.published_port != 0)
            .map(|p| format!("localhost:{} → {}", p.published_port, p.target_port))
            .collect();
        // Once for IPv4 and once more for IPv6.
        all.sort();
        all.dedup();
        all.join(", ")
    }
}

/// What Docker says, in words that tell what to do.
fn explain(said: &str, lang: &str) -> String {
    let low = said.to_lowercase();
    let known = if low.contains("permission denied")
        && low.contains("docker")
        && low.contains("sock")
    {
        Some((
            "Your user may not use Docker. Run  sudo usermod -aG docker $USER  and log in again",
            "Tu usuario no puede usar Docker. Ejecuta  sudo usermod -aG docker $USER  y vuelve a iniciar sesión",
        ))
    } else if low.contains("cannot connect to the docker daemon")
        || low.contains("docker desktop is")
    {
        Some((
            "Docker is not running. Start it and try again",
            "Docker no está en marcha. Inícialo y vuelve a probar",
        ))
    } else if low.contains("'compose' is not a docker command")
        || low.contains("unknown flag: --ansi")
    {
        Some((
            "This Docker does not have Compose. Install the docker-compose-plugin package",
            "Este Docker no tiene Compose. Instala el paquete docker-compose-plugin",
        ))
    } else {
        None
    };
    if let Some((en, es)) = known {
        return tr(lang, en, es).into();
    }
    // The warnings go first and the reason last.
    let lines: Vec<_> = said
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.contains("level=warning"))
        .collect();
    let last = &lines[lines.len().saturating_sub(6)..];
    if last.is_empty() {
        return "docker compose".into();
    }
    last.join("\n").chars().take(1500).collect()
}

/// For the manifest: the names must be the same.
#[cfg(test)]
fn is_project(name: &std::ffi::OsStr) -> bool {
    NAMES.iter().any(|n| std::ffi::OsStr::new(n) == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = r#"{"Service":"db","Image":"postgres:16","State":"running","Status":"Up 2 hours","Health":"healthy","ExitCode":0,"Publishers":[{"URL":"0.0.0.0","TargetPort":5432,"PublishedPort":5433,"Protocol":"tcp"},{"URL":"::","TargetPort":5432,"PublishedPort":5433,"Protocol":"tcp"}]}"#;

    #[test]
    fn containers_are_read_in_both_formats() {
        let two = format!("{LINE}\n{}\n", LINE.replace("\"db\"", "\"web\""));
        assert_eq!(containers(&two).unwrap().len(), 2);
        let list = containers(&format!("[{LINE}]")).unwrap();
        assert_eq!(list[0].ports(), "localhost:5433 → 5432");
        assert_eq!(list[0].shown("es"), "● En marcha");
        assert!(containers("").unwrap().is_empty());
        assert!(containers("nothing").is_err());
        // One without ports.
        let bare = r#"{"Service":"x","State":"exited","ExitCode":1,"Publishers":null}"#;
        let bare = &containers(bare).unwrap()[0];
        assert_eq!(
            (bare.ports(), bare.shown("en")),
            (String::new(), "× Failed (1)".into())
        );
    }

    #[test]
    fn what_docker_says_is_explained() {
        let no = "permission denied while trying to connect to the Docker daemon socket at unix:///var/run/docker.sock";
        assert!(explain(no, "es").contains("usermod"));
        assert!(
            explain(
                "Cannot connect to the Docker daemon at unix:///x. Is it running?",
                "en"
            )
            .contains("not running")
        );
        let other = "time=\"x\" level=warning msg=\"the attribute `version` is obsolete\"\nservices.web Additional property foo is not allowed\n";
        assert_eq!(
            explain(other, "en"),
            "services.web Additional property foo is not allowed"
        );
    }

    #[test]
    fn the_project_is_the_folder_with_its_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Project::of(dir.path(), "en").is_err());
        let file = dir.path().join("compose.yml");
        std::fs::write(&file, "services: {}").unwrap();
        for path in [dir.path(), &file] {
            assert_eq!(Project::of(path, "en").unwrap().folder, dir.path());
        }
    }

    #[test]
    fn the_manifest_knows_the_same_names() {
        let manifest = include_str!("../plugin.toml");
        for line in manifest
            .lines()
            .filter(|l| l.starts_with("extensions") || l.starts_with("beside"))
        {
            let names: Vec<_> = line.split('"').skip(1).step_by(2).collect();
            assert_eq!(names.len(), NAMES.len());
            assert!(
                names.iter().all(|n| is_project(std::ffi::OsStr::new(n))),
                "{line}"
            );
        }
    }
}
