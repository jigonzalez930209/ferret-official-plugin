//! What is shown of a repository: the graph with its branches, a commit, the changes of
//! files, their history and who wrote each line, and the marks of a folder.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ferret_plugin_sdk::{Choice, GraphBadge, GraphRow, Mark, PreviewBlock, Response, StyledSpan};

use crate::lanes::Lanes;
use crate::repo::{Repo, root_above};

/// Texts in the language of Ferret.
#[derive(Clone, Copy)]
pub struct Lang(pub bool);

impl Lang {
    pub fn t<'a>(self, english: &'a str, spanish: &'a str) -> &'a str {
        if self.0 { spanish } else { english }
    }
}

const MAX_STATUS: usize = 200;
const MAX_DIFF_LINES: usize = 4000;
/// The row of what is not in a commit yet.
pub const PENDING: &str = "changes";

pub struct Status {
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// (code, path, old name)
    pub files: Vec<(String, String, Option<String>)>,
}

impl Status {
    pub fn read(repo: &Repo) -> Result<Self, String> {
        let out = repo.git(&[
            "status",
            "--porcelain=v1",
            "-b",
            "-z",
            "--ignore-submodules=all",
        ])?;
        Ok(Self::parse(&out))
    }

    fn parse(text: &str) -> Self {
        let mut s = Self {
            upstream: None,
            ahead: 0,
            behind: 0,
            files: Vec::new(),
        };
        let mut fields = text.split('\0').filter(|f| !f.is_empty());
        while let Some(field) = fields.next() {
            if let Some(head) = field.strip_prefix("## ") {
                let Some((_, rest)) = head.split_once("...") else {
                    continue;
                };
                let (name, counts) = rest.split_once(" [").unwrap_or((rest, ""));
                s.upstream = Some(name.to_owned());
                for part in counts.trim_end_matches(']').split(", ") {
                    match part.split_once(' ') {
                        Some(("ahead", n)) => s.ahead = n.parse().unwrap_or(0),
                        Some(("behind", n)) => s.behind = n.parse().unwrap_or(0),
                        _ => {}
                    }
                }
                continue;
            }
            let (Some(code), Some(path)) = (field.get(..2), field.get(3..)) else {
                continue;
            };
            // Renames and copies are followed by the old name.
            let old = if code.contains(['R', 'C']) {
                fields.next().map(str::to_owned)
            } else {
                None
            };
            s.files.push((code.to_owned(), path.to_owned(), old));
        }
        s
    }

    pub fn staged(&self) -> usize {
        let staged = |c: &str| !c.starts_with([' ', '?', '!']);
        self.files.iter().filter(|(c, ..)| staged(c)).count()
    }

    fn table(&self, l: Lang) -> PreviewBlock {
        let rows = self.files.iter().take(MAX_STATUS).map(|(code, path, old)| {
            let state = state(code, l);
            let staged = if code.starts_with([' ', '?']) {
                ""
            } else {
                "✔"
            };
            let path = match old {
                Some(old) => format!("{old} → {path}"),
                None => path.clone(),
            };
            vec![state.to_owned(), staged.to_owned(), path]
        });
        PreviewBlock::Table {
            title: (self.files.len() > MAX_STATUS).then(|| {
                l.t("Status (first 200)", "Estado (primeros 200)")
                    .to_owned()
            }),
            headers: vec![
                l.t("State", "Estado").into(),
                l.t("Staged", "Preparado").into(),
                l.t("Path", "Ruta").into(),
            ],
            rows: rows.collect(),
        }
    }
}

fn state(code: &str, l: Lang) -> &'static str {
    let (en, es) = match code {
        "??" => ("Untracked", "Sin seguimiento"),
        "DD" | "AA" => ("Conflict", "Conflicto"),
        c if c.contains('U') => ("Conflict", "Conflicto"),
        c if c.contains('R') => ("Renamed", "Renombrado"),
        c if c.contains('C') => ("Copied", "Copiado"),
        c if c.contains('A') => ("Added", "Añadido"),
        c if c.contains('D') => ("Deleted", "Eliminado"),
        _ => ("Modified", "Modificado"),
    };
    if l.0 { es } else { en }
}

