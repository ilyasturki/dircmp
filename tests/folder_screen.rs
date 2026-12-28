use std::fs::File;
use std::time::{Duration, UNIX_EPOCH};

use crate::support::{Sandbox, find};

#[test]
fn folders_open_and_close_with_their_colours() {
    let sandbox = Sandbox::new();
    sandbox.write("left/same.txt", "same\n");
    sandbox.write("right/same.txt", "same\n");
    sandbox.write("left/folder/inside.txt", "left\n");
    sandbox.write("right/folder/inside.txt", "right, longer\n");
    let mut screen = sandbox.open(100, 24);

    screen.wait_for("folder/");
    screen.wait_for("same.txt");
    assert!(!screen.text().contains("inside.txt"));

    screen.press("l");
    screen.wait_for("inside.txt");
    screen.press("G");
    let colour = |text: &str| {
        screen.read(|shown| {
            let (row, column) = find(shown, text).unwrap();
            shown.cell(row, column).unwrap().fgcolor()
        })
    };
    assert_ne!(colour("inside.txt"), colour("same.txt"));

    screen.press("ggh");
    screen.wait_until("the folder closed", |shown| {
        find(shown, "inside.txt").is_none()
    });
    screen.press("q");
    assert_eq!(screen.wait_exit().exit_code(), 0);
}

#[test]
fn a_file_opens_and_closes() {
    let sandbox = Sandbox::new();
    sandbox.write("left/changed.txt", "one\n");
    sandbox.write("right/changed.txt", "two\n");
    let screen = sandbox.open(100, 24);

    screen.wait_for("1 diff");
    screen.press("\r");
    screen.wait_until("the file screen", |shown| find(shown, "1 diff").is_none());
    screen.press("q");
    screen.wait_for("1 diff");
}

#[test]
fn m_pairs_two_one_sided_entries_of_a_kind_in_the_same_folder() {
    let sandbox = Sandbox::new();
    for side in ["left", "right"] {
        sandbox.write(&format!("{side}/same.txt"), "same\n");
    }
    sandbox.write("left/gone/x", "x\n");
    sandbox.write("left/a.txt", "left\n");
    sandbox.write("right/b.txt", "right\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("same.txt");
    // Rows: gone/, a.txt, b.txt, same.txt
    let marked = |name: &'static str| {
        move |shown: &vt100::Screen| shown.contents().contains(&format!("[pair: {name}]"))
    };
    let unmarked = |shown: &vt100::Screen| !shown.contents().contains("[pair:");

    screen.press("jm");
    screen.wait_until("a.txt marked", marked("a.txt"));
    screen.press("m");
    screen.wait_until("the mark taken back", unmarked);
    screen.press("u");
    screen.wait_for("Nothing to undo");
    screen.press("U");
    screen.wait_for("Nothing to redo");

    screen.press("mkm");
    screen.wait_until("a folder's mark instead of a file's", marked("gone/"));

    screen.press("jjjm");
    screen.wait_until(
        "the folder's mark kept over an identical file",
        marked("gone/"),
    );

    screen.press("\tkm");
    screen.wait_until("a file's mark instead of a folder's", marked("b.txt"));

    screen.press("km");
    screen.wait_until("the file screen", |shown| find(shown, "same.txt").is_none());
    screen.press("q");
    screen.wait_for("same.txt");
}

