use std::path::MAIN_SEPARATOR;

use crate::support::{Sandbox, Screen, find};

const CLEAR: &str = "\x15";
const ESCAPE: &str = "\x1b";

fn listed(screen: &Screen, names: &'static [&str], hidden: &'static [&str]) {
    screen.wait_until("the listed entries", |shown| {
        find(shown, "Ignore Patterns").is_none()
            && names.iter().all(|name| find(shown, name).is_some())
            && hidden.iter().all(|name| find(shown, name).is_none())
    });
}

fn two_files(sandbox: &Sandbox) {
    for side in ["left", "right"] {
        sandbox.write(&format!("{side}/kept.log"), "x\n");
        sandbox.write(&format!("{side}/kept.txt"), "x\n");
    }
}

#[test]
fn an_ignore_pattern_is_added_edited_and_deleted_and_outlives_the_app() {
    let sandbox = Sandbox::new();
    two_files(&sandbox);
    let mut screen = sandbox.open(100, 30);
    screen.wait_for("kept.log");

    screen.press("I");
    screen.wait_for("No patterns defined");
    screen.press("a");
    screen.wait_for("Add:");
    screen.press("*.log\r");
    screen.wait_for("d: delete");
    screen.press("q");
    listed(&screen, &["kept.txt"], &["kept.log"]);
    screen.press("q");
    screen.wait_exit();

    let mut screen = sandbox.open(100, 30);
    screen.wait_for("kept.txt");
    listed(&screen, &["kept.txt"], &["kept.log"]);
    screen.press("I");
    screen.wait_for("*.log");
    screen.press("\r");
    screen.wait_for("<enter>: save");
    screen.press(&format!("{CLEAR}*.txt\r"));
    screen.wait_for("d: delete");
    screen.press("q");
    listed(&screen, &["kept.log"], &["kept.txt"]);

    screen.press("I");
    screen.wait_for("*.txt");
    screen.press("d");
    screen.wait_for("No patterns defined");
    screen.press("q");
    listed(&screen, &["kept.log", "kept.txt"], &[]);
    screen.press("q");
    screen.wait_exit();
}

#[test]
fn a_preference_applies_at_once_and_outlives_the_app() {
    let sandbox = Sandbox::new();
    two_files(&sandbox);
    let mut screen = sandbox.open(100, 30);
    screen.wait_for("space: push");

    screen.press(",");
    screen.wait_for("Show help hints");
    screen.press("j\r");
    screen.wait_until("hints off", |shown| {
        shown
            .contents()
            .lines()
            .any(|line| line.contains("* Show help hints") && line.contains("no"))
    });
    screen.press("q");
    screen.wait_until("the hints gone", |shown| {
        find(shown, "Preferences").is_none() && find(shown, "space: push").is_none()
    });
    screen.press("q");
    screen.wait_exit();

    let screen = sandbox.open(100, 30);
    screen.wait_for("kept.txt");
    assert!(!screen.text().contains("space: push"));
}

#[test]
fn show_dates_in_the_preferences_hides_the_date_column_and_outlives_the_app() {
    let sandbox = Sandbox::new();
    two_files(&sandbox);
    let dated = |shown: &vt100::Screen| {
        shown
            .rows(0, 100)
            .any(|line| line.starts_with('┃') && line.contains("kept.txt") && line.contains(':'))
    };
    let mut screen = sandbox.open(100, 30);
    screen.wait_until("the dates", dated);

    screen.press(",");
    screen.wait_for("Show dates");
    screen.press("jjj\r");
    screen.wait_until("dates off", |shown| {
        shown
            .contents()
            .lines()
            .any(|line| line.contains("* Show dates") && line.contains("no"))
    });
    screen.press("q");
    screen.wait_until("the date column gone", |shown| {
        find(shown, "Preferences").is_none() && find(shown, "kept.txt").is_some() && !dated(shown)
    });
    screen.press("q");
    screen.wait_exit();

    let screen = sandbox.open(100, 30);
    screen.wait_until("still no date column", |shown| {
        find(shown, "kept.txt").is_some() && !dated(shown)
    });
}