/// What the repository is in the middle of, if anything: its command and its name.
pub fn operation(repo: &Repo) -> Option<(&'static str, &'static str)> {
    let dir = repo.git(&["rev-parse", "--git-dir"]).ok()?;
    let dir = repo.root.join(dir.trim());
    [
        ("MERGE_HEAD", "merge", "Merge"),
        ("rebase-merge", "rebase", "Rebase"),
        ("rebase-apply", "rebase", "Rebase"),
        ("CHERRY_PICK_HEAD", "cherry-pick", "Cherry-pick"),
        ("REVERT_HEAD", "revert", "Revert"),
    ]
    .into_iter()
    .find(|(file, ..)| dir.join(file).exists())
    .map(|(_, command, name)| (command, name))
}

/// The page of a repository. Without `graph`, for a Ferret that cannot draw one, the
/// history is a plain list.
/// With `pick`, one of several stashes can be chosen.
pub fn page(
    repo: &Repo,
    commits: usize,
    graph: bool,
    pick: bool,
    l: Lang,
) -> Result<Response, String> {
    let branch = match repo.git(&["symbolic-ref", "--short", "-q", "HEAD"]) {
        Ok(name) => name.trim().to_owned(),
        Err(_) => match repo.git(&["rev-parse", "--short", "HEAD"]) {
            Ok(commit) => {
                let at = l.t("detached at", "suelto en");
                format!("{at} {}", commit.trim())
            }
            Err(_) => l.t("unknown", "desconocida").into(),
        },
    };
    let status = Status::read(repo);
    let name = repo.root.file_name().and_then(|n| n.to_str());
    let mut line = branch;
    if let Ok(s) = &status {
        if let Some(upstream) = &s.upstream {
            line.push_str(&format!(" → {upstream}"));
        }
        if s.ahead > 0 {
            line.push_str(&format!("  ↑{}", s.ahead));
        }
        if s.behind > 0 {
            line.push_str(&format!("  ↓{}", s.behind));
        }
    }
    let mut blocks = vec![
        PreviewBlock::heading(1, name.unwrap_or("Git")),
        PreviewBlock::field(l.t("Branch", "Rama"), line),
    ];
    let busy = operation(repo);
    if let Some((_, name)) = busy {
        blocks.push(PreviewBlock::note(format!(
            "{name}: {}",
            l.t(
                "not finished. Fix the files with conflicts, stage them and commit, or abort.",
                "sin terminar. Corrige los archivos con conflictos, prepáralos y confirma, o aborta."
            )
        )));
    }
    let mut actions: Vec<&str> = Vec::new();
    let changed = status.as_ref().map_or(0, |s| s.files.len());
    match &status {
        Ok(s) => {
            blocks.push(PreviewBlock::text(match (s.files.len(), l.0) {
                (0, false) => "Working tree clean".to_owned(),
                (0, true) => "Sin cambios pendientes".to_owned(),
                (1, false) => "1 changed path".to_owned(),
                (1, true) => "1 ruta cambiada".to_owned(),
                (n, false) => format!("{n} changed paths"),
                (n, true) => format!("{n} rutas cambiadas"),
            }));
            if !graph && !s.files.is_empty() {
                blocks.push(s.table(l));
            }
        }
        Err(e) => blocks.push(PreviewBlock::note(format!(
            "{}: {e}",
            l.t("Status not available", "Estado no disponible")
        ))),
    }
    if changed > 0 {
        actions.push("commit");
    }
    // Also without anything half done: what was put aside can clash when it comes back.
    let conflicts = crate::conflict::all(repo).len();
    if pick && conflicts > 0 {
        actions.insert(0, "conflicts");
    }
    let stashes = stashes(repo);
    match busy {
        Some(_) => {
            if pick && conflicts == 0 {
                actions.push("continue");
            }
            actions.push("abort");
        }
        None => {
            let remotes = repo.git(&["remote"]).unwrap_or_default();
            if !remotes.trim().is_empty() {
                actions.extend(["pull", "push", "fetch"]);
            }
            actions.push("new-branch");
            if changed > 0 {
                actions.push("stash");
            }
            if !stashes.is_empty() {
                actions.push("stash-pop");
            }
            if pick && stashes.len() > 1 {
                actions.push("stashes");
            }
        }
    }
    let history = history(repo, commits, changed, l);
    if history.is_empty() {
        blocks.push(PreviewBlock::text(
            l.t("No commits yet", "Aún no hay commits"),
        ));
    } else if graph {
        let count = history.len();
        blocks.push(graph_block(history, l));
        if count >= commits {
            blocks.push(PreviewBlock::note(if l.0 {
                format!("Solo los últimos {commits} commits.")
            } else {
                format!("Only the last {commits} commits.")
            }));
        }
        blocks.extend(branches(repo, l));
    } else {
        blocks.push(PreviewBlock::heading(
            2,
            l.t("Recent commits", "Commits recientes"),
        ));
        let lines: Vec<String> = history
            .iter()
            .filter(|r| !r.pending)
            .take(8)
            .map(|r| {
                let refs: Vec<&str> = r.badges.iter().map(|b| b.text.as_str()).collect();
                let refs = if refs.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", refs.join(", "))
                };
                let c = |i: usize| r.columns.get(i).map_or("", String::as_str);
                format!("{}{refs} {} ({}, {})", c(0), r.text, c(1), c(2))
            })
            .collect();
        blocks.push(PreviewBlock::code(None, lines.iter().map(String::as_str)));
    }
    if graph {
        table(&mut blocks, l.t("Stashes", "Guardados aparte"), stashes);
        table(&mut blocks, l.t("Remotes", "Remotos"), remotes(repo));
        let trees = worktrees(repo);
        if trees.len() > 1 {
            table(&mut blocks, l.t("Worktrees", "Árboles de trabajo"), trees);
        }
    }
    Ok(Response {
        blocks,
        actions: actions.into_iter().map(str::to_owned).collect(),
        ..Default::default()
    })
}

