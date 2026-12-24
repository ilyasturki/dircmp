use std::io::{self, Stdout, Write, stdout};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};

use ratatui::Frame;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::{Hide, Show};
use ratatui::crossterm::event::{DisableBracketedPaste, EnableBracketedPaste};
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::crossterm::{execute, style};

static ACTIVE: AtomicBool = AtomicBool::new(false);

pub struct Terminal(ratatui::Terminal<CrosstermBackend<Stdout>>);

impl Terminal {
    pub fn enter() -> io::Result<Self> {
        restore_on_panic();
        style::force_color_output(true);
        enter()?;
        ratatui::Terminal::new(CrosstermBackend::new(stdout()))
            .map(Self)
            .inspect_err(|_| leave())
    }

    pub fn draw(&mut self, render: impl FnOnce(&mut Frame)) -> io::Result<()> {
        self.0.draw(render).map(|_| ())
    }

    /// Makes the next draw write every cell.
    pub fn clear(&mut self) -> io::Result<()> {
        // `Terminal::clear` asks the terminal where its cursor is, and fails when unanswered.
        let area = self.0.size()?.into();
        self.0.resize(area)
    }

    pub fn suspend<T>(&mut self, run: impl FnOnce() -> T) -> io::Result<T> {
        leave();
        let result = run();
        enter()?;
        self.clear()?;
        Ok(result)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        leave();
    }
}

fn enter() -> io::Result<()> {
    enable_raw_mode()?;
    ACTIVE.store(true, Ordering::Release);
    execute!(stdout(), EnterAlternateScreen, Hide).inspect_err(|_| leave())?;
    // On Windows its marks would come as keys too, Esc first.
    if !cfg!(windows) {
        let _ = execute!(stdout(), EnableBracketedPaste);
    }
    Ok(())
}

fn leave() {
    if ACTIVE.swap(false, Ordering::AcqRel) {
        if !cfg!(windows) {
            let _ = execute!(stdout(), DisableBracketedPaste);
        }
        let _ = execute!(stdout(), LeaveAlternateScreen, Show);
        let _ = disable_raw_mode();
        let _ = stdout().flush();
    }
}

fn restore_on_panic() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let report = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |panic| {
            leave();
            report(panic);
        }));
    });
}
