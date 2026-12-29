//! Phase 5: first-run onboarding.
//!
//! Shown when no `config.toml` exists at startup (and reachable from
//! Settings). Three steps in one form: pick the collection folder,
//! the first dirty source, and the first system; it writes a starter
//! config through `crm_core::config::Config::save` and hands off to
//! the DATs screen to fetch that system's DAT. Nothing is written
//! until the user confirms, and validation failures are reported
//! inline rather than guessed at.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use iced::widget::{button, column, pick_list, row, text, text_input};
use iced::{Element, Length, Task};

use crm_core::config::{Config, GroupRef, Source, SourceMode, SystemConfig};

#[derive(Debug, Clone)]
pub struct WelcomeState {
    pub collection: String,
    pub library: String,
    pub source_path: String,
    pub system_id: String,
    pub group: String,
    pub official_name: String,
    pub error: Option<String>,
    pub created: Option<PathBuf>,
}

impl Default for WelcomeState {
    fn default() -> Self {
        WelcomeState {
            collection: ".".to_string(),
            library: "library".to_string(),
            source_path: String::new(),
            system_id: String::new(),
            group: "nointro".to_string(),
            official_name: String::new(),
            error: None,
            created: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum WelcomeMessage {
    CollectionChanged(String),
    LibraryChanged(String),
    SourceChanged(String),
    SystemIdChanged(String),
    GroupChanged(String),
    OfficialNameChanged(String),
    Create,
    Done(Result<PathBuf, String>),
}

pub fn update(state: &mut WelcomeState, message: WelcomeMessage) -> Task<WelcomeMessage> {
    match message {
        WelcomeMessage::CollectionChanged(value) => {
            state.collection = value;
            state.error = None;
            Task::none()
        }
        WelcomeMessage::LibraryChanged(value) => {
            state.library = value;
            state.error = None;
            Task::none()
        }
        WelcomeMessage::SourceChanged(value) => {
            state.source_path = value;
            state.error = None;
            Task::none()
        }
        WelcomeMessage::SystemIdChanged(value) => {
            state.system_id = value;
            state.error = None;
            Task::none()
        }
        WelcomeMessage::GroupChanged(value) => {
            state.group = value;
            state.error = None;
            Task::none()
        }
        WelcomeMessage::OfficialNameChanged(value) => {
            state.official_name = value;
            state.error = None;
            Task::none()
        }
        WelcomeMessage::Create => {
            if state.collection.trim().is_empty()
                || state.source_path.trim().is_empty()
                || state.system_id.trim().is_empty()
            {
                state.error =
                    Some("Collection folder, first source, and system id are required.".into());
                return Task::none();
            }
            let inputs = (
                state.collection.clone(),
                state.library.clone(),
                state.source_path.clone(),
                state.system_id.clone(),
                state.group.clone(),
                state.official_name.clone(),
            );
            Task::perform(async move { run_create(inputs) }, WelcomeMessage::Done)
        }
        WelcomeMessage::Done(result) => match result {
            Ok(path) => {
                state.created = Some(path);
                state.error = None;
                Task::none()
            }
            Err(error) => {
                state.error = Some(error);
                Task::none()
            }
        },
    }
}

pub fn view(state: &WelcomeState) -> Element<'_, WelcomeMessage> {
    fn step<'a>(
        number: u8,
        title: &str,
        body: Element<'a, WelcomeMessage>,
    ) -> Element<'a, WelcomeMessage> {
        column![text(format!("{number}. {title}")).size(18), body,]
            .spacing(8)
            .into()
    }

