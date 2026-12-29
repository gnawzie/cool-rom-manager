//! Phase 4: Convert, DATs and Art screens.
//!
//! Each mirrors its CLI command: Convert shells out through
//! `crm-convert` (tool from the override field, else PATH — the
//! `[convert]` config lookup is phase 5 settings work); DATs calls
//! `crm_providers::fetch`; Art calls `crm_providers::art::fetch_art`
//! over a DAT's entry names. All three are network- or tool-bound
//! jobs, so they run through `Task::perform` like the other screens.

use std::path::{Path, PathBuf};

use iced::widget::{button, column, pick_list, row, scrollable, text, text_input, toggler};
use iced::{Element, Length, Task};

use crate::import::load_dat;

// ---------------------------------------------------------------------
// Convert
// ---------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ConvertState {
    pub source: String,
    pub dest: String,
    pub target: String,
    pub kind: String,
    pub tool: String,
    pub running: bool,
    pub output: Option<PathBuf>,
    pub error: Option<String>,
}

impl Default for ConvertState {
    fn default() -> Self {
        ConvertState {
            source: String::new(),
            dest: String::new(),
            target: "chd".to_string(),
            kind: "auto".to_string(),
            tool: String::new(),
            running: false,
            output: None,
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ConvertMessage {
    SourceChanged(String),
    DestChanged(String),
    TargetChanged(String),
    KindChanged(String),
    ToolChanged(String),
    Run,
    Done(Result<PathBuf, String>),
}

pub fn convert_update(state: &mut ConvertState, message: ConvertMessage) -> Task<ConvertMessage> {
    match message {
        ConvertMessage::SourceChanged(value) => {
            state.source = value;
            state.output = None;
            Task::none()
        }
        ConvertMessage::DestChanged(value) => {
            state.dest = value;
            state.output = None;
            Task::none()
        }
        ConvertMessage::TargetChanged(value) => {
            state.target = value;
            state.output = None;
            Task::none()
        }
        ConvertMessage::KindChanged(value) => {
            state.kind = value;
            state.output = None;
            Task::none()
        }
        ConvertMessage::ToolChanged(value) => {
            state.tool = value;
            state.output = None;
            Task::none()
        }
        ConvertMessage::Run => {
            if state.running {
                return Task::none();
            }
            if state.source.trim().is_empty() || state.dest.trim().is_empty() {
                state.error = Some("Source and destination paths are required.".into());
                return Task::none();
            }
            let inputs = (
                state.source.clone(),
                state.dest.clone(),
                state.target.clone(),
                state.kind.clone(),
                state.tool.clone(),
            );
            state.running = true;
            state.output = None;
            state.error = None;
            Task::perform(async move { run_convert(inputs) }, ConvertMessage::Done)
        }
        ConvertMessage::Done(result) => {
            state.running = false;
            match result {
                Ok(output) => {
                    state.output = Some(output);
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            }
            Task::none()
        }
    }
}

pub fn convert_view(state: &ConvertState) -> Element<'_, ConvertMessage> {
    let controls = column![
        row![
            text_input("Source image (e.g. game.iso)", &state.source)
                .on_input(ConvertMessage::SourceChanged)
                .width(Length::Fill),
            text_input("Destination (e.g. game.chd)", &state.dest)
                .on_input(ConvertMessage::DestChanged)
                .width(Length::Fill),
        ]
        .spacing(12),
        row![
            pick_list(
                vec!["chd".to_string(), "rvz".to_string()],
                Some(state.target.clone()),
                ConvertMessage::TargetChanged,
            ),
            pick_list(
                vec![
                    "auto".to_string(),
                    "cd".to_string(),
                    "dvd".to_string(),
                    "raw".to_string()
                ],
                Some(state.kind.clone()),
                ConvertMessage::KindChanged,
            ),
            text_input("Tool path (optional, else PATH)", &state.tool)
                .on_input(ConvertMessage::ToolChanged)
                .width(Length::Fill),
        ]
        .spacing(12),
        button(text(if state.running {
            "Converting…"
        } else {
            "Convert"
        }))
        .on_press(ConvertMessage::Run),
    ]
    .spacing(12);

    let mut body: Vec<Element<'_, ConvertMessage>> = vec![
        text("Convert").size(28).into(),
        text("CHD via chdman, RVZ via dolphin-tool. The source is left untouched; lossy formats are refused.").into(),
        controls.into(),
    ];
    if let Some(output) = &state.output {
        body.push(
            text(format!("Converted -> {}", output.display()))
                .size(16)
                .into(),
        );
    }
    if let Some(error) = &state.error {
        body.push(text(format!("Error: {error}")).size(16).into());
    }
    column(body).spacing(12).into()
}

fn run_convert(inputs: (String, String, String, String, String)) -> Result<PathBuf, String> {
    let (source, dest, target_name, kind_name, tool_override) = inputs;
    let source = Path::new(source.trim());
    if !source.is_file() {
        return Err(format!("{} is not a file", source.display()));
    }
    let target = crm_convert::Target::parse(&target_name)
        .ok_or_else(|| format!("unknown target {target_name:?} (chd or rvz)"))?;
    let kind = match kind_name.trim().to_ascii_lowercase().as_str() {
        "auto" => crm_convert::ChdKind::for_path(source),
        other => crm_convert::ChdKind::parse(other)
            .ok_or_else(|| format!("unknown kind {other:?} (auto, cd, dvd, raw)"))?,
    };
    let configured = if tool_override.trim().is_empty() {
        None
    } else {
        Some(PathBuf::from(tool_override.trim()))
    };
    let tool = crm_convert::find_tool(target.tool_name(), configured.as_deref()).ok_or_else(
        || {
            format!(
                "{} not found (looked in the override path, then PATH) — install it or set [convert] in the config",
                target.tool_name()
            )
        },
    )?;
    crm_convert::convert(
        source,
        Path::new(dest.trim()),
        target,
        kind,
        &tool,
        &std::env::temp_dir(),
    )
}

// ---------------------------------------------------------------------
// DATs
// ---------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct DatsState {
    pub source_kind: String,
    pub code: String,
    pub dat_dir: String,
    pub running: bool,
    pub report: Option<crm_providers::FetchReport>,
    pub error: Option<String>,
}

impl Default for DatsState {
    fn default() -> Self {
        DatsState {
            source_kind: "redump".to_string(),
            code: String::new(),
            dat_dir: String::new(),
            running: false,
            report: None,
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum DatsMessage {
    SourceKindChanged(String),
    CodeChanged(String),
    DatDirChanged(String),
    Run,
    Done(Result<crm_providers::FetchReport, String>),
}

pub fn dats_update(state: &mut DatsState, message: DatsMessage) -> Task<DatsMessage> {
    match message {
        DatsMessage::SourceKindChanged(value) => {
            state.source_kind = value;
            state.report = None;
            Task::none()
        }
        DatsMessage::CodeChanged(value) => {
            state.code = value;
            state.report = None;
            Task::none()
        }
        DatsMessage::DatDirChanged(value) => {
            state.dat_dir = value;
            state.report = None;
            Task::none()
        }
        DatsMessage::Run => {
            if state.running {
                return Task::none();
            }
            if state.code.trim().is_empty() || state.dat_dir.trim().is_empty() {
                state.error = Some("Source code/name and DAT directory are required.".into());
                return Task::none();
            }
            let inputs = (
                state.source_kind.clone(),
                state.code.clone(),
                state.dat_dir.clone(),
            );
            state.running = true;
            state.report = None;
            state.error = None;
            Task::perform(async move { run_dat_fetch(inputs) }, DatsMessage::Done)
        }
        DatsMessage::Done(result) => {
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

pub fn dats_view(state: &DatsState) -> Element<'_, DatsMessage> {
    let controls = column![
        row![
            pick_list(
                vec!["redump".to_string(), "libretro".to_string()],
                Some(state.source_kind.clone()),
                DatsMessage::SourceKindChanged,
            ),
            text_input(
                if state.source_kind == "redump" {
                    "Redump code (e.g. segacd)"
                } else {
                    "Official system name (e.g. Atari - 2600)"
                },
                &state.code,
            )
            .on_input(DatsMessage::CodeChanged)
            .width(Length::Fill),
        ]
        .spacing(12),
        row![
            text_input("DAT directory", &state.dat_dir)
                .on_input(DatsMessage::DatDirChanged)
                .width(Length::Fill),
            button(text(if state.running {
                "Fetching…"
            } else {
                "Fetch DAT"
            }))
            .on_press(DatsMessage::Run),
        ]
        .spacing(12),
    ]
    .spacing(12);

    let mut body: Vec<Element<'_, DatsMessage>> = vec![
        text("DATs").size(28).into(),
        text("Download a DAT from Redump or the libretro-database mirror. A fetched DAT is parsed before install; a stale one is refused.").into(),
        controls.into(),
    ];
    if let Some(report) = &state.report {
        body.push(
            text(format!(
                "Installed {} ({} releases{})",
                report.installed.display(),
                report.releases,
                report
                    .version
                    .as_deref()
                    .map(|v| format!(", version {v}"))
                    .unwrap_or_default()
            ))
            .size(16)
            .into(),
        );
        if let Some(previous) = &report.previous {
            body.push(text(format!("  previous kept as {}", previous.display())).into());
        }
    }
    if let Some(error) = &state.error {
        body.push(text(format!("Error: {error}")).size(16).into());
    }
    column(body).spacing(12).into()
}

fn run_dat_fetch(inputs: (String, String, String)) -> Result<crm_providers::FetchReport, String> {
    let (kind, code, dat_dir) = inputs;
    let source = match kind.trim() {
        "libretro" => crm_providers::Source::Libretro {
            official_name: code.trim().to_string(),
        },
        _ => crm_providers::Source::Redump {
            code: code.trim().to_string(),
        },
    };
    let scratch = std::env::temp_dir().join("crm-dat-update");
    crm_providers::fetch(&source, Path::new(dat_dir.trim()), &scratch)
}

// ---------------------------------------------------------------------
// Art
// ---------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ArtState {
    pub system: String,
    pub dat_path: String,
    pub group: String,
    pub library: String,
    pub boxart: bool,
    pub logo: bool,
    pub screenshot: bool,
    pub title: bool,
    pub running: bool,
    pub report: Option<crm_providers::art::ArtReport>,
    pub error: Option<String>,
}

impl Default for ArtState {
    fn default() -> Self {
        ArtState {
            system: String::new(),
            dat_path: String::new(),
            group: "custom".to_string(),
            library: String::new(),
            boxart: true,
            logo: false,
            screenshot: false,
            title: false,
            running: false,
            report: None,
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum ArtMessage {
    SystemChanged(String),
    DatChanged(String),
    GroupChanged(String),
    LibraryChanged(String),
    Boxart(bool),
    Logo(bool),
    Screenshot(bool),
    Title(bool),
    Run,
    Done(Result<crm_providers::art::ArtReport, String>),
}

pub fn art_update(state: &mut ArtState, message: ArtMessage) -> Task<ArtMessage> {
    let invalidate = |state: &mut ArtState| {
        state.report = None;
    };
    match message {
        ArtMessage::SystemChanged(value) => {
            state.system = value;
            invalidate(state);
            Task::none()
        }
        ArtMessage::DatChanged(value) => {
            state.dat_path = value;
            invalidate(state);
            Task::none()
        }
        ArtMessage::GroupChanged(value) => {
            state.group = value;
            invalidate(state);
            Task::none()
        }
        ArtMessage::LibraryChanged(value) => {
            state.library = value;
            invalidate(state);
            Task::none()
        }
        ArtMessage::Boxart(value) => {
            state.boxart = value;
            invalidate(state);
            Task::none()
        }
        ArtMessage::Logo(value) => {
            state.logo = value;
            invalidate(state);
            Task::none()
        }
        ArtMessage::Screenshot(value) => {
            state.screenshot = value;
            invalidate(state);
            Task::none()
        }
        ArtMessage::Title(value) => {
            state.title = value;
            invalidate(state);
            Task::none()
        }
        ArtMessage::Run => {
            if state.running {
                return Task::none();
            }
            let kinds: Vec<crm_providers::art::ArtKind> = [
                (state.boxart, crm_providers::art::ArtKind::Boxart),
                (state.logo, crm_providers::art::ArtKind::Logo),
                (state.screenshot, crm_providers::art::ArtKind::Screenshot),
                (state.title, crm_providers::art::ArtKind::Title),
            ]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, kind)| kind)
            .collect();
            if state.system.trim().is_empty()
                || state.dat_path.trim().is_empty()
                || kinds.is_empty()
            {
                state.error =
                    Some("System, DAT path and at least one artwork kind are required.".into());
                return Task::none();
            }
            let inputs = (
                state.system.clone(),
                state.dat_path.clone(),
                state.group.clone(),
                state.library.clone(),
                kinds,
            );
            state.running = true;
            state.report = None;
            state.error = None;
            Task::perform(async move { run_art_fetch(inputs) }, ArtMessage::Done)
        }
        ArtMessage::Done(result) => {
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

pub fn art_view(state: &ArtState) -> Element<'_, ArtMessage> {
    let controls = column![
        row![
            text_input(
                "Official system name (e.g. Nintendo - Super Nintendo Entertainment System)",
                &state.system
            )
            .on_input(ArtMessage::SystemChanged)
            .width(Length::Fill),
            text_input("Path to a DAT file", &state.dat_path)
                .on_input(ArtMessage::DatChanged)
                .width(Length::Fill),
        ]
        .spacing(12),
        row![
            text_input("Library folder", &state.library)
                .on_input(ArtMessage::LibraryChanged)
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
                ArtMessage::GroupChanged,
            ),
        ]
        .spacing(12),
        row![
            toggler(state.boxart)
                .label("Boxarts")
                .on_toggle(ArtMessage::Boxart),
            toggler(state.logo)
                .label("Logos")
                .on_toggle(ArtMessage::Logo),
            toggler(state.screenshot)
                .label("Screenshots")
                .on_toggle(ArtMessage::Screenshot),
            toggler(state.title)
                .label("Titles")
                .on_toggle(ArtMessage::Title),
            button(text(if state.running {
                "Fetching…"
            } else {
                "Fetch art"
            }))
            .on_press(ArtMessage::Run),
        ]
        .spacing(12),
    ]
    .spacing(12);

    let mut body: Vec<Element<'_, ArtMessage>> = vec![
        text("Art").size(28).into(),
        text("Fetch artwork for a DAT's entries from libretro-thumbnails, into <library>/<system>/artwork/.").into(),
        controls.into(),
    ];
    if let Some(report) = &state.report {
        body.push(
            text(format!(
                "{} fetched, {} cached, {} missing",
                report.fetched.len(),
                report.cached.len(),
                report.missing.len()
            ))
            .size(16)
            .into(),
        );
        let fetched: Vec<Element<'_, ArtMessage>> = report
            .fetched
            .iter()
            .take(50)
            .map(|f| text(format!("  {} ({:?})", f.path.display(), f.kind)).into())
            .collect();
        if !fetched.is_empty() {
            body.push(
                scrollable(column(fetched).spacing(2))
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

fn run_art_fetch(
    inputs: (
        String,
        String,
        String,
        String,
        Vec<crm_providers::art::ArtKind>,
    ),
) -> Result<crm_providers::art::ArtReport, String> {
    let (system, dat_path, group, library, kinds) = inputs;
    let parsed = load_dat(Path::new(dat_path.trim()), &group)?;
    let names: Vec<String> = parsed.releases.iter().map(|r| r.name.clone()).collect();
    let art_dir = if library.trim().is_empty() {
        PathBuf::from(".").join(slug(&system)).join("artwork")
    } else {
        PathBuf::from(library.trim())
            .join(slug(&system))
            .join("artwork")
    };
    let repo = crm_providers::art::repo_for(system.trim());
    crm_providers::art::fetch_art(&repo, &names, &kinds, &art_dir)
}

/// Lowercase, non-alphanumeric -> `-`, collapsed — the library folder
/// name for a system (mirrors `crm art fetch`).
fn slug(system: &str) -> String {
    system
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_normalises_system_names() {
        assert_eq!(
            slug("Nintendo - Super Nintendo Entertainment System"),
            "nintendo-super-nintendo-entertainment-system"
        );
        assert_eq!(slug("Atari -- 2600!"), "atari-2600");
        assert_eq!(slug(""), "");
    }

    #[test]
    fn convert_rejects_missing_source_before_tool_lookup() {
        let err = run_convert((
            "/tmp/definitely-missing-crm-gui.iso".into(),
            "/tmp/out.chd".into(),
            "chd".into(),
            "auto".into(),
            String::new(),
        ))
        .unwrap_err();
        assert!(err.contains("is not a file"), "{err}");
    }

    #[test]
    fn convert_rejects_unknown_target_and_kind() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("game.iso");
        std::fs::write(&src, b"x").unwrap();
        let err = run_convert((
            src.to_string_lossy().into_owned(),
            dir.path().join("out.chd").to_string_lossy().into_owned(),
            "zip".into(),
            "auto".into(),
            String::new(),
        ))
        .unwrap_err();
        assert!(err.contains("unknown target"), "{err}");
        let err = run_convert((
            src.to_string_lossy().into_owned(),
            dir.path().join("out.chd").to_string_lossy().into_owned(),
            "chd".into(),
            "tape".into(),
            String::new(),
        ))
        .unwrap_err();
        assert!(err.contains("unknown kind"), "{err}");
    }
}
