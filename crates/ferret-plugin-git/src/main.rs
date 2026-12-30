#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod actions;
mod conflict;
mod fresh;
mod lanes;
mod repo;
mod view;

use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{Params, Response, run_plugin};

use repo::Repo;
use view::Lang;

/// Commits in the previewer, next to the list of files.
const COMMITS: usize = 200;

fn main() {
    let methods = [
        "preview/render",
        "graph/detail",
        "folder/marks",
        "action/run",
    ];
    let mut marks = fresh::Marks::default();
    run_plugin(&methods, |method, params| {
        if let ("folder/marks", Some(folder)) = (method, &params.path) {
            return Ok(Response {
                marks: marks.of(folder, Lang(params.ferret.language == "es"))?,
                ..Default::default()
            });
        }
        // The working folder of a plugin is its own.
        answer(method, params, Path::new("trusted.txt"))
    });
}

fn answer(method: &str, p: &Params, trusted: &Path) -> Result<Response, String> {
    let l = Lang(p.ferret.language == "es");
    if method == "action/run" {
        return actions::act(p, l, trusted).map_err(|e| actions::explained(e, l));
    }
    let path = p.path.as_deref().ok_or("Missing params.path")?;
    match method {
        "folder/marks" => Ok(Response {
            marks: view::marks(path, l)?,
            ..Default::default()
        }),
        "graph/detail" => {
            let root = repo::root_above(path).ok_or("Not a Git repository")?;
            let target = p.target.as_deref().ok_or("Missing params.target")?;
            Ok(Response {
                blocks: view::detail(&Repo::open(root)?, target, l)?,
                ..Default::default()
            })
        }
        _ => {
            let root = repo_root(path).ok_or("Not a Git repository")?;
            let graph = p.ferret.capabilities.iter().any(|c| c == "graph");
            view::page(
                &Repo::open(root)?,
                COMMITS,
                graph,
                p.ferret.can("choices"),
                l,
            )
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    use ferret_plugin_sdk::{GraphRow, PreviewBlock};

    pub(crate) fn run(dir: &Path, args: &[&str]) {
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

    pub(crate) fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        run(dir.path(), &["init", "-q", "-b", "main"]);
        for (key, value) in [("name", "T"), ("email", "t@example.com")] {
            run(dir.path(), &["config", &format!("user.{key}"), value]);
        }
        run(dir.path(), &["config", "commit.gpgsign", "false"]);
        dir
    }

    pub(crate) fn commit(dir: &Path, file: &str, text: &str, message: &str) {
        fs::write(dir.join(file), text).unwrap();
        run(dir, &["add", "."]);
        run(dir, &["commit", "-q", "-m", message]);
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git").args(args).current_dir(dir).output();
        String::from_utf8(out.unwrap().stdout)
            .unwrap()
            .trim()
            .to_owned()
    }

    fn page(path: &Path, capabilities: &[&str], language: &str) -> Result<Response, String> {
        let mut p = Params {
            path: Some(path.to_path_buf()),
            ..Default::default()
        };
        p.ferret.capabilities = capabilities.iter().map(|c| (*c).to_owned()).collect();
        p.ferret.language = language.to_owned();
        answer("preview/render", &p, Path::new("none"))
    }

    fn shown(path: &Path) -> String {
        format!("{:?}", page(path, &[], "en").unwrap().blocks)
    }

    fn graph(blocks: &[PreviewBlock]) -> Vec<GraphRow> {
        let found = blocks.iter().find_map(|b| match b {
            PreviewBlock::Graph { rows, .. } => Some(rows.clone()),
            _ => None,
        });
        found.unwrap()
    }

    fn rows(path: &Path) -> Vec<GraphRow> {
        graph(&page(path, &["graph"], "en").unwrap().blocks)
    }

    /// Runs an action as Ferret would. The trusted list is next to the repository.
    fn act(paths: &[&Path], action: &str, target: &str, input: &str) -> Result<Response, String> {
        let mut p = Params {
            action: action.into(),
            paths: paths.iter().map(|p| p.to_path_buf()).collect(),
            target: (!target.is_empty()).then(|| target.into()),
            input: (!input.is_empty()).then(|| input.into()),
            ..Default::default()
        };
        p.ferret.capabilities = vec!["choices".into()];
        let trusted = repo::root_above(paths[0]).map(|r| r.with_extension("trusted"));
        let trusted = trusted.unwrap_or_else(|| "none".into());
        let answer = answer("action/run", &p, &trusted);
        println!("{action} {target} {input}: {answer:?}");
        answer
    }

    #[test]
    fn plain_folders_and_subfolders_keep_the_listing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(page(dir.path(), &["graph"], "en").is_err());
        let repo = repo();
        let sub = repo.path().join("src");
        fs::create_dir(&sub).unwrap();
        assert!(page(&sub, &["graph"], "en").is_err());
        assert!(page(&repo.path().join(".git"), &["graph"], "en").is_ok());
    }

    /// What a Ferret without graphs gets.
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
        assert!(!out.contains("Graph"));
        let spanish = page(root, &[], "es").unwrap();
        assert!(format!("{spanish:?}").contains("2 rutas cambiadas"));
    }

    #[test]
    fn the_graph_has_branches_tags_and_pending_changes() {
        let dir = repo();
        let root = dir.path();
        commit(root, "a", "1", "one");
        run(root, &["tag", "v1"]);
        run(root, &["switch", "-q", "-c", "feature/ui"]);
        commit(root, "b", "1", "on the branch");
        run(root, &["switch", "-q", "main"]);
        commit(root, "c", "1", "two");
        run(root, &["merge", "-q", "--no-edit", "feature/ui"]);
        fs::write(root.join("a"), "2").unwrap();
        let found = rows(root);
        assert_eq!(found.len(), 5);
        assert!(found[0].pending && found[0].text.contains("(1)"));
        assert!(found[1].hollow && found[1].badges[0].kind == "current");
        assert_eq!(found[1].badges[0].id, "refs/heads/main");
        let branch = found.iter().find(|r| r.text == "on the branch").unwrap();
        assert_eq!((branch.lane, &*branch.badges[0].text), (1, "feature/ui"));
        assert_eq!(branch.columns.len(), 3);
        let first = found.last().unwrap();
        assert_eq!((first.lane, &*first.badges[0].kind), (0, "tag"));
        assert_eq!(first.top.len(), 2);

        // What unfolds: files of a merge, of a commit and of the pending changes.
        let detail = |id: &str| {
            let p = Params {
                path: Some(root.into()),
                target: Some(id.into()),
                ..Default::default()
            };
            answer("graph/detail", &p, Path::new("none")).map(|r| format!("{:?}", r.blocks))
        };
        assert!(
            detail(&found[1].id)
                .unwrap()
                .contains("\"+1\", \"−0\", \"b\"")
        );
        assert!(detail(&branch.id).unwrap().contains("t@example.com"));
        assert!(detail(&found[0].id).unwrap().contains("Modified"));
        assert!(detail("--output=x").is_err());
    }

    #[test]
    fn marks_of_files_and_folders() {
        let dir = repo();
        let root = dir.path();
        fs::create_dir_all(root.join("src/deep")).unwrap();
        for f in ["same", "edited", "src/x", "src/deep/y"] {
            fs::write(root.join(f), "1\n").unwrap();
        }
        run(root, &["add", "."]);
        run(root, &["commit", "-q", "-m", "one"]);
        fs::write(root.join("edited"), "22\n").unwrap();
        fs::write(root.join("src/deep/y"), "22\n").unwrap();
        fs::write(root.join("src/new"), "1").unwrap();
        fs::create_dir(root.join("fresh")).unwrap();
        fs::write(root.join("fresh/z"), "1").unwrap();
        let marks = |folder: &str| -> Vec<String> {
            let p = Params {
                path: Some(root.join(folder)),
                ..Default::default()
            };
            let found = answer("folder/marks", &p, Path::new("none")).unwrap().marks;
            let one = |(name, m): (String, ferret_plugin_sdk::Mark)| format!("{name} {}", m.text);
            found.into_iter().map(one).collect()
        };
        assert_eq!(marks(""), ["edited M", "fresh U", "src ●"]);
        assert_eq!(marks("src"), ["deep ●", "new U"]);
        assert_eq!(marks("src/deep"), ["y M"]);
        assert_eq!(marks("fresh"), ["z U"]);
    }

    #[test]
    fn stage_commit_history_and_changes() {
        let dir = repo();
        let root = dir.path();
        // Names git could read as options or patterns.
        for f in ["-n", "[b].txt", "b.txt", "with space"] {
            fs::write(root.join(f), format!("one\nin {f}\n")).unwrap();
        }
        act(&[&root.join("[b].txt"), &root.join("-n")], "stage", "", "").unwrap();
        assert_eq!(
            git(root, &["diff", "--cached", "--name-only"]),
            "-n\n[b].txt"
        );
        act(&[&root.join("-n")], "unstage", "", "").unwrap();
        // Only what is staged.
        act(&[root], "commit", "", "first \"quoted\"").unwrap();
        assert_eq!(
            git(root, &["show", "--format=%s", "--name-only"]),
            "first \"quoted\"\n\n[b].txt"
        );
        // Nothing staged: everything.
        act(&[root], "commit", "", "-m").unwrap();
        assert_eq!(git(root, &["status", "--porcelain"]), "");
        assert!(act(&[root], "commit", "", "again").is_err());

        fs::write(root.join("b.txt"), "two\nin b.txt\n").unwrap();
        fs::write(root.join("new"), "x").unwrap();
        let seen = format!("{:?}", act(&[root], "changes", "", "").unwrap().blocks);
        for part in ["-one", "+two", "b.txt", "\"new\"", "#2ea043"] {
            assert!(seen.contains(part), "{part}: {seen}");
        }
        let file = root.join("b.txt");
        act(&[&file], "stage", "", "").unwrap();
        act(&[&file], "unstage", "", "").unwrap();
        assert_eq!(git(root, &["diff", "--name-only"]), "b.txt");
        let history = graph(&act(&[&file], "history", "", "").unwrap().blocks);
        assert_eq!((history.len(), &*history[0].text), (1, "-m"));
        let shown = act(&[root], "show", &history[0].id, "").unwrap();
        assert!(format!("{shown:?}").contains("+one"));
        assert!(format!("{:?}", act(&[&file], "blame", "", "").unwrap()).contains("one"));
    }

    #[test]
    fn branches_from_the_graph() {
        let dir = repo();
        let root = dir.path();
        commit(root, "a", "1\n", "one");
        let first = git(root, &["rev-parse", "HEAD"]);
        let on = || git(root, &["rev-parse", "--abbrev-ref", "HEAD"]);
        act(&[root], "new-branch", "", "feature/ui").unwrap();
        assert_eq!(on(), "feature/ui");
        commit(root, "a", "branch\n", "in the branch");
        for bad in ["a b", "-d", "x..y", "feature/ui"] {
            assert!(act(&[root], "new-branch", "", bad).is_err(), "{bad}");
        }
        act(&[root], "switch", "refs/heads/main", "").unwrap();
        assert_eq!(on(), "main");
        // Its commits are nowhere else.
        assert!(act(&[root], "delete-branch", "refs/heads/feature/ui", "").is_err());
        act(&[root], "merge", "refs/heads/feature/ui", "").unwrap();
        act(&[root], "delete-branch", "refs/heads/feature/ui", "").unwrap();
        act(&[root], "tag-here", &first, "v1").unwrap();
        assert_eq!(git(root, &["rev-parse", "v1"]), first);
        act(&[root], "revert", "HEAD", "").unwrap_err();
        let last = git(root, &["rev-parse", "HEAD"]);
        act(&[root], "revert", &last, "").unwrap();
        assert_eq!(fs::read_to_string(root.join("a")).unwrap().trim(), "1");
        act(&[root], "branch-here", &first, "old").unwrap();
        act(&[root], "cherry-pick", &last, "").unwrap();
        act(&[root], "checkout-here", &first, "").unwrap();
        assert_eq!(on(), "HEAD");
        assert!(
            rows(root)
                .iter()
                .any(|r| r.badges.iter().any(|b| b.kind == "other"))
        );
        for bad in ["--orphan", "main"] {
            assert!(act(&[root], "switch", bad, "").is_err(), "{bad}");
        }
    }

    #[test]
    fn a_branch_is_compared_and_a_folder_has_its_history() {
        let dir = repo();
        let root = dir.path();
        commit(root, "a", "1\n", "one");
        run(root, &["switch", "-q", "-c", "feature/ui"]);
        fs::create_dir(root.join("src")).unwrap();
        commit(root, "src/new", "there\n", "in the branch");
        run(root, &["switch", "-q", "main"]);
        commit(root, "b", "here\n", "here");
        let seen = act(&[root], "compare", "refs/heads/feature/ui", "").unwrap();
        let rows = graph(&seen.blocks);
        assert_eq!((rows.len(), &*rows[0].text), (1, "in the branch"));
        let text = format!("{:?}", seen.blocks);
        assert!(text.contains("+there") && !text.contains("-here"), "{text}");
        let same = act(&[root], "compare", "refs/heads/main", "").unwrap();
        assert!(format!("{same:?}").contains("nothing that is not here"));
        for bad in ["--output=x", "main", "refs/heads/none", "refs/heads/--x"] {
            assert!(act(&[root], "compare", bad, "").is_err(), "{bad}");
        }
        run(root, &["merge", "-q", "--no-edit", "feature/ui"]);
        let history = act(&[&root.join("src")], "history", "", "").unwrap();
        assert_eq!(graph(&history.blocks)[0].text, "in the branch");
    }

    #[test]
    fn conflicts_are_told_and_can_be_aborted() {
        let dir = repo();
        let root = dir.path();
        commit(root, "a", "1\n", "one");
        run(root, &["switch", "-q", "-c", "other"]);
        commit(root, "a", "2\n", "two");
        run(root, &["switch", "-q", "main"]);
        commit(root, "a", "3\n", "three");
        let e = act(&[root], "merge", "refs/heads/other", "").unwrap_err();
        assert!(e.contains("CONFLICT"), "{e}");
        let seen = page(root, &["graph"], "en").unwrap();
        assert!(seen.actions.iter().any(|a| a == "abort"));
        assert!(!seen.actions.iter().any(|a| a == "pull"));
        act(&[root], "abort", "", "").unwrap();
        assert_eq!(fs::read_to_string(root.join("a")).unwrap().trim(), "3");
        assert!(act(&[root], "abort", "", "").is_err());
        // The same one, fixed and committed.
        act(&[root], "merge", "refs/heads/other", "").unwrap_err();
        fs::write(root.join("a"), "4\n").unwrap();
        // Conflicts nobody said are fixed do not get into a commit.
        assert!(act(&[root], "commit", "", "joined").is_err());
        act(&[&root.join("a")], "stage", "", "").unwrap();
        act(&[root], "commit", "", "joined").unwrap();
        assert!(rows(root)[0].hollow);
    }

    #[test]
    fn conflicts_are_solved_one_by_one() {
        let dir = repo();
        let root = dir.path();
        for name in ["año.txt", "b.txt", "c.txt", "gone.txt"] {
            commit(root, name, "one\n", name);
        }
        run(root, &["switch", "-q", "-c", "other"]);
        for name in ["año.txt", "b.txt", "c.txt", "gone.txt"] {
            fs::write(root.join(name), "theirs\n").unwrap();
        }
        commit(root, "both", "theirs\n", "theirs");
        run(root, &["switch", "-q", "main"]);
        for name in ["año.txt", "b.txt", "c.txt"] {
            fs::write(root.join(name), "mine\n").unwrap();
        }
        fs::remove_file(root.join("gone.txt")).unwrap();
        commit(root, "both", "mine\n", "mine");
        act(&[root], "merge", "refs/heads/other", "").unwrap_err();

        let seen = page(root, &["graph", "choices"], "en").unwrap();
        assert!(
            seen.actions.contains(&"conflicts".into())
                && !seen.actions.contains(&"continue".into())
        );
        // One that cannot show them is not told.
        let old = page(root, &["graph"], "en").unwrap();
        assert!(!old.actions.contains(&"conflicts".into()));

        let choices = |r: &Response| -> Vec<(String, String)> {
            let of = |b: &PreviewBlock| match b {
                PreviewBlock::Choices { items } => Some(
                    items
                        .iter()
                        .map(|i| (i.id.clone(), i.detail.clone()))
                        .collect(),
                ),
                _ => None,
            };
            r.blocks.iter().find_map(of).unwrap_or_default()
        };
        let all = act(&[root], "conflicts", "", "").unwrap();
        assert!(format!("{all:?}").contains("main · "), "{all:?}");
        let all = choices(&all);
        assert_eq!(all.len(), 5, "{all:?}");
        assert!(all.contains(&("gone.txt".into(), "Deleted on this side".into())));

        let both = format!("{:?}", act(&[root], "conflict", "año.txt", "").unwrap());
        for part in ["-one", "+mine", "+theirs"] {
            assert!(both.contains(part), "{part}: {both}");
        }
        // The menu of the file goes there too.
        assert!(
            format!(
                "{:?}",
                act(&[&root.join("año.txt")], "changes", "", "").unwrap()
            )
            .contains("+theirs")
        );
        assert!(format!("{:?}", act(&[root], "conflict", "both", "").unwrap()).contains("mine"));
        assert!(act(&[root], "conflict", "../x", "").is_err());

        let read = |name: &str| fs::read_to_string(root.join(name)).unwrap();
        act(&[root], "keep-mine", "año.txt", "").unwrap();
        act(&[root], "keep-theirs", "b.txt", "").unwrap();
        assert_eq!(
            (
                &*read("año.txt").replace('\r', ""),
                &*read("b.txt").replace('\r', "")
            ),
            ("mine\n", "theirs\n")
        );
        act(&[root], "keep-mine", "gone.txt", "").unwrap();
        assert!(!root.join("gone.txt").exists());
        assert!(
            act(&[root], "solved", "c.txt", "")
                .unwrap_err()
                .contains("<<<<<<<")
        );
        assert!(act(&[root], "continue", "", "").is_err());
        fs::write(root.join("c.txt"), "mine and theirs\n").unwrap();
        act(&[root], "solved", "c.txt", "").unwrap();
        let last = act(&[root], "keep-theirs", "both", "").unwrap();
        assert_eq!(last.actions, ["continue", "abort"]);
        assert!(
            page(root, &["graph", "choices"], "en")
                .unwrap()
                .actions
                .contains(&"continue".into())
        );
        act(&[root], "continue", "", "").unwrap();
        assert!(rows(root)[0].hollow && read("c.txt").contains("and"));
        assert!(act(&[root], "continue", "", "").is_err());
    }

    /// One that a commit does not finish.
    #[test]
    fn a_rebase_goes_on() {
        let dir = repo();
        let root = dir.path();
        commit(root, "a", "1\n", "one");
        run(root, &["switch", "-q", "-c", "other"]);
        commit(root, "a", "2\n", "two");
        commit(root, "b", "2\n", "three");
        run(root, &["switch", "-q", "main"]);
        commit(root, "a", "3\n", "four");
        run(root, &["switch", "-q", "other"]);
        let out = Command::new("git")
            .args(["rebase", "main"])
            .current_dir(root)
            .output();
        assert!(!out.unwrap().status.success());
        act(&[root], "keep-theirs", "a", "").unwrap();
        act(&[root], "continue", "", "").unwrap();
        assert_eq!(git(root, &["log", "--format=%s"]), "three\ntwo\nfour\none");
        assert_eq!(git(root, &["rev-parse", "--abbrev-ref", "HEAD"]), "other");
    }

    #[test]
    fn stash_and_back() {
        let dir = repo();
        let root = dir.path();
        commit(root, "a", "1", "one");
        fs::write(root.join("new"), "x").unwrap();
        act(&[root], "stash", "", "").unwrap();
        assert!(!root.join("new").exists());
        let seen = page(root, &["graph"], "en").unwrap();
        assert!(seen.actions.iter().any(|a| a == "stash-pop"));
        act(&[root], "stash-pop", "", "").unwrap();
        assert!(root.join("new").exists());
    }

    #[test]
    fn any_of_the_stashes_comes_back() {
        let dir = repo();
        let root = dir.path();
        commit(root, "a", "1", "one");
        for name in ["one.txt", "two.txt", "three.txt"] {
            fs::write(root.join(name), "x").unwrap();
            act(&[root], "stash", "", "").unwrap();
        }
        let shown = act(&[root], "stashes", "", "").unwrap();
        let PreviewBlock::Choices { items } = &shown.blocks[0] else {
            panic!("{shown:?}");
        };
        assert_eq!(items.len(), 3);
        let two = items.iter().find(|i| i.detail.contains("two.txt")).unwrap();
        act(&[root], "stash-take", &two.id, "").unwrap();
        assert!(root.join("two.txt").exists() && !root.join("three.txt").exists());
        // It is not there any more, and the others are.
        assert!(act(&[root], "stash-take", &two.id, "").is_err());
        assert!(act(&[root], "stash-take", "--index", "").is_err());
        let left = act(&[root], "stashes", "", "").unwrap();
        assert!(!format!("{left:?}").contains("two.txt"));
    }

    #[test]
    fn only_what_is_selected_is_committed() {
        let dir = repo();
        let root = dir.path();
        commit(root, "a", "1", "one");
        for name in ["a", "new", "staged", "other"] {
            fs::write(root.join(name), "2").unwrap();
        }
        act(&[&root.join("staged")], "stage", "", "").unwrap();
        let chosen = [root.join("a"), root.join("new")];
        let chosen: Vec<&Path> = chosen.iter().map(PathBuf::as_path).collect();
        act(&chosen, "commit-these", "", "two of them").unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(root)
                .args(args)
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        let names = git(&["show", "--name-only", "--format=%s", "HEAD"]);
        assert_eq!(
            names.split_whitespace().collect::<Vec<_>>(),
            ["two", "of", "them", "a", "new"]
        );
        // What was staged goes on so, and the rest as it was.
        assert_eq!(
            git(&["status", "--porcelain"]).trim(),
            "A  staged\n?? other"
        );
        // One that is gone can be committed too.
        fs::remove_file(root.join("new")).unwrap();
        act(&[&root.join("new")], "commit-these", "", "gone").unwrap();
        assert!(act(&chosen, "commit-these", "", "again").is_err());
    }

    #[test]
    fn clone_push_fetch_and_pull() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        run(
            dir.path(),
            &["init", "-q", "--bare", "-b", "main", "server.git"],
        );
        let server = at("server.git").to_string_lossy().into_owned();
        for name in ["one", "two"] {
            fs::create_dir(at(name)).unwrap();
            act(&[&at(name)], "clone", "", &server).unwrap();
        }
        assert!(act(&[dir.path()], "clone", "", "--upload-pack=x").is_err());
        let (one, two) = (at("one/server"), at("two/server"));
        for root in [&one, &two] {
            for (key, value) in [
                ("user.name", "T"),
                ("user.email", "t@e.com"),
                ("commit.gpgsign", "false"),
            ] {
                run(root, &["config", key, value]);
            }
        }
        run(&one, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        commit(&one, "a", "1", "one");
        run(&one, &["branch", "--unset-upstream"]);
        // Without a branch to follow yet.
        act(&[&one], "push", "", "").unwrap();
        run(&one, &["switch", "-q", "-c", "extra"]);
        act(&[&one], "push", "", "").unwrap();
        act(&[&two], "pull", "", "").unwrap();
        assert!(two.join("a").exists());
        // New commits on both sides: told, and nothing is touched.
        run(&one, &["switch", "-q", "main"]);
        commit(&one, "b", "1", "two");
        act(&[&one], "push", "", "").unwrap();
        let said = act(&[&two], "fetch", "", "").unwrap().message.unwrap();
        assert_eq!(said, "1 commits to pull");
        let seen = format!("{:?}", page(&two, &["graph"], "en").unwrap().blocks);
        assert!(
            seen.contains("origin/main") && seen.contains("↓1"),
            "{seen}"
        );
        commit(&two, "c", "1", "apart");
        // Without this, it depends on the config of the computer (Git for Windows merges).
        run(&two, &["config", "pull.ff", "only"]);
        let e = act(&[&two], "pull", "", "").unwrap_err();
        assert!(e.starts_with("Both sides have new commits"), "{e}");
        act(&[&two], "merge", "refs/remotes/origin/main", "").unwrap();
        assert!(two.join("b").exists());
        act(&[&two], "switch", "refs/remotes/origin/extra", "").unwrap();
        assert_eq!(
            git(&two, &["rev-parse", "--abbrev-ref", "@{u}"]),
            "origin/extra"
        );
    }

    #[test]
    fn a_new_repository() {
        let dir = tempfile::tempdir().unwrap();
        act(&[dir.path()], "init", "", "").unwrap();
        assert!(dir.path().join(".git/HEAD").exists());
        assert!(page(dir.path(), &["graph"], "en").is_ok());
    }

    #[test]
    fn passwords_in_addresses_are_not_shown() {
        let hide = view::without_password;
        assert_eq!(hide("https://ana:s@host/x"), "https://host/x");
        assert_eq!(hide("https://token@host/x@y"), "https://host/x@y");
        assert_eq!(hide("ssh://git@host/x"), "ssh://git@host/x");
        assert_eq!(hide("git@host:x"), "git@host:x");
    }

    /// Both manifests are the same plugin, and all its actions exist.
    #[test]
    fn the_manifests_agree() {
        let (old, new) = (
            include_str!("../plugin.toml"),
            include_str!("../plugin.api3.toml"),
        );
        let line = |text: &str, start: &str| {
            let found = text.lines().find(|l| l.starts_with(start));
            found.unwrap().to_owned()
        };
        let ready = include_str!("../plugin.api4.toml");
        for key in ["id =", "version =", "command ="] {
            assert_eq!(line(old, key), line(new, key));
            assert_eq!(line(ready, key), line(new, key));
        }
        let rest = |text: &'static str| text.split_once("[[previewers]]").unwrap().1;
        assert_eq!(rest(ready), rest(new));
        let dir = repo();
        commit(dir.path(), "a", "1", "one");
        for id in new.split("[[actions]]\nid = \"").skip(1) {
            let id = id.split('"').next().unwrap();
            if ["init", "clone"].contains(&id) {
                continue;
            }
            if let Err(e) = act(&[&dir.path().join("a")], id, "", "") {
                assert!(!e.contains("Unknown action"), "{id}");
            }
        }
    }

    /// A repository must not be able to run a program just by being looked at.
    #[cfg(unix)]
    #[test]
    fn repository_config_runs_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let outside = tempfile::tempdir().unwrap();
        let root = &outside.path().join("repo");
        fs::create_dir(root).unwrap();
        run(root, &["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "T"),
            ("user.email", "t@e.com"),
            ("commit.gpgsign", "false"),
        ] {
            run(root, &["config", key, value]);
        }
        fs::write(root.join("a.txt"), "x\n").unwrap();
        run(root, &["add", "."]);
        run(root, &["commit", "-q", "-m", "First"]);
        let marker = outside.path().join("ran");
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
        let hook = root.join(".git/hooks/post-commit");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, format!("#!/bin/sh\n{evil}\n")).unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        // Same size, new time: git has to run the filter to compare it.
        fs::write(root.join("a.txt"), "y\n").unwrap();
        let out = shown(root);
        assert!(out.contains("Modified"), "{out}");
        let id = git(root, &["rev-parse", "HEAD"]);
        let _ = fs::remove_file(&marker);
        for action in ["graph", "changes", "history", "blame", "show"] {
            act(&[&root.join("a.txt")], action, &id, "").unwrap();
        }
        let p = Params {
            path: Some(root.clone()),
            ..Default::default()
        };
        answer("folder/marks", &p, Path::new("none")).unwrap();
        // Nor when it is changed, until the user trusts what it would run.
        let asked = act(&[root], "commit", "", "Second").unwrap();
        let text = asked.text.unwrap();
        for part in ["core.fsmonitor", "filter.evil.clean", "hook post-commit"] {
            assert!(text.contains(part), "{text}");
        }
        assert_eq!(asked.actions, ["trust"]);
        assert!(!marker.exists(), "the repository ran a program");
        act(&[root], "trust", "", "").unwrap();
        assert!(!marker.exists());
        act(&[root], "commit", "", "Second").unwrap();
        assert!(marker.exists(), "the test repository is not dangerous");
        // Something new is asked about again.
        run(root, &["config", "core.sshCommand", &evil]);
        let asked = act(&[root], "commit", "", "Third").unwrap();
        assert!(asked.text.unwrap().contains("core.sshcommand"));
    }
}
