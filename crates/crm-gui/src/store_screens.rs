//! Phase 3: Verify, Merge and Export screens.
//!
//! Each mirrors its CLI command (crates/crm-cli/src/commands.rs):
//! load the primary (and optional legacy) DAT, collect the system's
//! library directory, then hand off to `crm-store`. Verify is
//! read-only; Merge and Export write, so they preview first
//! (dry run) and apply the same inputs afterwards — editing any input
//! invalidates the preview, as in the Import workbench.

use std::path::Path;

use iced::widget::{button, column, pick_list, row, scrollable, text, text_input, toggler};
use iced::{Element, Length, Task};

use crm_core::dat::Dat;
use crm_core::naming::{Lang, Region};
use crm_core::plan::Layout;
use crm_identify::Collected;
use crm_store::export::{Filter, Preferences};
use crm_store::verify::VerifyReport;

use crate::import::load_dat;

/// Load primary and optional legacy DATs, annotating both so parsed
/// names (bad-dump flags, titles) are available.
fn load_pair(dat_path: &str, group: &str, legacy_path: &str) -> Result<(Dat, Option<Dat>), String> {
    let mut primary = load_dat(Path::new(dat_path.trim()), group)?;
    crm_dat::annotate(&mut primary);
    let legacy = if legacy_path.trim().is_empty() {
        None
    } else {
        let mut legacy = load_dat(Path::new(legacy_path.trim()), group)?;
        crm_dat::annotate(&mut legacy);
        Some(legacy)
    };
    Ok((primary, legacy))
}

fn collect_system(library: &str, system: &str) -> Result<Collected, String> {
    let layout = Layout::new(library.trim(), system.trim());
    let system_dir = layout.system_dir();
    if !system_dir.is_dir() {
        return Err(format!(
            "no library directory for system {:?}: {} (import first?)",
            system.trim(),
            system_dir.display()
        ));
    }
    crm_identify::collect(&system_dir, &crm_identify::Options::default())
        .map_err(|e| format!("collecting {}: {e}", system_dir.display()))
}