#[test]
fn a_folder_pairing_is_undone_and_redone() {
    let sandbox = Sandbox::new();
    sandbox.write("left/old/f.txt", "one\n");
    sandbox.write("right/new/f.txt", "two\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("old/");
    screen.press("jm\tkm");
    screen.wait_for("paired: old/");

    screen.press("u");
    screen.wait_until("two one-sided folders again", |shown| {
        !shown.contents().contains("paired:") && shown.contents().contains("2 diffs")
    });

    screen.press("U");
    screen.wait_for("paired: old/");
}

#[test]
fn m_on_an_entry_of_another_folder_drops_the_mark() {
    let sandbox = Sandbox::new();
    sandbox.write("left/sub/c.txt", "left\n");
    sandbox.write("left/sub/same.txt", "same\n");
    sandbox.write("right/sub/same.txt", "same\n");
    sandbox.write("right/b.txt", "right\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("sub/");
    screen.press("ljm");
    screen.wait_for("[pair: c.txt]");

    screen.press("G\tm");

    screen.wait_until("the mark dropped, still on the folders", |shown| {
        !shown.contents().contains("[pair:") && shown.contents().contains("same.txt")
    });
}

#[test]
fn a_long_folder_keeps_the_old_blank_line_and_pages_by_what_it_shows() {
    let sandbox = Sandbox::new();
    for side in ["left", "right"] {
        for index in 1..=60 {
            sandbox.write(&format!("{side}/f{index:02}"), "x\n");
        }
    }
    let screen = sandbox.open(80, 20);
    screen.wait_for("f15");
    assert!(!screen.text().contains("f16"));

    screen.press("G");
    screen.wait_until("the last 15", |shown| {
        find(shown, "f46").is_some() && find(shown, "f45").is_none()
    });

    screen.press("zt");
    screen.press("gg");
    screen.wait_for("f01");
    screen.press("\x04\x04\x04");
    screen.wait_until("three half pages of 7 rows further", |shown| {
        find(shown, "f22").is_some() && find(shown, "f23").is_none()
    });
}

#[cfg(unix)]
#[test]
fn q_quits_while_the_folders_are_still_being_read() {
    let sandbox = Sandbox::new();
    for side in ["left/big.bin", "right/big.bin"] {
        let file = std::fs::File::create(sandbox.path(side)).unwrap();
        file.set_len(64 << 30).unwrap();
    }
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("Scanning directories...");

    screen.press("q");

    assert_eq!(screen.wait_exit().exit_code(), 0);
}

#[cfg(unix)]
#[test]
fn q_typed_right_after_escape_quits() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "x");
    for before in ["", "/a", "?"] {
        let mut screen = sandbox.open(100, 24);
        screen.wait_for("a.txt");
        screen.press(before);

        screen.press("\x1bq");

        assert_eq!(screen.wait_exit().exit_code(), 0);
    }
}

#[cfg(unix)]
#[test]
fn the_screen_answers_keys_while_a_big_copy_runs() {
    let sandbox = Sandbox::new();
    for number in 0..40_000 {
        sandbox.write(&format!("left/folder/{number}"), "x");
    }
    let screen = sandbox.open(100, 24);
    screen.wait_for("folder/");

    screen.press(">");
    let copied = || {
        let entries = std::fs::read_dir(sandbox.path("right")).unwrap();
        entries.count()
    };
    screen.wait_on("the copy to start", || copied() > 0);
    screen.press("?");

    screen.wait_for("Focus left panel");
    assert!(!sandbox.path("right/folder").exists(), "the copy had ended");
}

#[test]
fn search_finds_plain_and_accented_names_whatever_the_case() {
    let sandbox = Sandbox::new();
    for name in ["Report.TXT", "été.txt", "other.md"] {
        sandbox.write(&format!("left/{name}"), "x");
        sandbox.write(&format!("right/{name}"), "x");
    }
    let screen = sandbox.open(100, 24);
    screen.wait_for("other.md");

    screen.press("/rePORT.t");
    screen.wait_until("only the report", |shown| {
        find(shown, "Report.TXT").is_some() && find(shown, "other.md").is_none()
    });

    screen.press("\x1b");
    screen.wait_for("other.md");
    screen.press("/ÉT");
    screen.wait_until("only the accented name", |shown| {
        find(shown, "été.txt").is_some() && find(shown, "other.md").is_none()
    });
}

#[test]
fn a_tree_of_thousands_of_files_is_searched_filtered_and_jumped_through() {
    let sandbox = Sandbox::new();
    for number in 0..11_000 {
        sandbox.write(&format!("left/many/{number:05}"), "x");
        sandbox.write(&format!("right/many/{number:05}"), "x");
    }
    sandbox.write("left/many/05000", "changed");
    sandbox.write("left/other/deep/inside", "x");
    sandbox.write("right/other/deep/inside", "changed");
    sandbox.write("left/zed", "x");
    let screen = sandbox.open(100, 24);
    screen.wait_for("many/");

    let [changed, nested] = ["many/05000 ·", "other/deep/inside ·"]
        .map(|path| path.replace('/', std::path::MAIN_SEPARATOR_STR));
    screen.press("]c");
    screen.wait_for(&changed);
    screen.press("]c");
    screen.wait_for(&nested);
    screen.press("]c");
    screen.wait_for("only in left");
    screen.press("[c");
    screen.wait_for(&nested);

    screen.press("zMgg");
    screen.press("zR");
    screen.wait_for("00000");
    screen.press("/1099");
    screen.wait_for("12 matches");
    screen.press("9");
    screen.wait_until("the one file left", |shown| {
        find(shown, "2 matches").is_some() && find(shown, "10999").is_some()
    });
    screen.press("\x1b");
    screen.wait_for("00000");

    screen.press("f");
    screen.press("j");
    screen.press("\r");
    screen.wait_until("only what differs", |shown| {
        let listed = ["05000", "inside", "zed"];
        listed.iter().all(|name| find(shown, name).is_some()) && find(shown, "00000").is_none()
    });
}

