#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! The services of a Docker Compose project: how they are, start, stop and their logs.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod podman;
mod projects;

use ferret_plugin_sdk::{Choice, Params, PreviewBlock, Response, run_plugin, tr};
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
    run_plugin(&["action/run", "widget/render"], |method, params| {
        if method == "widget/render" {
            return Ok(projects::card(&params.ferret.language));
        }
        run(params)
    });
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
        "logs" => project.logs(None),
        "usage" => project.usage(),
        one => project.one(one, params.target.as_deref().unwrap_or("")),
    }
}

struct Project<'a> {
    folder: PathBuf,
    /// There is no Docker, but there is Podman, which does the same.
    podman: bool,
    lang: &'a str,
}

/// What Docker, or Podman, answers to `args`.
fn ask(args: &[&str], folder: Option<&Path>, podman: bool, lang: &str) -> Result<String, String> {
    let mut program = if podman {
        podman::program()
    } else {
        Command::new("docker")
    };
    if let Some(folder) = folder {
        program.current_dir(folder);
    }
    let out = program
            .args(args)
            .stdin(Stdio::null())
            // The personal folder can only be read from here.
            .env("BUILDX_CONFIG", std::env::temp_dir().join("ferret-buildx"))
            .output()
            .map_err(|_| {
                tr(
                    lang,
                    "Neither Docker nor Podman is installed. You can get Docker at docs.docker.com/get-docker",
                    "No está instalado ni Docker ni Podman. Docker lo tienes en docs.docker.com/get-docker",
                )
                .to_owned()
            })?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    if let Some(known) = podman::explain(&said, lang).filter(|_| podman) {
        return Err(known);
    }
    Err(explain(&said, lang))
}

