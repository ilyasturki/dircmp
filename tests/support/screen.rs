use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

const PATIENCE: Duration = Duration::from_secs(20);
const TYPING: Duration = Duration::from_millis(60);

struct Output {
    parser: vt100::Parser,
    ended: bool,
    received: usize,
}

type Shared<T> = Arc<(Mutex<T>, Condvar)>;

pub struct Screen {
    child: Box<dyn Child + Send + Sync>,
    master: Option<Box<dyn MasterPty + Send>>,
    input: Arc<Mutex<Box<dyn Write + Send>>>,
    last_sent: Mutex<Option<Instant>>,
    output: Shared<Output>,
    #[cfg_attr(not(unix), allow(dead_code))]
    hanging_up: Arc<AtomicBool>,
}

impl Screen {
    pub(super) fn start(command: CommandBuilder, columns: u16, rows: u16) -> Self {
        let pty = native_pty_system().openpty(size(columns, rows)).unwrap();
        let child = pty.slave.spawn_command(command).unwrap();
        drop(pty.slave);
        let input = Arc::new(Mutex::new(pty.master.take_writer().unwrap()));
        let output = Arc::new((
            Mutex::new(Output {
                parser: vt100::Parser::new(cells(rows), cells(columns), 0),
                ended: false,
                received: 0,
            }),
            Condvar::new(),
        ));
        let hanging_up = Arc::new(AtomicBool::new(false));
        std::thread::spawn({
            let mut reader = pty.master.try_clone_reader().unwrap();
            let input = Arc::clone(&input);
            let output = Arc::clone(&output);
            let hanging_up = Arc::clone(&hanging_up);
            move || {
                let mut buffer = [0; 65536];
                while let Ok(length @ 1..) = reader.read(&mut buffer) {
                    if hanging_up.load(Ordering::Acquire) {
                        break;
                    }
                    let bytes = &buffer[..length];
                    // Windows starts nothing until its question about the cursor is answered.
                    if bytes.windows(4).any(|part| part == b"\x1b[6n") {
                        let _ = input.lock().unwrap().write_all(b"\x1b[1;1R");
                    }
                    let mut shown = output.0.lock().unwrap();
                    shown.parser.process(bytes);
                    shown.received += length;
                    drop(shown);
                    output.1.notify_all();
                }
                drop((reader, input));
                output.0.lock().unwrap().ended = true;
                output.1.notify_all();
            }
        });
        Self {
            child,
            master: Some(pty.master),
            input,
            last_sent: Mutex::new(None),
            output,
            hanging_up,
        }
    }

    // Closes the terminal under the app, as a closed window or a cut ssh does.
    #[cfg(unix)]
    pub fn hang_up(&mut self) {
        let name = self.master.as_ref().unwrap().tty_name().unwrap();
        let mut slave = std::fs::File::options()
            .read(true)
            .write(true)
            .open(name)
            .unwrap();
        // Closing the writer types its end-of-file key, which would wake the app first.
        let quiet = std::process::Command::new("stty")
            .args(["eof", "undef"])
            .stdin(slave.try_clone().unwrap())
            .status()
            .unwrap();
        assert!(quiet.success());
        self.hanging_up.store(true, Ordering::Release);
        // The reader only lets go of the terminal once something is written to it.
        slave.write_all(b" ").unwrap();
        self.wait("the reader to let go", |output| output.ended);
        drop(slave);
        *self.input.lock().unwrap() = Box::new(std::io::sink());
        self.master = None;
    }

