use crate::support::Sandbox;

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
        !shown.alternate_screen() && find(shown, "viewing one two").is_some()
    });
    screen.press("done\n");
    screen.wait_until("the app back", |shown| {
        shown.alternate_screen() && find(shown, "1 diff").is_some()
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
