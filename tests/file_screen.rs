use crate::support::Sandbox;

#[test]
fn diff_of_two_files_compares_their_bytes() {
    let sandbox = Sandbox::new();
    sandbox.write("latin-left", b"caf\xe9\n");
    sandbox.write("latin-right", b"caf\xe8\n");
    sandbox.write("one", b"a\0b\n");
    sandbox.write("two", b"a\0c\n");

    let said = |left, right| {
        let output = sandbox.run(&["diff", left, right]);
        String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned()
    };
    assert!(!said("latin-left", "latin-right").contains("identical"));
    assert_eq!(said("one", "two"), "Binary files differ");
    assert_eq!(said("one", "one"), "Files are identical");
}
