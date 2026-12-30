//! Phase 2: the Import workbench.
//!
//! Mirrors `crm import` (crates/crm-cli/src/commands.rs): survey the
//! source against the DAT, build a [`Plan`], show it, and only then
//! apply. The preview is mandatory — Apply reuses the exact plan the
//! user saw, and editing any input invalidates it.
//!
//! `crm_fs::execute::apply` has no cancellation hook, so a running
//! apply is not interruptible from the GUI; the journal makes a
//! re-run after a crash safe instead.

use std::collections::BTreeMap;
use std::path::PathBuf;

use iced::widget::{button, column, pick_list, row, text, text_input};
use iced::{Element, Length, Task};

use crm_core::config::SourceMode;
use crm_core::dat::DatGroup;
use crm_core::matching::Matcher;
use crm_core::plan::{Layout, Plan, SkipReason, Step};

#[derive(Debug, Clone, Default)]
pub struct ImportState {
    pub source: String,
    pub dat_path: String,
    pub system: String,
    pub library: String,
    pub group: String,
    pub mode: String,
    pub previewing: bool,
    pub applying: bool,
    pub preview: Option<Preview>,
    pub report: Option<ImportReport>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Preview {
    pub writes: usize,
    pub bytes: u64,
    pub skips: usize,
    pub releasing: usize,
    pub skip_breakdown: Vec<(String, usize)>,
    pub walk_errors: usize,
    pub hash_errors: usize,
    pub plan: Plan,
}

#[derive(Debug, Clone, Default)]
pub struct ImportReport {
    pub committed: usize,
    pub released: usize,
    pub failed: Vec<(PathBuf, String)>,
    pub journal: PathBuf,
    pub run: String,
}

#[derive(Debug, Clone)]
pub struct ImportInputs {
    pub source: PathBuf,
    pub dat_path: PathBuf,
    pub system: String,
    pub library: PathBuf,
    pub group: String,
    pub mode: SourceMode,
    pub post: crm_fs::execute::PostProcess,
}

impl ImportState {
    /// The inputs, or `None` while any required field is blank.
    fn inputs(&self) -> Option<ImportInputs> {
        let field = |v: &str| {
            let trimmed = v.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        };
        Some(ImportInputs {
            source: PathBuf::from(field(&self.source)?),
            dat_path: PathBuf::from(field(&self.dat_path)?),
            system: field(&self.system)?,
            library: PathBuf::from(field(&self.library)?),
            group: if self.group.trim().is_empty() {
                "custom".to_string()
            } else {
                self.group.trim().to_string()
            },
            mode: if self.mode.trim() == "move" {
                SourceMode::Move
            } else {
                SourceMode::Copy
            },
            post: crm_fs::execute::PostProcess::default(),
        })
    }
}

#[derive(Debug, Clone)]
pub enum ImportMessage {
    SourceChanged(String),
    DatChanged(String),
    SystemChanged(String),
    LibraryChanged(String),
    GroupChanged(String),
    ModeChanged(String),
    Preview,
    PreviewDone(Result<Preview, String>),
    Apply,
    ApplyDone(Result<ImportReport, String>),
}

pub fn update(state: &mut ImportState, message: ImportMessage) -> Task<ImportMessage> {
    // Any input edit invalidates a stale preview: Apply must always
    // run the plan the user just saw. The job arms return early, so
    // only the field arms fall through to the invalidation below.
    let edited = match message {
        ImportMessage::SourceChanged(value) => {
            state.source = value;
            true
        }
        ImportMessage::DatChanged(value) => {
            state.dat_path = value;
            true
        }
        ImportMessage::SystemChanged(value) => {
            state.system = value;
            true
        }
        ImportMessage::LibraryChanged(value) => {
            state.library = value;
            true
        }
        ImportMessage::GroupChanged(value) => {
            state.group = value;
            true
        }
        ImportMessage::ModeChanged(value) => {
            state.mode = value;
            true
        }
        ImportMessage::Preview => {
            if state.previewing || state.applying {
                return Task::none();
            }
            let Some(inputs) = state.inputs() else {
                state.error = Some("Fill in source, DAT, system and library paths first.".into());
                return Task::none();
            };
            state.previewing = true;
            state.preview = None;
            state.report = None;
            state.error = None;
            return Task::perform(
                async move { run_preview(inputs) },
                ImportMessage::PreviewDone,
            );
        }
        ImportMessage::PreviewDone(result) => {
            state.previewing = false;
            match result {
                Ok(preview) => {
                    state.preview = Some(preview);
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            }
            return Task::none();
        }
        ImportMessage::Apply => {
            if state.applying || state.preview.is_none() {
                return Task::none();
            }
            let Some(inputs) = state.inputs() else {
                return Task::none();
            };
            let Some(preview) = state.preview.take() else {
                return Task::none();
            };
            state.applying = true;
            state.report = None;
            state.error = None;
            return Task::perform(
                async move { run_apply(inputs, preview.plan) },
                ImportMessage::ApplyDone,
            );
        }
        ImportMessage::ApplyDone(result) => {
            state.applying = false;
            match result {
                Ok(report) => {
                    state.report = Some(report);
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            }
            return Task::none();
        }
    };
    if edited {
        state.preview = None;
        state.report = None;
    }
    Task::none()
}

pub fn view(state: &ImportState) -> Element<'_, ImportMessage> {
    let controls = column![
        row![
            text_input("Source folder or file", &state.source)
                .on_input(ImportMessage::SourceChanged)
                .width(Length::Fill),
            text_input("Path to a DAT file", &state.dat_path)
                .on_input(ImportMessage::DatChanged)
                .width(Length::Fill),
        ]
        .spacing(12),
        row![
            text_input("System name (e.g. snes)", &state.system)
                .on_input(ImportMessage::SystemChanged)
                .width(Length::Fixed(260.0)),
            text_input("Library folder", &state.library)
                .on_input(ImportMessage::LibraryChanged)
                .width(Length::Fill),
        ]
        .spacing(12),
        row![
            pick_list(
                vec![
                    "custom".to_string(),
                    "nointro".to_string(),
                    "redump".to_string(),
                    "tosec".to_string(),
                    "goodtools".to_string(),
                    "libretro".to_string(),
                ],
                Some(state.group.clone()),
                ImportMessage::GroupChanged,
            ),
            pick_list(
                vec!["copy".to_string(), "move".to_string()],
                Some(state.mode.clone()),
                ImportMessage::ModeChanged,
            ),
            button(text(if state.previewing {
                "Previewing…"
            } else {
                "Preview"
            }))
            .on_press(ImportMessage::Preview),
        ]
        .spacing(12),
    ]
    .spacing(12);

    let mut body: Vec<Element<'_, ImportMessage>> = vec![
        text("Import workbench").size(28).into(),
        text("Preview the plan first — nothing is written until you apply it.").into(),
        controls.into(),
    ];

    if let Some(preview) = &state.preview {
        let mut lines = vec![text(format!(
            "Plan: {} to write ({} bytes), {} skipped",
            preview.writes, preview.bytes, preview.skips
        ))
        .size(18)
        .into()];
        for (label, count) in &preview.skip_breakdown {
            lines.push(text(format!("  skipped: {label} × {count}")).into());
        }
        if preview.releasing > 0 {
            lines.push(
                text(format!(
                    "⚠ {} source(s) will be released into quarantine after verification (move mode)",
                    preview.releasing
                ))
                .into(),
            );
        }
        if preview.walk_errors > 0 || preview.hash_errors > 0 {
            lines.push(
                text(format!(
                    "{} unreadable path(s), {} file(s) could not be hashed",
                    preview.walk_errors, preview.hash_errors
                ))
                .into(),
            );
        }
        lines.push(
            button(text(if state.applying {
                "Applying…"
            } else {
                "Apply plan"
            }))
            .on_press(ImportMessage::Apply)
            .into(),
        );
        body.push(column(lines).spacing(6).into());
    }

    if let Some(report) = &state.report {
        body.push(
            text(format!(
                "Done: {} committed, {} released into quarantine, {} failed — journal: {} (run {})",
                report.committed,
                report.released,
                report.failed.len(),
                report.journal.display(),
                report.run
            ))
            .size(16)
            .into(),
        );
        for (source, reason) in &report.failed {
            body.push(text(format!("  failed {}: {reason}", source.display())).into());
        }
    }
    if let Some(error) = &state.error {
        body.push(text(format!("Error: {error}")).size(16).into());
    }
    column(body).spacing(12).into()
}

/// Survey + plan only: nothing is written, not even the system
/// directory. The returned plan is what Apply will execute verbatim.
pub fn run_preview(inputs: ImportInputs) -> Result<Preview, String> {
    let mut dat = load_dat(&inputs.dat_path, &inputs.group)?;
    crm_dat::annotate(&mut dat);
    let matcher = Matcher::new(Some(&dat), None);
    let inventory =
        crm_identify::survey::run(&inputs.source, &matcher, &crm_identify::Options::default())
            .map_err(|e| format!("survey {}: {e}", inputs.source.display()))?;
    let layout = crm_fs::prepare::absolute(&Layout::new(&inputs.library, &inputs.system));
    let system_dir = layout.system_dir();
    let plan = crm_fs::prepare::build(&layout, &system_dir, inputs.mode, &inventory.candidates)
        .map_err(|e| format!("planning import: {e}"))?;
    let bytes: u64 = plan.writes().map(|(_, _, expect, _, _)| expect.size).sum();
    let releasing = plan
        .writes()
        .filter(|(_, _, _, release, _)| *release)
        .count();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for step in &plan.steps {
        if let Step::Skip { reason, .. } = step {
            *counts.entry(skip_label(reason).to_string()).or_default() += 1;
        }
    }
    Ok(Preview {
        writes: plan.count_writes(),
        bytes,
        skips: plan.count_skips(),
        releasing,
        skip_breakdown: counts.into_iter().collect(),
        walk_errors: inventory.walk_errors.len(),
        hash_errors: inventory.errors.len(),
        plan,
    })
}

/// Apply a previously previewed plan. The preview itself is the
/// confirmation for move-mode runs (the GUI has no `--yes`).
pub fn run_apply(inputs: ImportInputs, plan: Plan) -> Result<ImportReport, String> {
    if plan.is_empty() {
        return Ok(ImportReport::default());
    }
    let mut layout = Layout::new(&inputs.library, &inputs.system);
    let system_dir = layout.system_dir();
    crm_fs::prepare::check_system_dir(&system_dir)
        .map_err(|e| format!("preparing {}: {e}", system_dir.display()))?;
    layout = crm_fs::prepare::absolute(&layout);
    let run = crm_fs::journal::new_run_id();
    let report = crm_fs::execute::apply(
        &plan,
        &layout.library,
        &layout.system_dir(),
        &run,
        Some(&inputs.source),
        false,
    )
    .map_err(|e| format!("applying plan: {e}"))?;
    let mut report = report;
    crm_fs::execute::finalize(&mut report, &inputs.post);
    Ok(ImportReport {
        committed: report.committed.len(),
        released: report.released.len(),
        failed: report.failed,
        journal: report.journal,
        run: report.run,
    })
}

pub(crate) fn load_dat(path: &std::path::Path, group: &str) -> Result<crm_core::dat::Dat, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    crm_dat::load(file, group_of(group)).map_err(|e| format!("{}: {e}", path.display()))
}