#[test]
fn a_rebound_key_acts_at_once_and_outlives_the_app() {
    let sandbox = Sandbox::new();
    two_files(&sandbox);
    let mut screen = sandbox.open(100, 30);
    screen.wait_for("kept.txt");

    screen.press("K");
    screen.wait_for("Focus left panel");
    screen.press("e");
    screen.wait_for("esc: cancel");
    screen.press(&format!("{CLEAR}x\r"));
    screen.wait_for("d: reset");
    screen.press(ESCAPE);
    screen.wait_until("the list again", |shown| find(shown, "d: reset").is_none());
    screen.press("\tx.");
    screen.wait_for("Delete from left");
    screen.press(ESCAPE);
    screen.wait_until("the menu gone", |shown| {
        find(shown, "Delete from").is_none()
    });
    screen.press("q");
    screen.wait_exit();

    let screen = sandbox.open(100, 30);
    screen.wait_for("kept.txt");
    screen.press("\t.");
    screen.wait_for("Delete from right");
    screen.press(ESCAPE);
    screen.wait_until("the menu gone", |shown| {
        find(shown, "Delete from").is_none()
    });
    screen.press("x.");
    screen.wait_for("Delete from left");
}

#[test]
fn a_short_screen_keeps_the_question_of_a_confirmation_and_scrolls_the_rest() {
    let sandbox = Sandbox::new();
    sandbox.write("right/data/one", "1\n");
    sandbox.write("right/data/two", "2\n");
    let screen = sandbox.open(100, 30);
    screen.wait_for("data");
    screen.press("\td");
    screen.wait_for("Cancel (n)");

    for rows in [11, 8, 6] {
        screen.resize(100, rows);
        screen.wait_until("the question and its count", |shown| {
            shown.size().0.get() == rows
                && find(shown, "Delete data from right panel?").is_some()
                && find(shown, "2 files will go with it").is_some()
        });
    }
    screen.wait_for("↓");
    screen.press("jjj");
    screen.wait_for("Cancel (n)");
    screen.wait_for("↑");
}

#[test]
fn a_terminal_too_small_for_the_question_confirms_nothing() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "x\n");
    let screen = sandbox.open(100, 30);
    screen.wait_for("a.txt");
    screen.press("d");
    screen.wait_for("Delete a.txt from left panel?");

    screen.resize(20, 5);
    screen.wait_for("Terminal too");
    screen.press("yk\r");
    screen.wait_until("the dialog closed", |shown| {
        find(shown, "Terminal too").is_none()
    });
    screen.resize(100, 30);
    screen.wait_for("a.txt");
    assert!(sandbox.path("left/a.txt").exists());
}

#[test]
fn a_long_name_wraps_in_the_dialogs_that_show_it() {
    let sandbox = Sandbox::new();
    let name = format!("{}-the-end.txt", "long-name-".repeat(10));
    sandbox.write(&format!("left/{name}"), "x\n");
    let screen = sandbox.open(80, 24);
    screen.wait_for("long-name-");

    for (key, dialog) in [("d", "Cancel (n)"), (".", "Delete"), ("i", "Ignore:")] {
        screen.press(key);
        screen.wait_until(&format!("the whole name after {key:?}"), |shown| {
            find(shown, dialog).is_some() && find(shown, "-the-end.txt").is_some()
        });
        screen.press(ESCAPE);
        screen.wait_until("the dialog closed", |shown| {
            find(shown, "-the-end.txt").is_none()
        });
    }
}

#[test]
fn help_wraps_a_long_description() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(120, 35);
    screen.wait_for("Scanned in");
    screen.press("?");
    screen.wait_for("Keybindings");
    screen.press("/pair");
    screen.wait_for("diff them");
}

fn chosen(screen: &vt100::Screen, row: &str) -> bool {
    find(screen, row).is_some_and(|(line, column)| screen.cell(line, column).unwrap().inverse())
}

#[test]
fn the_dialog_edits_a_key_in_place_and_resets_it_keeping_the_search_and_the_line() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(200, 30);
    screen.wait_for("?: keybindings");
    assert!(!screen.text().contains("K: edit keybindings"));

    screen.press("?");
    screen.wait_for("<enter>: run | e: edit | d: reset | q: close");
    screen.press("/panel\rj");
    screen.wait_until("the second match chosen", |shown| {
        chosen(shown, "L  Focus right panel") && find(shown, "/panel (").is_some()
    });

    let title = find(&screen.read(Clone::clone), "Keybindings").unwrap().0;
    screen.press("e");
    screen.wait_until("the box no taller, its empty lines taken", |shown| {
        find(shown, "key, ctrl+key, gg").is_some()
            && find(shown, "esc: cancel").is_some()
            && find(shown, "Keybindings").is_some_and(|(row, _)| row == title)
    });
    screen.press(&format!("{CLEAR}x, ctrl+l\r"));
    screen.wait_until("the new keys, marked, on the line still chosen", |shown| {
        chosen(shown, "x/Ctrl+l *Focus right panel")
            && find(shown, "/panel (").is_some()
            && find(shown, "key, ctrl+key").is_none()
    });
    assert!(
        std::fs::read_to_string(sandbox.path("config/dircmp/keybindings.json"))
            .unwrap()
            .contains("ctrl+l")
    );

    screen.press("d");
    screen.wait_until("the default back, unmarked", |shown| {
        chosen(shown, "L  Focus right panel") && find(shown, "/panel (").is_some()
    });
}

