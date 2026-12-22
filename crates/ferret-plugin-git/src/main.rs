#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ferret_plugin_sdk::{PreviewBlock, Response, run_preview_plugin};

const MAX_STATUS: usize = 40;

fn main() {
    run_preview_plugin(render);
}

fn render(path: &Path, _dark: bool) -> Result<Response, String> {
    let root = repo_root(path).ok_or("Not a Git repository")?;
    let repo = Repo::open(root)?;
    let branch = match repo.git(&["symbolic-ref", "--short", "-q", "HEAD"]) {
        Ok(name) => name.trim().to_owned(),
        Err(_) => match repo.git(&["rev-parse", "--short", "HEAD"]) {
            Ok(commit) => format!("detached at {}", commit.trim()),
            Err(_) => "unknown".into(),
        },
    };
    let status = repo.git(&[
        "status",
        "--porcelain=v1",
        "-b",
        "-z",
        "--ignore-submodules=all",
    ]);
    let log = repo
        .git(&[
            "log",
            "-8",
            "--no-show-signature",
            "--no-color",
            "--decorate=short",
            "--format=%h%d %s (%an, %cr)",
        ])
        .unwrap_or_default();

    let name = repo.root.file_name().and_then(|n| n.to_str());
    let mut blocks = vec![
        PreviewBlock::heading(1, name.unwrap_or("Git repository")),
        PreviewBlock::field("Branch", branch),
    ];
    match status {
        Ok(status) => {
            let (upstream, dirty) = parse_status(&status);
            if let Some(upstream) = upstream {
                blocks.push(PreviewBlock::field("Upstream", upstream));
            }
            let total = dirty.len();
            blocks.push(PreviewBlock::text(match total {
                0 => "Working tree clean".to_owned(),
                1 => "1 changed path".to_owned(),
                n => format!("{n} changed paths"),
            }));
            if total > 0 {
                blocks.push(PreviewBlock::Table {
                    title: Some(if total > MAX_STATUS {
                        format!("Status (first {MAX_STATUS})")
                    } else {
                        "Status".into()
                    }),
                    headers: vec!["State".into(), "Path".into()],
                    rows: dirty.into_iter().take(MAX_STATUS).collect(),
                });
            }
        }
        Err(e) => blocks.push(PreviewBlock::note(format!("Status not available: {e}"))),
    }
    if log.trim().is_empty() {
        blocks.push(PreviewBlock::text("No commits yet"));
    } else {
        blocks.push(PreviewBlock::heading(2, "Recent commits"));
        blocks.push(PreviewBlock::code(None, log.lines()));
    }
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

/// Splits `status --porcelain=v1 -b -z`: the upstream (if any) and (state, path) rows.
fn parse_status(status: &str) -> (Option<String>, Vec<Vec<String>>) {
    let mut upstream = None;
    let mut rows = Vec::new();
    let mut fields = status.split('\0').filter(|f| !f.is_empty());
    while let Some(field) = fields.next() {
        if let Some(head) = field.strip_prefix("## ") {
            upstream = head.split_once("...").map(|(_, u)| u.to_owned());
            continue;
        }
        let (Some(code), Some(path)) = (field.get(..2), field.get(3..)) else {
            continue;
        };
        // Renames and copies are followed by the old name.
        let path = if code.contains(['R', 'C']) {
            match fields.next() {
                Some(old) => format!("{old} → {path}"),
                None => path.to_owned(),
            }
        } else {
            path.to_owned()
        };
        rows.push(vec![state(code).to_owned(), path]);
    }
    (upstream, rows)
}

fn state(code: &str) -> &'static str {
    match code {
        "??" => "Untracked",
        "DD" | "AA" => "Conflict",
        c if c.contains('U') => "Conflict",
        c if c.contains('R') => "Renamed",
        c if c.contains('C') => "Copied",
        c if c.contains('A') => "Added",
        c if c.contains('D') => "Deleted",
        _ => "Modified",
    }
}

/// Only the top folder of a repository (or its `.git`): every folder below it keeps
/// Ferret's own listing.
fn repo_root(path: &Path) -> Option<PathBuf> {
    if path.join(".git").exists() {
        return Some(path.to_path_buf());
    }
    (path.file_name()? == ".git" && path.join("HEAD").is_file())
        .then(|| path.parent().map(Path::to_path_buf))?
}

/// Runs git on a repository that may come from anywhere. Its own config can name
/// programs to run (`core.fsmonitor`, clean filters, signature checkers, transports), and
/// looking at a folder must never start them, so those settings are overridden.
struct Repo {
    root: PathBuf,
    overrides: Vec<(String, String)>,
}

