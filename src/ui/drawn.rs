use std::path::PathBuf;
use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

use super::dialogs::SortDialog;
use super::dialogs::{
    self, Asking, ComparisonDialog, ConfirmDelete, ContextMenu, FilterDialog, QuickIgnore,
};
use super::file::{FilePair, FileScreen};
use super::folder::FolderScreen;
use super::{Action, Canvas, Context, Launch, Shared, View};
use crate::command::{Command, Motion};
use crate::engine::Operation;
use crate::model::{Comparison, NodeId, Root};
use crate::settings::Paths;
use crate::side::{Side, Sides};

struct App {
    folder: tempfile::TempDir,
    long: String,
    shared: Shared,
}

impl App {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let long = "very-long-name-".repeat(12);
        for side in ["left", "right"] {
            let root = folder.path().join(side);
            std::fs::create_dir_all(root.join("folder/deeper")).unwrap();
            std::fs::write(root.join("folder/deeper/same.txt"), "same\n").unwrap();
            std::fs::write(root.join(&long), format!("{side} {long}\n").repeat(9)).unwrap();
        }
        std::fs::write(folder.path().join("left/folder/only-left 🎉.txt"), "1\n").unwrap();
        let paths = Paths {
            config: folder.path().join("config"),
            data: folder.path().join("data"),
            cache: folder.path().join("cache"),
        };
        let launch = Launch {
            roots: Sides::from_fn(|side| Root {
                path: folder.path().join(name(side)),
                ..Root::default()
            }),
            third: None,
            ignore: true,
            extra_ignore: Vec::new(),
            follow_links: false,
        };
        let shared = Shared::new(paths, launch);
        Self {
            folder,
            long,
            shared,
        }
    }

    fn scanned() -> Self {
        let mut app = Self::new();
        app.shared.rescan();
        app.settle(&mut FolderScreen::default());
        app
    }

    fn file(&self, side: Side) -> PathBuf {
        self.folder.path().join(name(side)).join(&self.long)
    }

    fn write(&self, path: &str) {
        let path = self.folder.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "x\n").unwrap();
    }

    // The first entry of the folders that the left side can delete.
    fn entry(&self) -> (&Comparison, NodeId) {
        let comparison = self.shared.comparison.as_ref().unwrap();
        let id = comparison
            .children(Comparison::ROOT)
            .iter()
            .find(|&&id| Operation::delete(comparison, id, Side::Left).is_some());
        (comparison, *id.unwrap())
    }

    fn context<'a>(shared: &'a mut Shared, actions: &'a mut Vec<Action>) -> Context<'a> {
        Context { shared, actions }
    }

    fn command(&mut self, view: &mut dyn View, command: Command) {
        view.command(
            command,
            &mut Self::context(&mut self.shared, &mut Vec::new()),
        );
    }

    fn keys(&mut self, view: &mut dyn View, keys: impl IntoIterator<Item = KeyCode>) {
        for code in keys {
            let key = KeyEvent::new(code, KeyModifiers::NONE);
            view.key(key, &mut Self::context(&mut self.shared, &mut Vec::new()));
        }
    }

    // Polls `view` until the jobs it started have ended.
    fn settle(&mut self, view: &mut dyn View) {
        let started = Instant::now();
        loop {
            let running = self.shared.jobs.any_running();
            if self.shared.poll_comparison().is_some() {
                view.comparison_changed(&Some, &self.shared);
            }
            view.poll(&mut Self::context(&mut self.shared, &mut Vec::new()));
            if !running
                && !self.shared.jobs.any_running()
                && !self.shared.is_scanning()
                && !self.shared.is_operating()
            {
                return;
            }
            assert!(started.elapsed().as_secs() < 20, "the jobs never ended");
            std::thread::yield_now();
        }
    }

    fn shown(&self, view: &mut dyn View) -> String {
        self.shown_at(view, 100, 24)
    }

    fn shown_at(&self, view: &mut dyn View, width: u16, height: u16) -> String {
        let area = Rect::new(0, 0, width, height);
        let mut buffer = Buffer::empty(area);
        view.draw(&mut Canvas {
            area,
            buffer: &mut buffer,
            shared: &self.shared,
            on_top: true,
        });
        buffer.content.iter().map(|cell| cell.symbol()).collect()
    }

    fn draw_at_every_size(&mut self, view: &mut dyn View) {
        for width in 1..=200 {
            for height in 1..=12 {
                let area = Rect::new(0, 0, width, height);
                view.draw(&mut Canvas {
                    area,
                    buffer: &mut Buffer::empty(area),
                    shared: &self.shared,
                    on_top: true,
                });
            }
        }
    }
}