fn require(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn capped<T: Clone>(items: &[T], cap: usize) -> Vec<T> {
    items.iter().take(cap).cloned().collect()
}

// ---------------------------------------------------------------------
// Verify
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct VerifyState {
    pub dat_path: String,
    pub legacy_path: String,
    pub system: String,
    pub library: String,
    pub group: String,
    pub running: bool,
    pub report: Option<VerifyReport>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum VerifyMessage {
    DatChanged(String),
    LegacyChanged(String),
    SystemChanged(String),
    LibraryChanged(String),
    GroupChanged(String),
    Run,
    Done(Result<VerifyReport, String>),
}

pub fn verify_update(state: &mut VerifyState, message: VerifyMessage) -> Task<VerifyMessage> {
    match message {
        VerifyMessage::DatChanged(value) => {
            state.dat_path = value;
            state.report = None;
            Task::none()
        }
        VerifyMessage::LegacyChanged(value) => {
            state.legacy_path = value;
            state.report = None;
            Task::none()
        }
        VerifyMessage::SystemChanged(value) => {
            state.system = value;
            state.report = None;
            Task::none()
        }
        VerifyMessage::LibraryChanged(value) => {
            state.library = value;
            state.report = None;
            Task::none()
        }
        VerifyMessage::GroupChanged(value) => {
            state.group = value;
            state.report = None;
            Task::none()
        }
        VerifyMessage::Run => {
            if state.running {
                return Task::none();
            }
            let inputs = (
                state.dat_path.clone(),
                state.group.clone(),
                state.legacy_path.clone(),
                state.library.clone(),
                state.system.clone(),
            );
            if inputs.0.trim().is_empty()
                || inputs.3.trim().is_empty()
                || inputs.4.trim().is_empty()
            {
                state.error = Some("DAT, system and library paths are required.".into());
                return Task::none();
            }
            state.running = true;
            state.report = None;
            state.error = None;
            Task::perform(
                async move { run_verify(inputs.0, inputs.1, inputs.2, inputs.3, inputs.4) },
                VerifyMessage::Done,
            )
        }
        VerifyMessage::Done(result) => {
            state.running = false;
            match result {
                Ok(report) => {
                    state.report = Some(report);
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            }
            Task::none()
        }
    }
}

pub fn verify_view(state: &VerifyState) -> Element<'_, VerifyMessage> {
    let controls = column![
        row![
            text_input("Path to a DAT file", &state.dat_path)
                .on_input(VerifyMessage::DatChanged)
                .width(Length::Fill),
            text_input("Legacy DAT (optional, e.g. GoodTools)", &state.legacy_path)
                .on_input(VerifyMessage::LegacyChanged)
                .width(Length::Fill),
        ]
        .spacing(12),
        row![
            text_input("System name (e.g. snes)", &state.system)
                .on_input(VerifyMessage::SystemChanged)
                .width(Length::Fixed(260.0)),
            text_input("Library folder", &state.library)
                .on_input(VerifyMessage::LibraryChanged)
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
                VerifyMessage::GroupChanged,
            ),
            button(text(if state.running {
                "Verifying…"
            } else {
                "Verify"
            }))
            .on_press(VerifyMessage::Run),
        ]
        .spacing(12),
    ]
    .spacing(12);

    let mut body: Vec<Element<'_, VerifyMessage>> = vec![
        text("Verify library").size(28).into(),
        text("Re-hash the system's library and re-match it against the DAT. Read-only.").into(),
        controls.into(),
    ];
    if let Some(report) = &state.report {
        body.push(
            text(format!(
                "{} ok, {} legacy-only, {} mismatched, {} unknown, {} missing, {} hash errors — {}",
                report.ok,
                report.legacy_only,
                report.mismatched.len(),
                report.unknown.len(),
                report.missing.len(),
                report.errors.len(),
                if report.is_clean() {
                    "clean"
                } else {
                    "problems found"
                }
            ))
            .size(18)
            .into(),
        );
        let mut details: Vec<Element<'_, VerifyMessage>> = Vec::new();
        for m in capped(&report.mismatched, 50) {
            details.push(text(format!("! {} (named {})", m.path.display(), m.claimed)).into());
        }
        for path in capped(&report.unknown, 50) {
            details.push(text(format!("? {}", path.display())).into());
        }
        for release in capped(&report.missing, 50) {
            details.push(text(format!("- missing: {}", release.name)).into());
        }
        for path in capped(&report.errors, 50) {
            details.push(text(format!("! cannot hash {}", path.display())).into());
        }
        if !details.is_empty() {
            body.push(
                scrollable(column(details).spacing(2))
                    .height(Length::Fixed(280.0))
                    .into(),
            );
        }
    }
    if let Some(error) = &state.error {
        body.push(text(format!("Error: {error}")).size(16).into());
    }
    column(body).spacing(12).into()
}

pub fn run_verify(
    dat_path: String,
    group: String,
    legacy_path: String,
    library: String,
    system: String,
) -> Result<VerifyReport, String> {
    let (primary, legacy) = load_pair(&dat_path, &group, &legacy_path)?;
    let collected = collect_system(&library, &system)?;
    let mut report = crm_store::verify::verify(&collected.identified, &primary, legacy.as_ref());
    report.errors = collected.errors;
    Ok(report)
}

// ---------------------------------------------------------------------
// Merge
// ---------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct MergeState {
    pub dat_path: String,
    pub legacy_path: String,
    pub system: String,
    pub library: String,
    pub group: String,
    pub previewing: bool,
    pub applying: bool,
    pub preview: Option<crm_store::merge::MergeReport>,
    pub report: Option<crm_store::merge::MergeReport>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum MergeMessage {
    DatChanged(String),
    LegacyChanged(String),
    SystemChanged(String),
    LibraryChanged(String),
    GroupChanged(String),
    Preview,
    PreviewDone(Result<crm_store::merge::MergeReport, String>),
    Apply,
    ApplyDone(Result<crm_store::merge::MergeReport, String>),
}

type MergeInputs = (String, String, String, String, String);

impl MergeState {
    fn inputs(&self) -> Option<MergeInputs> {
        Some((
            require(&self.dat_path)?.to_string(),
            self.group.clone(),
            self.legacy_path.clone(),
            require(&self.library)?.to_string(),
            require(&self.system)?.to_string(),
        ))
    }
}