#[test]
fn a_narrow_panel_drops_the_date_then_the_size_for_every_row() {
    let sandbox = Sandbox::new();
    let long = format!("z{}.txt", "n".repeat(100));
    for side in ["left", "right"] {
        for number in 10..60 {
            sandbox.write(&format!("{side}/{number}.txt"), "seven b");
        }
        sandbox.write(&format!("{side}/{long}"), "seven b");
    }
    let screen = sandbox.open(100, 24);
    screen.wait_for("10.txt");
    // Two borders, an icon, the names, a space, the size and the date.
    let beside_size = 2 + 2 + 12 + 1 + 7;
    let beside_date = 2 + 2 + 20 + 1 + 7 + 2 + "12/24/26, 10:12".len() as u16;
    for (panel, size, date) in [
        (beside_date, true, true),
        (beside_date - 1, true, false),
        (beside_size, true, false),
        (beside_size - 1, false, false),
    ] {
        screen.resize(2 * panel, 24);
        for (key, name) in [("gg", "10.txt"), ("G", "znnnn")] {
            screen.press(key);
            screen.wait_until("the same columns on every row", |shown| {
                let rows: Vec<String> = shown
                    .rows(0, 2 * panel)
                    .filter(|line| line.starts_with('┃') && line.contains(['.', '…']))
                    .collect();
                rows.iter().any(|row| row.contains(name))
                    && rows.iter().all(|row| {
                        row.ends_with('┃')
                            && row.chars().count() == usize::from(2 * panel)
                            && row.matches("7 B").count() == if size { 2 } else { 0 }
                            && row.matches(':').count() == if date { 2 } else { 0 }
                    })
            });
        }
    }
}

#[test]
fn a_focused_file_keeps_its_counts_and_sizes_beside_a_filter() {
    let sandbox = Sandbox::new();
    let folder = "a-folder-with-a-rather-long-name";
    sandbox.write("left/docs/api.md", "1\n2\n3\n");
    sandbox.write("right/docs/api.md", "1\n5\n");
    sandbox.write(&format!("left/{folder}/api.md"), "1\n2\n3\n");
    sandbox.write(&format!("right/{folder}/api.md"), "1\n5\n");
    let screen = sandbox.open(80, 24);
    screen.wait_for("docs");
    screen.press("/api\r");
    screen.wait_for("api.md");
    screen.press("G");
    let file = ["docs", "api.md"].join(std::path::MAIN_SEPARATOR_STR);
    screen.wait_for(&format!("{file} · +1 -2 · 6 B → 4 B"));
    screen.press("ggj");
    let end = ["", "api.md"].join(std::path::MAIN_SEPARATOR_STR);
    screen.wait_for(&format!("{end} · +1 -2 · 6 B → 4 B"));
}

