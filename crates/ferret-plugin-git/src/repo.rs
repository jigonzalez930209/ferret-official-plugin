//! Runs git on a repository that may come from anywhere. Its own config and its hooks can
//! name programs to run, and looking at a folder must never start them. To change it, the
//! user has to trust those programs first, if it has any.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const NOWHERE: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };

pub struct Repo {
    pub root: PathBuf,
    overrides: Vec<(String, String)>,
}

/// The nearest folder above `path` (or itself) with a repository.
pub fn root_above(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|p| p.join(".git").exists())
        .map(Path::to_path_buf)
}

impl Repo {
    /// For looking: nothing of the repository is run.
    pub fn open(root: PathBuf) -> Result<Self, String> {
        let mut repo = Self {
            root,
            overrides: [
                ("core.fsmonitor", "false"),
                ("core.hooksPath", NOWHERE),
                ("log.showSignature", "false"),
                ("protocol.allow", "never"),
                ("core.quotePath", "false"),
            ]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into(),
        };
        // Reading the config runs nothing. A git too old to take overrides from the
        // environment (before 2.31) answers something else here: stop.
        let hooks_path = repo.git(&["config", "--get", "core.hooksPath"])?;
        if hooks_path.trim() != NOWHERE {
            return Err("Git 2.31 or newer is needed for this preview".into());
        }
        let mut drivers: Vec<String> = repo
            .own_config()
            .into_iter()
            .filter(|(key, _)| key.starts_with("filter."))
            .filter_map(|(key, _)| Some(key.rsplit_once('.')?.0.to_owned()))
            .collect();
        drivers.sort();
        drivers.dedup();
        for driver in drivers {
            for (var, value) in [
                ("clean", ""),
                ("smudge", ""),
                ("process", ""),
                ("required", "false"),
            ] {
                repo.overrides
                    .push((format!("{driver}.{var}"), value.to_owned()));
            }
        }
        Ok(repo)
    }

    /// For changing it, with the settings and hooks of the repository in use. `Err` has
    /// the programs it would run, when the user has not trusted them yet.
    pub fn open_to_change(root: PathBuf, trusted: &Path) -> Result<Self, String> {
        let looking = Self::open(root)?;
        let programs = looking.programs();
        if !programs.is_empty() && !is_trusted(trusted, &looking.root, &programs) {
            return Err(format!("{UNTRUSTED}{}", programs.join("\n")));
        }
        Ok(Self {
            root: looking.root,
            overrides: vec![("core.quotePath".into(), "false".into())],
        })
    }

    /// Settings that come with the repository and not from the user's own config.
    fn own_config(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for scope in ["--local", "--worktree"] {
            // Without worktree settings, the second is the first again.
            let list = self.git(&["config", scope, "--includes", "--list", "-z"]);
            for entry in list.unwrap_or_default().split('\0') {
                let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
                if !key.is_empty() {
                    out.push((key.to_owned(), value.to_owned()));
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Every program that git could start because this repository says so.
    pub fn programs(&self) -> Vec<String> {
        let own = self.own_config();
        let mut out: Vec<String> = own
            .iter()
            .filter(|(key, value)| names_a_program(key, value))
            .map(|(key, value)| format!("{key} = {value}"))
            .collect();
        let hooks = own
            .iter()
            .rev()
            .find(|(k, _)| k == "core.hookspath")
            .map(|(_, v)| self.root.join(v))
            .or_else(|| {
                let dir = self.git(&["rev-parse", "--git-common-dir"]).ok()?;
                Some(self.root.join(dir.trim()).join("hooks"))
            });
        out.extend(hooks.iter().flat_map(|dir| hooks_in(dir)));
        // Git also works inside the submodules, which have a config of their own.
        let mut folders: Vec<PathBuf> = Vec::new();
        if let Ok(dir) = self.git(&["rev-parse", "--git-common-dir"]) {
            folders.push(self.root.join(dir.trim()).join("modules"));
        }
        while let Some(dir) = folders.pop() {
            if dir.join("HEAD").is_file() {
                let file = dir.join("config");
                let file = file.to_string_lossy();
                let list = self.git(&["config", "--file", &file, "--includes", "--list", "-z"]);
                let list = list.unwrap_or_default();
                let name = dir.file_name().map(|n| n.to_string_lossy().into_owned());
                let name = name.unwrap_or_default();
                let settings = list.split('\0').filter_map(|e| e.split_once('\n'));
                out.extend(
                    settings
                        .filter(|(key, value)| names_a_program(key, value))
                        .map(|(key, value)| format!("{name}: {key} = {value}")),
                );
                let hooks = hooks_in(&dir.join("hooks"));
                out.extend(hooks.into_iter().map(|h| format!("{name}: {h}")));
                folders.push(dir.join("modules"));
                continue;
            }
            // A name with `/` is a folder inside another.
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    folders.push(entry.path());
                }
            }
        }
        out
    }

    pub fn git(&self, args: &[&str]) -> Result<String, String> {
        self.git_in(&self.root, args)
    }

    pub fn git_in(&self, dir: &Path, args: &[&str]) -> Result<String, String> {
        run(dir, args, &self.overrides)
    }
}

/// Starts the error of a repository that has to be trusted first.
pub const UNTRUSTED: &str = "\u{1}untrusted\n";

fn names_a_program(key: &str, value: &str) -> bool {
    let last = key.rsplit('.').next().unwrap_or(key);
    match key.split('.').next().unwrap_or(key) {
        "core" => match last {
            // `true` and `false` are not a program.
            "fsmonitor" => !matches!(value, "" | "true" | "false"),
            _ => matches!(
                last,
                "sshcommand"
                    | "gitproxy"
                    | "editor"
                    | "askpass"
                    | "hookspath"
                    | "alternaterefscommand"
            ),
        },
        "filter" => matches!(last, "clean" | "smudge" | "process"),
        "merge" => last == "driver",
        "credential" => last == "helper",
        "gpg" => last == "program" || last == "defaultkeycommand",
        "remote" => matches!(last, "uploadpack" | "receivepack" | "vcs"),
        "submodule" => last == "update" && value.starts_with('!'),
        // Commands git starts with these names are not hooks, but run like them.
        "hook" => last == "command",
        "sequence" => last == "editor",
        "protocol" => true,
        _ => false,
    }
}

fn hooks_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| is_hook(&e.path()))
        .map(|e| format!("hook {}", e.file_name().to_string_lossy()))
        .collect();
    names.sort();
    names
}