fn table(blocks: &mut Vec<PreviewBlock>, title: &str, rows: Vec<Vec<String>>) {
    if !rows.is_empty() {
        blocks.push(PreviewBlock::Table {
            title: Some(title.to_owned()),
            headers: Vec::new(),
            rows,
        });
    }
}

fn graph_block(rows: Vec<GraphRow>, l: Lang) -> PreviewBlock {
    PreviewBlock::Graph {
        headers: vec![
            "Hash".into(),
            l.t("Author", "Autor").into(),
            l.t("Date", "Fecha").into(),
        ],
        rows,
    }
}

const FORMAT: &str = "--format=%x1e%H%x1f%P%x1f%h%x1f%an%x1f%ct%x1f%D%x1f%cd%x1f%s";

/// The commits of every branch, newest first, with their lanes; first of all, what is
/// not in a commit yet.
fn history(repo: &Repo, commits: usize, changed: usize, l: Lang) -> Vec<GraphRow> {
    let head = repo.git(&["rev-parse", "--verify", "-q", "HEAD"]).ok();
    let head = head.as_deref().map(str::trim);
    let max = format!("-{commits}");
    let mut args = vec![
        "log",
        &max,
        "--date-order",
        // The day and the time where the user is, as Git knows them.
        "--date=format-local:%Y-%m-%d %H:%M %z",
        "--decorate=full",
        "--no-color",
        "--no-show-signature",
        FORMAT,
        "--branches",
        "--remotes",
        "--tags",
    ];
    args.extend(head.map(|_| "HEAD"));
    args.push("--");
    let log = repo.git(&args).unwrap_or_default();
    let mut lanes = Lanes::new(head);
    let mut rows = Vec::new();
    if let (Some(head), true) = (head, changed > 0) {
        let mut row = GraphRow {
            id: PENDING.into(),
            text: if l.0 {
                format!("Cambios sin confirmar ({changed})")
            } else {
                format!("Uncommitted changes ({changed})")
            },
            pending: true,
            ..Default::default()
        };
        // It is the child of the commit in use, in the lane kept for it.
        lanes = Lanes::new(Some(PENDING));
        lanes.place(PENDING, &[head], &mut row);
        rows.push(row);
    }
    for (parents, mut row) in commits_of(&log, l) {
        let id = row.id.clone();
        let parents: Vec<&str> = parents.split(' ').filter(|p| !p.is_empty()).collect();
        lanes.place(&id, &parents, &mut row);
        rows.push(row);
    }
    rows
}

/// (parents, row without lanes) of a log in [`FORMAT`].
fn commits_of(log: &str, l: Lang) -> Vec<(String, GraphRow)> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    log.split('\u{1e}')
        .filter_map(|record| {
            let mut f = record.trim_end_matches('\n').splitn(8, '\u{1f}');
            let id = f.next().filter(|id| !id.is_empty())?.to_owned();
            let parents = f.next()?.to_owned();
            let (short, author, time) = (f.next()?, f.next()?, f.next()?);
            let refs = f.next()?;
            let time: u64 = time.trim().parse().unwrap_or(now);
            let age = now.saturating_sub(time);
            let (day, clock) = day_of(f.next()?, time, now, l);
            let row = GraphRow {
                id,
                badges: badges(refs),
                text: f.next()?.to_owned(),
                columns: vec![short.into(), author.into(), ago(age, l)],
                group: day,
                time: clock,
                ..Default::default()
            };
            Some((parents, row))
        })
        .collect()
}