pub(crate) fn group_of(s: &str) -> DatGroup {
    match s.to_ascii_lowercase().as_str() {
        "nointro" | "no-intro" => DatGroup::NoIntro,
        "redump" => DatGroup::Redump,
        "tosec" => DatGroup::Tosec,
        "goodtools" => DatGroup::GoodTools,
        "libretro" => DatGroup::Libretro,
        other => DatGroup::Custom(other.to_string()),
    }
}

fn skip_label(reason: &SkipReason) -> String {
    match reason {
        SkipReason::Unknown => "unknown (no DAT match)".to_string(),
        SkipReason::BadDump => "bad dump".to_string(),
        SkipReason::NeedsSetSupport { components } => {
            format!("multi-file set ({components} components)")
        }
        SkipReason::AlreadyPresent => "already present".to_string(),
        SkipReason::UnsafeName(_) => "unsafe name".to_string(),
        SkipReason::Occupied { .. } => "destination occupied".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAT: &str = r#"<?xml version="1.0"?>
<datafile>
  <header><name>Test System</name><version>1.0</version></header>
  <game name="Game (USA) (En)">
    <rom name="game-usa.sfc" size="3" crc="352441c2" md5="900150983cd24fb0d6963f7d28e17f72" sha1="a9993e364706816aba3e25717850c26c9cd0d89d"/>
  </game>
  <game name="Game (Europe) (En,Fr,De)">
    <rom name="game-eu.sfc" size="5" crc="36322368" md5="5d41402abc4b2a76b9719d911017c592" sha1="aaf4c61ddcc5e8a2dabede0f3b482cd6aeba82c"/>
  </game>
</datafile>
"#;

    fn fixture(mode: SourceMode) -> (tempfile::TempDir, ImportInputs) {
        let dir = tempfile::tempdir().unwrap();
        let dat_path = dir.path().join("test.dat");
        std::fs::write(&dat_path, DAT).unwrap();
        let source = dir.path().join("source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("game-usa.sfc"), b"abc").unwrap();
        std::fs::write(source.join("stray.bin"), b"not in the dat").unwrap();
        let inputs = ImportInputs {
            source,
            dat_path,
            system: "snes".to_string(),
            library: dir.path().join("library"),
            group: "custom".to_string(),
            mode,
            post: crm_fs::execute::PostProcess::default(),
        };
        (dir, inputs)
    }

    #[test]
    fn preview_counts_writes_and_skips_without_writing() {
        let (_dir, inputs) = fixture(SourceMode::Copy);
        let library = inputs.library.clone();
        let preview = run_preview(inputs).unwrap();
        assert_eq!(preview.writes, 1);
        assert_eq!(preview.skips, 1);
        assert_eq!(preview.bytes, 3);
        assert_eq!(preview.releasing, 0);
        assert!(!library.exists(), "preview must not create the library");
    }

    #[test]
    fn apply_commits_and_reports() {
        let (_dir, inputs) = fixture(SourceMode::Copy);
        let preview = run_preview(inputs.clone()).unwrap();
        let report = run_apply(inputs.clone(), preview.plan).unwrap();
        assert_eq!(report.committed, 1);
        assert_eq!(report.released, 0);
        assert!(report.failed.is_empty());
        assert!(inputs.library.join("snes/game-usa.sfc").exists());
        assert!(report.journal.exists());
    }

    #[test]
    fn move_preview_flags_releasing_and_apply_releases_source() {
        let (_dir, inputs) = fixture(SourceMode::Move);
        let source_file = inputs.source.join("game-usa.sfc");
        let preview = run_preview(inputs.clone()).unwrap();
        assert_eq!(preview.releasing, 1);
        let report = run_apply(inputs, preview.plan).unwrap();
        assert_eq!(report.committed, 1);
        assert_eq!(report.released, 1);
        assert!(!source_file.exists(), "move must release the source");
    }

    #[test]
    fn missing_dat_is_an_error() {
        let (_dir, mut inputs) = fixture(SourceMode::Copy);
        inputs.dat_path = inputs.dat_path.with_file_name("nope.dat");
        let err = run_preview(inputs).unwrap_err();
        assert!(err.contains("nope.dat"), "{err}");
    }
}
