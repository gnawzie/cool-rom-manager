//! Phase 5: Settings screen.
//!
//! Edits a [`crm_core::config::Config`] draft and persists it only
//! through `Config::save` (validate → serialize → atomic rename), so
//! the config file stays the single source of truth and an invalid
//! edit can never clobber a good file. Convert tool versions are
//! probed with `crm_convert::find_tool` on load and after each save
//! — the same gate the CLI applies.

use std::path::{Path, PathBuf};

use iced::widget::{
    button, column, container, pick_list, row, scrollable, text, text_input, toggler,
};
use iced::{Element, Length, Theme};

use crm_core::config::{Config, GroupRef, LegacyRef, Source, SourceMode, SystemConfig};

/// Accent shared with the shell (main.rs) so the GUI reads as one app.
pub const ACCENT: iced::Color = iced::Color::from_rgb(0.36, 0.52, 0.98);

#[derive(Debug, Clone, Default)]
pub struct SettingsState {
    pub path: String,
    pub draft: Option<Config>,
    pub dirty: bool,
    pub error: Option<String>,
    pub saved: Option<String>,
    pub chdman_version: Option<String>,
    pub dolphin_version: Option<String>,
}

#[derive(Debug, Clone)]
pub enum SettingsMessage {
    PathChanged(String),
    Load,
    New,
    Save,
    LibraryChanged(String),
    ScratchChanged(String),
    DeleteOldDats(bool),
    SourcePathChanged(usize, String),
    SourceModeChanged(usize, String),
    SourceSystemsChanged(usize, String),
    SourceStrictDatChanged(usize, String),
    SourceRemove(usize),
    SourceAdd,
    SystemIdChanged(String, String),
    SystemPrimaryGroupChanged(String, String),
    SystemPrimaryDatChanged(String, String),
    SystemLegacyGroupChanged(String, String),
    SystemLegacyEnabled(bool, String),
    SystemMerge(bool, String),
    SystemConvertToChanged(String, String),
    SystemCanonicalChanged(String, String),
    SystemDirectoryChanged(String, String),
    SystemDisplayNameChanged(String, String),
    SystemRemove(String),
    SystemAdd,
    ChdmanChanged(String),
    DolphinChanged(String),
    RegionPriorityChanged(String),
    ExcludeChanged(String),
    IncludeBios(bool),
    ProvidersChanged(String),
}

pub fn update(state: &mut SettingsState, message: SettingsMessage) -> Task<SettingsMessage> {
    match message {
        SettingsMessage::PathChanged(value) => {
            state.path = value;
            state.draft = None;
            state.dirty = false;
            state.saved = None;
            state.error = None;
            Task::none()
        }
        SettingsMessage::Load => {
            state.load_from_disk();
            Task::none()
        }
        SettingsMessage::New => {
            state.draft = Some(Config::default());
            state.dirty = true;
            state.error = None;
            state.saved = None;
            Task::none()
        }
        SettingsMessage::Save => {
            let Some(draft) = state.draft.clone() else {
                state.error = Some("Load or start a new config first.".into());
                return Task::none();
            };
            let path = PathBuf::from(state.path.trim());
            match draft.save(&path) {
                Ok(()) => {
                    state.dirty = false;
                    state.saved = Some(format!("Saved {}", path.display()));
                    state.error = None;
                    state.refresh_versions();
                }
                Err(error) => state.error = Some(error.to_string()),
            }
            Task::none()
        }
        other => {
            if let Some(draft) = &mut state.draft {
                apply_edit(draft, other);
                state.dirty = true;
                state.saved = None;
            }
            Task::none()
        }
    }
}

type Task<M> = iced::Task<M>;

impl SettingsState {
    pub fn load_from_disk(&mut self) {
        let path = PathBuf::from(self.path.trim());
        match Config::load(&path) {
            Ok(config) => {
                self.draft = Some(config);
                self.dirty = false;
                self.error = None;
                self.saved = None;
                self.refresh_versions();
            }
            Err(error) => {
                self.error = Some(error.to_string());
                self.draft = None;
                self.dirty = false;
            }
        }
    }