/// The heading of the day and the time of a commit, from its local date
/// (`2026-12-31 14:05 -0300`) and its seconds.
fn day_of(local: &str, time: u64, now: u64, l: Lang) -> (String, String) {
    let mut parts = local.split(' ');
    let (date, clock, zone) = (parts.next(), parts.next(), parts.next());
    let (Some(date), Some(clock), Some(zone)) = (date, clock, zone) else {
        return Default::default();
    };
    let number: i64 = zone.parse().unwrap_or(0);
    let offset = (number / 100) * 3600 + (number % 100) * 60;
    let days = |seconds: u64| (i64::try_from(seconds).unwrap_or(0) + offset).div_euclid(86_400);
    let (day, today) = (days(time), days(now));
    let mut ymd = date.split('-').filter_map(|n| n.parse::<usize>().ok());
    let (Some(year), Some(month), Some(of_month)) = (ymd.next(), ymd.next(), ymd.next()) else {
        return Default::default();
    };
    const WEEK: [(&str, &str); 7] = [
        ("Sunday", "Domingo"),
        ("Monday", "Lunes"),
        ("Tuesday", "Martes"),
        ("Wednesday", "Miércoles"),
        ("Thursday", "Jueves"),
        ("Friday", "Viernes"),
        ("Saturday", "Sábado"),
    ];
    const MONTHS: [(&str, &str); 12] = [
        ("January", "enero"),
        ("February", "febrero"),
        ("March", "marzo"),
        ("April", "abril"),
        ("May", "mayo"),
        ("June", "junio"),
        ("July", "julio"),
        ("August", "agosto"),
        ("September", "septiembre"),
        ("October", "octubre"),
        ("November", "noviembre"),
        ("December", "diciembre"),
    ];
    let heading = match today - day {
        0 => l.t("Today", "Hoy").to_owned(),
        1 => l.t("Yesterday", "Ayer").to_owned(),
        _ => {
            // The first day of 1970 was a Thursday.
            let week = usize::try_from((day + 4).rem_euclid(7)).unwrap_or(0);
            let week = WEEK.get(week).map_or("", |w| l.t(w.0, w.1));
            let month = MONTHS
                .get(month.wrapping_sub(1))
                .map_or("", |m| l.t(m.0, m.1));
            let this_year = date.len() >= 4 && now.abs_diff(time) < 300 * 86_400;
            let year = if this_year {
                String::new()
            } else {
                format!(" {year}")
            };
            if l.0 {
                let year = year.replace(' ', " de ");
                format!("{week} {of_month} de {month}{year}")
            } else {
                format!("{week}, {of_month} {month}{year}")
            }
        }
    };
    (heading, clock.to_owned())
}

/// `HEAD -> refs/heads/main, tag: refs/tags/v1, refs/remotes/origin/main`, the branch in
/// use first, then the others, the remote ones and the tags.
fn badges(refs: &str) -> Vec<GraphBadge> {
    let mut out: Vec<(u8, GraphBadge)> = refs
        .split(", ")
        .filter(|r| !r.is_empty())
        .filter_map(|r| {
            let (order, kind, id) = if let Some(id) = r.strip_prefix("HEAD -> ") {
                (0, "current", id)
            } else if r == "HEAD" {
                (0, "other", "")
            } else if let Some(id) = r.strip_prefix("tag: ") {
                (3, "tag", id)
            } else if r.starts_with("refs/heads/") {
                (1, "branch", r)
            } else if r.starts_with("refs/remotes/") && !r.ends_with("/HEAD") {
                (2, "remote", r)
            } else {
                return None;
            };
            let text = if id.is_empty() { r } else { short_ref(id) };
            Some((
                order,
                GraphBadge {
                    id: id.to_owned(),
                    text: text.to_owned(),
                    kind: kind.to_owned(),
                },
            ))
        })
        .collect();
    out.sort_by_key(|(order, _)| *order);
    out.into_iter().map(|(_, b)| b).collect()
}

pub fn short_ref(full: &str) -> &str {
    ["refs/heads/", "refs/remotes/", "refs/tags/"]
        .iter()
        .find_map(|p| full.strip_prefix(p))
        .unwrap_or(full)
}

