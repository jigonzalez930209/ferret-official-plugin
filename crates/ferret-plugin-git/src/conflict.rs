//! The files where two changes clash: both sides, and what to do with each one.
use ferret_plugin_sdk::{Choice, PreviewBlock, Response};

use crate::repo::Repo;
use crate::view::{self, Lang};

/// A file with a conflict, and which of the three it has: the one of before, the one of this
/// side and the one of the other.
pub struct Clash {
    pub path: String,
    stages: [bool; 3],
}

impl Clash {
    fn told(&self, l: Lang) -> &'static str {
        let (en, es) = match self.stages {
            [_, true, true] => ("Changed on both sides", "Cambiado en los dos lados"),
            [_, true, false] => ("Deleted on the other side", "Eliminado en el otro lado"),
            [_, false, true] => ("Deleted on this side", "Eliminado en este lado"),
            [_, false, false] => ("Renamed or deleted", "Renombrado o eliminado"),
        };
        if l.0 { es } else { en }
    }
}

pub fn all(repo: &Repo) -> Vec<Clash> {
    let out = repo.git(&["ls-files", "--unmerged", "-z"]);
    let mut found: Vec<Clash> = Vec::new();
    // `100644 <id> 2\t<path>`
    for entry in out.unwrap_or_default().split('\0') {
        let Some((about, path)) = entry.split_once('\t') else {
            continue;
        };
        let stage = about
            .rsplit(' ')
            .next()
            .and_then(|n| n.parse::<usize>().ok());
        let Some(stage) = stage.filter(|n| (1..=3).contains(n)) else {
            continue;
        };
        if found.last().is_none_or(|c| c.path != path) {
            found.push(Clash {
                path: path.to_owned(),
                stages: [false; 3],
            });
        }
        if let Some(clash) = found.last_mut() {
            clash.stages[stage - 1] = true;
        }
    }
    found
}

/// The one that a button is about. Its path comes back from Ferret: only one of these.
fn one(repo: &Repo, path: &str, l: Lang) -> Result<Clash, String> {
    let found = all(repo).into_iter().find(|c| c.path == path);
    found.ok_or_else(|| {
        l.t("It has no conflict any more", "Ya no tiene conflictos")
            .to_owned()
    })
}

/// All of them, or what is left to do when there are none.
pub fn list(repo: &Repo, l: Lang) -> Response {
    let clashes = all(repo);
    if clashes.is_empty() {
        let busy = view::operation(repo).is_some();
        let text = if busy {
            l.t(
                "There are no conflicts left. Finish to make the commit.",
                "Ya no quedan conflictos. Termina para hacer el commit.",
            )
        } else {
            l.t("There are no conflicts", "No hay conflictos")
        };
        return Response {
            blocks: vec![PreviewBlock::text(text)],
            actions: if busy {
                vec!["continue".into(), "abort".into()]
            } else {
                Vec::new()
            },
            ..Default::default()
        };
    }
    let items = clashes.into_iter().map(|c| Choice {
        detail: c.told(l).into(),
        id: c.path.clone(),
        title: c.path,
        action: "conflict".into(),
    });
    let mut blocks = sides(repo, l);
    blocks.push(PreviewBlock::Choices {
        items: items.collect(),
    });
    Response {
        blocks,
        actions: view::operation(repo)
            .map(|_| "abort".into())
            .into_iter()
            .collect(),
        ..Default::default()
    }
}

/// Which commit each side is.
fn sides(repo: &Repo, l: Lang) -> Vec<PreviewBlock> {
    let of = |name: &str| {
        let line = [
            "log",
            "-1",
            "--no-show-signature",
            "--no-color",
            "--format=%h %s (%an)",
            name,
            "--",
        ];
        repo.git(&line).ok().map(|s| s.trim().to_owned())
    };
    let other = [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "REBASE_HEAD",
    ]
    .into_iter()
    .find_map(of);
    let mut out = Vec::new();
    if let Some(mine) = of("HEAD") {
        let branch = repo.git(&["symbolic-ref", "--short", "-q", "HEAD"]);
        let mine = match branch {
            Ok(name) => format!("{} · {mine}", name.trim()),
            Err(_) => mine,
        };
        out.push(PreviewBlock::field(l.t("This side", "Este lado"), mine));
    }
    if let Some(other) = other {
        out.push(PreviewBlock::field(
            l.t("The other side", "El otro lado"),
            other,
        ));
    }
    out
}