    /// Probe the configured tool paths (falling back to PATH) for
    /// version display, mirroring the CLI's tool resolution.
    fn refresh_versions(&mut self) {
        let draft = self.draft.clone().unwrap_or_default();
        self.chdman_version = crm_convert::find_tool("chdman", draft.convert.chdman.as_deref())
            .and_then(|tool| tool.version)
            .map(|(major, minor)| format!("{major}.{minor}"));
        self.dolphin_version =
            crm_convert::find_tool("dolphin-tool", draft.convert.dolphin_tool.as_deref())
                .and_then(|tool| tool.version)
                .map(|(major, minor)| format!("{major}.{minor}"));
    }
}

/// Apply one field edit to the draft. Optional text fields become
/// `None` when blank; comma-separated fields become trimmed vectors.
fn apply_edit(draft: &mut Config, message: SettingsMessage) {
    let optional = |value: String| {
        let trimmed = value.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    };
    let list = |value: String| {
        value
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
    };
    match message {
        SettingsMessage::LibraryChanged(value) => draft.general.library = PathBuf::from(value),
        SettingsMessage::ScratchChanged(value) => {
            draft.general.scratch = optional(value).map(PathBuf::from)
        }
        SettingsMessage::DeleteOldDats(value) => draft.general.delete_old_dats = value,
        SettingsMessage::SourcePathChanged(index, value) => {
            if let Some(source) = draft.sources.get_mut(index) {
                source.path = PathBuf::from(value);
            }
        }
        SettingsMessage::SourceModeChanged(index, value) => {
            if let Some(source) = draft.sources.get_mut(index) {
                source.mode = if value == "move" {
                    SourceMode::Move
                } else {
                    SourceMode::Copy
                };
            }
        }
        SettingsMessage::SourceSystemsChanged(index, value) => {
            if let Some(source) = draft.sources.get_mut(index) {
                source.systems = list(value);
            }
        }
        SettingsMessage::SourceStrictDatChanged(index, value) => {
            if let Some(source) = draft.sources.get_mut(index) {
                source.strict_dat = optional(value);
            }
        }
        SettingsMessage::SourceRemove(index) => {
            if index < draft.sources.len() {
                draft.sources.remove(index);
            }
        }
        SettingsMessage::SourceAdd => draft.sources.push(Source {
            path: PathBuf::new(),
            systems: Vec::new(),
            strict_dat: None,
            mode: SourceMode::Copy,
        }),
        SettingsMessage::SystemIdChanged(old, new) => {
            let new = new.trim().to_string();
            if new.is_empty() || new == old {
                return;
            }
            if let Some(config) = draft.systems.remove(&old) {
                draft.systems.insert(new, config);
            }
        }
        SettingsMessage::SystemPrimaryGroupChanged(id, value) => {
            let primary = draft
                .systems
                .entry(id)
                .or_default()
                .primary
                .get_or_insert_with(|| GroupRef {
                    group: String::new(),
                    dat: None,
                });
            primary.group = value;
        }
        SettingsMessage::SystemPrimaryDatChanged(id, value) => {
            if let Some(primary) = draft.systems.get_mut(&id).and_then(|s| s.primary.as_mut()) {
                primary.dat = optional(value);
            }
        }
        SettingsMessage::SystemLegacyGroupChanged(id, value) => {
            let legacy = draft
                .systems
                .entry(id)
                .or_default()
                .legacy
                .get_or_insert_with(|| LegacyRef {
                    group: "goodtools".into(),
                    enabled: true,
                    dat: None,
                });
            legacy.group = value;
        }
        SettingsMessage::SystemLegacyEnabled(value, id) => {
            if let Some(legacy) = draft.systems.get_mut(&id).and_then(|s| s.legacy.as_mut()) {
                legacy.enabled = value;
            }
        }
        SettingsMessage::SystemMerge(value, id) => {
            if let Some(system) = draft.systems.get_mut(&id) {
                system.merge = value;
            }
        }
        SettingsMessage::SystemConvertToChanged(id, value) => {
            if let Some(system) = draft.systems.get_mut(&id) {
                system.convert_to = optional(value);
            }
        }
        SettingsMessage::SystemCanonicalChanged(id, value) => {
            if let Some(system) = draft.systems.get_mut(&id) {
                system.canonical_format = optional(value);
            }
        }
        SettingsMessage::SystemDirectoryChanged(id, value) => {
            if let Some(system) = draft.systems.get_mut(&id) {
                system.directory = optional(value);
            }
        }
        SettingsMessage::SystemDisplayNameChanged(id, value) => {
            if let Some(system) = draft.systems.get_mut(&id) {
                system.display_name = optional(value);
            }
        }
        SettingsMessage::SystemRemove(id) => {
            draft.systems.remove(&id);
        }
        SettingsMessage::SystemAdd => {
            draft
                .systems
                .entry("new-system".to_string())
                .or_insert_with(|| SystemConfig {
                    primary: Some(GroupRef {
                        group: "nointro".into(),
                        dat: None,
                    }),
                    ..Default::default()
                });
        }
        SettingsMessage::ChdmanChanged(value) => {
            draft.convert.chdman = optional(value).map(PathBuf::from);
        }
        SettingsMessage::DolphinChanged(value) => {
            draft.convert.dolphin_tool = optional(value).map(PathBuf::from);
        }
        SettingsMessage::RegionPriorityChanged(value) => {
            draft.export.region_priority = list(value);
        }
        SettingsMessage::ExcludeChanged(value) => {
            draft.export.exclude = list(value);
        }
        SettingsMessage::IncludeBios(value) => draft.export.include_bios = value,
        SettingsMessage::ProvidersChanged(value) => {
            draft.art.providers = list(value);
        }
        SettingsMessage::PathChanged(_)
        | SettingsMessage::Load
        | SettingsMessage::New
        | SettingsMessage::Save => unreachable!("handled in update"),
    }
}