pub fn ago(seconds: u64, l: Lang) -> String {
    let (n, en, es) = match seconds {
        0..60 => return l.t("now", "ahora").to_owned(),
        60..3600 => (seconds / 60, "min", "min"),
        3600..86_400 => (seconds / 3600, "h", "h"),
        86_400..2_592_000 => (seconds / 86_400, "d", "d"),
        2_592_000..31_536_000 => (seconds / 2_592_000, "mo", "mes."),
        _ => (seconds / 31_536_000, "y", "a."),
    };
    if l.0 {
        format!("hace {n} {es}")
    } else {
        format!("{n} {en} ago")
    }
}

/// Local branches with how far they are from the ones they follow.
fn branches(repo: &Repo, l: Lang) -> Option<PreviewBlock> {
    let out = repo
        .git(&[
            "for-each-ref",
            "--sort=-committerdate",
            "--count=30",
            "--format=%(HEAD)%1f%(refname:short)%1f%(upstream:short)%1f%(upstream:track,nobracket)%1f%(contents:subject)",
            "refs/heads",
        ])
        .ok()?;
    let rows: Vec<Vec<String>> = out
        .lines()
        .map(|line| {
            let f: Vec<&str> = line.splitn(5, '\u{1f}').collect();
            let get = |i: usize| f.get(i).copied().unwrap_or("");
            let mark = if get(0) == "*" { "● " } else { "" };
            let track = get(3)
                .replace("ahead ", "↑")
                .replace("behind ", "↓")
                .replace("gone", l.t("gone", "ya no existe"));
            let subject: String = get(4).chars().take(70).collect();
            vec![
                format!("{mark}{}", get(1)),
                get(2).to_owned(),
                track,
                subject,
            ]
        })
        .collect();
    (!rows.is_empty()).then(|| PreviewBlock::Table {
        title: Some(l.t("Branches", "Ramas").into()),
        headers: vec![
            l.t("Name", "Nombre").into(),
            l.t("Follows", "Sigue a").into(),
            "↑↓".into(),
            l.t("Last commit", "Último commit").into(),
        ],
        rows,
    })
}

fn stashes(repo: &Repo) -> Vec<Vec<String>> {
    let out = repo.git(&["stash", "list", "--format=%gd%x1f%gs"]);
    lines_of(&out.unwrap_or_default())
}

/// All that was put aside, to bring back any of it. Each one goes by the id of its commit:
/// its number changes as others come and go.
pub fn pick_stash(repo: &Repo, l: Lang) -> Result<Response, String> {
    let out = repo.git(&["stash", "list", "--format=%H%x1f%gs%x1f%ct"])?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| t.as_secs());
    let mut items = Vec::new();
    for line in lines_of(&out) {
        let [id, title, at] = line.as_slice() else {
            continue;
        };
        let files = repo.git(&["stash", "show", "--include-untracked", "--name-only", id]);
        let files = files.unwrap_or_default();
        let names: Vec<&str> = files.lines().collect();
        let mut detail = names.iter().take(4).copied().collect::<Vec<_>>().join(", ");
        if names.len() > 4 {
            detail += &format!("… ({})", names.len());
        }
        let when = ago(now.saturating_sub(at.parse().unwrap_or(now)), l);
        items.push(Choice {
            id: id.clone(),
            title: title.clone(),
            detail: format!("{when} · {detail}"),
            action: "stash-take".into(),
        });
    }
    if items.is_empty() {
        return Err(l
            .t("Nothing is put aside", "No hay nada guardado aparte")
            .into());
    }
    Ok(Response {
        blocks: vec![PreviewBlock::Choices { items }],
        ..Default::default()
    })
}

fn lines_of(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .take(30)
        .map(|l| l.split('\u{1f}').map(str::to_owned).collect())
        .collect()
}

fn remotes(repo: &Repo) -> Vec<Vec<String>> {
    let out = repo.git(&["remote", "-v"]).unwrap_or_default();
    out.lines()
        .filter_map(|l| l.strip_suffix(" (fetch)")?.split_once('\t'))
        .map(|(name, url)| vec![name.to_owned(), without_password(url)])
        .collect()
}

/// `https://ana:secret@host/x` → `https://host/x`: it may be on a shared screen.
pub fn without_password(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let host_end = rest.find('/').unwrap_or(rest.len());
    match rest[..host_end].rfind('@') {
        Some(at) if scheme.starts_with("http") || rest[..at].contains(':') => {
            format!("{scheme}://{}", &rest[at + 1..])
        }
        _ => url.to_owned(),
    }
}