fn is_hook(path: &Path) -> bool {
    path.is_file() && path.extension().is_none_or(|e| e != "sample") && can_run(path)
}

#[cfg(unix)]
fn can_run(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn can_run(_: &Path) -> bool {
    true
}

fn trust_line(root: &Path, programs: &[String]) -> String {
    let clean = |s: &str| s.replace(['\n', '\t'], " ");
    format!(
        "{}\t{}",
        clean(&root.to_string_lossy()),
        clean(&programs.join("; "))
    )
}

fn is_trusted(file: &Path, root: &Path, programs: &[String]) -> bool {
    let line = trust_line(root, programs);
    std::fs::read_to_string(file).is_ok_and(|text| text.lines().any(|l| l == line))
}

/// From now on, `programs` may run in this repository. Others that appear later are
/// asked about again.
pub fn trust(file: &Path, root: &Path, programs: &[String]) -> Result<(), String> {
    let start = format!("{}\t", trust_line(root, &[]).trim_end());
    let old = std::fs::read_to_string(file).unwrap_or_default();
    let mut lines: Vec<&str> = old.lines().filter(|l| !l.starts_with(&start)).collect();
    let line = trust_line(root, programs);
    lines.push(&line);
    std::fs::write(file, lines.join("\n") + "\n").map_err(|e| e.to_string())
}

/// In Ferret's sandbox the files of root seem to be of nobody, and ssh refuses to work with
/// a system config like that: only the user's own is read there.
#[cfg(unix)]
fn ssh_in_sandbox(dir: &Path, args: &[&str]) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    const NOBODY: u32 = 65534;
    if !matches!(args.first(), Some(&("clone" | "fetch" | "pull" | "push")))
        || std::fs::metadata("/etc").ok()?.uid() != NOBODY
    {
        return None;
    }
    // Someone who has chosen a command keeps it.
    let chosen = Command::new("git")
        .args(["config", "--get", "core.sshCommand"])
        .current_dir(dir)
        .output();
    if chosen.is_ok_and(|out| !out.stdout.is_empty()) {
        return None;
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let config = home.join(".ssh/config");
    let config = if config.is_file() {
        config.to_string_lossy().replace('\'', r"'\''")
    } else {
        "none".to_owned()
    };
    Some(format!("ssh -F '{config}'"))
}

/// Runs git without ever waiting for someone to type: a password that is missing is an
/// error.
pub fn run(dir: &Path, args: &[&str], overrides: &[(String, String)]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    // Names with `*` are names. Only where there are some: with it, `git stash` leaves the
    // new files where they are.
    if args.contains(&"--") {
        cmd.arg("--literal-pathspecs");
    }
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .env("LC_ALL", "C.UTF-8")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_EDITOR", "true")
        .env("GIT_MERGE_AUTOEDIT", "no")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GIT_CONFIG_COUNT", overrides.len().to_string());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    // While looking, a missing object is not asked for to another computer.
    if overrides.iter().any(|(key, _)| key == "protocol.allow") {
        cmd.env("GIT_NO_LAZY_FETCH", "1");
    }
    for (i, (key, value)) in overrides.iter().enumerate() {
        cmd.env(format!("GIT_CONFIG_KEY_{i}"), key)
            .env(format!("GIT_CONFIG_VALUE_{i}"), value);
    }
    #[cfg(unix)]
    if let Some(ssh) = ssh_in_sandbox(dir, args) {
        cmd.env("GIT_SSH_COMMAND", ssh);
    }
    let out = cmd.output().map_err(|e| format!("Cannot run git: {e}"))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    if out.status.success() {
        return Ok(text(&out.stdout));
    }
    let (err, said) = (text(&out.stderr), text(&out.stdout));
    // `git merge` tells about conflicts on the normal output.
    let both = [said.trim(), err.trim()].map(|s| s.trim_start_matches("error: ").to_owned());
    Err(both
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n"))
}