fn card<'a>(
    title: &'static str,
    body: impl Into<Element<'a, SettingsMessage>>,
) -> Element<'a, SettingsMessage> {
    let body: Element<'a, SettingsMessage> = body.into();
    container(column![text(title).size(20), body,].spacing(10))
        .style(|_theme: &Theme| container::Style {
            background: Some(iced::Background::Color(iced::Color::from_rgba(
                1.0, 1.0, 1.0, 0.04,
            ))),
            text_color: None,
            border: iced::Border {
                width: 1.0,
                color: iced::Color::from_rgba(1.0, 1.0, 1.0, 0.08),
                radius: iced::border::Radius::from(10.0),
            },
            shadow: iced::Shadow::default(),
        })
        .padding(16)
        .into()
}

fn section_header(title: &'static str) -> Element<'static, SettingsMessage> {
    text(title).size(22).into()
}

pub fn view(state: &SettingsState) -> Element<'_, SettingsMessage> {
    let toolbar = row![
        text_input("Config path (default: config.toml)", &state.path)
            .on_input(SettingsMessage::PathChanged)
            .width(Length::Fixed(320.0)),
        button(text("Load")).on_press(SettingsMessage::Load),
        button(text("New")).on_press(SettingsMessage::New),
        button(text(if state.dirty { "Save *" } else { "Save" }))
            .style(primary_style)
            .on_press(SettingsMessage::Save),
    ]
    .spacing(12);

    let Some(draft) = &state.draft else {
        let mut body: Vec<Element<'_, SettingsMessage>> = vec![
            section_header("Settings"),
            text("Edit the config file through crm-core::config — the file is the only truth, and saving validates before writing.").into(),
            toolbar.into(),
        ];
        if let Some(error) = &state.error {
            body.push(text(format!("Error: {error}")).into());
        }
        body.push(text("Load an existing config, or start a new one.").into());
        return column(body).spacing(12).into();
    };

    let general = column![row![
        text_input("Library root", &draft.general.library.to_string_lossy())
            .on_input(SettingsMessage::LibraryChanged)
            .width(Length::Fill),
        text_input(
            "Scratch dir (optional)",
            &draft
                .general
                .scratch
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default()
        )
        .on_input(SettingsMessage::ScratchChanged)
        .width(Length::Fill),
        toggler(draft.general.delete_old_dats)
            .label("Delete old DATs on replace")
            .on_toggle(SettingsMessage::DeleteOldDats),
    ]
    .spacing(12),]
    .spacing(12);

    let sources: Vec<Element<'_, SettingsMessage>> = draft
        .sources
        .iter()
        .enumerate()
        .map(|(index, source)| {
            column![
                row![
                    text_input("Source path", &source.path.to_string_lossy())
                        .on_input(move |value| SettingsMessage::SourcePathChanged(index, value))
                        .width(Length::Fill),
                    pick_list(
                        vec!["copy".to_string(), "move".to_string()],
                        Some(match source.mode {
                            SourceMode::Copy => "copy".to_string(),
                            SourceMode::Move => "move".to_string(),
                        }),
                        move |value| SettingsMessage::SourceModeChanged(index, value),
                    ),
                    button(text("Remove")).on_press(SettingsMessage::SourceRemove(index)),
                ]
                .spacing(12),
                row![
                    text_input("Systems (comma-separated)", &source.systems.join(", "))
                        .on_input(move |value| SettingsMessage::SourceSystemsChanged(index, value))
                        .width(Length::Fill),
                    text_input(
                        "Strict DAT system (optional)",
                        source.strict_dat.as_deref().unwrap_or_default()
                    )
                    .on_input(move |value| SettingsMessage::SourceStrictDatChanged(index, value))
                    .width(Length::Fill),
                ]
                .spacing(12),
            ]
            .spacing(8)
            .into()
        })
        .collect();
    let mut sources_body: Vec<Element<'_, SettingsMessage>> = sources;
    sources_body.push(
        button(text("Add source"))
            .on_press(SettingsMessage::SourceAdd)
            .into(),
    );
    let sources = column(sources_body).spacing(12);

    let systems: Vec<Element<'_, SettingsMessage>> = draft
        .systems
        .iter()
        .map(|(id, system)| {
            let id = id.clone();
            let id_for_id = id.clone();
            let id_group = id.clone();
            let id_dat = id.clone();
            let id_legacy = id.clone();
            let id_legacy_on = id.clone();
            let id_merge = id.clone();
            let id_convert = id.clone();
            let id_canonical = id.clone();
            let id_directory = id.clone();
            let id_display = id.clone();
            let primary_group = system
                .primary
                .as_ref()
                .map(|p| p.group.clone())
                .unwrap_or_default();
            let primary_dat = system
                .primary
                .as_ref()
                .and_then(|p| p.dat.clone())
                .unwrap_or_default();
            let legacy_group = system
                .legacy
                .as_ref()
                .map(|l| l.group.clone())
                .unwrap_or_default();
            let legacy_enabled = system.legacy.as_ref().map(|l| l.enabled).unwrap_or(false);
            column![
                row![
                    text_input("System id", &id)
                        .on_input(move |value| {
                            SettingsMessage::SystemIdChanged(id_for_id.clone(), value)
                        })
                        .width(Length::Fixed(200.0)),
                    text_input("Primary group", &primary_group)
                        .on_input(move |value| {
                            SettingsMessage::SystemPrimaryGroupChanged(id_group.clone(), value)
                        })
                        .width(Length::Fill),
                    text_input("Primary DAT file (optional)", &primary_dat)
                        .on_input(move |value| {
                            SettingsMessage::SystemPrimaryDatChanged(id_dat.clone(), value)
                        })
                        .width(Length::Fill),
                    button(text("Remove")).on_press(SettingsMessage::SystemRemove(id.clone())),
                ]
                .spacing(12),
                row![
                    text_input("Legacy group", &legacy_group)
                        .on_input(move |value| {
                            SettingsMessage::SystemLegacyGroupChanged(id_legacy.clone(), value)
                        })
                        .width(Length::Fill),
                    toggler(legacy_enabled)
                        .label("Legacy tier")
                        .on_toggle(move |value| SettingsMessage::SystemLegacyEnabled(
                            value,
                            id_legacy_on.clone()
                        )),
                    toggler(system.merge)
                        .label("Merge into archives")
                        .on_toggle(move |value| SettingsMessage::SystemMerge(
                            value,
                            id_merge.clone()
                        )),
                ]
                .spacing(12),
                row![
                    text_input(
                        "convert_to (optional, e.g. chd)",
                        system.convert_to.as_deref().unwrap_or_default()
                    )
                    .on_input(move |value| {
                        SettingsMessage::SystemConvertToChanged(id_convert.clone(), value)
                    })
                    .width(Length::Fill),
                    text_input(
                        "canonical_format (optional, e.g. keep)",
                        system.canonical_format.as_deref().unwrap_or_default()
                    )
                    .on_input(move |value| {
                        SettingsMessage::SystemCanonicalChanged(id_canonical.clone(), value)
                    })
                    .width(Length::Fill),
                    text_input(
                        "Directory (optional)",
                        system.directory.as_deref().unwrap_or_default()
                    )
                    .on_input(move |value| {
                        SettingsMessage::SystemDirectoryChanged(id_directory.clone(), value)
                    })
                    .width(Length::Fill),
                    text_input(
                        "Display name (optional)",
                        system.display_name.as_deref().unwrap_or_default()
                    )
                    .on_input(move |value| {
                        SettingsMessage::SystemDisplayNameChanged(id_display.clone(), value)
                    })
                    .width(Length::Fill),
                ]
                .spacing(12),
            ]
            .spacing(8)
            .into()
        })
        .collect();
    let mut systems_body: Vec<Element<'_, SettingsMessage>> = systems;
    systems_body.push(
        button(text("Add system"))
            .on_press(SettingsMessage::SystemAdd)
            .into(),
    );
    let systems = column(systems_body).spacing(12);

    let convert = column![
        row![
            text_input(
                "chdman path (empty = PATH)",
                &tool_text(draft.convert.chdman.as_deref())
            )
            .on_input(SettingsMessage::ChdmanChanged)
            .width(Length::Fill),
            text(match &state.chdman_version {
                Some(version) => format!("detected: chdman {version}"),
                None => "chdman not detected".to_string(),
            }),
        ]
        .spacing(12),
        row![
            text_input(
                "dolphin-tool path (empty = PATH)",
                &tool_text(draft.convert.dolphin_tool.as_deref())
            )
            .on_input(SettingsMessage::DolphinChanged)
            .width(Length::Fill),
            text(match &state.dolphin_version {
                Some(version) => format!("detected: dolphin-tool {version}"),
                None => "dolphin-tool not detected".to_string(),
            }),
        ]
        .spacing(12),
    ]
    .spacing(12);

    let export = column![row![
        text_input(
            "Region priority (comma-separated)",
            &draft.export.region_priority.join(", ")
        )
        .on_input(SettingsMessage::RegionPriorityChanged)
        .width(Length::Fill),
        text_input(
            "Exclude (comma-separated)",
            &draft.export.exclude.join(", ")
        )
        .on_input(SettingsMessage::ExcludeChanged)
        .width(Length::Fill),
        toggler(draft.export.include_bios)
            .label("Include BIOS")
            .on_toggle(SettingsMessage::IncludeBios),
    ]
    .spacing(12),]
    .spacing(12);

    let art = column![text_input(
        "Art providers (comma-separated)",
        &draft.art.providers.join(", ")
    )
    .on_input(SettingsMessage::ProvidersChanged)
    .width(Length::Fill),]
    .spacing(12);

    let mut body: Vec<Element<'_, SettingsMessage>> = vec![
        section_header("Settings"),
        text("The config file is the only truth. Saving validates first — an invalid edit is never written.").into(),
        toolbar.into(),
    ];
    if let Some(saved) = &state.saved {
        body.push(text(saved).into());
    }
    if let Some(error) = &state.error {
        body.push(text(format!("Error: {error}")).into());
    }
    body.push(card("General", general));
    body.push(card("Sources", sources));
    body.push(card("Systems", systems));
    body.push(card("Convert", convert));
    body.push(card("Export", export));
    body.push(card("Art", art));
    body.push(card(
        "Keyboard",
        column![
            text("Ctrl+1..9 — switch screens (Library, Import, Verify, Merge, Export, Convert, DATs, Art, Settings)"),
            text("Ctrl+I — Import    Ctrl+S — Save (Settings)    Esc — back to Library"),
        ]
        .spacing(4),
    ));
    scrollable(column(body).spacing(16)).into()
}