impl Repo {
    fn open(root: PathBuf) -> Result<Self, String> {
        let hooks = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let mut repo = Self {
            root,
            overrides: [
                ("core.fsmonitor", "false"),
                ("core.hooksPath", hooks),
                ("log.showSignature", "false"),
                ("protocol.allow", "never"),
            ]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into(),
        };
        // Reading the config runs nothing. A git too old to take overrides from the
        // environment (before 2.31) answers something else here: stop.
        let hooks_path = repo.git(&["config", "--get", "core.hooksPath"])?;
        if hooks_path.trim() != hooks {
            return Err("Git 2.31 or newer is needed for this preview".into());
        }
        // No match is exit code 1 with nothing printed.
        let filters = repo
            .git(&["config", "-z", "--name-only", "--get-regexp", "^filter\\."])
            .unwrap_or_default();
        for key in filters.split('\0') {
            if let Some((driver, _)) = key.rsplit_once('.') {
                for (var, value) in [("clean", ""), ("process", ""), ("required", "false")] {
                    repo.overrides
                        .push((format!("{driver}.{var}"), value.to_owned()));
                }
            }
        }
        repo.overrides.sort();
        repo.overrides.dedup();
        Ok(repo)
    }

    fn git(&self, args: &[&str]) -> Result<String, String> {
        let mut cmd = Command::new("git");
        cmd.args(args)
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_CONFIG_COUNT", self.overrides.len().to_string());
        for (i, (key, value)) in self.overrides.iter().enumerate() {
            cmd.env(format!("GIT_CONFIG_KEY_{i}"), key)
                .env(format!("GIT_CONFIG_VALUE_{i}"), value);
        }
        let out = cmd.output().map_err(|e| format!("Cannot run git: {e}"))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn run(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args([
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &["init", "-q", "-b", "main"]);
        dir
    }

    fn shown(path: &Path) -> String {
        format!("{:?}", render(path, false).unwrap().blocks)
    }

    #[test]
    fn plain_folders_and_subfolders_keep_the_listing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(render(dir.path(), false).is_err());
        let repo = repo();
        let sub = repo.path().join("src");
        fs::create_dir(&sub).unwrap();
        assert!(render(&sub, false).is_err());
        assert!(render(&repo.path().join(".git"), false).is_ok());
    }

    #[test]
    fn branch_status_and_log() {
        let dir = repo();
        let root = dir.path();
        let empty = shown(root);
        assert!(empty.contains("\"main\"") && empty.contains("No commits yet"));
        fs::write(root.join("old name.txt"), "some text\n").unwrap();
        run(root, &["add", "."]);
        run(root, &["commit", "-q", "-m", "First"]);
        assert!(shown(root).contains("Working tree clean"));
        run(root, &["mv", "old name.txt", "año.txt"]);
        fs::write(root.join("new.txt"), "x").unwrap();
        let out = shown(root);
        assert!(out.contains("old name.txt → año.txt"), "{out}");
        assert!(out.contains("Untracked") && out.contains("First"), "{out}");
        assert!(out.contains("2 changed paths"), "{out}");
    }

    /// A repository must not be able to run a program just by being looked at.
    #[cfg(unix)]
    #[test]
    fn repository_config_runs_nothing() {
        let dir = repo();
        let root = dir.path();
        fs::write(root.join("a.txt"), "x\n").unwrap();
        run(root, &["add", "."]);
        run(root, &["commit", "-q", "-m", "First"]);
        let marker = root.join("ran");
        let evil = format!("touch '{}'; cat", marker.display());
        run(root, &["config", "core.fsmonitor", &evil]);
        for driver in ["evil", "e=v.il"] {
            run(root, &["config", &format!("filter.{driver}.clean"), &evil]);
            run(
                root,
                &["config", &format!("filter.{driver}.required"), "true"],
            );
        }
        fs::write(
            root.join(".git/info/attributes"),
            "a.txt filter=evil\nb.txt filter=e=v.il\n",
        )
        .unwrap();
        // Same size, new time: git has to run the filter to compare it.
        fs::write(root.join("a.txt"), "y\n").unwrap();
        let out = shown(root);
        assert!(out.contains("Modified"), "{out}");
        assert!(!marker.exists(), "the repository ran a program");
        // The same repository does run it without the overrides.
        run(root, &["status"]);
        assert!(marker.exists(), "the test repository is not dangerous");
    }
}