#[test]
fn a_refused_undo_says_why_beside_a_long_name() {
    let sandbox = Sandbox::new();
    let name = format!("start{}end.txt", "u".repeat(88));
    sandbox.write(&format!("left/{name}"), "left\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("1 diff");
    screen.press(">");
    screen.wait_for("0 diffs");

    sandbox.write(&format!("right/{name}"), "changed since\n");
    screen.press("u");
    screen.wait_until("why, and both ends of the name", |shown| {
        shown.rows(0, 100).any(|line| {
            line.starts_with("Not undone. It changed since: start") && line.ends_with("uend.txt")
        })
    });
}

#[test]
fn the_reason_a_folder_cannot_be_read_wraps() {
    let sandbox = Sandbox::new();
    sandbox.write("left/a.txt", "x\n");
    sandbox.write("right/a.txt", "x\n");
    let screen = sandbox.open(30, 12);
    screen.wait_for("a.txt");

    std::fs::rename(sandbox.path("right"), sandbox.path("gone")).unwrap();
    let reason = match cfg!(windows) {
        true => "The system cannot find the path specified.",
        false => "No such file or directory",
    };
    screen.press("r");
    screen.wait_until("the whole reason", |shown| {
        let text = shown.contents();
        let words: Vec<&str> = text.split_whitespace().collect();
        let words = words.join(" ");
        words.contains("Error:") && words.contains(reason)
    });
}

#[cfg(unix)]
#[test]
fn the_empty_side_of_a_one_sided_row_is_red_and_an_identical_broken_link_dimmed() {
    let sandbox = Sandbox::new();
    for side in ["left", "right"] {
        sandbox.write(&format!("{side}/same.txt"), "same\n");
        std::os::unix::fs::symlink("nowhere", sandbox.path(&format!("{side}/broken"))).unwrap();
    }
    sandbox.write("right/only.txt", "right\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("only.txt");
    // Rows: broken@, only.txt, same.txt
    screen.press("j");

    let red = vt100::Color::Idx(1);
    screen.wait_until("a red bar on the side without the entry", |shown| {
        find(shown, "only.txt").is_some_and(|(row, _)| {
            let cell = shown.cell(row, 10).unwrap();
            cell.inverse() && cell.fgcolor() == red
        })
    });
    screen.read(|shown| {
        let (row, column) = find(shown, "broken@").unwrap();
        let icon = shown.cell(row, column + "broken@ ".len() as u16).unwrap();
        assert_eq!((icon.fgcolor(), icon.dim()), (red, true));
    });
}

#[test]
fn a_refused_undo_keeps_the_name_of_the_file_in_sight() {
    let sandbox = Sandbox::new();
    let deep = "a-long-folder-name/".repeat(5);
    sandbox.write(&format!("{deep}left/precious.txt"), "left\n");
    sandbox.write(&format!("{deep}right/precious.txt"), "right, longer\n");
    let roots = [format!("{deep}left"), format!("{deep}right")];
    let screen = sandbox.open_with(&[&roots[0], &roots[1]], 100, 24);
    screen.wait_for("1 diff");
    screen.press(">");
    screen.wait_for("0 diffs");

    sandbox.write(&format!("{deep}right/precious.txt"), "changed since\n");
    let file = ["", "right", "precious.txt"].join(std::path::MAIN_SEPARATOR_STR);
    screen.press("u");
    screen.wait_until("why, and which file", |shown| {
        let text = shown.contents();
        text.contains("Not undone. It changed since:") && text.contains(&file)
    });
}

#[test]
fn z_shift_d_hides_the_date_column_until_it_is_pressed_again() {
    let sandbox = Sandbox::new();
    sandbox.write("config/dircmp/config.json", r#"{"compareDates": true}"#);
    let long = "report-for-the-finance-team-2001.pdf";
    for (side, days) in [("left", 0), ("right", 400)] {
        let at = UNIX_EPOCH + Duration::from_secs(981_201_600 + days * 86_400);
        for name in ["dated.txt", long] {
            let written = sandbox.write(&format!("{side}/{name}"), "same\n");
            let file = File::options().write(true).open(written).unwrap();
            let day = if name == long {
                UNIX_EPOCH + Duration::from_secs(981_201_600)
            } else {
                at
            };
            file.set_modified(day).unwrap();
        }
    }
    let saved = || std::fs::read_to_string(sandbox.path("config/dircmp/config.json")).unwrap();
    // The status bar, under the panels, keeps its two dates.
    let rows_dated = |shown: &vt100::Screen| {
        shown
            .rows(0, 100)
            .any(|line| line.starts_with('┃') && line.contains("02/03/01"))
    };
    let status_dated = |shown: &vt100::Screen| {
        shown.rows(0, 100).any(|line| {
            line.starts_with("[all") && line.contains("02/03/01") && line.contains("03/10/02")
        })
    };

    let mut screen = sandbox.open(100, 24);
    screen.wait_until("the date column", |shown| {
        rows_dated(shown) && status_dated(shown) && find(shown, long).is_none()
    });
    screen.press("zD");
    screen.wait_until("no date column", |shown| {
        !rows_dated(shown)
            && status_dated(shown)
            && find(shown, long).is_some()
            && find(shown, "5 B").is_some()
            && find(shown, "Show dates: off").is_some()
    });
    assert!(saved().contains("\"showDates\": false"), "{}", saved());
    screen.press("q");
    screen.wait_exit();

    let screen = sandbox.open(100, 24);
    screen.wait_until("the column still hidden", |shown| {
        find(shown, long).is_some() && !rows_dated(shown)
    });
    screen.press("zD");
    screen.wait_until("the date column back", |shown| {
        rows_dated(shown) && find(shown, "Show dates: on").is_some()
    });
    assert!(!saved().contains("\"showDates\": false"), "{}", saved());
}

#[test]
fn z_shift_d_on_a_panel_too_narrow_for_dates_says_there_is_no_room() {
    let sandbox = Sandbox::new();
    sandbox.write("left/dated.txt", "same\n");
    sandbox.write("right/dated.txt", "same\n");
    let screen = sandbox.open(80, 24);
    screen.wait_for("dated.txt");

    screen.press("zD");
    screen.wait_for("Show dates: off");
    screen.press("zD");
    screen.wait_for("Show dates: on, no room");
    screen.resize(120, 24);
    // Only the wider screen has room for this hint: the new size is drawn.
    screen.wait_for("e: edit");
    screen.press("zDzD");
    screen.wait_until("plain on, the column there", |shown| {
        let text = shown.contents();
        text.contains("Show dates: on") && !text.contains("no room")
    });
}

#[cfg(unix)]
#[test]
fn a_date_key_whose_setting_cannot_be_saved_says_the_failure() {
    use std::os::unix::fs::PermissionsExt;

    let sandbox = Sandbox::new();
    sandbox.write("config/dircmp/config.json", "{}");
    sandbox.write("left/dated.txt", "same\n");
    sandbox.write("right/dated.txt", "same\n");
    let screen = sandbox.open(100, 24);
    screen.wait_for("dated.txt");

    let mode = |mode| std::fs::Permissions::from_mode(mode);
    let file = sandbox.path("config/dircmp/config.json");
    std::fs::set_permissions(&file, mode(0o400)).unwrap();
    for (key, state) in [("zD", "Show dates:"), ("zd", "Compare dates:")] {
        screen.press(key);
        screen.wait_until(state, |shown| {
            let text = shown.contents();
            text.contains("Failed to save preferences") && !text.contains(state)
        });
        screen.wait_until("the failure gone", |shown| {
            !shown.contents().contains("Failed to save")
        });
    }
}

#[test]
fn a_swap_right_after_a_copy_shows_without_another_key() {
    let sandbox = Sandbox::new();
    for number in 10..50 {
        sandbox.write(&format!("left/{number}.txt"), "new\n");
    }
    sandbox.write("right/other.txt", "other\n");
    let screen = sandbox.open(100, 50);
    screen.wait_for(" diff");
    for number in 10..50 {
        let swapped = number % 2 == 1;
        screen.press(if swapped { "<" } else { ">" });
        let copy = sandbox.path(&format!("right/{number}.txt"));
        screen.wait_until("the copy", |_| copy.exists());
        screen.press("zs");
        screen.wait_until("the panels swapped", |shown| {
            let on_the_left = find(shown, "other.txt").map(|(_, column)| column < 50);
            on_the_left == Some(!swapped)
        });
        screen.press("j");
    }
}

#[test]
fn a_sequence_that_fails_starts_again_from_the_key_just_pressed() {
    let sandbox = Sandbox::new();
    sandbox.write("left/kept", "x\n");
    let screen = sandbox.open(100, 30);
    screen.wait_for("kept");

    screen.press("gzd");

    screen.wait_for("Compare dates: on");
    assert!(!screen.text().contains("Confirm (y)"), "{}", screen.text());
}

#[cfg(unix)]
#[test]
fn the_last_copy_asked_stops_the_one_still_running_and_is_kept() {
    for quit in ["", "q"] {
        let mut sandbox = Sandbox::new();
        sandbox.write("left/aaa", "x\n");
        sandbox.write("left/bbb", "x\n");
        let [clip, hung] = ["clip", "hung"].map(|name| sandbox.path(name));
        // The first copy never finishes by itself.
        for program in ["bin/wl-copy", "bin/pbcopy"] {
            let body = format!(
                "text=$(cat); case \"$text\" in *aaa) echo $$ > '{}'; exec sleep 30;; esac; \
                 printf %s \"$text\" > '{}'",
                hung.display(),
                clip.display()
            );
            sandbox.script(program, &body);
        }
        let path = std::env::var("PATH").unwrap();
        let path = format!("{}:{path}", sandbox.path("bin").display());
        sandbox.set("PATH", &path);
        sandbox.set("WAYLAND_DISPLAY", "test");
        let screen = sandbox.open(100, 30);
        screen.wait_for("bbb");
        screen.press("y");
        let first = || std::fs::read_to_string(&hung).unwrap_or_default();
        screen.wait_on("the first copy", || first().ends_with('\n'));

        screen.press(&format!("jy{quit}"));

        screen.wait_on("the second copy", || {
            std::fs::read_to_string(&clip).is_ok_and(|clip| clip.ends_with("bbb"))
        });
        let alive = std::process::Command::new("kill")
            .args(["-0", first().trim()])
            .output()
            .unwrap();
        assert!(!alive.status.success(), "the first copy still runs");
    }
}