    // The exit code, once the app is gone by itself.
    #[cfg(unix)]
    pub fn wait_gone(&mut self, patience: Duration) -> u32 {
        let deadline = Instant::now() + patience;
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.exit_code();
            }
            assert!(
                Instant::now() < deadline,
                "the app outlived its terminal by {patience:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// One key after the other: Windows takes keys that come together for a paste.
    pub fn press(&self, keys: &str) {
        if cfg!(unix) {
            return self.send(keys);
        }
        let mut rest = keys;
        while let Some(first) = rest.chars().next() {
            let length = match rest.starts_with("\x1b[") {
                true => {
                    2 + rest[2..]
                        .find(|char: char| char.is_ascii_alphabetic())
                        .unwrap()
                        + 1
                }
                false => first.len_utf8(),
            };
            let (key, after) = rest.split_at(length);
            self.send(key);
            rest = after;
        }
    }

    pub fn send(&self, keys: &str) {
        let mut last_sent = self.last_sent.lock().unwrap();
        if let Some(last_sent) = last_sent.filter(|_| cfg!(windows)) {
            std::thread::sleep(TYPING.saturating_sub(last_sent.elapsed()));
        }
        let mut input = self.input.lock().unwrap();
        input.write_all(keys.as_bytes()).unwrap();
        input.flush().unwrap();
        *last_sent = Some(Instant::now());
    }

    pub fn resize(&self, columns: u16, rows: u16) {
        let mut output = self.output.0.lock().unwrap();
        output
            .parser
            .screen_mut()
            .set_size(cells(rows), cells(columns));
        self.master
            .as_ref()
            .unwrap()
            .resize(size(columns, rows))
            .unwrap();
    }

    /// Resizes, then waits for the app to write something.
    #[cfg(unix)]
    pub fn redraw_at(&self, columns: u16, rows: u16) {
        let before = self.output.0.lock().unwrap().received;
        self.resize(columns, rows);
        self.wait("a redraw", |output| output.received > before);
    }

    pub fn wait_for(&self, text: &str) {
        self.wait_until(&format!("{text:?} on screen"), |screen| {
            screen.contents().contains(text)
        });
    }

    pub fn wait_until(&self, what: &str, reached: impl Fn(&vt100::Screen) -> bool) {
        self.wait(what, |output| reached(output.parser.screen()));
    }

    #[cfg(unix)]
    pub fn wait_on(&self, what: &str, reached: impl Fn() -> bool) {
        let deadline = Instant::now() + PATIENCE;
        while !reached() {
            assert!(Instant::now() < deadline, "waited for {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn text(&self) -> String {
        self.read(|screen| {
            let rows: Vec<String> = screen.rows(0, screen.size().1.into()).collect();
            rows.join("\n").trim_end().to_owned()
        })
    }

    pub fn read<T>(&self, read: impl FnOnce(&vt100::Screen) -> T) -> T {
        read(self.output.0.lock().unwrap().parser.screen())
    }

    pub fn wait_exit(&mut self) -> portable_pty::ExitStatus {
        self.wait_exit_within(PATIENCE)
    }

    pub fn wait_exit_within(&mut self, patience: Duration) -> portable_pty::ExitStatus {
        // On Windows the output only ends once the pseudo-terminal is dropped.
        if cfg!(unix) {
            self.wait_within(patience, "the app to exit", |output| output.ended);
        }
        self.child.wait().unwrap()
    }

    #[cfg(unix)]
    pub fn process_id(&self) -> u32 {
        self.child.process_id().unwrap()
    }

    fn wait(&self, what: &str, reached: impl Fn(&Output) -> bool) {
        self.wait_within(PATIENCE, what, reached);
    }

    fn wait_within(&self, patience: Duration, what: &str, reached: impl Fn(&Output) -> bool) {
        let deadline = Instant::now() + patience;
        let (output, changed) = &*self.output;
        let mut output = output.lock().unwrap();
        while !reached(&output) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let screen = output.parser.screen().contents();
                drop(output);
                panic!("waited for {what}, the screen shows:\n{screen}");
            }
            output = changed.wait_timeout(output, left).unwrap().0;
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn find(screen: &vt100::Screen, text: &str) -> Option<(u16, u16)> {
    let (rows, columns) = screen.size();
    (0..rows.get())
        .flat_map(|row| (0..columns.get()).map(move |column| (row, column)))
        .find(|&(row, column)| {
            let mut left = text;
            let mut column = column;
            while !left.is_empty() {
                let Some(cell) = screen.cell(row, column) else {
                    return false;
                };
                let shown = if cell.has_contents() {
                    cell.contents()
                } else {
                    " "
                };
                let Some(rest) = left.strip_prefix(shown) else {
                    return false;
                };
                left = rest;
                column += if cell.is_wide() { 2 } else { 1 };
            }
            true
        })
}

fn cells(count: u16) -> NonZeroU16 {
    NonZeroU16::new(count).unwrap()
}

fn size(columns: u16, rows: u16) -> PtySize {
    PtySize {
        rows,
        cols: columns,
        pixel_width: 0,
        pixel_height: 0,
    }
}
