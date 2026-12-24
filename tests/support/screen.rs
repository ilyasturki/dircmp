use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

const PATIENCE: Duration = Duration::from_secs(20);

struct Output {
    parser: vt100::Parser,
    ended: bool,
}

type Shared<T> = Arc<(Mutex<T>, Condvar)>;

pub struct Screen {
    child: Box<dyn Child + Send + Sync>,
    master: Box<dyn MasterPty + Send>,
    input: Arc<Mutex<Box<dyn Write + Send>>>,
    output: Shared<Output>,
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
            }),
            Condvar::new(),
        ));
        std::thread::spawn({
            let mut reader = pty.master.try_clone_reader().unwrap();
            let input = Arc::clone(&input);
            let output = Arc::clone(&output);
            move || {
                let mut buffer = [0; 65536];
                while let Ok(length @ 1..) = reader.read(&mut buffer) {
                    let bytes = &buffer[..length];
                    // Windows starts nothing until its question about the cursor is answered.
                    if bytes.windows(4).any(|part| part == b"\x1b[6n") {
                        let _ = input.lock().unwrap().write_all(b"\x1b[1;1R");
                    }
                    output.0.lock().unwrap().parser.process(bytes);
                    output.1.notify_all();
                }
                output.0.lock().unwrap().ended = true;
                output.1.notify_all();
            }
        });
        Self {
            child,
            master: pty.master,
            input,
            output,
        }
    }

    pub fn press(&self, keys: &str) {
        let mut input = self.input.lock().unwrap();
        input.write_all(keys.as_bytes()).unwrap();
        input.flush().unwrap();
    }

    pub fn resize(&self, columns: u16, rows: u16) {
        let mut output = self.output.0.lock().unwrap();
        output
            .parser
            .screen_mut()
            .set_size(cells(rows), cells(columns));
        self.master.resize(size(columns, rows)).unwrap();
    }

    pub fn wait_for(&self, text: &str) {
        self.wait_until(&format!("{text:?} on screen"), |screen| {
            screen.contents().contains(text)
        });
    }

    pub fn wait_until(&self, what: &str, reached: impl Fn(&vt100::Screen) -> bool) {
        self.wait(what, |output| reached(output.parser.screen()));
    }

    pub fn text(&self) -> String {
        self.read(vt100::Screen::contents)
    }

    pub fn read<T>(&self, read: impl FnOnce(&vt100::Screen) -> T) -> T {
        read(self.output.0.lock().unwrap().parser.screen())
    }

    pub fn wait_exit(&mut self) -> portable_pty::ExitStatus {
        // On Windows the output only ends once the pseudo-terminal is dropped.
        if cfg!(unix) {
            self.wait("the app to exit", |output| output.ended);
        }
        self.child.wait().unwrap()
    }

    #[cfg(unix)]
    pub fn process_id(&self) -> u32 {
        self.child.process_id().unwrap()
    }

    fn wait(&self, what: &str, reached: impl Fn(&Output) -> bool) {
        let deadline = Instant::now() + PATIENCE;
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