fn worktrees(repo: &Repo) -> Vec<Vec<String>> {
    let out = repo
        .git(&["worktree", "list", "--porcelain"])
        .unwrap_or_default();
    out.split("\n\n")
        .filter_map(|entry| {
            let get = |key: &str| entry.lines().find_map(|l| l.strip_prefix(key));
            let path = get("worktree ")?.to_owned();
            let branch = get("branch ").map_or("—", short_ref).to_owned();
            Some(vec![branch, path])
        })
        .collect()
}

/// What unfolds under a row of the graph.
pub fn detail(repo: &Repo, id: &str, l: Lang) -> Result<Vec<PreviewBlock>, String> {
    if id == PENDING {
        return Ok(vec![Status::read(repo)?.table(l)]);
    }
    commit_id(id)?;
    let head = repo.git(&[
        "show",
        "-s",
        "--no-show-signature",
        "--no-color",
        "--format=%H%x1f%P%x1f%an <%ae>%x1f%ad%x1f%cn%x1f%B",
        "--date=iso",
        id,
    ])?;
    let f: Vec<&str> = head.splitn(6, '\u{1f}').collect();
    let get = |i: usize| f.get(i).copied().unwrap_or("").trim();
    let mut blocks = vec![PreviewBlock::text(get(5))];
    blocks.push(PreviewBlock::field("Commit", get(0)));
    if !get(1).is_empty() {
        let short: Vec<&str> = get(1).split(' ').map(|p| p.get(..8).unwrap_or(p)).collect();
        blocks.push(PreviewBlock::field(
            l.t("Parents", "Padres"),
            short.join(" "),
        ));
    }
    let author = format!("{} · {}", get(2), get(3));
    blocks.push(PreviewBlock::field(l.t("Author", "Autor"), author));
    let files = repo.git(&[
        "show",
        "--format=",
        "--numstat",
        "-M",
        "-m",
        "--first-parent",
        "--no-ext-diff",
        "--no-textconv",
        id,
    ])?;
    let rows: Vec<Vec<String>> = files
        .lines()
        .filter(|l| !l.is_empty())
        .map(|line| {
            let mut f = line.splitn(3, '\t');
            let (added, removed) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
            let sign = |s: &str, n: &str| match n {
                "-" => "bin".to_owned(),
                n => format!("{s}{n}"),
            };
            let path = f.next().unwrap_or("").to_owned();
            vec![sign("+", added), sign("−", removed), path]
        })
        .collect();
    let count = rows.len();
    let title = match (count, l.0) {
        (1, false) => "file",
        (_, false) => "files",
        (1, true) => "archivo",
        (_, true) => "archivos",
    };
    table(
        &mut blocks,
        &format!("{count} {title}"),
        rows.into_iter().take(MAX_STATUS).collect(),
    );
    Ok(blocks)
}

/// A row sends back the id of its commit; anything else could be read as an option.
pub fn commit_id(id: &str) -> Result<&str, String> {
    let hex = matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit());
    if hex {
        Ok(id)
    } else {
        Err("Not a commit".into())
    }
}

/// Everything a commit changed.
pub fn show(repo: &Repo, id: &str, l: Lang) -> Result<Vec<PreviewBlock>, String> {
    let mut blocks = detail(repo, commit_id(id)?, l)?;
    let diff = repo.git(&[
        "show",
        "--format=",
        "-p",
        "-M",
        "-m",
        "--first-parent",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        id,
    ])?;
    blocks.extend(diff_blocks(&diff, l));
    Ok(blocks)
}

/// The changes of these paths that are not in a commit yet.
/// What a branch or a tag has and the current one does not: the other way round is counted.
pub fn compare(repo: &Repo, name: &str, l: Lang) -> Result<Vec<PreviewBlock>, String> {
    // The whole name of a branch, a remote one or a tag, and never an option.
    if short_ref(name) == name {
        return Err("Not a branch".into());
    }
    let tip = repo.git(&["rev-parse", "--verify", "-q", &format!("{name}^{{commit}}")])?;
    let tip = commit_id(tip.trim())?;
    let count = repo.git(&[
        "rev-list",
        "--left-right",
        "--count",
        &format!("HEAD...{tip}"),
    ])?;
    let mut count = count.split_whitespace().map(str::to_owned);
    let (here, there) = (
        count.next().unwrap_or_default(),
        count.next().unwrap_or_default(),
    );
    let short = short_ref(name);
    let mut blocks = vec![
        PreviewBlock::heading(2, short),
        PreviewBlock::field(
            l.t("Commits only there", "Commits solo allí"),
            there.as_str(),
        ),
        PreviewBlock::field(l.t("Commits only here", "Commits solo aquí"), here.as_str()),
    ];
    let mut args = vec!["log", "-200", "--decorate=full", "--no-color"];
    args.extend(["--no-show-signature", FORMAT]);
    let only = format!("HEAD..{tip}");
    args.push(&only);
    let rows: Vec<GraphRow> = commits_of(&repo.git(&args)?, l)
        .into_iter()
        .map(|(_, row)| row)
        .collect();
    if !rows.is_empty() {
        blocks.push(graph_block(rows, l));
    }
    // From where they parted: what is new here is not shown as taken away there.
    let base = repo.git(&["merge-base", "HEAD", tip]).ok();
    let from = base.as_deref().map_or("HEAD", str::trim);
    let diff = repo.git(&[
        "diff",
        "-M",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        from,
        tip,
    ])?;
    if diff.is_empty() {
        blocks.push(PreviewBlock::text(l.t(
            "Its files have nothing that is not here",
            "Sus archivos no tienen nada que no esté aquí",
        )));
    } else {
        blocks.extend(diff_blocks(&diff, l));
    }
    Ok(blocks)
}