    let mut body: Vec<Element<'_, WelcomeMessage>> = vec![
        text("Welcome to crm").size(30).into(),
        text("First-run setup: choose where the library lives, point at your first folder of ROMs, and pick your first system. A config file is written and the DATs screen fetches its DAT — nothing is imported yet.").into(),
        step(
            1,
            "Collection",
            row![
                text_input("Collection folder (holds config.toml, dats/, library/)", &state.collection)
                    .on_input(WelcomeMessage::CollectionChanged)
                    .width(Length::Fill),
                text_input("Library folder name", &state.library)
                    .on_input(WelcomeMessage::LibraryChanged)
                    .width(Length::Fixed(200.0)),
            ]
            .spacing(12)
            .into(),
        ),
        step(
            2,
            "First source",
            text_input(
                "Folder with ROMs to import (e.g. ~/Downloads/snes)",
                &state.source_path,
            )
            .on_input(WelcomeMessage::SourceChanged)
            .width(Length::Fill)
            .into(),
        ),
        step(
            3,
            "First system",
            column![
                row![
                    text_input("System id (e.g. snes)", &state.system_id)
                        .on_input(WelcomeMessage::SystemIdChanged)
                        .width(Length::Fixed(200.0)),
                    pick_list(
                        vec![
                            "nointro".to_string(),
                            "redump".to_string(),
                            "libretro".to_string(),
                            "goodtools".to_string(),
                            "custom".to_string(),
                        ],
                        Some(state.group.clone()),
                        WelcomeMessage::GroupChanged,
                    ),
                    text_input(
                        "Official system name (for fetching, e.g. Nintendo - Super Nintendo Entertainment System)",
                        &state.official_name,
                    )
                    .on_input(WelcomeMessage::OfficialNameChanged)
                    .width(Length::Fill),
                ]
                .spacing(12),
                text("The official name is used to fetch the DAT and artwork; the id is the short key used everywhere else.").size(13),
            ]
            .spacing(8)
            .into(),
        ),
        button(text("Create config and fetch a DAT")).on_press(WelcomeMessage::Create).into(),
    ];
    if let Some(created) = &state.created {
        body.push(
            text(format!("Config written to {}", created.display()))
                .size(16)
                .into(),
        );
    }
    if let Some(error) = &state.error {
        body.push(text(format!("Error: {error}")).size(16).into());
    }
    column(body).spacing(16).into()
}

/// Build the starter config for a collection. Pure: the caller
/// decides where (and whether) to write it.
pub fn build_starter_config(
    library: &str,
    source_path: &str,
    system_id: &str,
    group: &str,
) -> Config {
    let mut config = Config::default();
    config.general.library = PathBuf::from(if library.trim().is_empty() {
        "library"
    } else {
        library.trim()
    });
    config.sources = vec![Source {
        path: PathBuf::from(source_path.trim()),
        systems: vec![system_id.trim().to_string()],
        strict_dat: None,
        mode: SourceMode::Copy,
    }];
    config.systems = BTreeMap::from([(
        system_id.trim().to_string(),
        SystemConfig {
            primary: Some(GroupRef {
                group: group.trim().to_string(),
                dat: None,
            }),
            ..Default::default()
        },
    )]);
    config
}

fn run_create(inputs: (String, String, String, String, String, String)) -> Result<PathBuf, String> {
    let (collection, library, source_path, system_id, group, _official_name) = inputs;
    let config = build_starter_config(&library, &source_path, &system_id, &group);
    let path = Path::new(collection.trim()).join("config.toml");
    config.save(&path).map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starter_config_is_valid_and_names_the_system() {
        let config = build_starter_config("library", "/dirty", "snes", "nointro");
        assert!(config.validate().is_ok());
        assert_eq!(config.sources.len(), 1);
        assert_eq!(config.sources[0].mode, SourceMode::Copy);
        assert_eq!(
            config.systems["snes"].primary.as_ref().unwrap().group,
            "nointro"
        );
    }

    #[test]
    fn create_writes_a_loadable_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = run_create((
            dir.path().to_string_lossy().into_owned(),
            "roms".into(),
            "/dirty".into(),
            "gb".into(),
            "redump".into(),
            "Nintendo - Game Boy".into(),
        ))
        .unwrap();
        assert_eq!(path, dir.path().join("config.toml"));
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.general.library, PathBuf::from("roms"));
        assert!(loaded.systems.contains_key("gb"));
    }

    #[test]
    fn empty_inputs_are_rejected_before_writing() {
        let mut state = WelcomeState {
            collection: String::new(),
            ..Default::default()
        };
        let _ = update(&mut state, WelcomeMessage::Create);
        assert!(state.error.is_some());
    }
}
