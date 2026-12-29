//! The marks of a folder without asking Git again when nothing has changed. A process that
//! stays ready keeps the answer with the time and the size of all it depends on, as Git
//! itself does with its index.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use ferret_plugin_sdk::Mark;

use crate::repo::{Repo, root_above};
use crate::view::{self, Lang};

/// In a folder with more than these, to look at all of them takes as long as asking Git.
const MOST: usize = 6000;
/// Ferret shows one folder or two at a time.
const FOLDERS: usize = 6;
/// Something changed so recently could change again without its time being another one: some
/// disks only count every two seconds.
const RECENT: Duration = Duration::from_secs(2);
/// The rules of the user about what to ignore are out of the repository.
const OLD: Duration = Duration::from_secs(300);

/// The time, the size and, where there is one, the time of any change.
type Stamp = Option<(SystemTime, u64, i64, i64)>;

struct Kept {
    marks: BTreeMap<String, Mark>,
    spanish: bool,
    seen: Vec<(PathBuf, Stamp)>,
    since: Instant,
}

#[derive(Default)]
pub struct Marks {
    kept: HashMap<PathBuf, Kept>,
}

impl Marks {
    pub fn of(&mut self, folder: &Path, l: Lang) -> Result<BTreeMap<String, Mark>, String> {
        if let Some(marks) = self.ready(folder, l) {
            return Ok(marks);
        }
        self.kept.remove(folder);
        // Before asking Git: what changes meanwhile will not match.
        let begun = SystemTime::now();
        let seen = depends_on(folder);
        let marks = view::marks(folder, l)?;
        let recent = |s: &Stamp| s.is_some_and(|(at, ..)| at + RECENT > begun);
        let seen = seen.filter(|seen| !seen.iter().any(|(_, s)| recent(s)));
        if let Some(seen) = seen {
            if self.kept.len() >= FOLDERS {
                self.kept.clear();
            }
            let kept = Kept {
                marks: marks.clone(),
                spanish: l.0,
                seen,
                since: Instant::now(),
            };
            self.kept.insert(folder.to_owned(), kept);
        }
        Ok(marks)
    }

    /// The answer of before, if it is still good.
    fn ready(&self, folder: &Path, l: Lang) -> Option<BTreeMap<String, Mark>> {
        let kept = self.kept.get(folder)?;
        let good = kept.spanish == l.0
            && kept.since.elapsed() < OLD
            && kept.seen.iter().all(|(path, was)| stamp(path) == *was);
        good.then(|| kept.marks.clone())
    }
}

fn stamp(path: &Path) -> Stamp {
    let about = std::fs::symlink_metadata(path).ok()?;
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        (about.ctime(), about.ctime_nsec())
    };
    #[cfg(not(unix))]
    let changed = (0, 0);
    Some((about.modified().ok()?, about.len(), changed.0, changed.1))
}