fn name(side: Side) -> &'static str {
    match side {
        Side::Left => "left",
        Side::Right => "right",
    }
}

fn typed(text: &str) -> impl Iterator<Item = KeyCode> {
    text.chars().map(KeyCode::Char)
}

#[test]
fn the_folder_screen_draws_at_any_size() {
    let mut app = App::new();
    let mut screen = FolderScreen::default();
    app.draw_at_every_size(&mut screen);

    app.shared.rescan();
    app.settle(&mut screen);
    app.command(&mut screen, Command::ExpandAll);
    app.command(&mut screen, Command::OpenSearch);
    app.keys(&mut screen, typed("very"));
    let long = app.long.clone();
    app.shared
        .show_toast(format!("Not undone. It changed since: /{long}/{long}"));
    app.draw_at_every_size(&mut screen);
    app.shared.error = Some(format!("/{long}: No such file or directory"));
    app.draw_at_every_size(&mut screen);
}

#[test]
fn the_dialogs_of_an_entry_draw_at_any_size() {
    let mut app = App::scanned();
    let (comparison, id) = app.entry();
    let mut views: Vec<Box<dyn View>> = vec![
        Box::new(ContextMenu::new(comparison, id, Side::Left)),
        Box::new(QuickIgnore::new(&PathBuf::from(&app.long))),
        Box::new(SortDialog::new(app.shared.sort.mode)),
        Box::new(FilterDialog::new(app.shared.filter)),
        Box::new(ConfirmDelete::new(
            Operation::delete(comparison, id, Side::Left).unwrap(),
            Asking::Delete,
            Side::Left,
            None,
            None,
        )),
    ];
    for view in &mut views {
        app.draw_at_every_size(view.as_mut());
    }
}

#[test]
fn the_dialogs_that_take_text_draw_at_any_size() {
    let mut app = App::scanned();
    let long = app.long.clone();
    let editing: [(Command, Vec<KeyCode>); 3] = [
        (
            Command::OpenKeybindings,
            std::iter::once(KeyCode::Char('e'))
                .chain(typed(&long))
                .collect(),
        ),
        (
            Command::OpenPreferences,
            std::iter::once(KeyCode::Enter)
                .chain(typed(&long))
                .collect(),
        ),
        (
            Command::OpenIgnore,
            typed("a").chain(typed(&long)).collect(),
        ),
    ];
    for (command, keys) in editing {
        let mut view = dialogs::open(command, &mut app.shared).unwrap();
        app.draw_at_every_size(view.as_mut());
        app.keys(view.as_mut(), keys);
        app.draw_at_every_size(view.as_mut());
    }
}

#[test]
fn help_and_release_notes_draw_at_any_size() {
    let mut app = App::scanned();
    for (command, search) in [
        (Command::OpenHelp, "/pair"),
        (Command::OpenReleaseNotes, "/fix"),
    ] {
        let mut view = dialogs::open(command, &mut app.shared).unwrap();
        app.draw_at_every_size(view.as_mut());
        app.keys(view.as_mut(), typed(search));
        app.draw_at_every_size(view.as_mut());
    }
}

#[test]
fn the_file_screen_draws_at_any_size() {
    let mut app = App::scanned();
    let paths = Sides::from_fn(|side| app.file(side));
    let mut screen = FileScreen::new(FilePair {
        paths,
        third: None,
        node: None,
    });
    app.settle(&mut screen);
    app.draw_at_every_size(&mut screen);
}

// A delete is a rename into the trash: too quick to be caught running from a terminal.
#[test]
fn a_long_delete_says_that_it_runs() {
    let mut app = App::new();
    let mut screen = FolderScreen::default();
    app.shared.rescan();
    app.settle(&mut screen);

    let mut actions = Vec::new();
    screen.command(
        Command::Delete,
        &mut App::context(&mut app.shared, &mut actions),
    );
    let Some(Action::Open(mut dialog)) = actions.pop() else {
        panic!("no confirmation");
    };
    app.shown(dialog.as_mut());
    app.keys(dialog.as_mut(), typed("y"));
    assert!(!app.shown(&mut screen).contains("Deleting"));

    assert!(app.shared.announce(Instant::now() + Duration::from_secs(1)));
    let shown = app.shown(&mut screen);
    assert!(shown.contains("Deleting folder/…"), "{shown}");
    app.settle(&mut screen);
    assert!(!app.shown(&mut screen).contains("Deleting"));
}

