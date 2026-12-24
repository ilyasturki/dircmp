use std::io;
use std::process::Command as Program;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event, KeyEvent, KeyEventKind};

use super::shared::Change;
use super::{Action, Canvas, Context, Shared, Terminal, View};
use crate::settings::ShortcutReader;

const JOB_POLL: Duration = Duration::from_millis(8);
const FRAME: Duration = Duration::from_millis(16);
const IDLE: Duration = Duration::from_secs(3600);

struct App {
    shared: Shared,
    views: Vec<Box<dyn View>>,
    shortcuts: ShortcutReader,
    actions: Vec<Action>,
    quit: bool,
    signals: Signals,
}

pub enum Exit {
    Done,
    Signal(i32),
}

pub fn run(shared: Shared, first: Box<dyn View>) -> io::Result<Exit> {
    let mut terminal = Terminal::enter()?;
    let mut app = App {
        shared,
        views: vec![first],
        shortcuts: ShortcutReader::default(),
        actions: Vec::new(),
        quit: false,
        signals: Signals::listen()?,
    };
    let mut changed = true;
    loop {
        let jobs_running = app.shared.jobs.any_running() || app.shared.is_operating();
        changed |= app.poll();
        app.settle(&mut terminal)?;
        if app.quit && !app.shared.is_operating() {
            return Ok(Exit::Done);
        }
        if let Some(signal) = app.signals.received() {
            return Ok(Exit::Signal(signal));
        }
        if std::mem::take(&mut changed) {
            app.draw(&mut terminal)?;
        }
        if event::poll(app.wait(jobs_running))? {
            changed = true;
            let frame_end = Instant::now() + FRAME;
            loop {
                app.event(&event::read()?);
                app.settle(&mut terminal)?;
                if app.quit || Instant::now() >= frame_end || !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
    }
}

impl App {
    fn wait(&self, jobs_running: bool) -> Duration {
        let now = Instant::now();
        let deadline = self
            .views
            .iter()
            .filter_map(|view| view.deadline())
            .chain(self.shared.deadline())
            .min()
            .map_or(IDLE, |deadline| deadline.saturating_duration_since(now));
        if jobs_running {
            deadline.min(JOB_POLL)
        } else {
            deadline
        }
    }

    fn poll(&mut self) -> bool {
        let mut changed = self.shared.expire_toast(Instant::now());
        if let Some(change) = self.shared.poll_comparison() {
            self.follow(&change);
            changed = true;
        }
        for view in &mut self.views {
            changed |= view.poll(&mut Context {
                shared: &mut self.shared,
                actions: &mut self.actions,
            });
        }
        changed || !self.actions.is_empty()
    }

    fn follow(&mut self, change: &Change) {
        let previous = match change {
            Change::Scanned(previous) => previous.as_ref(),
            Change::Edited => None,
            Change::Unchanged => return,
        };
        let Some(current) = &self.shared.comparison else {
            return;
        };
        let origin = previous.unwrap_or(current);
        let moved = |id| current.find(&origin.place(id));
        for view in &mut self.views {
            view.comparison_changed(&moved, &self.shared);
        }
    }

    fn event(&mut self, event: &Event) {
        if let Event::Key(key) = event
            && key.kind != KeyEventKind::Release
        {
            self.key(*key);
        }
    }

    fn key(&mut self, key: KeyEvent) {
        let Some(view) = self.views.last_mut() else {
            return;
        };
        let command = view.mode().and_then(|mode| {
            self.shortcuts
                .read(key, mode, &self.shared.keymap, Instant::now())
        });
        let mut context = Context {
            shared: &mut self.shared,
            actions: &mut self.actions,
        };
        match command {
            Some(command) => view.command(command, &mut context),
            None => view.key(key, &mut context),
        }
    }

    fn settle(&mut self, terminal: &mut Terminal) -> io::Result<()> {
        while !self.actions.is_empty() {
            for action in std::mem::take(&mut self.actions) {
                self.apply(action, terminal)?;
            }
        }
        Ok(())
    }

    fn apply(&mut self, action: Action, terminal: &mut Terminal) -> io::Result<()> {
        match action {
            Action::Open(view) => {
                self.shortcuts.clear();
                self.views.push(view);
            }
            Action::Close => {
                self.shortcuts.clear();
                if self.views.len() > 1 {
                    self.views.pop();
                } else {
                    self.leave();
                }
            }
            Action::Quit => self.leave(),
            Action::Command(command) => {
                if let Some(view) = self.views.last_mut() {
                    view.command(
                        command,
                        &mut Context {
                            shared: &mut self.shared,
                            actions: &mut self.actions,
                        },
                    );
                }
            }
            Action::Run(program) => self.run(program, terminal)?,
        }
        Ok(())
    }

    fn leave(&mut self) {
        if std::mem::replace(&mut self.quit, true) {
            self.shared.cancel_operations();
        } else if self.shared.is_operating() {
            self.shared
                .show_toast("Finishing the file operation, quit again to cancel it");
        }
    }

    fn run(&mut self, mut program: Program, terminal: &mut Terminal) -> io::Result<()> {
        let result = terminal.suspend(|| program.status())?;
        self.signals.forget_interrupt();
        if let Err(error) = result {
            self.shared.show_toast(format!(
                "Failed to run: {} ({error})",
                program.get_program().display()
            ));
        }
        Ok(())
    }

    fn draw(&mut self, terminal: &mut Terminal) -> io::Result<()> {
        let first = self
            .views
            .iter()
            .rposition(|view| view.covers_screen())
            .unwrap_or(0);
        let last = self.views.len() - 1;
        terminal.draw(|frame| {
            for (index, view) in self.views.iter_mut().enumerate().skip(first) {
                view.draw(&mut Canvas {
                    area: frame.area(),
                    buffer: frame.buffer_mut(),
                    shared: &self.shared,
                    on_top: index == last,
                });
            }
        })
    }
}

#[cfg(unix)]
struct Signals(std::sync::Arc<std::sync::atomic::AtomicI32>);

#[cfg(unix)]
impl Signals {
    fn listen() -> io::Result<Self> {
        use std::sync::atomic::Ordering;

        use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM, SIGWINCH};
        use signal_hook::iterator::Signals as Listener;

        let received = std::sync::Arc::default();
        let mut listener = Listener::new([SIGHUP, SIGINT, SIGTERM])?;
        std::thread::spawn({
            let received = std::sync::Arc::clone(&received);
            move || {
                for signal in listener.forever() {
                    std::sync::atomic::AtomicI32::store(&received, signal, Ordering::Release);
                    // A resize is the one signal that ends crossterm's wait for a key.
                    let _ = signal_hook::low_level::raise(SIGWINCH);
                }
            }
        });
        Ok(Self(received))
    }

    fn received(&self) -> Option<i32> {
        Some(self.0.load(std::sync::atomic::Ordering::Acquire)).filter(|&signal| signal != 0)
    }

    // Ctrl+C in the external program reaches this process too.
    fn forget_interrupt(&self) {
        use std::sync::atomic::Ordering;

        let _ = self.0.compare_exchange(
            signal_hook::consts::SIGINT,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}

#[cfg(not(unix))]
struct Signals;

#[cfg(not(unix))]
impl Signals {
    fn listen() -> io::Result<Self> {
        Ok(Self)
    }

    fn received(&self) -> Option<i32> {
        None
    }

    fn forget_interrupt(&self) {}
}