/// What each side did with a file, and the ways out.
pub fn both(repo: &Repo, path: &str, l: Lang) -> Result<Response, String> {
    let clash = one(repo, path, l)?;
    let mut blocks = vec![PreviewBlock::heading(2, path)];
    blocks.extend(sides(repo, l));
    let names = [
        (2, l.t("What this side changed", "Lo que cambió este lado")),
        (
            3,
            l.t("What the other side changed", "Lo que cambió el otro lado"),
        ),
    ];
    for (stage, title) in names {
        blocks.push(PreviewBlock::heading(3, title));
        let [before, now] = [1, stage].map(|n| format!(":{n}:{path}"));
        if !clash.stages[stage - 1] {
            blocks.push(PreviewBlock::text(l.t("It was deleted", "Se eliminó")));
        } else if clash.stages[0] {
            let args = [
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                &before,
                &now,
                "--",
            ];
            blocks.extend(without_name(view::diff_blocks(&repo.git(&args)?, l)));
        } else {
            // New on both sides: there is nothing to compare it with.
            let text = repo.git(&["cat-file", "blob", &now])?;
            let lines = text.lines().take(400).map(|t| t.get(..2000).unwrap_or(t));
            blocks.push(PreviewBlock::code(None, lines.collect::<Vec<_>>()));
        }
    }
    let way = |action: &str, detail: &str| Choice {
        id: path.to_owned(),
        title: path.rsplit('/').next().unwrap_or(path).to_owned(),
        detail: detail.to_owned(),
        action: action.to_owned(),
    };
    let left_out = |stage: usize| {
        if clash.stages[stage - 1] {
            l.t(
                "The changes of the other one are left out",
                "Los cambios del otro no entran",
            )
        } else {
            l.t("The file is deleted", "El archivo se elimina")
        }
    };
    blocks.push(PreviewBlock::Choices {
        items: vec![
            way("keep-mine", left_out(2)),
            way("keep-theirs", left_out(3)),
            way(
                "solved",
                l.t(
                    "After opening it and leaving it as you want, without the marks <<<<<<< and >>>>>>>",
                    "Después de abrirlo y dejarlo como quieras, sin las marcas <<<<<<< y >>>>>>>",
                ),
            ),
        ],
    });
    Ok(Response {
        blocks,
        actions: vec!["conflicts".into()],
        ..Default::default()
    })
}

/// The title of each side is enough.
fn without_name(mut blocks: Vec<PreviewBlock>) -> Vec<PreviewBlock> {
    blocks.retain(|b| !matches!(b, PreviewBlock::Heading { .. }));
    blocks
}

pub fn solve(repo: &Repo, action: &str, path: &str, l: Lang) -> Result<Response, String> {
    let clash = one(repo, path, l)?;
    let (side, stage) = match action {
        "keep-mine" => ("--ours", 2),
        "keep-theirs" => ("--theirs", 3),
        _ => {
            if has_marks(&repo.root.join(path)) {
                return Err(l
                    .t(
                        "It still has the marks <<<<<<< and >>>>>>>. Open it, leave what you want and delete them.",
                        "Todavía tiene las marcas <<<<<<< y >>>>>>>. Ábrelo, deja lo que quieras y bórralas.",
                    )
                    .into());
            }
            repo.git(&["add", "-A", "--", path])?;
            return Ok(after(repo, l));
        }
    };
    if clash.stages[stage - 1] {
        repo.git(&["checkout", side, "--", path])?;
        repo.git(&["add", "--", path])?;
    } else {
        repo.git(&["rm", "-q", "-f", "--", path])?;
    }
    Ok(after(repo, l))
}

fn after(repo: &Repo, l: Lang) -> Response {
    Response {
        message: Some(l.t("Solved", "Resuelto").into()),
        refresh: true,
        ..list(repo, l)
    }
}

/// Those that Git leaves in a file at the start of a line.
fn has_marks(file: &std::path::Path) -> bool {
    let bytes = std::fs::read(file).unwrap_or_default();
    let starts = |mark: &[u8]| bytes.split(|b| *b == b'\n').any(|l| l.starts_with(mark));
    starts(b"<<<<<<< ") && starts(b">>>>>>> ")
}