pub fn changes(repo: &Repo, paths: &[&str], l: Lang) -> Result<Vec<PreviewBlock>, String> {
    let has_commits = repo.git(&["rev-parse", "--verify", "-q", "HEAD"]).is_ok();
    let mut args = vec!["diff", "-M", "--no-color", "--no-ext-diff", "--no-textconv"];
    args.push(if has_commits { "HEAD" } else { "--cached" });
    args.push("--");
    args.extend(paths);
    let mut blocks = diff_blocks(&repo.git(&args)?, l);
    let mut args = vec!["ls-files", "-z", "--others", "--exclude-standard", "--"];
    args.extend(paths);
    let new = repo.git(&args)?;
    let rows: Vec<Vec<String>> = new
        .split('\0')
        .filter(|p| !p.is_empty())
        .take(MAX_STATUS)
        .map(|p| vec![p.to_owned()])
        .collect();
    table(
        &mut blocks,
        l.t("Untracked files", "Archivos sin seguimiento"),
        rows,
    );
    if blocks.is_empty() {
        blocks.push(PreviewBlock::text(l.t(
            "No changes since the last commit",
            "Sin cambios desde el último commit",
        )));
    }
    Ok(blocks)
}

pub fn diff_blocks(diff: &str, l: Lang) -> Vec<PreviewBlock> {
    // Readable on a light and on a dark background.
    let color = |line: &str| match line.as_bytes().first() {
        Some(b'+') => Some("#2ea043"),
        Some(b'-') => Some("#e5534b"),
        Some(b'@') => Some("#8a8fd8"),
        _ => None,
    };
    let mut blocks = Vec::new();
    let mut left = MAX_DIFF_LINES;
    let text = format!("\n{diff}");
    for file in text.split("\ndiff --git ").skip(1) {
        if left == 0 {
            blocks.push(PreviewBlock::note(l.t(
                "Too long: the rest is not shown.",
                "Demasiado largo: el resto no se muestra.",
            )));
            break;
        }
        let mut lines = file.lines();
        let names = lines.next().unwrap_or("");
        let body: Vec<&str> = lines.collect();
        let named = |prefix: &str| {
            body.iter()
                .take_while(|l| !l.starts_with("@@"))
                .find_map(|l| l.strip_prefix(prefix))
                .filter(|n| *n != "/dev/null")
        };
        let name = named("+++ b/")
            .or_else(|| named("--- a/"))
            .or_else(|| named("rename to "))
            .or_else(|| Some(names.rsplit_once(" b/")?.1))
            .unwrap_or(names);
        blocks.push(PreviewBlock::heading(3, name.trim_end()));
        let start = body.iter().position(|l| l.starts_with("@@"));
        let shown = match start {
            Some(start) => &body[start..],
            None => &body[..],
        };
        let lines: Vec<Vec<StyledSpan>> = shown
            .iter()
            .take(left)
            .map(|line| {
                let mut span = StyledSpan::plain(line.chars().take(2000).collect::<String>());
                span.color = color(line).map(str::to_owned);
                vec![span]
            })
            .collect();
        left -= lines.len();
        blocks.push(PreviewBlock::Code {
            language: None,
            lines,
        });
    }
    blocks
}

