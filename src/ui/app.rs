use std::collections::VecDeque;
use std::io::{self, Write};
use std::process::{Command as Program, ExitStatus};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::shared::Change;
use super::{Action, Canvas, Context, Shared, Terminal, View, pasted};
use crate::settings::ShortcutReader;

const COPY_ON_QUIT: Duration = Duration::from_secs(2);
const JOB_POLL: Duration = Duration::from_millis(8);
const FRAME: Duration = Duration::from_millis(16);
const IDLE: Duration = Duration::from_secs(3600);
// Not zero: crossterm's tty reader looks at nothing at all with a zero timeout.
const DRAIN: Duration = Duration::from_millis(1);
#[cfg(unix)]
const HANGUP_POLL: Duration = Duration::from_millis(200);

struct App {
    shared: Shared,
    views: Vec<Box<dyn View>>,
    shortcuts: ShortcutReader,
    actions: Vec<Action>,
    quit: bool,
    resized: bool,
    input: Input,
    held: VecDeque<Event>,
    signals: Signals,
}

struct Input {
    gathered: VecDeque<Event>,
    was_empty: Instant,
}

impl Input {
    fn next(&mut self, wait: Duration) -> io::Result<Option<Event>> {
        if let Some(event) = self.gathered.pop_front() {
            return Ok(Some(event));
        }
        if !cfg!(windows) {
            let event = read(wait)?;
            // Terminals send Alt+q as Esc then q: read together, the two keys look the same.
            if let Some(Event::Key(key)) = event
                && (key.code, key.modifiers) == (KeyCode::Char('q'), KeyModifiers::ALT)
            {
                self.gathered
                    .push_back(Event::Key(KeyCode::Char('q').into()));
                return Ok(Some(Event::Key(KeyCode::Esc.into())));
            }
            return Ok(event);
        }
        let (first, behind) = match read(Duration::ZERO)? {
            Some(first) => (Some(first), self.was_empty.elapsed()),
            None => (read(wait)?, Duration::ZERO),
        };
        if let Some(first) = first {
            self.gathered = pasted::gather(first, behind, read)?.into();
        }
        self.was_empty = Instant::now();
        Ok(self.gathered.pop_front())
    }
}

fn read(wait: Duration) -> io::Result<Option<Event>> {
    match event::poll(wait)? {
        true => event::read().map(Some),
        false => Ok(None),
    }
}

pub enum Exit {
    Done,
    Signal(i32),
}

pub fn run(shared: Shared, first: Box<dyn View>) -> io::Result<Exit> {
    let signals = Signals::listen()?;
    let mut terminal = Terminal::enter()?;
    // Changes of size are heard from the first poll on, and the first frame may already need one.
    event::poll(Duration::ZERO)?;
    let mut app = App {
        shared,
        views: vec![first],
        shortcuts: ShortcutReader::default(),
        actions: Vec::new(),
        quit: false,
        resized: false,
        input: Input {
            gathered: VecDeque::new(),
            was_empty: Instant::now(),
        },
        held: VecDeque::new(),
        signals,
    };
    let ended = app.drive(&mut terminal);
    // Asked before anything more is written: it silences a lost terminal.
    let lost = app.signals.hangup();
    // Given back first: the screen does not stay up, frozen, while a copy ends.
    drop(terminal);
    app.shared.finish_yank(COPY_ON_QUIT);
    for kept in app.shared.finish_operations() {
        let _ = writeln!(io::stderr(), "{kept}");
    }
    // It can be closed during that wait too.
    lost.or_else(|| app.signals.hangup())
        .map_or(ended, |hangup| Ok(Exit::Signal(hangup)))
}