#[test]
fn an_action_left_without_a_key_is_listed_and_given_one() {
    let sandbox = Sandbox::new();
    sandbox.write(
        "config/dircmp/keybindings.json",
        r#"{ "swapPanels": null }"#,
    );
    let screen = sandbox.open(100, 30);
    screen.wait_for("(empty)");

    screen.press("?/swap\r");
    screen.wait_until("the action, marked, with no key", |shown| {
        chosen(shown, "*Swap left and right panels") && find(shown, "zs *Swap").is_none()
    });
    screen.press("e");
    screen.wait_for("esc: cancel");
    screen.press("X\r");
    screen.wait_until("its key", |shown| {
        chosen(shown, "X *Swap left and right panels")
    });
}

#[test]
fn a_default_given_to_another_action_is_not_listed_even_after_a_reset() {
    let sandbox = Sandbox::new();
    sandbox.write(
        "config/dircmp/keybindings.json",
        r#"{ "swapPanels": "zD", "toggleShowDates": "X" }"#,
    );
    let screen = sandbox.open(100, 30);
    screen.wait_for("(empty)");

    screen.press("?/or hide\r");
    screen.wait_until("the key the user gave it", |shown| {
        chosen(shown, "X *Show or hide modification dates")
    });
    screen.press("d");
    screen.wait_until("unmarked, its default being taken", |shown| {
        chosen(shown, " Show or hide modification dates") && find(shown, "*Show or hide").is_none()
    });
    assert!(!screen.text().contains("zD"));
    screen.press("/");
    screen.press(&format!("{CLEAR}swap\r"));
    screen.wait_until("the key still with the other action", |shown| {
        chosen(shown, "zD *Swap left and right panels")
    });
}

#[test]
fn a_key_that_cannot_be_read_is_refused_with_the_reason() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(100, 30);
    screen.wait_for("(empty)");

    screen.press("?e");
    screen.wait_for("esc: cancel");
    screen.press(&format!("{CLEAR}Alt+x\r"));
    screen.wait_for("Unknown modifier \"alt\"");
    screen.press(ESCAPE);
    screen.wait_until("the list unchanged", |shown| {
        find(shown, "Unknown modifier").is_none() && chosen(shown, "H  Focus left panel")
    });
}

#[test]
fn a_low_terminal_shows_a_refused_key_under_the_field_it_was_typed_in() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(44, 12);
    screen.wait_for("(empty)");

    screen.press("?e");
    screen.wait_for("esc: cancel");
    screen.press(", zq\r");
    screen.wait_until("the field and the reason", |shown| {
        find(shown, "H, zq").is_some()
            && find(shown, "Sequences like \"zq\"").is_some()
            && find(shown, "other keys").is_some()
    });
}

#[test]
fn a_long_list_of_keys_wraps_between_two_keys() {
    let sandbox = Sandbox::new();
    sandbox.write(
        "config/dircmp/keybindings.json",
        r#"{ "focusLeft": ["x", "ctrl+l", "ctrl+g", "ctrl+o", "ctrl+p", "ctrl+n"] }"#,
    );
    let screen = sandbox.open(100, 30);
    screen.wait_for("(empty)");

    screen.press("?");
    screen.wait_until("whole keys on both lines", |shown| {
        find(shown, "x/Ctrl+l/Ctrl+g/ *Focus left panel").is_some()
            && find(shown, "Ctrl+o/Ctrl+p/").is_some()
    });
}

#[test]
fn enter_runs_the_chosen_action_in_the_dialog_opened_with_the_question_mark() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(100, 30);
    screen.wait_for("(empty)");

    screen.press("?/preferences\r\r");
    screen.wait_for("Show help hints");
}

