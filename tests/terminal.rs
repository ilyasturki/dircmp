use std::io;

use dircmp::model::Root;
use dircmp::settings::Paths;
use dircmp::side::Sides;
use dircmp::ui::{self, Canvas, Context, Launch, Shared, Terminal, View};
use ratatui::crossterm::event::KeyEvent;
use ratatui::style::Style;

use crate::support::Sandbox;

struct PanicsOnKey;

impl View for PanicsOnKey {
    fn draw(&mut self, canvas: &mut Canvas) {
        canvas.buffer.set_string(0, 0, "app running", Style::new());
    }

    fn key(&mut self, _key: KeyEvent, _context: &mut Context) {
        panic!("on purpose");
    }
}

#[test]
#[ignore = "opened in a pseudo-terminal by a_panic_restores_the_terminal"]
fn app_that_panics() {
    let root = |path: &str| Root {
        path: path.into(),
        ..Root::default()
    };
    let shared = Shared::new(
        Paths::from_env(),
        Launch {
            roots: Sides::new(root("left"), root("right")),
            third: None,
            ignore: true,
            extra_ignore: Vec::new(),
            follow_links: false,
        },
    );
    let _ = ui::run(shared, Box::new(PanicsOnKey));
}

#[test]
#[ignore = "opened in a pseudo-terminal by an_error_restores_the_terminal"]
fn app_that_fails() -> io::Result<()> {
    let mut terminal = Terminal::enter()?;
    terminal.draw(|frame| {
        frame
            .buffer_mut()
            .set_string(0, 0, "app running", Style::new());
    })?;
    io::stdin().read_line(&mut String::new())?;
    Err(io::Error::other("on purpose"))
}

#[cfg(unix)]
fn assert_restored_after(app: &str) {
    let sandbox = Sandbox::new();
    let mut screen = sandbox.open_test(app);
    screen.wait_for("app running");
    assert!(screen.read(|shown| shown.alternate_screen() && shown.hide_cursor()));
    assert!(screen.read(vt100::Screen::bracketed_paste));

    screen.press("\n");

    assert!(!screen.wait_exit().success());
    assert!(screen.read(|shown| !shown.alternate_screen() && !shown.hide_cursor()));
    assert!(!screen.read(vt100::Screen::bracketed_paste));
    let text = screen.text();
    assert!(text.contains("on purpose"), "{text}");
}

#[cfg(unix)]
#[test]
fn a_panic_restores_the_terminal() {
    assert_restored_after("terminal::app_that_panics");
}

#[cfg(unix)]
#[test]
fn an_error_restores_the_terminal() {
    assert_restored_after("terminal::app_that_fails");
}

#[test]
fn a_resize_redraws_to_the_new_size() {
    let sandbox = Sandbox::new();
    for number in 0..60 {
        sandbox.write(&format!("left/file-{number:02}.txt"), "left\n");
    }
    let screen = sandbox.open(100, 20);
    screen.wait_for("file-00.txt");
    assert!(!screen.text().contains("file-30.txt"));

    screen.resize(80, 50);
    screen.wait_for("file-30.txt");
}

#[test]
fn a_held_key_loses_no_step() {
    let sandbox = Sandbox::new();
    for number in 0..200 {
        sandbox.write(&format!("left/file-{number:03}.txt"), "left\n");
    }
    let screen = sandbox.open(100, 20);
    screen.wait_for("file-000.txt");

    screen.press(&"j".repeat(199));
    screen.press("\x15");
    screen.press("\x04");
    screen.wait_for("file-199.txt");
}

