//! What the plugin can do to a repository. Nothing here loses work: the changes put
//! aside can be brought back, and a branch that is not merged is not deleted.

use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{Params, Response};

use crate::conflict;
use crate::repo::{Repo, UNTRUSTED, root_above, run, trust};
use crate::view::{self, Lang, Status, commit_id, short_ref};

/// Commits in the window of a repository.
const COMMITS: usize = 1000;

fn done(message: impl Into<String>) -> Result<Response, String> {
    Ok(Response {
        message: Some(message.into()),
        refresh: true,
        ..Default::default()
    })
}

fn shown(blocks: Vec<ferret_plugin_sdk::PreviewBlock>) -> Result<Response, String> {
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

/// Says what to do about the errors of git that do not say it.
pub fn explained(error: String, l: Lang) -> String {
    let hint = if error.contains("Host key verification failed") {
        l.t(
            "This server is not known yet: connect to it once from a terminal (ssh) to accept its key.",
            "Este servidor aún no es conocido: conéctate una vez desde una terminal (ssh) para aceptar su clave.",
        )
    } else if error.contains("terminal prompts disabled")
        || error.contains("Permission denied (publickey")
    {
        l.t(
            "It needs to know who you are: set up an SSH key or a Git credential helper.",
            "Necesita saber quién eres: configura una clave SSH o un gestor de credenciales de Git.",
        )
    } else if error.contains("divergent branches") || error.contains("Not possible to fast-forward")
    {
        l.t(
            "Both sides have new commits: merge the remote branch from the graph.",
            "Hay commits nuevos en los dos lados: fusiona la rama remota desde el grafo.",
        )
    } else {
        return error;
    };
    format!("{hint}\n\n{error}")
}

/// `trusted` is the file with the repositories whose programs may run.
pub fn act(p: &Params, l: Lang, trusted: &Path) -> Result<Response, String> {
    let first = p.paths.first().ok_or("Missing params.paths")?;
    let input = p.input.as_deref().unwrap_or("").trim();
    match p.action.as_str() {
        "init" => {
            run(first, &["init"], &[])?;
            return done(l.t("Repository created", "Repositorio creado"));
        }
        "clone" => {
            if input.is_empty() || input.starts_with('-') {
                return Err(l.t("Not an address", "No es una dirección").into());
            }
            run(first, &["clone", "--", input], &[])?;
            return done(l.t("Cloned", "Clonado"));
        }
        _ => {}
    }
    let root = root_above(first).ok_or("Not a Git repository")?;
    let paths = relative(&root, &p.paths)?;
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let target = p.target.as_deref().unwrap_or("");
    // Only looks: nothing of the repository is run.
    match p.action.as_str() {
        "graph" => {
            return view::page(
                &Repo::open(root)?,
                COMMITS,
                true,
                p.ferret.can("choices"),
                l,
            );
        }
        "stashes" => return view::pick_stash(&Repo::open(root)?, l),
        "show" => return shown(view::show(&Repo::open(root)?, target, l)?),
        "compare" => return shown(view::compare(&Repo::open(root)?, target, l)?),
        "conflicts" => return Ok(conflict::list(&Repo::open(root)?, l)),
        "conflict" => return conflict::both(&Repo::open(root)?, target, l),
        "changes"
            if paths.len() == 1 && p.ferret.can("choices") && {
                let looking = Repo::open(root.clone())?;
                conflict::all(&looking).iter().any(|c| c.path == paths[0])
            } =>
        {
            return conflict::both(&Repo::open(root)?, paths[0], l);
        }
        "changes" => return shown(view::changes(&Repo::open(root)?, &paths, l)?),
        "history" => return shown(view::file_history(&Repo::open(root)?, paths[0], l)?),
        "blame" => return shown(view::blame(&Repo::open(root)?, paths[0])?),
        "trust" => {
            let programs = Repo::open(root.clone())?.programs();
            trust(trusted, &root, &programs)?;
            return done(l.t(
                "Trusted. Now you can do it again.",
                "Marcado como de confianza. Ya puedes repetirlo.",
            ));
        }
        _ => {}
    }
    let repo = match Repo::open_to_change(root, trusted) {
        Ok(repo) => repo,
        Err(e) => match e.strip_prefix(UNTRUSTED) {
            Some(programs) => return Ok(ask_for_trust(programs, l)),
            None => return Err(e),
        },
    };
    change(&repo, &p.action, &paths, target, input, l)
}

fn ask_for_trust(programs: &str, l: Lang) -> Response {
    let intro = l.t(
        "This repository has programs of its own, which Git would run now:",
        "Este repositorio tiene programas propios, que Git ejecutaría ahora:",
    );
    let outro = l.t(
        "Nothing was run or changed. If you know where it comes from, trust it and do it again.",
        "No se ha ejecutado ni cambiado nada. Si sabes de dónde viene, confía en él y repítelo.",
    );
    Response {
        text: Some(format!("{intro}\n\n{programs}\n\n{outro}")),
        actions: vec!["trust".into()],
        ..Default::default()
    }
}

fn change(
    repo: &Repo,
    action: &str,
    paths: &[&str],
    target: &str,
    input: &str,
    l: Lang,
) -> Result<Response, String> {
    let git = |args: &[&str]| repo.git(args);
    let with = |args: &[&str]| {
        let all: Vec<&str> = args.iter().chain(paths).copied().collect();
        repo.git(&all)
    };
    let name = short_ref(target);
    match action {
        "stage" => {
            with(&["add", "-A", "--"])?;
            done(l.t(
                "Staged for the next commit",
                "Preparado para el próximo commit",
            ))
        }
        "unstage" => {
            if git(&["rev-parse", "--verify", "-q", "HEAD"]).is_ok() {
                with(&["restore", "--staged", "--"])?;
            } else {
                with(&["rm", "-r", "-q", "--cached", "--"])?;
            }
            done(l.t(
                "Not in the next commit any more",
                "Fuera del próximo commit",
            ))
        }
        "commit" => {
            let status = Status::read(repo)?;
            if status.files.is_empty() && view::operation(repo).is_none() {
                return Err(l.t("Nothing to commit", "Nada que confirmar").into());
            }
            // With nothing chosen, everything.
            if status.staged() == 0 {
                git(&["add", "-A"])?;
            }
            git(&["commit", "-m", input])?;
            let id = git(&["rev-parse", "--short", "HEAD"])?;
            done(format!("Commit {}", id.trim()))
        }
        "commit-these" => {
            let mut changed = vec!["status", "--porcelain", "--"];
            changed.extend(paths);
            if git(&changed)?.trim().is_empty() {
                return Err(l.t("They have no changes", "No tienen cambios").into());
            }
            // The new ones have to be known first. What else is staged waits for its commit.
            with(&["add", "-A", "--"])?;
            with(&["commit", "-m", input, "--only", "--"])?;
            let id = git(&["rev-parse", "--short", "HEAD"])?;
            done(format!("Commit {}", id.trim()))
        }
        "fetch" => {
            git(&["fetch", "--all", "--prune"])?;
            let s = Status::read(repo)?;
            done(match (s.behind, l.0) {
                (0, false) => "Up to date".to_owned(),
                (0, true) => "Al día".to_owned(),
                (n, false) => format!("{n} commits to pull"),
                (n, true) => format!("{n} commits por traer"),
            })
        }
        "pull" => {
            git(&["pull", "--no-edit"])?;
            done(l.t("Pulled", "Cambios traídos"))
        }
        "push" => {
            let branch = git(&["symbolic-ref", "--short", "-q", "HEAD"]).map_err(|_| {
                l.t("There is no branch in use", "No hay ninguna rama en uso")
                    .to_owned()
            })?;
            if Status::read(repo)?.upstream.is_some() {
                git(&["push"])?;
            } else {
                // The first time: to the only remote, or to `origin`.
                let remotes = git(&["remote"])?;
                let names: Vec<&str> = remotes.lines().collect();
                let remote = match names.as_slice() {
                    [] => return Err(l.t("There is no remote", "No hay ningún remoto").into()),
                    [one] => one,
                    _ => "origin",
                };
                git(&["push", "-u", remote, branch.trim()])?;
            }
            done(l.t("Pushed", "Cambios enviados"))
        }
        "new-branch" | "branch-here" => {
            new_name(repo, input, "refs/heads/", l)?;
            let mut args = vec!["switch", "-c", input];
            if action == "branch-here" {
                args.push(commit_id(target)?);
            }
            git(&args)?;
            done(format!("{} {input}", l.t("Now on", "Ahora en")))
        }
        "tag-here" => {
            new_name(repo, input, "refs/tags/", l)?;
            git(&["tag", input, commit_id(target)?])?;
            done(format!("{} {input}", l.t("Tag", "Etiqueta")))
        }
        "switch" => {
            let on = switch(repo, target)?;
            done(format!("{} {on}", l.t("Now on", "Ahora en")))
        }
        "checkout-here" => {
            git(&["switch", "--detach", commit_id(target)?])?;
            done(l.t(
                "On that commit, without a branch",
                "En ese commit, sin ninguna rama",
            ))
        }
        "merge" => {
            existing(target)?;
            let kind = match target.split('/').nth(1) {
                Some("tags") => "tag",
                Some("remotes") => "remote-tracking branch",
                _ => "branch",
            };
            git(&["merge", "-m", &format!("Merge {kind} '{name}'"), target])?;
            done(format!("{} {name}", l.t("Merged", "Fusionado")))
        }
        "delete-branch" => {
            existing(target)?;
            // Only when its commits are somewhere else too.
            git(&["branch", "-d", "--", name])?;
            done(format!("{} {name}", l.t("Deleted", "Eliminada")))
        }
        "cherry-pick" | "revert" => {
            let id = commit_id(target)?;
            let parents = git(&["rev-list", "--parents", "-1", id])?;
            let mut args = vec![action];
            args.extend((action == "revert").then_some("--no-edit"));
            // Of a merge, what it brought to its branch.
            if parents.split_whitespace().count() > 2 {
                args.extend(["-m", "1"]);
            }
            args.push(id);
            git(&args)?;
            done(l.t("Done in a new commit", "Hecho en un commit nuevo"))
        }
        "stash" => {
            git(&["stash", "push", "--include-untracked"])?;
            done(l.t("Changes put aside", "Cambios guardados aparte"))
        }
        "stash-pop" => {
            git(&["stash", "pop"])?;
            done(l.t("Changes are back", "Cambios recuperados"))
        }
        "stash-take" => {
            let id = commit_id(target)?;
            let all = git(&["stash", "list", "--format=%H"])?;
            let at = all
                .lines()
                .position(|l| l == id)
                .ok_or_else(|| l.t("It is not there any more", "Ya no está").to_owned())?;
            git(&["stash", "pop", &format!("stash@{{{at}}}")])?;
            done(l.t("Changes are back", "Cambios recuperados"))
        }
        "keep-mine" | "keep-theirs" | "solved" => conflict::solve(repo, action, target, l),
        "continue" => {
            let (command, _) = view::operation(repo)
                .ok_or_else(|| l.t("Nothing to finish", "Nada que terminar").to_owned())?;
            if !conflict::all(repo).is_empty() {
                return Err(l
                    .t("There are conflicts left", "Todavía quedan conflictos")
                    .into());
            }
            git(&[command, "--continue"])?;
            done(l.t("Finished", "Terminado"))
        }
        "abort" => {
            let (command, _) = view::operation(repo)
                .ok_or_else(|| l.t("Nothing to abort", "Nada que abortar").to_owned())?;
            git(&[command, "--abort"])?;
            done(l.t("Aborted", "Abortado"))
        }
        other => Err(format!("Unknown action: {other}")),
    }
}

fn existing(target: &str) -> Result<(), String> {
    if target.starts_with("refs/") {
        Ok(())
    } else {
        Err("Not a branch".into())
    }
}

fn new_name(repo: &Repo, name: &str, kind: &str, l: Lang) -> Result<(), String> {
    let full = format!("{kind}{name}");
    if name.starts_with('-') || repo.git(&["check-ref-format", &full]).is_err() {
        return Err(format!(
            "{}: {name}",
            l.t("That name cannot be used", "Ese nombre no se puede usar")
        ));
    }
    Ok(())
}

/// Goes to a branch; to a remote one, through the local branch that follows it.
fn switch(repo: &Repo, target: &str) -> Result<String, String> {
    existing(target)?;
    let name = short_ref(target);
    let Some(remote_branch) = target.strip_prefix("refs/remotes/") else {
        repo.git(&["switch", name])?;
        return Ok(name.to_owned());
    };
    let remotes = repo.git(&["remote"])?;
    let local = remotes
        .lines()
        .filter_map(|r| remote_branch.strip_prefix(r)?.strip_prefix('/'))
        .min_by_key(|l| l.len())
        .ok_or("Not a branch")?;
    let full = format!("refs/heads/{local}");
    if repo.git(&["show-ref", "--verify", "-q", &full]).is_ok() {
        repo.git(&["switch", local])?;
    } else {
        repo.git(&["switch", "-c", local, "--track", remote_branch])?;
    }
    Ok(local.to_owned())
}

/// The paths as git wants them: from the top of the repository, with `/`.
fn relative(root: &Path, paths: &[PathBuf]) -> Result<Vec<String>, String> {
    paths
        .iter()
        .map(|p| {
            let inside = p
                .strip_prefix(root)
                .map_err(|_| "They are in more than one repository".to_owned())?;
            let text = inside
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            Ok(if text.is_empty() { ".".into() } else { text })
        })
        .collect()
}
