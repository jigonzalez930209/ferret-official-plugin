//! A plugin under test: what was tried of it and what went wrong.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ferret_plugins::{Options, Part, Plugin, PluginError, Response, When};

/// What Ferret waits for a preview.
const PREVIEW: Duration = Duration::from_secs(15);

pub struct Report {
    pub id: String,
    pub version: String,
    pub formats: usize,
    pub actions: usize,
    pub checks: usize,
    pub skipped: Vec<String>,
    pub failures: Vec<String>,
    pub time: Duration,
}

pub struct Bench {
    pub plugin: Plugin,
    samples: PathBuf,
    /// For this plugin only.
    pub work: PathBuf,
    previewed: BTreeSet<String>,
    acted: BTreeSet<(String, String)>,
    checks: usize,
    skipped: Vec<String>,
    /// Its actions could not be tried.
    excused: bool,
    failures: Vec<String>,
}

impl Bench {
    pub fn new(mut plugin: Plugin, samples: &Path, root: &Path) -> Self {
        // As Ferret does: a folder that its updates do not touch.
        plugin.data = Some(root.join("data").join(&plugin.manifest.id));
        // With a space and an accent, as the folders of people have.
        let work = root.join(format!("Prueba de {} é", plugin.manifest.id));
        std::fs::create_dir_all(&work).expect("a folder for the plugin");
        Self {
            plugin,
            samples: samples.to_owned(),
            work,
            previewed: BTreeSet::new(),
            acted: BTreeSet::new(),
            checks: 0,
            skipped: Vec::new(),
            excused: false,
            failures: Vec::new(),
        }
    }

    pub fn id(&self) -> &str {
        &self.plugin.manifest.id
    }

    pub fn fail(&mut self, why: impl Into<String>) {
        self.failures.push(why.into());
    }

    pub fn check(&mut self, ok: bool, what: impl Into<String>) {
        self.checks += 1;
        if !ok {
            self.fail(what);
        }
    }

    /// What this computer cannot try, and why: it is told in the table. Where everything
    /// has to be there (`E2E_STRICT`), it is a failure.
    pub fn skip(&mut self, why: &str) {
        if std::env::var_os("E2E_STRICT").is_some() {
            self.fail(why);
        }
        self.skipped.push(why.into());
        self.excused = true;
    }

    /// A copy of a sample with another name, for this plugin.
    pub fn sample(&self, sample: &str, name: &str) -> PathBuf {
        let to = self.work.join(name);
        std::fs::copy(self.samples.join(sample), &to).unwrap_or_else(|e| panic!("{sample}: {e}"));
        to
    }

    pub fn write(&self, name: &str, body: impl AsRef<[u8]>) -> PathBuf {
        let to = self.work.join(name);
        if let Some(folder) = to.parent() {
            std::fs::create_dir_all(folder).expect("a folder");
        }
        std::fs::write(&to, body).expect("a file");
        to
    }

    pub fn preview(&mut self, path: &Path) -> Result<Response, PluginError> {
        let ext = path.extension().or(path.file_name()).unwrap_or_default();
        self.previewed.insert(ext.to_string_lossy().to_lowercase());
        self.plugin.render_preview(path, true, PREVIEW)
    }

    /// The same with what the user has chosen over the preview.
    pub fn preview_with(&mut self, path: &Path, chosen: &Options) -> Result<Response, PluginError> {
        self.plugin
            .render_preview_with(path, true, chosen, PREVIEW, &mut |_| true)
    }

    #[cfg(feature = "forms")]
    pub fn rows(
        &self,
        path: &Path,
        query: &ferret_plugins::GridQuery,
    ) -> Result<ferret_plugins::GridData, PluginError> {
        self.plugin
            .query_data(path, &Options::new(), query, PREVIEW, &mut |_| true)
    }