pub fn merge_update(state: &mut MergeState, message: MergeMessage) -> Task<MergeMessage> {
    match message {
        MergeMessage::DatChanged(value) => {
            state.dat_path = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        MergeMessage::LegacyChanged(value) => {
            state.legacy_path = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        MergeMessage::SystemChanged(value) => {
            state.system = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        MergeMessage::LibraryChanged(value) => {
            state.library = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        MergeMessage::GroupChanged(value) => {
            state.group = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        MergeMessage::Preview => {
            if state.previewing || state.applying {
                return Task::none();
            }
            let Some(inputs) = state.inputs() else {
                state.error = Some("DAT, system and library paths are required.".into());
                return Task::none();
            };
            state.previewing = true;
            state.preview = None;
            state.report = None;
            state.error = None;
            Task::perform(
                async move { run_merge(inputs, true) },
                MergeMessage::PreviewDone,
            )
        }
        MergeMessage::PreviewDone(result) => {
            state.previewing = false;
            match result {
                Ok(preview) => {
                    state.preview = Some(preview);
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            }
            Task::none()
        }
        MergeMessage::Apply => {
            if state.applying || state.preview.is_none() {
                return Task::none();
            }
            let Some(inputs) = state.inputs() else {
                return Task::none();
            };
            state.applying = true;
            state.report = None;
            state.error = None;
            Task::perform(
                async move { run_merge(inputs, false) },
                MergeMessage::ApplyDone,
            )
        }
        MergeMessage::ApplyDone(result) => {
            state.applying = false;
            match result {
                Ok(report) => {
                    state.report = Some(report);
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            }
            Task::none()
        }
    }
}

pub fn merge_view(state: &MergeState) -> Element<'_, MergeMessage> {
    let controls = column![
        row![
            text_input("Path to a DAT file", &state.dat_path)
                .on_input(MergeMessage::DatChanged)
                .width(Length::Fill),
            text_input("Legacy DAT (optional)", &state.legacy_path)
                .on_input(MergeMessage::LegacyChanged)
                .width(Length::Fill),
        ]
        .spacing(12),
        row![
            text_input("System name (e.g. snes)", &state.system)
                .on_input(MergeMessage::SystemChanged)
                .width(Length::Fixed(260.0)),
            text_input("Library folder", &state.library)
                .on_input(MergeMessage::LibraryChanged)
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
                MergeMessage::GroupChanged,
            ),
            button(text(if state.previewing {
                "Previewing…"
            } else {
                "Preview"
            }))
            .on_press(MergeMessage::Preview),
        ]
        .spacing(12),
    ]
    .spacing(12);

    let mut body: Vec<Element<'_, MergeMessage>> = vec![
        text("Merge groups").size(28).into(),
        text("Repack multi-version titles into one <title>.zip each; originals go to quarantine, never deletion.").into(),
        controls.into(),
    ];
    if let Some(preview) = &state.preview {
        body.push(
            text(format!(
                "Preview: {} container(s), {} singleton(s) left loose, {} original(s) would be quarantined",
                preview.merged.len(),
                preview.singletons,
                preview.quarantined.len()
            ))
            .size(18)
            .into(),
        );
        body.push(
            button(text(if state.applying {
                "Applying…"
            } else {
                "Apply merge"
            }))
            .on_press(MergeMessage::Apply)
            .into(),
        );
    }
    if let Some(report) = &state.report {
        body.push(
            text(format!(
                "Done: {} container(s), {} singleton(s) left loose, {} quarantined",
                report.merged.len(),
                report.singletons,
                report.quarantined.len()
            ))
            .size(18)
            .into(),
        );
        for path in capped(&report.merged, 50) {
            body.push(text(format!("  merged -> {}", path.display())).into());
        }
    }
    if let Some(error) = &state.error {
        body.push(text(format!("Error: {error}")).size(16).into());
    }
    column(body).spacing(12).into()
}

fn run_merge(inputs: MergeInputs, dry_run: bool) -> Result<crm_store::merge::MergeReport, String> {
    let (dat_path, group, legacy_path, library, system) = inputs;
    let (primary, legacy) = load_pair(&dat_path, &group, &legacy_path)?;
    let collected = collect_system(&library, &system)?;
    crm_store::merge::merge_system(
        &collected,
        &primary,
        legacy.as_ref(),
        Path::new(library.trim()),
        dry_run,
    )
    .map_err(|e| format!("merge: {e}"))
}

// ---------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ExportState {
    pub dat_path: String,
    pub legacy_path: String,
    pub system: String,
    pub library: String,
    pub dest: String,
    pub group: String,
    pub regions: String,
    pub langs: String,
    pub trusted_only: bool,
    pub include_bios: bool,
    pub goodtools: bool,
    pub previewing: bool,
    pub applying: bool,
    pub preview: Option<crm_store::export::ExportReport>,
    pub report: Option<crm_store::export::ExportReport>,
    pub error: Option<String>,
}

impl Default for ExportState {
    fn default() -> Self {
        ExportState {
            dat_path: String::new(),
            legacy_path: String::new(),
            system: String::new(),
            library: String::new(),
            dest: String::new(),
            group: "custom".to_string(),
            regions: String::new(),
            langs: String::new(),
            trusted_only: false,
            include_bios: false,
            goodtools: false,
            previewing: false,
            applying: false,
            preview: None,
            report: None,
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ExportMessage {
    DatChanged(String),
    LegacyChanged(String),
    SystemChanged(String),
    LibraryChanged(String),
    DestChanged(String),
    GroupChanged(String),
    RegionsChanged(String),
    LangsChanged(String),
    TrustedOnly(bool),
    IncludeBios(bool),
    GoodTools(bool),
    Preview,
    PreviewDone(Result<crm_store::export::ExportReport, String>),
    Apply,
    ApplyDone(Result<crm_store::export::ExportReport, String>),
}

type ExportInputs = (String, String, String, String, String, String, Filter);

impl ExportState {
    fn inputs(&self) -> Option<ExportInputs> {
        let parse_list = |v: &str| -> Vec<String> {
            v.split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect()
        };
        Some((
            require(&self.dat_path)?.to_string(),
            self.group.clone(),
            self.legacy_path.clone(),
            require(&self.library)?.to_string(),
            require(&self.system)?.to_string(),
            require(&self.dest)?.to_string(),
            Filter {
                regions: parse_list(&self.regions)
                    .iter()
                    .map(|r| Region::parse(r))
                    .collect(),
                langs: parse_list(&self.langs)
                    .iter()
                    .filter_map(|l| Lang::parse(l))
                    .collect(),
                exclude: Vec::new(),
                include_bios: self.include_bios,
                trusted_only: self.trusted_only,
                goodtools: self.goodtools,
            },
        ))
    }
}

pub fn export_update(state: &mut ExportState, message: ExportMessage) -> Task<ExportMessage> {
    match message {
        ExportMessage::DatChanged(value) => {
            state.dat_path = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        ExportMessage::LegacyChanged(value) => {
            state.legacy_path = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        ExportMessage::SystemChanged(value) => {
            state.system = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        ExportMessage::LibraryChanged(value) => {
            state.library = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        ExportMessage::DestChanged(value) => {
            state.dest = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        ExportMessage::GroupChanged(value) => {
            state.group = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        ExportMessage::RegionsChanged(value) => {
            state.regions = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        ExportMessage::LangsChanged(value) => {
            state.langs = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        ExportMessage::TrustedOnly(value) => {
            state.trusted_only = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        ExportMessage::IncludeBios(value) => {
            state.include_bios = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        ExportMessage::GoodTools(value) => {
            state.goodtools = value;
            state.preview = None;
            state.report = None;
            Task::none()
        }
        ExportMessage::Preview => {
            if state.previewing || state.applying {
                return Task::none();
            }
            let Some(inputs) = state.inputs() else {
                state.error = Some("DAT, system, library and destination are required.".into());
                return Task::none();
            };
            state.previewing = true;
            state.preview = None;
            state.report = None;
            state.error = None;
            Task::perform(
                async move { run_export(inputs, true) },
                ExportMessage::PreviewDone,
            )
        }
        ExportMessage::PreviewDone(result) => {
            state.previewing = false;
            match result {
                Ok(preview) => {
                    state.preview = Some(preview);
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            }
            Task::none()
        }
        ExportMessage::Apply => {
            if state.applying || state.preview.is_none() {
                return Task::none();
            }
            let Some(inputs) = state.inputs() else {
                return Task::none();
            };
            state.applying = true;
            state.report = None;
            state.error = None;
            Task::perform(
                async move { run_export(inputs, false) },
                ExportMessage::ApplyDone,
            )
        }
        ExportMessage::ApplyDone(result) => {
            state.applying = false;
            match result {
                Ok(report) => {
                    state.report = Some(report);
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            }
            Task::none()
        }
    }
}

pub fn export_view(state: &ExportState) -> Element<'_, ExportMessage> {
    let controls = column![
        row![
            text_input("Path to a DAT file", &state.dat_path)
                .on_input(ExportMessage::DatChanged)
                .width(Length::Fill),
            text_input("Legacy DAT (optional)", &state.legacy_path)
                .on_input(ExportMessage::LegacyChanged)
                .width(Length::Fill),
        ]
        .spacing(12),
        row![
            text_input("System name (e.g. snes)", &state.system)
                .on_input(ExportMessage::SystemChanged)
                .width(Length::Fixed(260.0)),
            text_input("Library folder", &state.library)
                .on_input(ExportMessage::LibraryChanged)
                .width(Length::Fill),
        ]
        .spacing(12),
        row![
            text_input("Destination (must be new or empty)", &state.dest)
                .on_input(ExportMessage::DestChanged)
                .width(Length::Fill),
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
                ExportMessage::GroupChanged,
            ),
        ]
        .spacing(12),
        row![
            text_input(
                "Regions (comma-separated, e.g. USA, Europe)",
                &state.regions
            )
            .on_input(ExportMessage::RegionsChanged)
            .width(Length::Fill),
            text_input("Languages (comma-separated, e.g. en, fr)", &state.langs)
                .on_input(ExportMessage::LangsChanged)
                .width(Length::Fill),
        ]
        .spacing(12),
        row![
            toggler(state.trusted_only)
                .label("Trusted only")
                .on_toggle(ExportMessage::TrustedOnly),
            toggler(state.include_bios)
                .label("Include BIOS")
                .on_toggle(ExportMessage::IncludeBios),
            toggler(state.goodtools)
                .label("GoodTools tier")
                .on_toggle(ExportMessage::GoodTools),
            button(text(if state.previewing {
                "Previewing…"
            } else {
                "Preview"
            }))
            .on_press(ExportMessage::Preview),
        ]
        .spacing(12),
    ]
    .spacing(12);

    let mut body: Vec<Element<'_, ExportMessage>> = vec![
        text("Export").size(28).into(),
        text("Project one version per game into a fresh directory. Empty filters mean all.").into(),
        controls.into(),
    ];
    if let Some(preview) = &state.preview {
        body.push(
            text(format!(
                "Preview: {} file(s) would be written, {} title(s) skipped (no version matches)",
                preview.written.len(),
                preview.skipped.len()
            ))
            .size(18)
            .into(),
        );
        body.push(
            button(text(if state.applying {
                "Applying…"
            } else {
                "Apply export"
            }))
            .on_press(ExportMessage::Apply)
            .into(),
        );
    }
    if let Some(report) = &state.report {
        body.push(
            text(format!(
                "Done: {} file(s) written, {} title(s) skipped",
                report.written.len(),
                report.skipped.len()
            ))
            .size(18)
            .into(),
        );
        for path in capped(&report.written, 50) {
            body.push(text(format!("  {}", path.display())).into());
        }
    }
    if let Some(error) = &state.error {
        body.push(text(format!("Error: {error}")).size(16).into());
    }
    column(body).spacing(12).into()
}

fn run_export(
    inputs: ExportInputs,
    dry_run: bool,
) -> Result<crm_store::export::ExportReport, String> {
    let (dat_path, group, legacy_path, library, system, dest, filter) = inputs;
    let (primary, legacy) = load_pair(&dat_path, &group, &legacy_path)?;
    let collected = collect_system(&library, &system)?;
    crm_store::export::export(
        &collected,
        &primary,
        legacy.as_ref(),
        &filter,
        &Preferences::default(),
        Path::new(dest.trim()),
        dry_run,
    )
    .map_err(|e| format!("export: {e}"))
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

    fn fixture() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let dat_path = dir.path().join("test.dat");
        std::fs::write(&dat_path, DAT).unwrap();
        let library = dir.path().join("library");
        std::fs::create_dir_all(library.join("snes")).unwrap();
        (dir, dat_path, library)
    }

    #[test]
    fn verify_reports_ok_mismatch_unknown_and_missing() {
        let (_dir, dat_path, library) = fixture();
        let system_dir = library.join("snes");
        std::fs::write(system_dir.join("game-usa.sfc"), b"abc").unwrap();
        std::fs::write(system_dir.join("game-eu.sfc"), b"xyz").unwrap(); // right name, wrong bytes
        std::fs::write(system_dir.join("stray.bin"), b"not in the dat").unwrap();
        let report = run_verify(
            dat_path.to_string_lossy().into_owned(),
            "custom".into(),
            String::new(),
            library.to_string_lossy().into_owned(),
            "snes".into(),
        )
        .unwrap();
        assert_eq!(report.ok, 1);
        assert_eq!(report.mismatched.len(), 1);
        assert_eq!(report.mismatched[0].claimed, "game-eu.sfc");
        assert_eq!(report.unknown.len(), 1);
        assert_eq!(report.missing.len(), 1);
        assert!(!report.is_clean());
    }

    #[test]
    fn merge_preview_leaves_files_then_apply_quarantines_originals() {
        let (_dir, dat_path, library) = fixture();
        let system_dir = library.join("snes");
        std::fs::write(system_dir.join("game-usa.sfc"), b"abc").unwrap();
        std::fs::write(system_dir.join("game-eu.sfc"), b"hello").unwrap();
        let inputs = (
            dat_path.to_string_lossy().into_owned(),
            "custom".into(),
            String::new(),
            library.to_string_lossy().into_owned(),
            "snes".into(),
        );
        let preview = run_merge(inputs.clone(), true).unwrap();
        assert_eq!(
            preview.merged.len(),
            1,
            "both versions share the title Game"
        );
        assert!(
            system_dir.join("game-usa.sfc").exists(),
            "preview must not move files"
        );
        let report = run_merge(inputs, false).unwrap();
        assert_eq!(report.merged.len(), 1);
        assert_eq!(report.quarantined.len(), 2);
        assert!(!system_dir.join("game-usa.sfc").exists());
        assert!(report.merged[0].is_file());
    }

    #[test]
    fn export_preview_counts_then_apply_writes_one_per_title() {
        let (_dir, dat_path, library) = fixture();
        let system_dir = library.join("snes");
        std::fs::write(system_dir.join("game-usa.sfc"), b"abc").unwrap();
        std::fs::write(system_dir.join("game-eu.sfc"), b"hello").unwrap();
        let dest = library.join("../export-out");
        let inputs = (
            dat_path.to_string_lossy().into_owned(),
            "custom".into(),
            String::new(),
            library.to_string_lossy().into_owned(),
            "snes".into(),
            dest.to_string_lossy().into_owned(),
            Filter::default(),
        );
        let preview = run_export(inputs.clone(), true).unwrap();
        assert_eq!(preview.written.len(), 1, "1G1R picks one version of Game");
        assert!(!dest.exists(), "preview must not create the destination");
        let report = run_export(inputs, false).unwrap();
        assert_eq!(report.written.len(), 1);
        assert!(report.written[0].is_file());
    }

    #[test]
    fn export_refuses_non_empty_destination() {
        let (_dir, dat_path, library) = fixture();
        let dest = library.join("../busy");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("occupied.txt"), b"x").unwrap();
        let inputs = (
            dat_path.to_string_lossy().into_owned(),
            "custom".into(),
            String::new(),
            library.to_string_lossy().into_owned(),
            "snes".into(),
            dest.to_string_lossy().into_owned(),
            Filter::default(),
        );
        let err = run_export(inputs, false).unwrap_err();
        assert!(err.contains("not empty"), "{err}");
    }
}