#[test]
fn enter_changes_the_keys_in_the_dialog_opened_with_k() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(100, 30);
    screen.wait_for("(empty)");

    screen.press("K/preferences\r");
    screen.wait_for("<enter>: edit | d: reset | q: close");
    screen.press("\r");
    screen.wait_for("key, ctrl+key, gg");
    assert!(!screen.text().contains("Show help hints"));
}

#[test]
fn a_disabled_action_is_not_run_from_the_dialog() {
    let sandbox = Sandbox::new();
    sandbox.write(
        "config/dircmp/keybindings.json",
        r#"{ "preferences": null }"#,
    );
    let screen = sandbox.open(100, 30);
    screen.wait_for("(empty)");

    screen.press("?/preferences\r\r");
    screen.wait_for("Disabled: e gives it a key");
    assert!(!screen.text().contains("Show help hints"));
    screen.press("e");
    screen.wait_for("key, ctrl+key, gg");
}

#[test]
fn a_long_entry_in_a_text_field_shows_all_of_it_and_the_cursor() {
    let sandbox = Sandbox::new();
    two_files(&sandbox);
    let screen = sandbox.open(80, 24);
    screen.wait_for("kept.log");
    screen.press("I");
    screen.wait_for("No patterns defined");
    screen.press("a");
    screen.wait_for("Add:");

    screen.press(&format!("START{}END", "a".repeat(80)));
    screen.press("\x1b[D\x1b[D\x1b[D");
    screen.wait_until("both ends and the cursor on the E of END", |shown| {
        find(shown, "START").is_some()
            && find(shown, "END")
                .is_some_and(|(row, column)| shown.cell(row, column).unwrap().inverse())
    });
}

#[cfg(unix)]
#[test]
fn a_text_taller_than_its_dialog_follows_the_cursor() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "x");
    let typed: String = (0..100).map(|number| format!("{number:03}")).collect();
    let (columns, rows) = (40, 8);
    for open in ["Ia", ",\r", "?e", "?/", "n/"] {
        let screen = sandbox.open(columns, rows);
        screen.wait_for("a.txt");
        screen.press(open);
        screen.press(&typed);
        screen.press(&"\x1b[D".repeat(200));
        screen.press("@\x1b[D");
        screen.wait_until("the cursor on what was typed last", |shown| {
            let mut cells = (0..rows).flat_map(|row| (0..columns).map(move |column| (row, column)));
            cells.any(|(row, column)| {
                let cell = shown.cell(row, column);
                cell.is_some_and(|cell| cell.inverse() && cell.contents() == "@")
            })
        });
    }
}

#[test]
fn ignoring_a_very_long_name_keeps_both_choices_in_sight() {
    let sandbox = Sandbox::new();
    sandbox.write(&format!("left/{}.txt", "n".repeat(111)), "x");
    let screen = sandbox.open(40, 12);
    screen.wait_for("nnn");
    screen.press("i");
    screen.wait_until("both choices, the first selected", |shown| {
        find(shown, "▸ This comparison  /n").is_some() && find(shown, "  Global  /n").is_some()
    });
    screen.press("j");
    screen.wait_until("both choices, the second selected", |shown| {
        find(shown, "  This comparison  /n").is_some() && find(shown, "▸ Global  /n").is_some()
    });
}

#[test]
fn the_keybindings_list_shows_seven_actions_and_its_hints_at_80x24() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(80, 24);
    screen.wait_for("(empty)");

    screen.press("?");
    screen.wait_until("the seventh action above the hints", |shown| {
        find(shown, "Redo last undone action").is_some() && find(shown, "q: close").is_some()
    });
}

#[test]
fn a_low_terminal_shows_all_of_a_long_field_before_and_after_a_refusal() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(44, 12);
    screen.wait_for("(empty)");

    screen.press("?/modification\r");
    screen.press("e");
    screen.wait_until("the label and the typed key", |shown| {
        find(shown, "zd").is_some() && find(shown, "esc: cancel").is_some()
    });
    screen.press(",zq\r");
    screen.wait_until("the field and the reason", |shown| {
        find(shown, "Toggle comparing modification").is_some()
            && find(shown, "zd,zq").is_some()
            && find(shown, "with other keys").is_some()
    });
}