    /// The size of a page, asked for 300 pixels wide.
    pub fn page(&mut self, path: &Path, chosen: &Options, page: u32) -> Option<(u32, u32)> {
        let part = Part {
            page,
            width: 300,
            area: None,
        };
        let answer = self
            .plugin
            .render_parts(path, true, chosen, &[part], PREVIEW, &mut |_| true);
        let frame = answer.ok()?.into_iter().next()??;
        let size = image::image_dimensions(&frame.path).ok();
        let _ = std::fs::remove_file(&frame.path);
        size
    }

    /// Runs an action as Ferret does, if it is one that Ferret would offer there. The
    /// files it is asked about must be the same after it.
    pub fn act(&mut self, action: &str, paths: &[&Path], input: &str) -> Response {
        self.act_on(action, paths, "", input)
    }

    pub fn act_on(&mut self, action: &str, paths: &[&Path], target: &str, input: &str) -> Response {
        match self.try_act(action, paths, target, input) {
            Ok(response) => {
                let shown = said(&response);
                self.check(!has_emoji(&shown), format!("{action} answers with emoji"));
                response
            }
            Err(e) => {
                self.checks += 1;
                self.fail(format!("{action}: {e}"));
                Response::default()
            }
        }
    }

    pub fn try_act(
        &mut self,
        action: &str,
        paths: &[&Path],
        target: &str,
        input: &str,
    ) -> Result<Response, PluginError> {
        let def = self
            .plugin
            .manifest
            .actions
            .iter()
            .find(|a| a.id == action)
            .cloned();
        let Some(def) = def else {
            panic!("there is no action {action}");
        };
        for path in paths {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            self.acted
                .insert((action.into(), kind(&name, &def.extensions)));
            let offered = match def.when {
                When::Background => def.fits_in(path),
                When::File => path.is_file() && def.takes(&name),
                When::Any => def.takes(&name),
                _ => true,
            };
            if !offered || def.selected.is_some_and(|n| n != paths.len()) {
                self.fail(format!("{action} is not offered for {name}"));
            }
        }
        // The order of the pages is not written: it comes from the window.
        if def.input.is_some() == input.is_empty() && action != "arrange" {
            self.fail(format!(
                "{action}: the case and the manifest do not agree about its text"
            ));
        }
        let files: Vec<_> = paths
            .iter()
            .filter(|p| p.is_file())
            .map(|p| (*p, std::fs::read(p).ok()))
            .collect();
        let paths: Vec<PathBuf> = paths.iter().map(|p| p.to_path_buf()).collect();
        let some = |t: &str| (!t.is_empty()).then(|| t.to_owned());
        let answer = self.plugin.run_action_with(
            action,
            &paths,
            some(target).as_deref(),
            some(input).as_deref(),
            def.timeout(),
        );
        for (path, before) in files {
            let same = std::fs::read(path).ok() == before;
            self.check(same, format!("{action} changed {}", path.display()));
        }
        if let Ok(r) = &answer {
            for button in &r.actions {
                let known = match button.strip_prefix("listener:") {
                    Some(id) => self.plugin.manifest.listeners.iter().any(|l| l.id == id),
                    None => self.plugin.manifest.actions.iter().any(|a| a.id == *button),
                };
                self.check(
                    known,
                    format!("{action} offers {button}, which does not exist"),
                );
            }
        }
        answer
    }

    /// Runs an action with its form filled in: the name of each field and its text.
    #[cfg(feature = "forms")]
    pub fn act_form(&mut self, action: &str, path: &Path, fields: &[(&str, &str)]) -> Response {
        use ferret_plugins::{Form, FormValue};
        let text = |(k, v): &(&str, &str)| ((*k).to_owned(), FormValue::Text((*v).to_owned()));
        let form = Form(fields.iter().map(text).collect());
        let ext = path.extension().unwrap_or_default().to_string_lossy();
        self.acted.insert((action.into(), ext.to_lowercase()));
        let paths = [path.to_path_buf()];
        let time = Duration::from_secs(60);
        let answer = self.plugin.run_action_filled(
            action,
            &paths,
            None,
            None,
            Some(&form),
            time,
            &mut |_| true,
        );
        self.check(
            answer.is_ok(),
            format!("{action}: {:?}", answer.as_ref().err()),
        );
        answer.unwrap_or_default()
    }