/// One container, as `docker compose ps` tells it.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Container {
    name: String,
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
            podman: podman::instead(),
            lang,
        })
    }

    fn compose(&self, args: &[&str]) -> Result<String, String> {
        let first = ["compose", "--ansi", "never", "--progress", "quiet"];
        // The one that Podman uses does not have those.
        let first = if self.podman { &first[..1] } else { &first };
        self.docker(&[first, args].concat())
    }

    fn docker(&self, args: &[&str]) -> Result<String, String> {
        ask(args, Some(&self.folder), self.podman, self.lang)
    }

    fn state(&self) -> Result<Response, String> {
        let lang = self.lang;
        let services = self.services()?;
        let containers = self.containers()?;
        let running = containers.iter().filter(|c| c.state == "running").count();
        let any = !containers.is_empty();
        let mut actions = Vec::new();
        if running < services.len() {
            actions.push("start");
        }
        if running > 0 {
            actions.extend(["stop", "restart", "usage"]);
        }
        if any {
            actions.push("logs");
        }
        let folder = self.folder.file_name();
        let folder = folder.map(|n| n.to_string_lossy().into_owned());
        let mut blocks = vec![table(folder, &services, &containers, lang)];
        // With only one, the buttons over it do the same.
        if services.len() > 1 {
            let one = |service: &String| Choice {
                id: service.clone(),
                title: service.clone(),
                detail: tr(
                    lang,
                    "Start, stop, restart or read only this one",
                    "Iniciar, detener, reiniciar o leer solo este",
                )
                .into(),
                action: "service".into(),
            };
            blocks.push(PreviewBlock::Choices {
                items: services.iter().map(one).collect(),
            });
        }
        Ok(Response {
            blocks,
            actions: actions.into_iter().map(ToOwned::to_owned).collect(),
            ..Default::default()
        })
    }

    /// All of them, also those never started.
    fn services(&self) -> Result<Vec<String>, String> {
        let said = self.compose(&["config", "--services"])?;
        let lines = said.lines().filter(|l| !l.is_empty());
        let mut all: Vec<String> = lines.map(ToOwned::to_owned).collect();
        all.sort_unstable();
        Ok(all)
    }

    fn containers(&self) -> Result<Vec<Container>, String> {
        if self.podman {
            return podman::containers(&self.docker(&podman::LIST)?, &self.folder);
        }
        containers(&self.compose(&["ps", "--all", "--format", "json"])?)
    }

    /// Something with a single service.
    fn one(&self, action: &str, service: &str) -> Result<Response, String> {
        let lang = self.lang;
        // Its name goes to Docker: only one that is there.
        if !self.services()?.iter().any(|s| s == service) {
            let none = tr(lang, "There is no such service", "Ese servicio no existe");
            return Err(format!("{none}: {service}"));
        }
        let message = match action {
            "service" => None,
            "service-start" => {
                self.compose(&["up", "--detach", "--quiet-pull", service])?;
                Some(tr(lang, "Started", "Iniciado"))
            }
            "service-stop" => {
                self.compose(&["stop", service])?;
                Some(tr(lang, "Stopped", "Detenido"))
            }
            "service-restart" => {
                self.compose(&["restart", service])?;
                Some(tr(lang, "Restarted", "Reiniciado"))
            }
            "service-logs" => return self.logs(Some(service)),
            other => return Err(format!("Unknown action: {other}")),
        };
        let own: Vec<_> = self
            .containers()?
            .into_iter()
            .filter(|c| c.service == service)
            .collect();
        let running = own.iter().any(|c| c.state == "running");
        let start = [(
            "service-start",
            "With those it needs",
            "Con los que necesita",
        )];
        let others = [
            (
                "service-stop",
                "Only this one: the others go on",
                "Solo este: los demás siguen",
            ),
            (
                "service-restart",
                "To begin again with what has changed in its files",
                "Para que empiece de nuevo con lo que haya cambiado en sus archivos",
            ),
        ];
        let logs = [("service-logs", "What it writes", "Lo que escribe")];
        let mut can = if running {
            others.to_vec()
        } else {
            start.to_vec()
        };
        if !own.is_empty() {
            can.extend(logs);
        }
        let items = can.into_iter().map(|(action, en, es)| Choice {
            id: service.into(),
            title: service.into(),
            detail: tr(lang, en, es).into(),
            action: action.into(),
        });
        Ok(Response {
            message: message.map(Into::into),
            blocks: vec![
                table(None, &[service.to_owned()], &own, lang),
                PreviewBlock::Choices {
                    items: items.collect(),
                },
            ],
            actions: vec!["state".into()],
            ..Default::default()
        })
    }

    /// The processor and the memory of each one, at this moment.
    fn usage(&self) -> Result<Response, String> {
        let lang = self.lang;
        let mut running = self.containers()?;
        running.retain(|c| c.state == "running" && !c.name.is_empty());
        if running.is_empty() {
            return Err(tr(lang, "None is running", "No hay ninguno en marcha").into());
        }
        let mut args = vec!["stats", "--no-stream", "--format", USAGE, "--"];
        args.extend(running.iter().map(|c| c.name.as_str()));
        let rows = usage(&self.docker(&args)?, &running);
        let headers = [
            ("Service", "Servicio"),
            ("Processor", "Procesador"),
            ("Memory", "Memoria"),
            ("Network (in / out)", "Red (entra / sale)"),
            ("Disk (read / written)", "Disco (leído / escrito)"),
        ];
        Ok(Response {
            blocks: vec![PreviewBlock::Table {
                title: None,
                headers: headers.map(|(en, es)| tr(lang, en, es).to_owned()).to_vec(),
                rows,
            }],
            actions: vec!["state".into(), "usage".into()],
            ..Default::default()
        })
    }

    fn logs(&self, service: Option<&str>) -> Result<Response, String> {
        let mut args = vec!["logs", "--no-color", "--tail", LOG_LINES];
        args.extend(service);
        let text = self.compose(&args)?;
        let text = podman::plain(&text);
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

fn table(
    title: Option<String>,
    services: &[String],
    containers: &[Container],
    lang: &str,
) -> PreviewBlock {
    let mut rows = Vec::new();
    for service in services {
        let own: Vec<_> = containers
            .iter()
            .filter(|c| c.service == *service)
            .collect();
        if own.is_empty() {
            let never = tr(lang, "○ Not created", "○ Sin crear").to_owned();
            rows.push(vec![service.clone(), never, String::new(), String::new()]);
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
    let headers = [
        ("Service", "Servicio"),
        ("State", "Estado"),
        ("Address", "Dirección"),
        ("Image", "Imagen"),
    ];
    PreviewBlock::Table {
        title,
        headers: headers.map(|(en, es)| tr(lang, en, es).to_owned()).to_vec(),
        rows,
    }
}

/// What each container takes: Docker and Podman have the same names for it.
const USAGE: &str = "{{.Name}}|{{.CPUPerc}}|{{.MemUsage}}|{{.NetIO}}|{{.BlockIO}}";

fn usage(said: &str, running: &[Container]) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    for line in said.lines().filter(|l| !l.trim().is_empty()) {
        let mut row: Vec<String> = line.split('|').map(|c| c.trim().to_owned()).collect();
        if let Some(own) = running.iter().find(|c| c.name == row[0]) {
            row[0].clone_from(&own.service);
        }
        rows.push(row);
    }
    rows.sort();
    rows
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
    let has = |part: &str| low.contains(part);
    // Each version of Docker says in its own way that there is nobody to talk to.
    let unreachable = has("cannot connect to the docker daemon")
        || has("failed to connect to the docker api")
        || has("error during connect")
        || has("is the docker daemon running")
        || has("docker desktop is");
    let known = if has("permission denied") && has("docker") && has("sock") {
        Some((
            "Your user may not use Docker. Run  sudo usermod -aG docker $USER  and log in again",
            "Tu usuario no puede usar Docker. Ejecuta  sudo usermod -aG docker $USER  y vuelve a iniciar sesión",
        ))
    } else if has("pipe") && has("access is denied") {
        Some((
            "Your user may not use Docker. Add it to the docker-users group of Windows and sign in again",
            "Tu usuario no puede usar Docker. Añádelo al grupo docker-users de Windows y vuelve a iniciar sesión",
        ))
    } else if unreachable
        && (has("npipe") || has("//./pipe") || has("desktop") || has("/.docker/run/"))
    {
        Some((
            "Docker Desktop is not running. Open it, wait until it says it is running and try again",
            "Docker Desktop no está abierto. Ábrelo, espera a que diga que está en marcha y vuelve a probar",
        ))
    } else if unreachable && has("unix://") {
        Some((
            "The Docker service is stopped. Run  sudo systemctl start docker  and try again",
            "El servicio de Docker está parado. Ejecuta  sudo systemctl start docker  y vuelve a probar",
        ))
    } else if unreachable {
        Some((
            "Docker cannot be reached. Check that it is running, and DOCKER_HOST if it is on another computer",
            "No se llega a Docker. Comprueba que está en marcha, y DOCKER_HOST si está en otro equipo",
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
    fn what_each_one_uses_has_the_name_of_its_service() {
        let line = "p-db-1|0.52%|33MiB / 31GiB|4kB / 5kB|1MB / 2kB\n";
        let running = containers(&LINE.replace("{\"Service", "{\"Name\":\"p-db-1\",\"Service"));
        let rows = usage(line, &running.unwrap());
        assert_eq!(
            rows,
            [["db", "0.52%", "33MiB / 31GiB", "4kB / 5kB", "1MB / 2kB"]]
        );
    }

    #[test]
    fn what_docker_says_is_explained() {
        let no = "permission denied while trying to connect to the Docker daemon socket at unix:///var/run/docker.sock";
        assert!(explain(no, "es").contains("usermod"));
        let stopped = "Cannot connect to the Docker daemon at unix:///x. Is it running?";
        assert!(explain(stopped, "en").contains("systemctl start docker"));
        // What Docker Desktop for Windows says when it is closed, as it was reported.
        let closed = "failed to connect to the docker API at npipe:////./pipe/dockerDesktopLinuxEngine; check if the path is correct and if the daemon is running: open //./pipe/dockerDesktopLinuxEngine: El sistema no puede encontrar el archivo especificado.";
        assert!(explain(closed, "es").starts_with("Docker Desktop no está abierto"));
        let other_computer = "error during connect: Get http://10.0.0.2:2375: timeout";
        assert!(explain(other_computer, "en").contains("DOCKER_HOST"));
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
