//! crm-gui — the iced workbench for cool-rom-manager.
//!
//! Phases 1–4 of docs/07-gui-design.md: app shell, sidebar,
//! completeness view, the Import workbench, Verify/Merge/Export,
//! and Convert/DATs/Art.
//!
//! Run headless for screenshots:
//!   xvfb-run -s "-screen 0 1280x800x24" ./target/debug/crm-gui
//!   import -window root /tmp/shot.png

use std::collections::HashSet;
use std::path::PathBuf;

use iced::widget::{button, column, container, pick_list, row, scrollable, text, text_input};
use iced::{Element, Length, Task, Theme};

mod import;
mod phase4;
mod store_screens;

use import::{ImportMessage, ImportState};
use phase4::{ArtMessage, ArtState, ConvertMessage, ConvertState, DatsMessage, DatsState};
use store_screens::{
    ExportMessage, ExportState, MergeMessage, MergeState, VerifyMessage, VerifyState,
};

use crm_core::dat::Dat;
use crm_core::dat::ReleaseId;
use crm_core::matching::{missing_releases, verdict_release, FileHashes, Matcher, Tier};

fn main() -> iced::Result {
    iced::application("cool-rom-manager", update, view)
        .theme(|_| Theme::Dark)
        .window(iced::window::Settings {
            size: iced::Size::new(1280.0, 800.0),
            ..Default::default()
        })
        .run_with(|| {
            (
                App {
                    group: "custom".to_string(),
                    import: ImportState {
                        group: "custom".to_string(),
                        mode: "copy".to_string(),
                        ..Default::default()
                    },
                    verify: VerifyState {
                        group: "custom".to_string(),
                        ..Default::default()
                    },
                    merge: MergeState {
                        group: "custom".to_string(),
                        ..Default::default()
                    },
                    art: ArtState {
                        group: "custom".to_string(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                Task::none(),
            )
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Screen {
    #[default]
    Library,
    Import,
    Verify,
    Merge,
    Export,
    Convert,
    Dats,
    Art,
    Settings,
}

#[derive(Debug, Clone, Default)]
struct Report {
    dat_name: String,
    dat_version: Option<String>,
    total_releases: usize,
    present: usize,
    present_legacy: usize,
    unknown: usize,
    errors: usize,
    missing: Vec<String>,
}

#[derive(Debug, Default)]
struct App {
    screen: Screen,
    dat_path: String,
    library_path: String,
    group: String,
    scanning: bool,
    report: Option<Report>,
    error: Option<String>,
    import: ImportState,
    verify: VerifyState,
    merge: MergeState,
    export: ExportState,
    convert: ConvertState,
    dats: DatsState,
    art: ArtState,
}

#[derive(Debug, Clone)]
enum Message {
    Navigate(Screen),
    DatPathChanged(String),
    LibraryPathChanged(String),
    GroupChanged(String),
    Scan,
    ScanDone(Result<Report, String>),
    Import(ImportMessage),
    Verify(VerifyMessage),
    Merge(MergeMessage),
    Export(ExportMessage),
    Convert(ConvertMessage),
    Dats(DatsMessage),
    Art(ArtMessage),
}

fn update(state: &mut App, message: Message) -> Task<Message> {
    match message {
        Message::Navigate(screen) => {
            state.screen = screen;
            Task::none()
        }
        Message::DatPathChanged(value) => {
            state.dat_path = value;
            Task::none()
        }
        Message::LibraryPathChanged(value) => {
            state.library_path = value;
            Task::none()
        }
        Message::GroupChanged(value) => {
            state.group = value;
            Task::none()
        }
        Message::Scan => {
            if state.scanning
                || state.dat_path.trim().is_empty()
                || state.library_path.trim().is_empty()
            {
                return Task::none();
            }
            state.scanning = true;
            state.error = None;
            let dat_path = PathBuf::from(state.dat_path.trim());
            let library_path = PathBuf::from(state.library_path.trim());
            let group = state.group.clone();
            Task::perform(
                async move { run_completeness(dat_path, library_path, group) },
                Message::ScanDone,
            )
        }
        Message::Import(message) => {
            Task::map(import::update(&mut state.import, message), Message::Import)
        }
        Message::Verify(message) => Task::map(
            store_screens::verify_update(&mut state.verify, message),
            Message::Verify,
        ),
        Message::Merge(message) => Task::map(
            store_screens::merge_update(&mut state.merge, message),
            Message::Merge,
        ),
        Message::Export(message) => Task::map(
            store_screens::export_update(&mut state.export, message),
            Message::Export,
        ),
        Message::Convert(message) => Task::map(
            phase4::convert_update(&mut state.convert, message),
            Message::Convert,
        ),
        Message::Dats(message) => Task::map(
            phase4::dats_update(&mut state.dats, message),
            Message::Dats,
        ),
        Message::Art(message) => Task::map(phase4::art_update(&mut state.art, message), Message::Art),
        Message::ScanDone(result) => {
            state.scanning = false;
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

fn view(state: &App) -> Element<'_, Message> {
    let nav = column![
        nav_button(Screen::Library, "Library"),
        nav_button(Screen::Import, "Import"),
        nav_button(Screen::Verify, "Verify"),
        nav_button(Screen::Merge, "Merge"),
        nav_button(Screen::Export, "Export"),
        nav_button(Screen::Convert, "Convert"),
        nav_button(Screen::Dats, "DATs"),
        nav_button(Screen::Art, "Art"),
        nav_button(Screen::Settings, "Settings (phase 5)"),
    ]
    .spacing(8)
    .width(Length::Fixed(200.0))
    .padding(16);

    let content: Element<'_, Message> = match state.screen {
        Screen::Library => library_view(state),
        Screen::Import => import::view(&state.import).map(Message::Import),
        Screen::Verify => store_screens::verify_view(&state.verify).map(Message::Verify),
        Screen::Merge => store_screens::merge_view(&state.merge).map(Message::Merge),
        Screen::Export => store_screens::export_view(&state.export).map(Message::Export),
        Screen::Convert => phase4::convert_view(&state.convert).map(Message::Convert),
        Screen::Dats => phase4::dats_view(&state.dats).map(Message::Dats),
        Screen::Art => phase4::art_view(&state.art).map(Message::Art),
        other => placeholder(other),
    };

    let body = row![
        container(nav)
            .width(Length::Fixed(232.0))
            .height(Length::Fill),
        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(16),
    ]
    .height(Length::Fill);

    column![
        body,
        container(status_bar(state))
            .height(Length::Fixed(36.0))
            .padding(8)
    ]
    .height(Length::Fill)
    .into()
}

fn nav_button(screen: Screen, label: &str) -> Element<'_, Message> {
    button(text(label))
        .on_press(Message::Navigate(screen))
        .into()
}

fn placeholder(screen: Screen) -> Element<'static, Message> {
    let name = match screen {
        Screen::Import => "Import workbench",
        Screen::Settings => "Settings",
        Screen::Library
        | Screen::Verify
        | Screen::Merge
        | Screen::Export
        | Screen::Convert
        | Screen::Dats
        | Screen::Art => unreachable!(),
    };
    text(format!(
        "{name} — not built yet (see docs/07-gui-design.md)"
    ))
    .size(20)
    .into()
}

fn library_view(state: &App) -> Element<'_, Message> {
    let controls = column![
        row![
            text_input("Path to a DAT file", &state.dat_path)
                .on_input(Message::DatPathChanged)
                .width(Length::Fill),
            text_input("Path to a library folder", &state.library_path)
                .on_input(Message::LibraryPathChanged)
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
                Message::GroupChanged,
            ),
            button(text(if state.scanning {
                "Scanning…"
            } else {
                "Scan"
            }))
            .on_press(Message::Scan),
        ]
        .spacing(12),
    ]
    .spacing(12);

    let mut body: Vec<Element<'_, Message>> = vec![
        text("Library completeness").size(28).into(),
        controls.into(),
    ];

    if let Some(report) = &state.report {
        body.push(
            text(format!(
                "{} {} — {} of {} releases present ({} legacy-tier), {} missing, {} unknown files, {} errors",
                report.dat_name,
                report
                    .dat_version
                    .as_deref()
                    .map(|v| format!("(version {v})"))
                    .unwrap_or_default(),
                report.present,
                report.total_releases,
                report.present_legacy,
                report.missing.len(),
                report.unknown,
                report.errors
            ))
            .size(16)
            .into(),
        );
        if !report.missing.is_empty() {
            let mut missing = vec![text(format!("Missing ({}):", report.missing.len()))
                .size(20)
                .into()];
            for name in report.missing.iter().take(50) {
                missing.push(text(format!("  {name}")).into());
            }
            if report.missing.len() > 50 {
                missing.push(text(format!("  … and {} more", report.missing.len() - 50)).into());
            }
            body.push(
                scrollable(column(missing).spacing(2))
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

fn status_bar(state: &App) -> Element<'_, Message> {
    let message = if state.scanning {
        "Scanning…".to_string()
    } else if let Some(error) = &state.error {
        error.clone()
    } else if let Some(report) = &state.report {
        format!(
            "Last scan: {} present, {} missing",
            report.present,
            report.missing.len()
        )
    } else {
        "Pick a DAT and a library folder, then Scan.".to_string()
    };
    text(message).size(13).into()
}

/// The completeness computation, mirroring `crm scan`: primary-tier
/// hits only feed the "have" set (feeding legacy ids silently marks
/// unrelated primary releases as present).
fn run_completeness(
    dat_path: PathBuf,
    library_path: PathBuf,
    group: String,
) -> Result<Report, String> {
    let dat_group = match group.as_str() {
        "nointro" => crm_core::dat::DatGroup::NoIntro,
        "redump" => crm_core::dat::DatGroup::Redump,
        "tosec" => crm_core::dat::DatGroup::Tosec,
        "goodtools" => crm_core::dat::DatGroup::GoodTools,
        "libretro" => crm_core::dat::DatGroup::Libretro,
        other => crm_core::dat::DatGroup::Custom(other.to_string()),
    };
    let file =
        std::fs::File::open(&dat_path).map_err(|e| format!("{}: {e}", dat_path.display()))?;
    let dat: Dat =
        crm_dat::load(file, dat_group).map_err(|e| format!("{}: {e}", dat_path.display()))?;
    let collected = crm_identify::collect(&library_path, &crm_identify::Options::default())
        .map_err(|e| format!("{}: {e}", library_path.display()))?;
    let matcher = Matcher::new(Some(&dat), None);
    let mut have: HashSet<ReleaseId> = HashSet::new();
    let mut present = 0usize;
    let mut present_legacy = 0usize;
    let mut unknown = 0usize;
    for f in &collected.identified {
        let hashes = FileHashes::new(
            f.size,
            f.hashes.crc32,
            f.hashes.md5.clone(),
            f.hashes.sha1.clone(),
        );
        let classification = matcher.classify(&hashes);
        match classification.tier {
            Some(Tier::Primary) => {
                if let Some(id) = verdict_release(&classification.verdict) {
                    have.insert(id);
                    present += 1;
                }
            }
            Some(Tier::Legacy) => present_legacy += 1,
            None => unknown += 1,
        }
    }
    let missing: Vec<String> = missing_releases(&dat, &have)
        .iter()
        .map(|r| r.name.clone())
        .collect();
    Ok(Report {
        dat_name: dat.set.name.clone(),
        dat_version: dat.set.version.clone(),
        total_releases: dat.releases.len(),
        present,
        present_legacy,
        unknown,
        errors: collected.errors.len() + collected.walk_errors.len(),
        missing,
    })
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

    #[test]
    fn completeness_counts_present_and_missing() {
        let dir = tempfile::tempdir().unwrap();
        let dat_path = dir.path().join("test.dat");
        std::fs::write(&dat_path, DAT).unwrap();
        let library = dir.path().join("library");
        std::fs::create_dir_all(&library).unwrap();
        std::fs::write(library.join("game-usa.sfc"), b"abc").unwrap();
        std::fs::write(library.join("stray.bin"), b"not in the dat").unwrap();

        let report = run_completeness(dat_path, library, "custom".to_string()).unwrap();
        assert_eq!(report.dat_name, "Test System");
        assert_eq!(report.total_releases, 2);
        assert_eq!(report.present, 1);
        assert_eq!(report.unknown, 1);
        assert_eq!(report.missing, vec!["Game (Europe) (En,Fr,De)"]);
    }

    #[test]
    fn completeness_reports_bad_dat_path() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_completeness(
            dir.path().join("nope.dat"),
            dir.path().to_path_buf(),
            "custom".to_string(),
        )
        .unwrap_err();
        assert!(err.contains("nope.dat"), "{err}");
    }
}