#[cfg(unix)]
#[test]
fn an_external_program_gets_the_terminal_and_gives_it_back() {
    use std::os::unix::fs::PermissionsExt;

    use crate::support::find;

    let sandbox = Sandbox::new();
    sandbox.write("left/changed.txt", "one\n");
    sandbox.write("right/changed.txt", "two\n");
    let program = sandbox.write(
        "viewer",
        "#!/bin/sh\necho \"viewing $(cat \"$1\" \"$2\" | tr '\\n' ' ')\"\nread answer\n",
    );
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    sandbox.write(
        "config/dircmp/config.json",
        format!(r#"{{"diffCommand": "{}"}}"#, program.display()),
    );
    let screen = sandbox.open(100, 24);
    screen.wait_for("1 diff");

    screen.press("\r");
    screen.wait_until("the program on the normal screen", |shown| {
        !shown.alternate_screen()
            && !shown.bracketed_paste()
            && find(shown, "viewing one two").is_some()
    });
    screen.press("done\n");
    screen.wait_until("the app back", |shown| {
        shown.alternate_screen() && shown.bracketed_paste() && find(shown, "1 diff").is_some()
    });
}

#[cfg(unix)]
#[test]
fn a_termination_signal_restores_the_terminal() {
    let sandbox = Sandbox::new();
    sandbox.write("left/file.txt", "left\n");
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("file.txt");
    assert!(screen.read(|shown| shown.alternate_screen() && shown.hide_cursor()));

    let killed = std::process::Command::new("kill")
        .args(["-TERM", &screen.process_id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());

    assert!(!screen.wait_exit().success());
    assert!(screen.read(|shown| !shown.alternate_screen() && !shown.hide_cursor()));
}

#[cfg(unix)]
fn assert_gone_once_hung_up(screen: &mut crate::support::Screen) {
    screen.hang_up();
    // 129: it ended itself as after SIGHUP, neither killed nor by a panic.
    assert_eq!(screen.wait_gone(std::time::Duration::from_secs(1)), 129);
}

#[cfg(unix)]
#[test]
fn a_closed_terminal_ends_the_idle_app() {
    let sandbox = Sandbox::new();
    sandbox.write("left/file.txt", "left\n");
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("1 diff");

    assert_gone_once_hung_up(&mut screen);
}

#[cfg(unix)]
#[test]
fn a_closed_terminal_ends_the_app_while_it_loads() {
    let sandbox = Sandbox::new();
    for side in ["left/big.bin", "right/big.bin"] {
        let file = std::fs::File::create(sandbox.path(side)).unwrap();
        file.set_len(64 << 30).unwrap();
    }
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("Scanning");

    assert_gone_once_hung_up(&mut screen);
}

#[cfg(unix)]
#[test]
fn a_closed_terminal_ends_a_copy_and_leaves_no_half_of_it() {
    let sandbox = Sandbox::new();
    for number in 0..40_000 {
        sandbox.write(&format!("left/folder/{number}"), "x");
    }
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("folder/");

    screen.press(">");
    let target = || {
        let entries = std::fs::read_dir(sandbox.path("right")).unwrap();
        entries.count()
    };
    screen.wait_on("the copy to start", || target() > 0);
    assert_gone_once_hung_up(&mut screen);

    assert_eq!(target(), 0);
}

// As a terminal does it: the text is marked as a paste only for an app that asked for that.
// Windows consoles hand a paste over as keys, all at once.
fn paste(screen: &crate::support::Screen, text: &str) {
    if screen.read(vt100::Screen::bracketed_paste) {
        screen.send(&format!("\x1b[200~{text}\x1b[201~"));
    } else {
        let kept = |char: &char| !char.is_control() || matches!(char, '\r' | '\t');
        let text: String = text.replace("\r\n", "\r").replace('\n', "\r");
        screen.send(&text.chars().filter(kept).collect::<String>());
    }
}

#[test]
fn pasted_text_runs_no_command() {
    let sandbox = Sandbox::new();
    sandbox.write("left/changed.txt", "one\n");
    sandbox.write("right/changed.txt", "two two\n");
    let mut screen = sandbox.open(100, 24);
    screen.wait_for("1 diff");
    let untouched = || {
        let read = |path| std::fs::read_to_string(sandbox.path(path)).unwrap_or_default();
        assert_eq!(read("left/changed.txt"), "one\n");
        assert_eq!(read("right/changed.txt"), "two two\n");
    };

    // As keys, two characters cannot be told from a shortcut.
    let short = ["dy"].into_iter().filter(|_| cfg!(unix));
    for text in short.chain(["dyes", "<div>", "> a quoted reply"]) {
        paste(&screen, text);
    }
    screen.press("?");
    screen.wait_for("Keybindings");
    screen.press("q");
    screen.wait_for("1 diff");
    untouched();

    screen.press("d");
    screen.wait_for("Cancel (n)");
    paste(&screen, if cfg!(unix) { "y" } else { "yes" });
    screen.press("n");
    screen.wait_until("the dialog closed", |shown| {
        !shown.contents().contains("Cancel (n)")
    });
    untouched();

    screen.press("\r");
    screen.wait_until("the file screen", |shown| {
        !shown.contents().contains("1 diff")
    });
    paste(&screen, if cfg!(unix) { ">q" } else { ">qq" });
    screen.press("?");
    screen.wait_for("Keybindings");
    assert!(screen.text().contains("two two"), "{}", screen.text());
    untouched();
    screen.press("qqq");
    assert_eq!(screen.wait_exit().exit_code(), 0);
    assert!(!screen.read(vt100::Screen::bracketed_paste));
}

#[test]
fn a_paste_fills_the_focused_text_field() {
    let sandbox = Sandbox::new();
    sandbox.write("left/alpha.txt", "x\n");
    sandbox.write("left/beta.txt", "x\n");
    let screen = sandbox.open(100, 30);
    screen.wait_for("beta.txt");

    screen.press("/");
    screen.wait_for("2 matches");
    paste(&screen, "al\r\np\th\x07a\n");
    screen.wait_until("the text searched, on one line", |shown| {
        let text = shown.contents();
        text.contains("/alpha") && text.contains("1 match") && !text.contains("beta.txt")
    });
    screen.press("\x1b");
    screen.wait_for("beta.txt");

    screen.press("I");
    screen.wait_for("No patterns defined");
    screen.press("a");
    screen.wait_for("Add:");
    paste(&screen, "*.log\r\nq\n");
    screen.wait_for("Add: *.logq");
}

#[cfg(unix)]
#[test]
fn a_large_paste_never_hangs_a_text_field() {
    let sandbox = Sandbox::new();
    sandbox.write("left/alpha.txt", "x\n");
    let large = format!("{}END", "0123 ".repeat(200_000));
    for (field, ready) in [
        ("/", "1 match"),
        ("Ia", "Add:"),
        ("?/", "/"),
        ("n/", "/"),
        ("?e", "save"),
        (",\r", "Date locale:"),
    ] {
        let screen = sandbox.open(100, 30);
        screen.wait_for("alpha.txt");
        screen.press(field);
        screen.wait_for(ready);
        paste(&screen, &large);
        screen.wait_until("the end of the text", |shown| {
            shown
                .contents()
                .replace(['┃', ' ', '\n'], "")
                .contains("3END")
        });
    }
}
