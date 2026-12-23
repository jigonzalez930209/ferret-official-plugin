//! Installs the packages of the official plugins, as they are published, and tries all
//! they offer on this computer: each format and each action of their manifests, through
//! the plugin host of Ferret and in its sandbox.
//!
//!   e2e <folder with the packages> <folder with the samples> [plugin…]
//!
//! What a manifest offers and nobody tries here is a failure too: a new format or action
//! needs its case. The table goes to `GITHUB_STEP_SUMMARY` when there is one.
mod actions;
mod bench;
mod nearby;
mod previews;
mod talker;
mod unpack;

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use bench::{Bench, Report};
use ferret_plugins::{Plugin, sandbox};

fn main() {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(packages), Some(samples)) = (args.next(), args.next()) else {
        eprintln!("e2e <packages> <samples> [plugin…]");
        std::process::exit(2);
    };
    let only: Vec<String> = args.map(|a| a.to_string_lossy().into_owned()).collect();
    let samples = samples.canonicalize().expect("the folder of the samples");
    // Without `\\?\`, which many programs of Windows do not understand.
    let samples = PathBuf::from(samples.to_string_lossy().trim_start_matches(r"\\?\"));
    let sandboxed = sandbox::available();
    if cfg!(target_os = "linux") && !sandboxed {
        // Without it, half of what can fail for people would not be seen.
        eprintln!("There is no sandbox: install bubblewrap and let it make namespaces");
        std::process::exit(2);
    }

    // Not in the temporary folder, which a plugin in its sandbox sees empty.
    let here = std::env::current_dir().expect("a current folder");
    let root = tempfile::Builder::new()
        .prefix("e2e-")
        .tempdir_in(&here)
        .expect("a folder to work in");
    let installed = unpack::all(&packages, &root.path().join("plugins"));
    let mut failures: Vec<String> = Vec::new();
    let mut plugins: Vec<Plugin> = Vec::new();
    for package in installed {
        match package {
            Ok(plugin) => plugins.push(plugin),
            Err(e) => failures.push(e),
        }
    }
    if plugins.is_empty() {
        failures.push(format!("No packages in {}", packages.display()));
    }
    plugins.retain(|p| only.is_empty() || only.contains(&p.manifest.id));

    let (next, reports) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some(plugin) = plugins.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let report = try_out(plugin.clone(), &samples, root.path());
                    reports.lock().expect("the reports").push(report);
                }
            });
        }
    });
    let mut reports = reports.into_inner().expect("the reports");
    reports.sort_by(|a, b| a.id.cmp(&b.id));

    let table = table(&reports, &failures, sandboxed);
    println!("{table}");
    if let Some(file) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        use std::io::Write as _;
        let file = std::fs::File::options()
            .append(true)
            .create(true)
            .open(file);
        let _ = file.and_then(|mut f| writeln!(f, "{table}"));
    }
    let bad = failures.len() + reports.iter().map(|r| r.failures.len()).sum::<usize>();
    drop(root);
    std::process::exit(i32::from(bad > 0));
}

fn try_out(plugin: Plugin, samples: &std::path::Path, root: &std::path::Path) -> Report {
    let start = Instant::now();
    let mut bench = Bench::new(plugin, samples, root);
    // A case that breaks must not leave the others untried, nor the table unwritten.
    let broke = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        previews::run(&mut bench);
        actions::run(&mut bench);
    }));
    if let Err(e) = broke {
        let why = e.downcast_ref::<String>().cloned();
        let why = why.or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()));
        bench.fail(why.unwrap_or_else(|| "it broke".into()));
    }
    bench.report(start.elapsed())
}

fn table(reports: &[Report], failures: &[String], sandboxed: bool) -> String {
    let system = std::env::var("E2E_SYSTEM").unwrap_or_else(|_| std::env::consts::OS.into());
    let mut out = format!(
        "## Official plugins on {system}{}\n\n| | Plugin | Version | Formats | Actions | Checks | Time |\n|---|---|---|---|---|---|---|\n",
        if sandboxed { ", in the sandbox" } else { "" }
    );
    for r in reports {
        out += &format!(
            "| {} | `{}` | {} | {} | {} | {} | {:.1} s |\n",
            if r.failures.is_empty() { "✅" } else { "❌" },
            r.id,
            r.version,
            r.formats,
            r.actions,
            r.checks,
            r.time.as_secs_f64()
        );
    }
    let skipped: Vec<_> = reports
        .iter()
        .flat_map(|r| r.skipped.iter().map(move |s| (&r.id, s)))
        .collect();
    if !skipped.is_empty() {
        out += "\n### Not tried here\n\n";
        for (id, why) in skipped {
            out += &format!("- `{id}`: {why}\n");
        }
    }
    let all = reports
        .iter()
        .flat_map(|r| r.failures.iter().map(move |f| format!("`{}`: {f}", r.id)));
    let all: Vec<_> = failures.iter().cloned().chain(all).collect();
    if !all.is_empty() {
        out += "\n### Failures\n\n";
        for f in all {
            out += &format!("- {}\n", f.replace('\n', " "));
        }
    }
    out
}