#[test]
fn a_deletion_is_only_confirmed_with_its_whole_question_on_screen() {
    let mut app = App::new();
    let mut asked = Vec::new();
    for name in ["short".to_owned(), "n".repeat(114)] {
        let [file, folder, merged, replaced] =
            ["1", "2", "3", "4"].map(|first| format!("{first}{name}"));
        app.write(&format!("left/{file}"));
        for number in 0..250 {
            app.write(&format!("left/{folder}/{number}"));
            app.write(&format!("right/{replaced}/{number}"));
        }
        app.write(&format!("left/{replaced}"));
        app.write(&format!("left/{merged}/kept"));
        app.write(&format!("right/{merged}/lost"));
        app.write(&format!("right/{merged}/lost too"));
        let question = |name: &str, side| format!("Delete {name} from {side} panel?");
        let note = "250 files will go with it";
        asked.extend([
            (file.clone(), Asking::Delete, question(&file, "left")),
            (
                folder.clone(),
                Asking::Delete,
                question(&folder, "left") + note,
            ),
            (
                merged.clone(),
                Asking::Merge,
                question(&format!("2 files only in {merged}"), "right"),
            ),
            (
                replaced.clone(),
                Asking::Replace,
                question(&replaced, "right") + note,
            ),
        ]);
    }
    app.shared.rescan();
    app.settle(&mut FolderScreen::default());

    let bare = |text: &str| text.replace([' ', '┃', '↑', '↓'], "");
    for (name, asking, question) in asked {
        let comparison = app.shared.comparison.as_ref().unwrap();
        let children = comparison.children(Comparison::ROOT).iter();
        let id = *children
            .clone()
            .find(|&&id| comparison.name(id, Side::Left) == name.as_str())
            .unwrap();
        let (operation, side) = match asking {
            Asking::Delete => (Operation::delete(comparison, id, Side::Left), Side::Left),
            _ => (Operation::copy(comparison, id, Side::Right), Side::Right),
        };
        let mut dialog = ConfirmDelete::new(operation.unwrap(), asking, side, None, None);
        for (width, height) in (20..=120).flat_map(|width| (1..=14).map(move |h| (width, h))) {
            let shown = app.shown_at(&mut dialog, width, height);
            let mut actions = Vec::new();
            dialog.key(
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                &mut App::context(&mut app.shared, &mut actions),
            );
            let whole = bare(&shown).contains(&bare(&question));
            let confirmed = !actions.is_empty();
            assert!(
                whole || !confirmed,
                "{question} at {width}x{height}: {shown}"
            );
            assert!(confirmed || (width, height) != (120, 14), "{shown}");
        }
    }
    app.settle(&mut FolderScreen::default());
}

#[test]
fn a_long_copy_says_that_it_runs_beside_the_search_at_any_width() {
    let mut app = App::new();
    let long = "a-folder-with-a-long-name".repeat(4);
    app.write(&format!("left/{long}/file"));
    let mut screen = FolderScreen::default();
    app.shared.rescan();
    app.settle(&mut screen);
    app.command(&mut screen, Command::CopyTo(Side::Right));
    app.command(&mut screen, Command::OpenSearch);
    app.keys(&mut screen, typed("file"));
    app.shared.announce(Instant::now() + Duration::from_secs(1));

    for width in 24..=200 {
        let shown = app.shown_at(&mut screen, width, 24);
        assert!(shown.contains("Copying"), "{width}: {shown}");
        assert!(shown.contains("/file "), "{width}: {shown}");
    }
    app.settle(&mut screen);
}

