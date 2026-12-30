//! Phase 6: the Systems screen.
//!
//! Systems come from the config. Adding one records its id and DAT
//! selection; the system then appears in the listing. Right-clicking
//! a row opens a context menu: import ROMs from a directory (the
//! existing survey/prepare/apply pipeline, repack/rename/strip in
//! phase 6c), download images, or download metadata.

use std::path::{Path, PathBuf};

use iced::widget::{
    button, column, container, mouse_area, pick_list, row, scrollable, text, text_input,
};
use iced::{Element, Length, Task};

use crm_core::config::SourceMode;
use crm_core::config::{Config, GroupRef, SystemConfig};

use crate::import::{run_apply, run_preview, ImportInputs};

#[derive(Debug, Clone)]
pub struct SystemsState {
    pub path: String,
    pub config: Option<Config>,
    /// Directory holding the config (dats/ lives here).
    pub config_dir: PathBuf,
    pub menu_for: Option<String>,
    pub add_id: String,
    pub add_group: String,
    pub add_dat: String,
    pub add_display: String,
    pub import_dir: String,
    pub status: Option<String>,
    pub error: Option<String>,
    pub busy: bool,
}

impl Default for SystemsState {
    fn default() -> Self {
        SystemsState {
            path: "config.toml".to_string(),
            config: None,
            config_dir: PathBuf::from("."),
            menu_for: None,
            add_id: String::new(),
            add_group: "nointro".to_string(),
            add_dat: String::new(),
            add_display: String::new(),
            import_dir: String::new(),
            status: None,
            error: None,
            busy: false,
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum SystemsMessage {
    Reload,
    AddIdChanged(String),
    AddGroupChanged(String),
    AddDatChanged(String),
    AddDisplayChanged(String),
    AddSystem,
    RightClick(String),
    ImportDirChanged(String),
    StartImport,
    DownloadImages,
    DownloadMetadata,
    JobDone(Result<String, String>),
}

pub fn update(state: &mut SystemsState, message: SystemsMessage) -> Task<SystemsMessage> {
    match message {
        SystemsMessage::Reload => {
            state.load();
            Task::none()
        }
        SystemsMessage::AddIdChanged(value) => {
            state.add_id = value;
            Task::none()
        }
        SystemsMessage::AddGroupChanged(value) => {
            state.add_group = value;
            Task::none()
        }
        SystemsMessage::AddDatChanged(value) => {
            state.add_dat = value;
            Task::none()
        }
        SystemsMessage::AddDisplayChanged(value) => {
            state.add_display = value;
            Task::none()
        }
        SystemsMessage::AddSystem => {
            let id = state.add_id.trim().to_string();
            if id.is_empty() {
                state.error = Some("System id is required.".into());
                return Task::none();
            }
            let Some(config) = &mut state.config else {
                state.error = Some("No config loaded.".into());
                return Task::none();
            };
            config.systems.insert(
                id,
                SystemConfig {
                    primary: Some(GroupRef {
                        group: state.add_group.clone(),
                        dat: if state.add_dat.trim().is_empty() {
                            None
                        } else {
                            Some(state.add_dat.trim().to_string())
                        },
                    }),
                    display_name: if state.add_display.trim().is_empty() {
                        None
                    } else {
                        Some(state.add_display.trim().to_string())
                    },
                    ..Default::default()
                },
            );
            if let Err(e) = config.save(Path::new(&state.path)) {
                state.error = Some(e.to_string());
            } else {
                state.add_id.clear();
                state.add_dat.clear();
                state.add_display.clear();
                state.status = Some("System added.".into());
            }
            Task::none()
        }
        SystemsMessage::RightClick(id) => {
            state.menu_for = if state.menu_for.as_deref() == Some(id.as_str()) {
                None
            } else {
                Some(id)
            };
            Task::none()
        }
        SystemsMessage::ImportDirChanged(value) => {
            state.import_dir = value;
            Task::none()
        }
        SystemsMessage::StartImport => {
            let (Some(system), Some(config)) = (state.menu_for.clone(), &state.config) else {
                return Task::none();
            };
            let dir = state.import_dir.trim().to_string();
            if dir.is_empty() {
                state.error = Some("Pick a directory to import from.".into());
                return Task::none();
            }
            let (dat_path, group) = match config.dat_file(&state.config_dir.join("dats"), &system) {
                Ok(pair) => pair,
                Err(e) => {
                    state.error = Some(e.to_string());
                    return Task::none();
                }
            };
            let library = resolve(&state.config_dir, &config.general.library);
            state.busy = true;
            let inputs = ImportInputs {
                source: PathBuf::from(dir),
                dat_path,
                system,
                library,
                group,
                mode: SourceMode::Copy,
                post: crm_fs::execute::PostProcess {
                    archive_format: Some(config.general.archive_format.clone()),
                    autoconvert_chd: config.general.autoconvert_chd,
                },
            };
            Task::perform(
                async move {
                    let preview = run_preview(inputs.clone()).map_err(|e| e.to_string())?;
                    run_apply(inputs, preview.plan)
                        .map(|r| format!("Imported {} files.", r.committed))
                        .map_err(|e| e.to_string())
                },
                SystemsMessage::JobDone,
            )
        }
        SystemsMessage::DownloadImages => {
            let (Some(system), Some(config)) = (state.menu_for.clone(), &state.config) else {
                return Task::none();
            };
            let (dat_path, _group) = match config.dat_file(&state.config_dir.join("dats"), &system)
            {
                Ok(pair) => pair,
                Err(e) => {
                    state.error = Some(e.to_string());
                    return Task::none();
                }
            };
            let art_dir = state.config_dir.join("art").join(&system);
            state.busy = true;
            Task::perform(
                async move {
                    let dat = load_dat_names(&dat_path)?;
                    let report = crm_providers::art::fetch_art(
                        "libretro-thumbnails",
                        &dat,
                        &[
                            crm_providers::art::ArtKind::Boxart,
                            crm_providers::art::ArtKind::Logo,
                            crm_providers::art::ArtKind::Screenshot,
                            crm_providers::art::ArtKind::Title,
                        ],
                        &art_dir,
                    )
                    .map_err(|e| e.to_string())?;
                    Ok(format!(
                        "Fetched {} images ({} missing, {} cached).",
                        report.fetched.len(),
                        report.missing.len(),
                        report.cached.len()
                    ))
                },
                SystemsMessage::JobDone,
            )
        }
        SystemsMessage::DownloadMetadata => {
            let (Some(system), Some(config)) = (state.menu_for.clone(), &state.config) else {
                return Task::none();
            };
            let display = config
                .systems
                .get(&system)
                .and_then(|s| s.display_name.clone())
                .unwrap_or_else(|| system.clone());
            let dat_dir = state.config_dir.join("dats");
            state.busy = true;
            Task::perform(
                async move {
                    crm_providers::fetch_metadat(&display, &dat_dir)
                        .map(|report| format!("Fetched {} metadata DATs.", report.fetched.len()))
                        .map_err(|e| e.to_string())
                },
                SystemsMessage::JobDone,
            )
        }
        SystemsMessage::JobDone(result) => {
            state.busy = false;
            match result {
                Ok(msg) => {
                    state.status = Some(msg);
                    state.error = None;
                }
                Err(e) => state.error = Some(e),
            }
            Task::none()
        }
    }
}

impl SystemsState {
    pub fn load(&mut self) {
        match Config::load(Path::new(&self.path)) {
            Ok(config) => {
                self.config_dir = Path::new(&self.path)
                    .parent()
                    .map(|p| p.to_path_buf())
                    .unwrap_or_else(|| PathBuf::from("."));
                self.config = Some(config);
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
}

fn resolve(base: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

fn load_dat_names(dat_path: &Path) -> Result<Vec<String>, String> {
    let file = std::fs::File::open(dat_path).map_err(|e| format!("{}: {e}", dat_path.display()))?;
    let mut dat = crm_dat::load(file, crm_core::dat::DatGroup::NoIntro)
        .map_err(|e| format!("{}: {e}", dat_path.display()))?;
    crm_dat::annotate(&mut dat);
    Ok(dat.releases.iter().map(|r| r.name.clone()).collect())
}

pub fn view(state: &SystemsState) -> Element<'_, SystemsMessage> {
    let mut body: Vec<Element<'_, SystemsMessage>> = vec![
        text("Systems").size(24).into(),
        text(
            "Right-click a system for its context menu: import ROMs, download images or metadata.",
        )
        .size(13)
        .into(),
    ];

    if let Some(config) = &state.config {
        if config.systems.is_empty() {
            body.push(text("No systems yet — add one below.").into());
        }
        for (id, sys) in &config.systems {
            let primary = sys
                .primary
                .as_ref()
                .map(|p| format!("{} ({})", p.group, p.dat.as_deref().unwrap_or("auto")))
                .unwrap_or_else(|| "no primary DAT".into());
            let title = sys.display_name.clone().unwrap_or_else(|| id.clone());
            let row = container(
                column![
                    text(format!("{title}  —  {id}")).size(16),
                    text(format!("primary: {primary}")).size(13),
                ]
                .spacing(2),
            )
            .padding(10)
            .width(Length::Fill);
            let mut row_el: Element<'_, SystemsMessage> = mouse_area(row)
                .on_right_press(SystemsMessage::RightClick(id.clone()))
                .into();
            if state.menu_for.as_deref() == Some(id.as_str()) {
                let menu: Element<'_, SystemsMessage> = column![
                    text("Import ROMs from directory").size(15),
                    text_input("Directory of ROMs", &state.import_dir)
                        .on_input(SystemsMessage::ImportDirChanged)
                        .width(Length::Fixed(420.0)),
                    row![
                        button(text("Start import")).on_press(SystemsMessage::StartImport),
                        button(text("Download images")).on_press(SystemsMessage::DownloadImages),
                        button(text("Download metadata"))
                            .on_press(SystemsMessage::DownloadMetadata),
                    ]
                    .spacing(8),
                ]
                .spacing(8)
                .padding(10)
                .into();
                row_el = column![row_el, menu].spacing(0).into();
            }
            body.push(row_el);
        }
    }

    body.push(
        column![
            text("Add system").size(18),
            row![
                text_input("System id (e.g. n64)", &state.add_id)
                    .on_input(SystemsMessage::AddIdChanged)
                    .width(Length::Fixed(200.0)),
                pick_list(
                    vec![
                        "nointro".to_string(),
                        "redump".to_string(),
                        "libretro".to_string(),
                        "goodtools".to_string(),
                        "custom".to_string(),
                    ],
                    Some(state.add_group.clone()),
                    SystemsMessage::AddGroupChanged,
                ),
                text_input(
                    "DAT file in dats/ (optional; defaults to <group>-<id>.dat)",
                    &state.add_dat,
                )
                .on_input(SystemsMessage::AddDatChanged)
                .width(Length::Fill),
                text_input(
                    "Display name (e.g. Nintendo - GameCube)",
                    &state.add_display
                )
                .on_input(SystemsMessage::AddDisplayChanged)
                .width(Length::Fixed(320.0)),
                button(text("Add system")).on_press(SystemsMessage::AddSystem),
            ]
            .spacing(12),
        ]
        .spacing(8)
        .into(),
    );

    if let Some(status) = &state.status {
        body.push(text(status.clone()).size(14).into());
    }
    if let Some(error) = &state.error {
        body.push(text(format!("Error: {error}")).size(14).into());
    }
    scrollable(column(body).spacing(12)).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_a_system_persists_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        Config::default().save(&path).unwrap();
        let mut state = SystemsState {
            path: path.to_string_lossy().into_owned(),
            ..Default::default()
        };
        state.load();
        state.add_id = "n64".into();
        state.add_group = "nointro".into();
        let _ = update(&mut state, SystemsMessage::AddSystem);
        let loaded = Config::load(&path).unwrap();
        assert!(loaded.systems.contains_key("n64"));
        assert_eq!(
            loaded.systems["n64"].primary.as_ref().unwrap().group,
            "nointro"
        );
    }
}