    /// Runs an action that has to make one new file or folder, and nothing else, next to
    /// the first path. Checks how the file begins.
    pub fn makes(&mut self, action: &str, paths: &[&Path], input: &str, start: &[u8]) -> PathBuf {
        let folder = paths[0].parent().expect("a folder").to_owned();
        let before = names(&folder);
        self.act(action, paths, input);
        let new: Vec<_> = names(&folder).difference(&before).cloned().collect();
        let [one] = new.as_slice() else {
            self.check(false, format!("{action} made {new:?}, not one file"));
            return folder.join("nothing");
        };
        let path = folder.join(one);
        if path.is_file() {
            let bytes = std::fs::read(&path).unwrap_or_default();
            let ok = !bytes.is_empty() && bytes.starts_with(start);
            self.check(ok, format!("{action}: {one} is not what it should be"));
        } else {
            self.check(
                !names(&path).is_empty(),
                format!("{action}: {one} is empty"),
            );
        }
        path
    }

    /// Whether the answer has a text in any of its parts.
    pub fn says(&mut self, what: &str, answer: &Response, word: &str) {
        let all = said(answer);
        let short: String = all.chars().take(300).collect();
        self.check(
            all.to_lowercase().contains(&word.to_lowercase()),
            format!("{what} does not say {word:?}: {short}"),
        );
    }

    pub fn report(mut self, time: Duration) -> Report {
        let m = self.plugin.manifest.clone();
        for ext in m.previewers.iter().flat_map(|p| &p.extensions) {
            if !numbered(ext) && !self.previewed.contains(&ext.to_lowercase()) {
                self.fail(format!("nobody tries the preview of .{ext}"));
            }
        }
        let folders = m.previewers.iter().any(|p| p.directories);
        if folders && !self.previewed.contains("<folder>") {
            self.fail("nobody tries the preview of folders");
        }
        for a in m
            .actions
            .iter()
            .filter(|_| !self.excused)
            .collect::<Vec<_>>()
        {
            if !self.acted.iter().any(|(id, _)| *id == a.id) {
                self.fail(format!("nobody tries the action {}", a.id));
                continue;
            }
            for ext in &a.extensions {
                if !self.acted.contains(&(a.id.clone(), ext.to_lowercase())) {
                    self.fail(format!("nobody tries the action {} with {ext}", a.id));
                }
            }
        }
        Report {
            id: m.id,
            version: m.version,
            formats: self.previewed.len(),
            actions: m.actions.len(),
            checks: self.checks,
            skipped: self.skipped,
            failures: self.failures,
            time,
        }
    }

    pub fn previewed_folder(&mut self) {
        self.previewed.insert("<folder>".into());
    }
}

pub fn names(folder: &Path) -> BTreeSet<String> {
    let items = std::fs::read_dir(folder).into_iter().flatten();
    items
        .filter_map(|f| Some(f.ok()?.file_name().to_string_lossy().into_owned()))
        .collect()
}

/// The letters of Ferret have no emoji: people would see a hole.
pub fn has_emoji(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c, '\u{1f000}'..='\u{1faff}' | '\u{26aa}' | '\u{26ab}'))
}

/// How the manifest calls the kind of a file.
fn kind(name: &str, extensions: &[String]) -> String {
    let name = name.to_lowercase();
    if extensions.contains(&name) {
        return name;
    }
    Path::new(&name)
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub fn said(answer: &Response) -> String {
    format!(
        "{} {} {:?}",
        answer.message.as_deref().unwrap_or_default(),
        answer.text.as_deref().unwrap_or_default(),
        answer.blocks
    )
}

/// The scans of a microscope go from `.000` to `.999`: trying one of them is enough.
pub fn numbered(ext: &str) -> bool {
    ext != "003" && !ext.is_empty() && ext.bytes().all(|c| c.is_ascii_digit())
}