/// The commits that changed one file or folder.
pub fn file_history(repo: &Repo, path: &str, l: Lang) -> Result<Vec<PreviewBlock>, String> {
    let is_file = repo.root.join(path).is_file();
    let mut args = vec!["log", "-500", "--decorate=full", "--no-color"];
    args.extend(["--no-show-signature", FORMAT]);
    args.extend(is_file.then_some("--follow"));
    args.extend(["--", path]);
    let commits = commits_of(&repo.git(&args).unwrap_or_default(), l);
    if commits.is_empty() {
        return Ok(vec![PreviewBlock::text(l.t(
            "It is not in any commit yet",
            "Aún no está en ningún commit",
        ))]);
    }
    let last = commits.len() - 1;
    let rows = commits.into_iter().enumerate().map(|(i, (_, row))| {
        let line = |draw: bool| if draw { vec![[0, 0, 0]] } else { Vec::new() };
        GraphRow {
            top: line(i > 0),
            bottom: line(i < last),
            ..row
        }
    });
    Ok(vec![
        PreviewBlock::heading(2, path),
        graph_block(rows.collect(), l),
    ])
}

/// Who wrote each line of a file, and when.
pub fn blame(repo: &Repo, path: &str) -> Result<Vec<PreviewBlock>, String> {
    let out = repo.git(&["blame", "--date=short", "-w", "--no-textconv", "--", path]);
    // An older git has no such option there.
    let out = out.or_else(|_| repo.git(&["blame", "--date=short", "-w", "--", path]))?;
    let lines: Vec<&str> = out.lines().take(MAX_DIFF_LINES).collect();
    Ok(vec![
        PreviewBlock::heading(2, path),
        PreviewBlock::code(None, lines),
    ])
}

/// The state of the files of `folder`; a folder has the one that matters most inside.
pub fn marks(folder: &Path, l: Lang) -> Result<BTreeMap<String, Mark>, String> {
    let root = root_above(folder).ok_or("Not a Git repository")?;
    let inside = folder.strip_prefix(&root).map_err(|e| e.to_string())?;
    let prefix = inside
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/");
    let repo = Repo::open(root)?;
    let out = repo.git_in(
        folder,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--ignore-submodules=all",
            "--untracked-files=normal",
            "--",
            ".",
        ],
    )?;
    let mut found: BTreeMap<String, (u8, Mark)> = BTreeMap::new();
    for (code, path, _) in Status::parse(&out).files {
        let (weight, letter, kind) = match code.as_str() {
            "??" => (1, "U", "success"),
            "DD" | "AA" => (5, "!", "danger"),
            c if c.contains('U') => (5, "!", "danger"),
            c if c.contains('M') || c.contains('T') => (4, "M", "warning"),
            c if c.contains('R') => (3, "R", "warning"),
            c if c.contains('D') => (3, "D", "danger"),
            _ => (2, "A", "success"),
        };
        let mark = |text: &str| Mark {
            text: text.to_owned(),
            kind: kind.to_owned(),
            tip: Some(state(&code, l).to_owned()),
        };
        let rest = if prefix.is_empty() {
            Some(path.as_str())
        } else {
            path.strip_prefix(&prefix).and_then(|r| r.strip_prefix('/'))
        };
        let Some(rest) = rest.filter(|r| !r.is_empty()) else {
            // This folder is inside one without a single file in git.
            if format!("{prefix}/").starts_with(&path) {
                for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    found.insert(name, (weight, mark(letter)));
                }
            }
            continue;
        };
        let (name, text) = match rest.split_once('/') {
            Some((name, "")) => (name, letter),
            Some((name, _)) => (name, "●"),
            None => (rest, letter),
        };
        if found.get(name).is_none_or(|(w, _)| *w < weight) {
            found.insert(name.to_owned(), (weight, mark(text)));
        }
    }
    Ok(found.into_iter().map(|(n, (_, m))| (n, m)).collect())
}

#[cfg(test)]
mod day_tests {
    use super::*;

    #[test]
    fn commits_go_under_their_day() {
        // 2026-12-31 15:00 UTC.
        let now = 1_798_729_200;
        let of = |date: &str, back: u64, es| day_of(date, now - back, now, Lang(es));
        assert_eq!(
            of("2026-12-31 12:00 -0300", 0, false),
            ("Today".into(), "12:00".into())
        );
        assert_eq!(of("2026-12-30 09:05 +0000", 86_400, true).0, "Ayer");
        assert_eq!(
            of("2026-12-24 15:00 +0000", 7 * 86_400, false).0,
            "Thursday, 24 December"
        );
        assert_eq!(
            of("2025-12-31 15:00 +0000", 365 * 86_400, true).0,
            "Miércoles 31 de diciembre de 2025"
        );
        // A log of another kind has no heading.
        assert_eq!(of("3 days ago", 0, false), Default::default());
    }
}