// A scan that lands within the milliseconds of a jump can't be timed from a terminal.
#[test]
fn a_long_jump_is_still_made_when_the_listing_is_replaced_under_it() {
    let mut app = App::new();
    for number in 0..10_100 {
        app.write(&format!("left/a/{number}"));
        app.write(&format!("right/a/{number}"));
    }
    let mut screen = FolderScreen::default();
    app.shared.rescan();
    app.settle(&mut screen);

    app.command(&mut screen, Command::JumpToChange(Motion::Down));
    assert!(screen.holds_keys());
    screen.comparison_changed(&Some, &app.shared);
    assert!(!screen.holds_keys());

    let mut actions = Vec::new();
    screen.command(
        Command::Delete,
        &mut App::context(&mut app.shared, &mut actions),
    );
    let Some(Action::Open(mut dialog)) = actions.pop() else {
        panic!("no confirmation");
    };
    let shown = app.shown(dialog.as_mut());
    assert!(shown.contains("Delete only-left"), "{shown}");
}

#[test]
fn the_history_draws_at_any_size() {
    let mut app = App::scanned();
    let mut empty = dialogs::open(Command::OpenHistory, &mut app.shared).unwrap();
    app.draw_at_every_size(empty.as_mut());
    for _ in 0..3 {
        let (comparison, id) = app.entry();
        let delete = Operation::delete(comparison, id, Side::Left).unwrap();
        app.shared.operate(delete, None);
        app.settle(&mut FolderScreen::default());
        let mut view = dialogs::open(Command::OpenHistory, &mut app.shared).unwrap();
        app.draw_at_every_size(view.as_mut());
        app.keys(view.as_mut(), [KeyCode::Char('G'), KeyCode::Enter]);
        app.settle(view.as_mut());
        app.draw_at_every_size(view.as_mut());
    }
}

#[test]
fn the_comparison_draws_at_any_size() {
    let mut app = App::scanned();
    app.write("right/many/of/them.txt");
    app.shared.rescan();
    app.settle(&mut FolderScreen::default());
    for query in ["", "a long search 🎉"] {
        let comparison = app.shared.comparison.as_ref().unwrap();
        let mut dialog = ComparisonDialog::new(comparison, query, &app.shared);
        app.draw_at_every_size(&mut dialog);
        app.keys(&mut dialog, [KeyCode::Char('G')]);
        app.draw_at_every_size(&mut dialog);
    }
}

#[test]
fn quitting_starts_no_further_step_of_a_run() {
    let mut app = App::scanned();
    for _ in 0..2 {
        let (comparison, id) = app.entry();
        let delete = Operation::delete(comparison, id, Side::Left).unwrap();
        app.shared.operate(delete, None);
        app.settle(&mut FolderScreen::default());
    }
    let mut history = dialogs::open(Command::OpenHistory, &mut app.shared).unwrap();
    app.keys(history.as_mut(), [KeyCode::Char('G'), KeyCode::Enter]);
    app.shared.start_quitting();
    app.settle(history.as_mut());
    assert_eq!(app.shared.steps().done.len(), 1);
}

#[test]
fn comparing_dates_asked_during_an_update_applies_to_what_it_brings_back() {
    let mut app = App::new();
    for side in ["left", "right"] {
        app.write(&format!("{side}/folder/dated"));
    }
    let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
    let file = app.folder.path().join("left/folder/dated");
    let file = std::fs::File::options().write(true).open(file).unwrap();
    file.set_modified(old).unwrap();
    app.shared.rescan();
    app.settle(&mut FolderScreen::default());
    let dated = |app: &App| {
        let comparison = app.shared.comparison.as_ref().unwrap();
        let folder = comparison.children(Comparison::ROOT).iter().copied();
        let inside = folder.flat_map(|id| comparison.children(id).iter().copied());
        let id = inside
            .into_iter()
            .find(|&id| comparison.name(id, Side::Left) == "dated")
            .unwrap();
        (id, comparison.status(id))
    };
    let (id, same) = dated(&app);

    app.shared.refresh(id);
    assert!(app.shared.save_config(|config| config.compare_dates = true));
    // The change just made is reported first, then what the refresh brought back.
    app.shared.poll_comparison();
    app.settle(&mut FolderScreen::default());

    assert_ne!(dated(&app).1, same);
}

#[test]
fn a_preference_that_cannot_be_saved_is_not_hidden_by_the_scan_it_starts() {
    let mut app = App::scanned();
    // A folder where the file goes.
    std::fs::create_dir_all(app.shared.paths.config.join("config.json")).unwrap();

    assert!(
        !app.shared
            .save_config(|config| config.compare_contents = !config.compare_contents)
    );
    app.settle(&mut FolderScreen::default());

    let said = app.shared.toast().unwrap_or_default();
    assert!(said.starts_with("Failed to save preferences"), "{said}");
}