fn tool_text(path: Option<&Path>) -> String {
    path.map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn primary_style(_theme: &Theme, _status: button::Status) -> button::Style {
    button::Style {
        background: Some(iced::Background::Color(ACCENT)),
        text_color: iced::Color::WHITE,
        border: iced::Border::default(),
        shadow: iced::Shadow::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use crm_core::config::General;

    fn sample_config() -> Config {
        Config {
            general: General {
                library: PathBuf::from("library"),
                scratch: None,
                delete_old_dats: false,
                archive_format: "7z".into(),
                autoconvert_chd: false,
                autostrip_headers: false,
            },
            sources: vec![Source {
                path: PathBuf::from("/dirty"),
                systems: vec!["snes".into()],
                strict_dat: Some("snes".into()),
                mode: SourceMode::Copy,
            }],
            systems: BTreeMap::from([(
                "snes".to_string(),
                SystemConfig {
                    primary: Some(GroupRef {
                        group: "nointro".into(),
                        dat: Some("nointro-snes.dat".into()),
                    }),
                    legacy: Some(LegacyRef {
                        group: "goodtools".into(),
                        enabled: true,
                        dat: None,
                    }),
                    merge: true,
                    convert_to: None,
                    canonical_format: Some("keep".into()),
                    directory: None,
                    display_name: None,
                },
            )]),
            ..Default::default()
        }
    }

    #[test]
    fn edits_mutate_the_draft_and_mark_dirty() {
        let mut state = SettingsState {
            draft: Some(sample_config()),
            ..Default::default()
        };
        let _ = update(&mut state, SettingsMessage::LibraryChanged("roms".into()));
        assert_eq!(
            state.draft.as_ref().unwrap().general.library,
            PathBuf::from("roms")
        );
        assert!(state.dirty);
    }

    #[test]
    fn blank_optionals_become_none_and_lists_trim() {
        let mut config = sample_config();
        apply_edit(
            &mut config,
            SettingsMessage::SystemPrimaryDatChanged("snes".into(), "  ".into()),
        );
        assert!(config.systems["snes"]
            .primary
            .as_ref()
            .unwrap()
            .dat
            .is_none());
        apply_edit(
            &mut config,
            SettingsMessage::RegionPriorityChanged("USA, Europe,, Japan ".into()),
        );
        assert_eq!(
            config.export.region_priority,
            vec!["USA", "Europe", "Japan"]
        );
    }

    #[test]
    fn save_validates_and_writes_through_config_save() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = SettingsState {
            path: dir
                .path()
                .join("config.toml")
                .to_string_lossy()
                .into_owned(),
            draft: Some(sample_config()),
            ..Default::default()
        };
        let _ = update(&mut state, SettingsMessage::Save);
        assert!(state.saved.is_some(), "{}", state.error.unwrap_or_default());
        assert!(!state.dirty);
        assert_eq!(
            Config::load(&dir.path().join("config.toml"))
                .unwrap()
                .systems
                .len(),
            1
        );
    }

    #[test]
    fn save_of_invalid_draft_reports_error_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = SettingsState {
            path: dir
                .path()
                .join("config.toml")
                .to_string_lossy()
                .into_owned(),
            draft: Some({
                let mut cfg = Config::default();
                cfg.general.archive_format = "rar".into(); // unsupported: invalid
                cfg
            }),
            ..Default::default()
        };
        let _ = update(&mut state, SettingsMessage::Save);
        assert!(state.error.is_some());
        assert!(!dir.path().join("config.toml").exists());
    }

    #[test]
    fn system_id_rename_moves_the_entry() {
        let mut config = sample_config();
        apply_edit(
            &mut config,
            SettingsMessage::SystemIdChanged("snes".into(), "sfc".into()),
        );
        assert!(config.systems.contains_key("sfc"));
        assert!(!config.systems.contains_key("snes"));
    }
}