impl App {
    fn drive(&mut self, terminal: &mut Terminal) -> io::Result<Exit> {
        let mut changed = true;
        loop {
            let finished = self.shared.jobs.finished();
            let opening = self.shared.is_opening_trash();
            changed |= self.poll();
            self.settle(terminal)?;
            if self.quit && !self.shared.is_operating() {
                return Ok(Exit::Done);
            }
            if let Some(signal) = self.signals.received() {
                return Ok(Exit::Signal(signal));
            }
            if std::mem::take(&mut changed) {
                self.draw(terminal)?;
            }
            // Read after the poll, which starts jobs; one that already ended still counts.
            let jobs_running = self.shared.jobs.any_running()
                || opening
                || self.shared.jobs.finished() != finished
                || self.shared.is_operating();
            let mut next = self.next_event(self.wait(jobs_running))?;
            changed |= next.is_some();
            let frame_end = Instant::now() + FRAME;
            while let Some(event) = next {
                let views = self.views.len();
                self.event(&event);
                self.settle(terminal)?;
                // A dialog, or a new size, is drawn before the next key acts on it.
                let unseen = self.resized || self.views.len() > views;
                if self.quit || unseen || Instant::now() >= frame_end {
                    break;
                }
                next = self.next_event(DRAIN)?;
            }
        }
    }

    fn holds_keys(&self) -> bool {
        self.shared.is_exchanging() || self.views.iter().any(|view| view.holds_keys())
    }