/// All that the marks of `folder` depend on. `None` if it is too much, or not known.
fn depends_on(folder: &Path) -> Option<Vec<(PathBuf, Stamp)>> {
    let root = root_above(folder)?;
    let repo = Repo::open(root.clone()).ok()?;
    let mut paths: Vec<PathBuf> = Vec::new();

    // What is staged and the commit in use. A worktree has its own, and shares the rest.
    let dirs = repo
        .git(&["rev-parse", "--git-dir", "--git-common-dir"])
        .ok()?;
    let mut dirs = dirs.lines().map(|d| root.join(d));
    let (own, shared) = (dirs.next()?, dirs.next()?);
    paths.extend(["index", "HEAD", "config.worktree", "info/sparse-checkout"].map(|n| own.join(n)));
    paths.extend(
        ["config", "packed-refs", "info/exclude", "info/attributes"].map(|n| shared.join(n)),
    );
    if let Ok(branch) = repo.git(&["symbolic-ref", "-q", "HEAD"]) {
        paths.push(shared.join(branch.trim()));
    }

    // The files that Git follows, and the folders where a new one could appear.
    let mut folders = vec![folder.to_owned()];
    let known = repo.git_in(folder, &["ls-files", "-z", "--", "."]).ok()?;
    let mut last = PathBuf::new();
    for name in known.split('\0').filter(|n| !n.is_empty()) {
        let path = folder.join(name);
        if path.parent() != Some(&last) {
            last = path.parent()?.to_owned();
            let inside = last.ancestors().take_while(|a| *a != folder);
            folders.extend(inside.map(Path::to_owned));
        }
        paths.push(path);
        if paths.len() > MOST {
            return None;
        }
    }
    // Those it does not follow yet, but not the ignored ones.
    let new = [
        "ls-files",
        "-z",
        "--others",
        "--directory",
        "--exclude-standard",
        "--",
        ".",
    ];
    let new = repo.git_in(folder, &new).ok()?;
    let mut new: Vec<PathBuf> = new
        .split('\0')
        .filter(|n| n.ends_with('/'))
        .map(|n| folder.join(n.trim_end_matches('/')))
        .collect();
    while let Some(dir) = new.pop() {
        for entry in std::fs::read_dir(&dir).ok()?.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                new.push(entry.path());
            }
        }
        folders.push(dir);
        if folders.len() > MOST {
            return None;
        }
    }
    folders.sort_unstable();
    folders.dedup();
    // What each folder ignores, also from above.
    let above = folder
        .ancestors()
        .skip(1)
        .take_while(|a| a.starts_with(&root));
    paths.extend(above.map(|a| a.join(".gitignore")));
    paths.extend(folders.iter().map(|a| a.join(".gitignore")));
    paths.extend(folders);
    if paths.len() > MOST {
        return None;
    }
    Some(paths.into_iter().map(|p| (p.clone(), stamp(&p))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{commit, repo, run};
    use std::fs;

    /// Everything is as if it had been so for a while.
    fn age(dir: &Path) {
        let old = SystemTime::now() - Duration::from_secs(60);
        for entry in fs::read_dir(dir).unwrap().flatten() {
            if entry.file_type().unwrap().is_dir() {
                age(&entry.path());
            } else {
                let file = fs::File::options().write(true).open(entry.path());
                // Those of Git are only for reading.
                let _ = file.and_then(|f| f.set_modified(old));
            }
        }
        #[cfg(unix)]
        fs::File::open(dir).unwrap().set_modified(old).unwrap();
        // On Windows a folder needs more than `std` to be opened.
        #[cfg(windows)]
        std::thread::sleep(Duration::from_millis(1));
    }

    #[cfg(unix)]
    #[test]
    fn the_answer_is_kept_until_something_changes() {
        let dir = repo();
        let root = dir.path();
        fs::create_dir_all(root.join("src/deep")).unwrap();
        fs::write(root.join("src/deep/y"), "1\n").unwrap();
        fs::write(root.join(".gitignore"), "target\n").unwrap();
        commit(root, "a", "1\n", "one");
        fs::create_dir_all(root.join("fresh/empty")).unwrap();
        fs::create_dir(root.join("target")).unwrap();
        age(root);
        let l = Lang(false);
        let mut marks = Marks::default();
        // Each step with what it changes, and whether that has to be seen.
        let steps: [(&str, &dyn Fn(), bool); 9] = [
            ("nothing", &|| (), false),
            (
                "ignored",
                &|| fs::write(root.join("target/x"), "1").unwrap(),
                false,
            ),
            (
                "deep",
                &|| fs::write(root.join("src/deep/y"), "2\n").unwrap(),
                true,
            ),
            (
                "new",
                &|| fs::write(root.join("fresh/empty/z"), "1").unwrap(),
                true,
            ),
            ("stage", &|| run(root, &["add", "."]), true),
            (
                "commit",
                &|| run(root, &["commit", "-q", "-m", "two"]),
                true,
            ),
            (
                "back",
                &|| run(root, &["reset", "-q", "--soft", "HEAD~1"]),
                true,
            ),
            ("gone", &|| fs::remove_file(root.join("a")).unwrap(), true),
            (
                "rules",
                &|| fs::write(root.join(".gitignore"), "\n").unwrap(),
                true,
            ),
        ];
        for (name, change, seen) in steps {
            // Kept, from here on.
            marks.of(root, l).unwrap();
            assert!(marks.ready(root, l).is_some(), "before {name}");
            assert!(marks.ready(root, Lang(true)).is_none());
            change();
            assert_eq!(marks.ready(root, l).is_none(), seen, "{name}");
            let now = view::marks(root, l).unwrap();
            assert_eq!(
                format!("{:?}", marks.of(root, l).unwrap()),
                format!("{now:?}"),
                "{name}"
            );
            // Just changed: it is not trusted yet.
            assert_eq!(marks.ready(root, l).is_none(), seen, "{name}");
            age(root);
        }
    }
}