#[cfg(unix)]
#[test]
fn escape_typed_fast_before_a_key_closes_a_dialog_and_runs_nothing() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "from the left\n");
    sandbox.write("right/a.txt", "on the right\n");
    let screen = sandbox.open(120, 40);
    screen.wait_for("[1 diff]");

    for (open, shown, typed) in [
        ("?/copy entry to right\r", "<enter>: run", "\r"),
        ("i", "<enter>: select", "\r"),
        ("i", "<enter>: select", "1"),
        ("sj", "r: reverse", "\r"),
        ("fj", "<space>: apply", "\r"),
        (",", "Show help hints", "\r"),
        ("I", "No patterns defined", "\r"),
    ] {
        screen.press(open);
        screen.wait_for(shown);
        screen.send(&format!("{ESCAPE}{typed}"));
        screen.wait_until(&format!("{shown:?} closed"), |now| {
            find(now, shown).is_none()
        });
        let text = screen.text();
        assert!(!text.contains("Add:"), "{text}");
    }

    let text = screen.text();
    for kept in ["a.txt", "[all (f)]", "[name ↑ (s/S)]", "[1 diff]"] {
        assert!(text.contains(kept), "{kept}: {text}");
    }
    let right = std::fs::read_to_string(sandbox.path("right/a.txt")).unwrap();
    assert_eq!(right, "on the right\n");
}

#[cfg(unix)]
#[test]
fn escape_typed_fast_before_enter_in_a_field_saves_nothing() {
    let sandbox = Sandbox::new();
    two_files(&sandbox);
    let screen = sandbox.open(100, 40);
    screen.wait_for("kept.log");
    let dropped = |field: &str, typed: &str| {
        screen.wait_for(field);
        screen.press(typed);
        screen.wait_for(typed);
        screen.send(&format!("{ESCAPE}\r"));
        screen.wait_until(&format!("{field:?} closed"), |now| {
            find(now, field).is_none()
        });
    };

    screen.press("Ia");
    dropped("Add:", "kept.log");
    screen.press("q");
    screen.wait_until("the list closed", |now| find(now, "No patterns").is_none());

    screen.press(",G\r");
    dropped("Diff command:", "vimdiff");
    screen.press("q");
    screen.wait_until("the preferences closed", |now| {
        find(now, "Show help").is_none()
    });

    screen.press(&format!("?/switch panel\re{CLEAR}"));
    dropped("key, ctrl+key", "%");
    screen.press("q");
    screen.wait_until("the keys closed", |now| find(now, "<enter>: run").is_none());

    assert!(screen.text().contains("kept.log"));
    assert!(!sandbox.path("config/dircmp/config.json").exists());
    assert!(!sandbox.path("config/dircmp/keybindings.json").exists());
    assert!(!sandbox.path("data/dircmp/ignore").exists());
}