    fn next_event(&mut self, wait: Duration) -> io::Result<Option<Event>> {
        if !self.holds_keys()
            && let Some(event) = self.held.pop_front()
        {
            return Ok(Some(event));
        }
        self.input.next(wait)
    }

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
        let now = Instant::now();
        let mut changed = self.shared.expire_toast(now);
        changed |= self.shared.announce(now);
        changed |= self.shared.poll_yank();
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
            Change::Scanned(previous) => previous.as_deref(),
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
        // A size that went and came back still left the terminal's screen clipped.
        self.resized |= matches!(event, Event::Resize(..));
        let typed = match event {
            Event::Key(key) => {
                (key.code, key.modifiers) != (KeyCode::Char('c'), KeyModifiers::CONTROL)
            }
            Event::Paste(_) => true,
            _ => false,
        };
        if typed && self.holds_keys() {
            self.held.push_back(event.clone());
            return;
        }
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => self.key(*key),
            Event::Paste(text) => self.paste(text),
            _ => {}
        }
    }

    fn paste(&mut self, text: &str) {
        // A paste ends the keys of a shortcut typed before it.
        self.shortcuts.clear();
        if let Some(view) = self.views.last_mut() {
            view.paste(
                text,
                &mut Context {
                    shared: &mut self.shared,
                    actions: &mut self.actions,
                },
            );
        }
    }

    fn key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('c') && key.modifiers == KeyModifiers::CONTROL {
            self.leave();
            return;
        }
        let Some(view) = self.views.last_mut() else {
            return;
        };
        if view.intercept(key) {
            return;
        }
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
            Action::CommandOn {
                command,
                node,
                name,
                offered,
            } => {
                if let Some(view) = self.views.last_mut() {
                    if !node.is_some_and(|node| view.focus(node, &self.shared)) {
                        self.shared
                            .show_toast(format!("{name} is no longer in the list"));
                    } else if !offered {
                        self.shared
                            .show_toast(format!("{name} has changed since the menu opened"));
                    } else {
                        view.command(
                            command,
                            &mut Context {
                                shared: &mut self.shared,
                                actions: &mut self.actions,
                            },
                        );
                    }
                }
            }
            Action::Run(mut program) => {
                self.run(&mut program, terminal)?;
            }
            Action::Edit {
                mut program,
                node,
                report,
            } => {
                if let Some(status) = self.run(&mut program, terminal)?
                    && report
                    && !status.success()
                {
                    let program = program.get_program().display();
                    self.shared
                        .show_toast(format!("The editor {program} failed ({status})"));
                }
                if let Some(node) = node {
                    self.shared.refresh(node);
                }
            }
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

    fn run(
        &mut self,
        program: &mut Program,
        terminal: &mut Terminal,
    ) -> io::Result<Option<ExitStatus>> {
        let result = terminal.suspend(|| program.status())?;
        self.signals.forget_interrupt();
        Ok(result
            .inspect_err(|error| {
                self.shared.show_toast(format!(
                    "Failed to run: {} ({error})",
                    program.get_program().display()
                ));
            })
            .ok())
    }

    fn draw(&mut self, terminal: &mut Terminal) -> io::Result<()> {
        let first = self
            .views
            .iter()
            .rposition(|view| view.covers_screen())
            .unwrap_or(0);
        let last = self.views.len() - 1;
        if std::mem::take(&mut self.resized) {
            terminal.clear()?;
        }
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
struct Signals {
    received: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    terminal: std::sync::Arc<std::os::fd::OwnedFd>,
    _silence: std::io::PipeWriter,
}

#[cfg(unix)]
impl Signals {
    fn listen() -> io::Result<Self> {
        use std::fs::File;
        use std::io::IsTerminal;
        use std::os::fd::AsFd;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM, SIGWINCH};
        use signal_hook::iterator::Signals as Listener;

        // crossterm reads stdin only when it is a terminal, and stdin is what gets replaced.
        if !io::stdin().is_terminal() {
            let tty = File::options().read(true).write(true).open("/dev/tty")?;
            rustix::stdio::dup2_stdin(tty)?;
        }
        let terminal = Arc::new(io::stdin().as_fd().try_clone_to_owned()?);
        let (empty, silence) = io::pipe()?;
        rustix::fs::fcntl_setfl(&empty, rustix::fs::OFlags::NONBLOCK)?;

        let received = Arc::<AtomicUsize>::default();
        // In the handler: a thread could hear a Ctrl+C typed in an editor after it was forgotten.
        for signal in [SIGHUP, SIGINT, SIGTERM] {
            signal_hook::flag::register_usize(signal, Arc::clone(&received), signal as usize)?;
        }
        let mut listener = Listener::new([SIGHUP, SIGINT, SIGTERM])?;
        std::thread::spawn(move || {
            for _ in listener.forever() {
                // A resize is the one signal that ends crossterm's wait for a key.
                let _ = signal_hook::low_level::raise(SIGWINCH);
            }
        });
        std::thread::spawn({
            let received = Arc::clone(&received);
            let terminal = Arc::clone(&terminal);
            move || {
                while !lost(&terminal) {
                    std::thread::sleep(HANGUP_POLL);
                }
                received.store(SIGHUP as usize, Ordering::Release);
                // crossterm reads a hung-up terminal for ever: an empty pipe in its place ends that.
                let _ = rustix::stdio::dup2_stdin(&empty);
                let _ = signal_hook::low_level::raise(SIGWINCH);
            }
        });
        Ok(Self {
            received,
            terminal,
            _silence: silence,
        })
    }

    fn received(&self) -> Option<i32> {
        let signal = self.received.load(std::sync::atomic::Ordering::Acquire);
        i32::try_from(signal).ok().filter(|&signal| signal != 0)
    }

    fn hangup(&self) -> Option<i32> {
        lost(&self.terminal).then_some(signal_hook::consts::SIGHUP)
    }

    // Ctrl+C in the external program reaches this process too.
    fn forget_interrupt(&self) {
        use std::sync::atomic::Ordering;

        let _ = self.received.compare_exchange(
            signal_hook::consts::SIGINT as usize,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}

#[cfg(unix)]
fn lost(terminal: &std::os::fd::OwnedFd) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};

    let mut watched = [PollFd::new(terminal, PollFlags::IN)];
    let _ = poll(&mut watched, Some(&Timespec::default()));
    let lost = watched[0].revents().contains(PollFlags::HUP);
    // A write to a lost terminal fails, and whoever reports that failure on it panics.
    if lost && let Ok(null) = std::fs::File::options().write(true).open("/dev/null") {
        let _ = rustix::stdio::dup2_stdout(&null);
        let _ = rustix::stdio::dup2_stderr(&null);
    }
    lost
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

    fn hangup(&self) -> Option<i32> {
        None
    }

    fn forget_interrupt(&self) {}
}
