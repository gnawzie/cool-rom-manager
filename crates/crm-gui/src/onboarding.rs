//! Phase 6: first-run welcome.
//!
//! Shown when no `config.toml` exists at startup. It asks only for
//! what a fresh collection needs: where the library lives, the
//! archive format for repacked containers, and two import policies
//! (autoconvert disc images to `.chd`, strip DAT-declared copier
//! headers). No source and no system yet — those are added from the
//! Systems screen once the main program opens. Nothing is written
//! until the user confirms; validation failures are reported inline.

use std::path::{Path, PathBuf};

use iced::widget::{button, column, pick_list, row, text, text_input, toggler};
use iced::{Element, Length, Task};

use crm_core::config::Config;

#[derive(Debug, Clone)]
pub struct WelcomeState {
    pub collection: String,
    pub library: String,
    pub archive_format: String,
    pub autoconvert_chd: bool,
    pub autostrip_headers: bool,
    pub error: Option<String>,
    pub created: Option<PathBuf>,
}

impl Default for WelcomeState {
    fn default() -> Self {
        WelcomeState {
            collection: ".".to_string(),
            library: "library".to_string(),
            archive_format: "7z".to_string(),
            autoconvert_chd: false,
            autostrip_headers: false,
            error: None,
            created: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum WelcomeMessage {
    CollectionChanged(String),
    LibraryChanged(String),
    ArchiveFormatChanged(String),
    AutoconvertChanged(bool),
    AutostripChanged(bool),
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
        WelcomeMessage::ArchiveFormatChanged(value) => {
            state.archive_format = value;
            state.error = None;
            Task::none()
        }
        WelcomeMessage::AutoconvertChanged(value) => {
            state.autoconvert_chd = value;
            state.error = None;
            Task::none()
        }
        WelcomeMessage::AutostripChanged(value) => {
            state.autostrip_headers = value;
            state.error = None;
            Task::none()
        }
        WelcomeMessage::Create => {
            if state.collection.trim().is_empty() || state.library.trim().is_empty() {
                state.error = Some("Collection folder and library folder are required.".into());
                return Task::none();
            }
            let inputs = (
                state.collection.clone(),
                state.library.clone(),
                state.archive_format.clone(),
                state.autoconvert_chd,
                state.autostrip_headers,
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
    let mut body: Vec<Element<'_, WelcomeMessage>> = vec![
        text("Welcome to crm").size(30).into(),
        text("Set up a collection: where the library lives and how imports are stored. Systems and sources are added afterwards, from the Systems screen.").into(),
        column![
            text("1. Collection").size(18),
            row![
                text_input(
                    "Collection folder (holds config.toml, dats/, library/)",
                    &state.collection,
                )
                .on_input(WelcomeMessage::CollectionChanged)
                .width(Length::Fill),
                text_input("Library folder name", &state.library)
                    .on_input(WelcomeMessage::LibraryChanged)
                    .width(Length::Fixed(200.0)),
            ]
            .spacing(12),
        ]
        .spacing(8)
        .into(),
        column![
            text("2. Storage & import policy").size(18),
            row![
                text("Archive format"),
                pick_list(
                    vec![
                        "7z".to_string(),
                        "zip".to_string(),
                        "tar.xz".to_string(),
                    ],
                    Some(state.archive_format.clone()),
                    WelcomeMessage::ArchiveFormatChanged,
                ),
            ]
            .spacing(12),
            row![
                toggler(state.autoconvert_chd)
                    .label("Autoconvert disc images to .chd on import")
                    .on_toggle(WelcomeMessage::AutoconvertChanged),
            ]
            .spacing(12),
            row![
                toggler(state.autostrip_headers)
                    .label("Strip DAT-declared copier headers from headered dumps")
                    .on_toggle(WelcomeMessage::AutostripChanged),
            ]
            .spacing(12),
            text("Header stripping only fires when the DAT records a header size for a dump — headerless variants are never guessed.").size(13),
        ]
        .spacing(8)
        .into(),
        button(text("Create config and open crm"))
            .on_press(WelcomeMessage::Create)
            .into(),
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

/// Build the welcome config: library location + storage policy only.
/// No sources, no systems — those arrive via the Systems screen.
pub fn build_welcome_config(
    library: &str,
    archive_format: &str,
    autoconvert_chd: bool,
    autostrip_headers: bool,
) -> Config {
    let mut config = Config::default();
    config.general.library = PathBuf::from(if library.trim().is_empty() {
        "library"
    } else {
        library.trim()
    });
    config.general.archive_format = archive_format.trim().to_string();
    config.general.autoconvert_chd = autoconvert_chd;
    config.general.autostrip_headers = autostrip_headers;
    config
}

fn run_create(inputs: (String, String, String, bool, bool)) -> Result<PathBuf, String> {
    let (collection, library, archive_format, autoconvert_chd, autostrip_headers) = inputs;
    let config = build_welcome_config(
        &library,
        &archive_format,
        autoconvert_chd,
        autostrip_headers,
    );
    let path = Path::new(collection.trim()).join("config.toml");
    config.save(&path).map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_config_is_valid_and_has_no_sources_or_systems() {
        let config = build_welcome_config("library", "7z", true, true);
        assert!(config.validate().is_ok());
        assert!(config.sources.is_empty());
        assert!(config.systems.is_empty());
        assert!(config.general.autoconvert_chd);
        assert!(config.general.autostrip_headers);
    }

    #[test]
    fn create_writes_a_loadable_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = run_create((
            dir.path().to_string_lossy().into_owned(),
            "roms".into(),
            "tar.xz".into(),
            false,
            true,
        ))
        .unwrap();
        assert_eq!(path, dir.path().join("config.toml"));
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.general.library, PathBuf::from("roms"));
        assert_eq!(loaded.general.archive_format, "tar.xz");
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