#[test]
fn an_action_given_an_empty_list_of_keys_is_not_run_from_the_dialog() {
    let sandbox = Sandbox::new();
    sandbox.write("config/dircmp/keybindings.json", r#"{ "preferences": [] }"#);
    let screen = sandbox.open(100, 30);
    screen.wait_for("(empty)");

    screen.press("?/preferences\r\r");
    screen.wait_for("Disabled: e gives it a key");
    assert!(!screen.text().contains("Show help hints"));
}

#[test]
fn keys_saved_as_they_were_shown_keep_the_one_that_works_in_one_view() {
    let sandbox = Sandbox::new();
    sandbox.write("config/dircmp/keybindings.json", r#"{ "swapPanels": "%" }"#);
    let screen = sandbox.open(100, 30);
    screen.wait_for("(empty)");

    screen.press("?/switch panel\r");
    screen.wait_until("the action, its taken key unlisted", |shown| {
        chosen(shown, "Tab  Switch panel focus")
    });
    screen.press("e");
    screen.wait_for("esc: cancel");
    screen.press("\r");

    screen.wait_until("the field closed, the action unmarked", |shown| {
        find(shown, "esc: cancel").is_none() && chosen(shown, "Tab  Switch panel focus")
    });
    let saved = std::fs::read_to_string(sandbox.path("config/dircmp/keybindings.json")).unwrap();
    assert!(!saved.contains("switchPanel"), "{saved}");
}

#[test]
fn the_field_opens_under_the_name_in_a_box_that_neither_moves_nor_grows() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(100, 24);
    screen.wait_for("(empty)");
    screen.press("K");
    screen.wait_for("Focus left panel");
    let at = |text: &str| screen.read(|shown| find(shown, text));
    let frame = || (at("Keybindings"), at("<enter>: "));

    // The second action, then the last one the list shows, whose field needs the room above it.
    for (keys, name) in [("j", "Focus right panel"), ("jjjjj", "Redo last undone")] {
        screen.press(keys);
        screen.wait_until("the action chosen", |shown| chosen(shown, name));
        let (listed, place) = (frame(), at(name).unwrap());
        screen.press("e");
        screen.wait_for("esc: cancel");

        let (row, column) = at(name).unwrap();
        assert_eq!(column, place.1);
        assert!(
            name.starts_with("Redo") || row == place.0,
            "{}",
            screen.text()
        );
        assert_eq!(
            at("key, ctrl+key, gg, or several: k, up"),
            Some((row + 2, column))
        );
        assert_eq!(frame(), listed, "{}", screen.text());

        screen.press(&format!("{CLEAR}Alt+x\r"));
        screen.wait_for("Unknown modifier");
        assert_eq!(at("Alt+x"), Some((row + 1, column)));
        assert_eq!(at("Unknown modifier"), Some((row + 2, column)));
        assert_eq!(at("key, ctrl+key"), None);
        assert_eq!(frame(), listed, "{}", screen.text());

        screen.press(ESCAPE);
        screen.wait_until("the list again", |shown| {
            find(shown, "esc: cancel").is_none()
        });
        assert_eq!(frame(), listed);
    }
}

#[test]
fn a_low_terminal_keeps_the_name_of_the_action_above_its_field() {
    let sandbox = Sandbox::new();
    for (columns, rows, keys, name, field) in [
        (80, 18, "j", &["Focus right panel"][..], "L"),
        (80, 14, "j", &["Focus right panel"], "L"),
        (60, 16, "j", &["Focus right panel"], "L"),
        (
            40,
            14,
            "/modification\r",
            &["Toggle comparing", "modification dates"],
            "zd",
        ),
    ] {
        let screen = sandbox.open(columns, rows);
        screen.wait_for("(empty)");
        screen.press("?");
        screen.wait_for("<enter>: run");
        screen.press(keys);
        screen.wait_until("the action chosen", |shown| chosen(shown, name[0]));
        let title = screen.read(|shown| find(shown, "Keybindings"));
        screen.press("e");
        screen.wait_for("esc: cancel");

        let at = |text: &str| screen.read(|shown| find(shown, text));
        let (row, column) = at(name[0]).unwrap_or_else(|| panic!("{}", screen.text()));
        for (line, below) in name.iter().zip(row..) {
            assert_eq!(at(line), Some((below, column)), "{}", screen.text());
        }
        let under = row + u16::try_from(name.len()).unwrap();
        let typed = screen.read(|shown| {
            shown
                .cell(under, column)
                .map(|cell| cell.contents().to_owned())
        });
        assert_eq!(typed.as_deref(), Some(&field[..1]), "{}", screen.text());
        assert_eq!(at("Keybindings"), title, "{}", screen.text());

        // A field too long for the window makes it grow rather than cover the name.
        screen.press(&"x".repeat(150));
        screen.wait_until("the name above the long field", |shown| {
            find(shown, name[0]).is_some() && find(shown, &"x".repeat(20)).is_some()
        });
    }
}

#[test]
fn a_refused_key_always_shows_why_on_a_low_terminal() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(40, 12);
    screen.wait_for("(empty)");
    screen.press("?");
    screen.wait_for("<enter>: run");
    screen.press("je");
    screen.wait_for("esc: cancel");
    let why = ["Sequences like", "be combined with other", "keys"];
    let shown_with = |field: &'static str| {
        move |shown: &vt100::Screen| {
            find(shown, field).is_some() && why.iter().all(|line| find(shown, line).is_some())
        }
    };

    screen.press(",f1,f2,f3,f4,f5,f6,f7,f8,f9,f10,f11,f12,ctrl+a,ctrl+b,ctrl+d\r");
    screen.wait_until("why, under the end of the field", shown_with("+b,ctrl+d"));

    // Home, then Enter again: the field's end gives way, not the reason.
    screen.press("\x1b[H");
    screen.wait_until("the reason gone", |shown| find(shown, why[0]).is_none());
    screen.press("\r");
    screen.wait_until("why, under the start of the field", shown_with("L,f1,f2"));
}

