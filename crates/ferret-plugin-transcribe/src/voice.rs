//! whisper.cpp, which listens.
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::Task;
use crate::lines::Line;

pub struct Voice {
    context: WhisperContext,
}

pub struct Part {
    pub language: String,
    pub lines: Vec<Line>,
}

/// whisper.cpp is built for the processors of the last ten years: on an older one the
/// plugin would be stopped without a word.
pub fn runs_here() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
            && std::arch::is_x86_feature_detected!("f16c")
            && std::arch::is_x86_feature_detected!("bmi2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

impl Voice {
    pub fn open(model: &Path) -> Result<Self, String> {
        // It writes what it does, which nobody would read.
        whisper_rs::install_logging_hooks();
        let context = WhisperContext::new_with_params(model, WhisperContextParameters::default())
            .map_err(|e| format!("The model cannot be opened: {e}"))?;
        Ok(Self { context })
    }

    /// What is said in `samples`, which begin at `start` seconds. `language` is empty until
    /// it is known. `tell` hears how far it is, also when nothing changes.
    pub fn listen(
        &mut self,
        samples: &[f32],
        start: f64,
        language: &str,
        task: Task,
        tell: &dyn Fn(f32),
    ) -> Result<Part, String> {
        let bad = |e| format!("whisper.cpp: {e}");
        let mut state = self.context.create_state().map_err(bad)?;
        let mut params = FullParams::new(SamplingStrategy::BeamSearch {
            beam_size: 5,
            patience: -1.0,
        });
        // Half of what there is: the rest of the computer still answers.
        let threads = std::thread::available_parallelism().map_or(4, usize::from);
        params.set_n_threads(i32::try_from(threads.div_ceil(2).clamp(1, 8)).unwrap_or(4));
        params.set_language(Some(if language.is_empty() {
            "auto"
        } else {
            language
        }));
        params.set_translate(task == Task::English);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_suppress_nst(true);
        let (tx, rx) = mpsc::channel();
        params.set_progress_callback_safe(move |p: i32| {
            let _ = tx.send(p);
        });
        let state = std::thread::scope(|scope| {
            let work = scope.spawn(move || {
                let done = state.full(params, samples);
                done.map(|_| state)
            });
            let mut done = 0.0;
            while !work.is_finished() {
                if let Ok(p) = rx.recv_timeout(Duration::from_millis(300)) {
                    done = (p as f32 / 100.0).clamp(0.0, 1.0);
                }
                tell(done);
            }
            work.join()
        });
        let state = state
            .map_err(|_| "whisper.cpp stopped".to_owned())?
            .map_err(bad)?;
        let mut lines: Vec<Line> = Vec::new();
        for s in state.as_iter() {
            let text = s.to_str_lossy().map_err(bad)?.trim().to_owned();
            // Without anybody speaking it repeats itself, or tells of the noises.
            let noise = text.starts_with(['[', '(', '♪']) && text.ends_with([']', ')', '♪']);
            if text.is_empty() || noise || lines.last().is_some_and(|l| l.text == text) {
                continue;
            }
            // Hundredths of a second.
            let time = |t: i64| start + t as f64 / 100.0;
            lines.push(Line {
                from: time(s.start_timestamp()),
                to: time(s.end_timestamp()),
                text,
            });
        }
        let id = state.full_lang_id_from_state();
        Ok(Part {
            language: whisper_rs::get_lang_str(id).unwrap_or_default().to_owned(),
            lines,
        })
    }
}