#[test]
fn a_dialog_shows_all_of_a_name_with_half_width_sound_marks() {
    let sandbox = Sandbox::new();
    let name = "ｶﾞｷﾞｸﾞｹﾞｺﾞｻﾞｼﾞｽﾞｾﾞｿﾞ-dir";
    sandbox.write(&format!("left/{name}/a.txt"), "x\n");
    let screen = sandbox.open(120, 30);
    screen.wait_for("ｶﾞｷﾞ");

    screen.press("d");
    screen.wait_for("Confirm (y)");
    // Not the whole line: this terminal gives the marks no column, and shifts what follows them.
    let path = format!("{MAIN_SEPARATOR}left{MAIN_SEPARATOR}{name}");
    for whole in [format!("Delete {name}"), path] {
        assert!(screen.text().contains(&whole), "{}", screen.text());
    }
    screen.press("n");
    screen.wait_until("the question gone", |shown| {
        find(shown, "Confirm (y)").is_none()
    });

    screen.press("i");
    screen.wait_for("<enter>: select");
    let pattern = format!("  /{name}");
    assert!(screen.text().contains(&pattern), "{}", screen.text());
}

#[test]
fn a_comma_typed_after_a_key_is_not_part_of_it() {
    let sandbox = Sandbox::new();
    let screen = sandbox.open(100, 30);
    screen.wait_for("(empty)");
    screen.press("K");
    screen.wait_for("Focus left panel");

    screen.press("e");
    screen.wait_for("esc: cancel");
    screen.press(&format!("{CLEAR}x,\r"));
    screen.wait_for("d: reset");
    let saved = std::fs::read_to_string(sandbox.path("config/dircmp/keybindings.json")).unwrap();
    assert!(saved.contains(r#""focusLeft": "x""#), "{saved}");

    // The comma alone is still the comma, which the preferences have.
    screen.press("e");
    screen.wait_for("esc: cancel");
    screen.press(&format!("{CLEAR},\r"));
    screen.wait_for("\",\" is taken");
}

#[test]
fn the_dialog_and_the_keys_follow_the_file_and_keep_the_keys_when_it_cannot_be_read() {
    let sandbox = Sandbox::new();
    two_files(&sandbox);
    let screen = sandbox.open(100, 30);
    screen.wait_for("kept.txt");

    sandbox.write(
        "config/dircmp/keybindings.json",
        r#"{ "preferences": "x" }"#,
    );
    screen.press("K");
    screen.wait_until("the key of the file", |shown| {
        find(shown, "x *Open preferences").is_some() || find(shown, "d: reset").is_some()
    });
    screen.press(ESCAPE);
    screen.wait_until("the dialog gone", |shown| find(shown, "d: reset").is_none());
    screen.press("x");
    screen.wait_for("Show help hints");
    screen.press("q");
    screen.wait_until("the preferences gone", |shown| {
        find(shown, "Show help hints").is_none()
    });

    // Half saved by an editor.
    sandbox.write("config/dircmp/keybindings.json", r#"{ "preferences": "#);
    screen.press("K");
    screen.wait_for("Current keys are kept. Cannot read");
    screen.press(ESCAPE);
    screen.wait_until("the dialog gone", |shown| find(shown, "d: reset").is_none());
    screen.press("x");
    screen.wait_for("Show help hints");
}

#[test]
fn spaces_typed_at_either_end_of_a_pattern_stay_in_it() {
    let sandbox = Sandbox::new();
    for name in [" first.txt", "first.txt", "last "] {
        // Windows drops a name's last space.
        if cfg!(windows) && name.ends_with(' ') {
            continue;
        }
        sandbox.write(&format!("left/{name}"), "x\n");
    }
    let screen = sandbox.open(100, 30);
    screen.wait_for("first.txt");
    screen.press("I");
    screen.wait_for("This comparison:");

    screen.press("a first.txt\r");
    screen.wait_for("\\ first.txt");
    screen.press("alast\\ \r");
    screen.wait_until("the second pattern saved", |shown| {
        find(shown, "Add:").is_none() && find(shown, "last\\").is_some()
    });
    let pairs = sandbox.path("data/dircmp/pairs");
    let file = std::fs::read_dir(pairs).unwrap().next().unwrap().unwrap();
    let written = std::fs::read_to_string(file.path()).unwrap();
    assert!(
        written.ends_with("\n\\ first.txt\nlast\\ \n"),
        "{written:?}"
    );
}
