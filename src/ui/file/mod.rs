mod beside;
pub(crate) mod load;
mod scroll;

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use self::beside::{Beside, Said, ThirdFile};
use self::load::{Content, Document, Loaded, Text, UNENDED};
use self::scroll::{Position, Rows};
use super::{Action, Canvas, Context, Job, Shared, View, dialogs, programs, widgets};
use crate::command::{Command, Motion};
use crate::diff::{Block, Layout, Row, Splice, Words};
use crate::engine::{Operation, Stop};
use crate::line::{self, Cell, header, line_color};
use crate::model::NodeId;
use crate::settings::{FILE_HINTS, Mode};
use crate::side::{Side, Sides};
use crate::{text, theme};

pub(crate) const CONTEXT: usize = 3;
const CACHED_LINES: usize = 4096;
const SIDEWAYS: usize = 8;

#[derive(Clone, Debug)]
pub struct FilePair {
    pub paths: Sides<PathBuf>,
    pub third: Option<PathBuf>,
    pub node: Option<NodeId>,
}

pub struct FileScreen {
    pair: FilePair,
    content: Option<Content>,
    // As first read: a link put there since is not taken for the file opened.
    real: Option<Sides<PathBuf>>,
    job: Option<Job<Result<Loaded, Stop>>>,
    third: Option<ThirdFile>,
    beside: Option<Beside>,
    third_job: Option<Job<Result<(ThirdFile, Beside), Stop>>>,
    // The files asked for by an exchange, shown once read.
    next: Option<(Sides<PathBuf>, PathBuf)>,
    // None, or behind the engine's: the files are to be read again.
    read_at: Option<u64>,
    edited: bool,
    // A change asked for at this version: the rows are older than the files until a later read.
    awaiting: Option<u64>,
    layout: Layout,
    context: usize,
    wrap: bool,
    // Columns scrolled out at the left, of lines not wrapped.
    scrolled: usize,
    // The side the last copy read from, whose line numbers it kept.
    copied_from: Option<Side>,
    hunk: usize,
    line: Option<usize>,
    top: Position,
    reveal: bool,
    pending: Option<char>,
    columns: usize,
    height: usize,
    breaks: Breaks,
    words: HashMap<(usize, usize), Rc<Words>>,
}

#[derive(Default)]
struct Breaks(HashMap<(Side, usize), Rc<[usize]>>);

impl Breaks {
    fn of(&mut self, document: &Document, side: Side, line: usize, columns: usize) -> Rc<[usize]> {
        if self.0.len() >= CACHED_LINES {
            self.0.clear();
        }
        self.0
            .entry((side, line))
            .or_insert_with(|| line::breaks(document.texts[side].shown(line), columns).into())
            .clone()
    }

    fn height(
        &mut self,
        (document, beside): (&Document, Option<&Beside>),
        layout: &Layout,
        (wrap, columns): (bool, usize),
        row: usize,
    ) -> usize {
        let Row::Lines {
            left,
            right,
            changed,
        } = row_of(document, beside, layout, row)
        else {
            return 1;
        };
        let note = document.unended(left, right, changed, columns);
        [(Side::Left, left), (Side::Right, right)]
            .into_iter()
            .filter_map(|(side, line)| {
                let line = line?;
                let own = if wrap {
                    self.of(document, side, line, columns).len()
                } else {
                    1
                };
                let note = note.as_ref().filter(|note| note.0 == side);
                Some(own + note.map_or(0, |note| note.1.len()))
            })
            .max()
            .unwrap_or(1)
    }
}

// Where the hunks are: between the two files shown, and where only the third differs.
fn blocks_of<'a>(document: &'a Document, beside: Option<&'a Beside>) -> &'a [Block] {
    match beside {
        Some(Beside::Hunks { blocks, .. }) => blocks,
        _ => &document.blocks,
    }
}

fn row_of(document: &Document, beside: Option<&Beside>, layout: &Layout, row: usize) -> Row {
    let mut shown = layout.row(blocks_of(document, beside), row);
    if let (Row::Lines { changed, .. }, Some(Beside::Hunks { said, .. })) = (&mut shown, beside) {
        *changed &= !layout.block_at(row).is_some_and(|block| said[block].agreed);
    }
    shown
}

impl FileScreen {
    pub fn new(pair: FilePair) -> Self {
        Self {
            pair,
            content: None,
            real: None,
            job: None,
            third: None,
            beside: None,
            third_job: None,
            next: None,
            read_at: None,
            edited: false,
            awaiting: None,
            layout: Layout::default(),
            context: CONTEXT,
            wrap: false,
            scrolled: 0,
            copied_from: None,
            hunk: 0,
            line: None,
            top: Position::default(),
            reveal: true,
            pending: None,
            columns: 0,
            height: 0,
            breaks: Breaks::default(),
            words: HashMap::new(),
        }
    }

    fn document(&self) -> Option<&Document> {
        match &self.content {
            Some(Content::Diff(document)) => Some(document),
            _ => None,
        }
    }

    fn identical(&self) -> bool {
        self.document().is_some() && self.blocks().is_empty()
    }

    fn blocks(&self) -> &[Block] {
        self.document()
            .map_or(&[], |document| blocks_of(document, self.beside.as_ref()))
    }

    fn focused_block(&self) -> Option<usize> {
        let block = match self.line {
            Some(line) => self.layout.changed_row(line).0,
            None => self.hunk,
        };
        (block < self.blocks().len()).then_some(block)
    }

    fn focused_said(&self) -> Option<Said> {
        match &self.beside {
            Some(Beside::Hunks { said, .. }) => said.get(self.focused_block()?).copied(),
            _ => None,
        }
    }

    // Lays out other hunks around the same text, with the focus at the same height on screen.
    fn rearrange(&mut self, change: impl FnOnce(&mut Self)) {
        let top = self.top;
        let window = self.height;
        let old = self.focused_block().map(|block| {
            let line = self
                .line
                .map(|line| line - self.layout.changed_before(block));
            (self.blocks()[block].left.clone(), line)
        });
        let first = self.focused_rows().map(|(row, _)| Position { row, sub: 0 });
        let down = first.filter(|first| top <= *first).and_then(|first| {
            self.with_rows(|rows| rows.distance(top, first, window))
                .filter(|down| *down < window)
        });
        change(self);
        if let Some((left, line)) = &old {
            let blocks = self.blocks();
            self.hunk = blocks
                .iter()
                .position(|block| block.left == *left)
                .or_else(|| blocks.iter().position(|block| block.left.end >= left.start))
                .unwrap_or(blocks.len().saturating_sub(1));
            self.line = None;
            self.relayout();
            if let Some(line) = line.filter(|_| self.layout.changed_rows() > 0) {
                let rows = self.layout.block_rows(self.hunk);
                self.line = Some(self.layout.changed_before(self.hunk) + line.min(rows.len() - 1));
            }
        } else {
            self.relayout();
        }
        if let (Some(down), Some((row, _))) = (down, self.focused_rows()) {
            let top = self.with_rows(|rows| rows.back(Position { row, sub: 0 }, down));
            self.top = top.unwrap_or_default();
        }
    }

    fn exchange(&mut self, shared: &mut Shared) {
        let Some(third) = &self.pair.third else {
            let message = match shared.third() {
                Some(_) => "These two files were paired by hand: there is no other one",
                None => "There is no other file: dircmp takes a third one",
            };
            return shared.show_toast(message);
        };
        let name = shared.third().map(|root| shared.short_name(root));
        let name = name.unwrap_or_default();
        match &self.third {
            None => return shared.show_toast(format!("Still reading {name}")),
            Some(ThirdFile::Missing) => {
                return shared.show_toast(format!("This file is missing in {name}"));
            }
            Some(ThirdFile::Failed(why)) => {
                return shared.show_toast(format!("{} (r to read it again)", text::escape(why)));
            }
            Some(ThirdFile::Text(_) | ThirdFile::Unshown) => {}
        }
        let left = self.pair.paths[Side::Left].clone();
        let right = self.pair.paths[Side::Right].clone();
        let next = (Sides::new(left, third.clone()), right);
        if shared.comparison.is_none() {
            shared.exchange_files();
        } else {
            shared.exchange();
            if !shared.is_exchanging() {
                return;
            }
        }
        self.next = Some(next);
        if self.awaiting.is_none() {
            self.read_at = None;
        }
    }

    // A copy asked for before the exchange is read first: the margin takes what it wrote.
    fn coming(&self) -> Option<&Sides<PathBuf>> {
        let (paths, _) = self.next.as_ref().filter(|_| self.awaiting.is_none())?;
        Some(paths)
    }

    fn third_text(&self) -> Option<Text> {
        match (self.coming(), &self.third) {
            (Some(_), _) => Some(self.document()?.texts[Side::Right].clone()),
            (None, Some(ThirdFile::Text(text))) => Some(text.clone()),
            _ => None,
        }
    }

    fn start(&mut self, shared: &Shared) {
        let paths = self.coming().unwrap_or(&self.pair.paths).clone();
        let third = self.third_text();
        self.third_job = None;
        let jobs = &shared.jobs;
        self.job = Some(jobs.start(move |task| load::load(&paths, third.as_ref(), task)));
    }

    fn start_third(&mut self, shared: &Shared) {
        let (Some(third), Some(content)) = (self.pair.third.clone(), &self.content) else {
            return;
        };
        let shown = beside::shown(content);
        let paths = self.pair.paths.clone();
        let jobs = &shared.jobs;
        self.third_job = Some(jobs.start(move |task| beside::load(&paths, &third, shown, task)));
    }

    fn poll_third(&mut self) -> bool {
        let Some(result) = self.third_job.as_ref().and_then(Job::poll) else {
            return false;
        };
        self.third_job = None;
        if let Ok((third, beside)) = result {
            self.third = Some(third);
            if self.beside.as_ref() != Some(&beside) {
                self.rearrange(|screen| screen.beside = Some(beside));
            }
        }
        true
    }

    fn show(&mut self, loaded: Loaded) {
        let third = self.third_text().map(ThirdFile::Text);
        let Loaded {
            paths,
            real,
            content,
            beside,
        } = loaded;
        let exchanged = self.next.take_if(|(next, _)| *next == paths);
        let is_exchanged = exchanged.is_some();
        if let Some((paths, right)) = exchanged {
            self.pair.paths = paths;
            self.pair.third = Some(right);
            self.real = None;
        }
        self.real.get_or_insert(real);
        let had_hunks = matches!(self.beside, Some(Beside::Hunks { .. }));
        let beside = match beside {
            // What the margin says of the whole file holds until the third is read again.
            None if !is_exchanged && !had_hunks => self.beside.take(),
            beside => beside,
        };
        if is_exchanged {
            self.third = third;
            self.rearrange(|screen| {
                screen.content = Some(content);
                screen.beside = beside;
                screen.breaks = Breaks::default();
                screen.words.clear();
            });
            return;
        }
        let from = self.copied_from.take().unwrap_or(Side::Left);
        // What a copy leaves identical stays where the eye was.
        let anchor = match &content {
            Content::Diff(document)
                if blocks_of(document, beside.as_ref()).is_empty() && !self.identical() =>
            {
                self.anchor(from)
            }
            _ => None,
        };
        self.content = Some(content);
        self.beside = beside;
        self.breaks = Breaks::default();
        self.words.clear();
        self.relayout();
        if let Some((place, down)) = anchor {
            let top = self.with_rows(|rows| {
                let place = rows.clamp(place);
                rows.back(place, down)
            });
            self.top = top.unwrap_or_default();
        }
    }

    // The first line in view that the side has: where it is in the file, and on screen.
    fn anchor(&mut self, side: Side) -> Option<(Position, usize)> {
        let (top, window) = (self.top, self.height);
        let (row, line) = {
            let rows = top.row..self.layout.len().min(top.row.saturating_add(window));
            rows.into_iter().find_map(|row| {
                let Row::Lines { left, right, .. } = self.layout.row(self.blocks(), row) else {
                    return None;
                };
                Some((row, Sides::new(left, right)[side]?))
            })?
        };
        if row == top.row {
            let place = Position {
                row: line,
                sub: top.sub,
            };
            return Some((place, 0));
        }
        let start = Position { row, sub: 0 };
        let down = self.with_rows(|rows| rows.distance(top, start, window))?;
        Some((Position { row: line, sub: 0 }, down))
    }

    fn relayout(&mut self) {
        self.layout = match self.document() {
            Some(document) => Layout::new(
                self.blocks(),
                document.texts[Side::Left].len(),
                self.context,
            ),
            None => Layout::default(),
        };
        let hunks = self.blocks().len();
        self.hunk = self.hunk.min(hunks.saturating_sub(1));
        let changed = self.layout.changed_rows();
        self.line = self
            .line
            .filter(|_| changed > 0)
            .map(|line| line.min(changed - 1));
        self.reveal = true;
    }

    fn set_context(&mut self, context: usize) {
        if self.identical() {
            return;
        }
        self.context = context;
        // The old app scrolled once before its rows changed and once after.
        self.reveal = true;
        self.settle_scroll();
        self.relayout();
    }

    fn focused_rows(&self) -> Option<(usize, usize)> {
        if self.layout.is_empty() || self.identical() {
            return None;
        }
        Some(match self.line {
            Some(line) => {
                let (_, row) = self.layout.changed_row(line);
                (row, row)
            }
            None => {
                let rows = self.layout.block_rows(self.hunk);
                (rows.start, rows.end - 1)
            }
        })
    }

    fn with_rows<T>(
        &mut self,
        use_rows: impl FnOnce(&mut Rows<&mut dyn FnMut(usize) -> usize>) -> T,
    ) -> Option<T> {
        let Some(Content::Diff(document)) = &self.content else {
            return None;
        };
        let (layout, breaks) = (&self.layout, &mut self.breaks);
        let shape = (self.wrap, self.columns);
        let texts = (document, self.beside.as_ref());
        let mut height = |row| breaks.height(texts, layout, shape, row);
        Some(use_rows(&mut Rows {
            count: layout.len(),
            height: &mut height,
        }))
    }

    fn settle_scroll(&mut self) {
        let focused = self.focused_rows();
        let (top, window, context) = (self.top, self.height, self.context);
        let reveal = std::mem::take(&mut self.reveal);
        let top = self.with_rows(|rows| {
            let top = rows.clamp(top);
            match focused {
                None => top.min(rows.bottom(window.max(1))),
                Some((first, last)) if reveal => {
                    let last = rows.clamp(Position {
                        row: last,
                        sub: usize::MAX,
                    });
                    let first = Position { row: first, sub: 0 };
                    rows.reveal(top, first, last, window.max(1), context)
                }
                Some(_) => top,
            }
        });
        self.top = top.unwrap_or_default();
    }

    fn scroll(&mut self, key: char) {
        let (top, window) = (self.top, self.height.max(1));
        let first = self.focused_rows().map(|(row, _)| Position { row, sub: 0 });
        let top = self.with_rows(|rows| match (key, first) {
            ('e', _) => rows.forward(top, 1).min(rows.bottom(window)),
            ('y', _) => rows.back(top, 1),
            ('g', _) => Position::default(),
            ('G', _) => rows.bottom(window),
            ('z', Some(first)) => rows.back(first, window / 2),
            ('t', Some(first)) => first,
            ('b', Some(first)) => rows.back(first, window - 1),
            _ => top,
        });
        self.top = top.unwrap_or(self.top);
    }

    // The widest line in view, counted no further than `most` columns.
    fn widest(&self, most: usize) -> usize {
        let Some(document) = self.document() else {
            return 0;
        };
        let rows = self.top.row..self.layout.len().min(self.top.row + self.height);
        rows.filter_map(|row| match self.layout.row(self.blocks(), row) {
            Row::Lines { left, right, .. } => Some(Sides::new(left, right)),
            Row::Header { .. } => None,
        })
        .flat_map(|lines| {
            Side::ALL.map(|side| {
                lines[side].map_or(0, |line| {
                    line::width(document.texts[side].shown(line), most)
                })
            })
        })
        .max()
        .unwrap_or(0)
    }

    fn pan(&mut self, to: Side) {
        if self.wrap {
            return;
        }
        self.settle_scroll();
        let from = self.scrolled;
        let target = match to {
            Side::Left => from.saturating_sub(SIDEWAYS),
            Side::Right => from + SIDEWAYS,
        };
        let reach = from.max(target) + self.columns;
        let furthest = self.widest(reach).saturating_sub(self.columns);
        self.scrolled = match to {
            Side::Left => target.min(furthest),
            Side::Right => target.min(furthest).max(from),
        };
    }

    fn go(&mut self, motion: Motion) {
        if self.identical() {
            return self.scroll(match motion {
                Motion::Up => 'y',
                Motion::Down => 'e',
                Motion::Top => 'g',
                Motion::Bottom => 'G',
            });
        }
        let (current, count) = match self.line {
            Some(line) => (line, self.layout.changed_rows()),
            None => (self.hunk, self.blocks().len()),
        };
        if count == 0 {
            return;
        }
        let next = match motion {
            Motion::Up => current.saturating_sub(1),
            Motion::Down => current + 1,
            Motion::Top => 0,
            Motion::Bottom => usize::MAX,
        }
        .min(count - 1);
        if next != current {
            match &mut self.line {
                Some(line) => *line = next,
                None => self.hunk = next,
            }
            self.reveal = true;
        }
    }

    fn toggle_line_mode(&mut self) {
        if self.line.take().is_none() && self.layout.changed_rows() > 0 {
            self.line = Some(self.layout.changed_before(self.hunk));
        }
        self.reveal = true;
    }

    fn edit(&mut self, context: &mut Context) {
        let side = context.shared.focus;
        let path = &self.pair.paths[side];
        if !path.exists() {
            let other = side.other().label();
            return context.shared.show_toast(format!("Only exists on {other}"));
        }
        if programs::edit(path, None, context) {
            self.edited = true;
        }
    }

    // The focused hunk's lines on each side, or in line mode the focused line's.
    fn focused_lines(&self) -> Option<Sides<Range<usize>>> {
        let blocks = self.blocks();
        if blocks.is_empty() {
            return None;
        }
        let (block, nth) = match self.line {
            Some(line) => {
                let (block, row) = self.layout.changed_row(line);
                (block, Some(row - self.layout.block_rows(block).start))
            }
            None => (self.hunk, None),
        };
        let block = &blocks[block];
        let mut lines = Sides::new(block.left.clone(), block.right.clone());
        if let Some(nth) = nth {
            lines = lines.map(|lines| {
                let at = lines.start + nth.min(lines.len());
                at..at + usize::from(nth < lines.len())
            });
        }
        Some(lines)
    }

    fn yank(&self, shared: &mut Shared) {
        let (Some(document), Some(lines)) = (self.document(), self.focused_lines()) else {
            return;
        };
        let side = shared.focus;
        let (text, lines) = (&document.texts[side], &lines[side]);
        let said = match lines.len() {
            0 if self.focused_said().is_some_and(|said| said.agreed) => {
                let third = shared.third().map(|root| shared.short_name(root));
                return shared.show_toast(format!("Only in {}", third.unwrap_or_default()));
            }
            0 => {
                let other = side.other().label();
                return shared.show_toast(format!("Only exists on {other}"));
            }
            1 => "Copied 1 line".to_owned(),
            count => format!("Copied {count} lines"),
        };
        shared.yank(Arc::clone(&text.bytes), text.span(lines), Some(said));
    }

    // Copies the focused hunk, or in line mode the focused line, to that side.
    fn copy(&mut self, to: Side, shared: &mut Shared) {
        if self.awaiting.is_some() || self.next.is_some() {
            return;
        }
        if self.focused_said().is_some_and(|said| said.agreed)
            && let Some(message) = shared.only_third_differs("fileDiffOtherFile")
        {
            return shared.show_toast(message);
        }
        let (Some(Content::Diff(document)), Some(real), Some(lines)) =
            (&self.content, &self.real, self.focused_lines())
        else {
            return;
        };
        let (source, target) = (&document.texts[to.other()], &document.texts[to]);
        let splice = Splice {
            at: target.span(&lines[to]),
            source: Arc::clone(&source.bytes),
            from: source.span(&lines[to.other()]),
        };
        let write = Operation::write(
            shared.comparison.as_deref(),
            self.pair.paths.clone(),
            to,
            real[to].clone(),
            Arc::clone(&target.bytes),
            splice,
        );
        if shared.operate(write, None) {
            self.awaiting = Some(shared.disk_version());
            self.copied_from = Some(to.other());
        }
    }

    fn draw_rows(
        &mut self,
        buffer: &mut Buffer,
        (panels, margin): (Sides<Rect>, Option<Rect>),
        gutter: usize,
        focus: Side,
    ) {
        let focused = self.focused_rows();
        let Some(Content::Diff(document)) = &self.content else {
            return;
        };
        let height = usize::from(panels[Side::Left].height);
        let mut row = self.top.row;
        let mut sub = self.top.sub;
        let mut screen = 0;
        let mut said_of = None;
        while screen < height && row < self.layout.len() {
            let in_focus = focused.is_some_and(|(first, last)| (first..=last).contains(&row));
            let block = self.layout.block_at(row);
            match row_of(document, self.beside.as_ref(), &self.layout, row) {
                Row::Header { skipped } => {
                    for panel in panels.as_ref().into_array() {
                        header(buffer, *panel, screen as u16, skipped);
                    }
                    screen += 1;
                }
                Row::Lines {
                    left,
                    right,
                    changed,
                } => {
                    let lines = Sides::new(left, right);
                    let breaks = Sides::from_fn(|side| match lines[side] {
                        Some(line) if self.wrap => {
                            Some(self.breaks.of(document, side, line, self.columns))
                        }
                        _ => None,
                    });
                    let words = match (changed, left, right) {
                        (true, Some(left), Some(right)) => {
                            Some(cached_words(&mut self.words, document, left, right))
                        }
                        _ => None,
                    };
                    let note = document.unended(left, right, changed, self.columns);
                    let own = Sides::from_fn(|side| {
                        lines[side].map_or(0, |_| breaks[side].as_ref().map_or(1, |b| b.len()))
                    });
                    let rows = Side::ALL
                        .into_iter()
                        .map(|side| {
                            let note = note.as_ref().filter(|note| note.0 == side);
                            own[side] + note.map_or(0, |note| note.1.len())
                        })
                        .fold(1, usize::max);
                    while sub < rows && screen < height {
                        if let Some(margin) = margin {
                            let line = Rect {
                                y: margin.y + screen as u16,
                                height: 1,
                                ..margin
                            };
                            if in_focus {
                                buffer.set_style(
                                    line,
                                    Style::new().bg(theme::DIM_SELECTED_BACKGROUND),
                                );
                            }
                            // On the first row in view, for a hunk that starts above it.
                            if let (Some(block), Some(Beside::Hunks { said, .. })) =
                                (block.filter(|_| said_of != block), &self.beside)
                            {
                                widgets::standing(buffer, line, Some(said[block].standing));
                                said_of = Some(block);
                            }
                        }
                        for side in Side::ALL {
                            let shown = lines[side].and_then(|number| {
                                let text = document.texts[side].shown(number);
                                let (from, to) = match &breaks[side] {
                                    Some(breaks) => (
                                        *breaks.get(sub)?,
                                        breaks.get(sub + 1).copied().unwrap_or(text.len()),
                                    ),
                                    None => (sub == 0).then_some((0, text.len()))?,
                                };
                                Some((number, text, from, to))
                            });
                            let note = note.as_ref().filter(|note| note.0 == side);
                            let note = note.and_then(|(_, breaks)| {
                                let at = sub.checked_sub(own[side])?;
                                let to = breaks.get(at + 1).copied().unwrap_or(UNENDED.len());
                                Some(line::Piece {
                                    line: UNENDED,
                                    from: *breaks.get(at)?,
                                    to,
                                    changed: &[],
                                    cut_mark: false,
                                    skip: 0,
                                })
                            });
                            let color = match note {
                                Some(_) => Some(theme::DIM_TEXT),
                                None => {
                                    line_color(side, changed, shown.is_some(), lines[side.other()])
                                }
                            };
                            let changed = words.as_ref().map_or(&[][..], |words| match side {
                                Side::Left => &words.left,
                                Side::Right => &words.right,
                            });
                            let cell = Cell {
                                number: shown.filter(|_| sub == 0).map(|shown| shown.0 + 1),
                                piece: shown
                                    .map(|(_, text, from, to)| line::Piece {
                                        line: text,
                                        from,
                                        to,
                                        changed,
                                        cut_mark: !self.wrap,
                                        skip: self.scrolled,
                                    })
                                    .or(note),
                                color,
                                focused_side: side == focus,
                                in_focus,
                            };
                            cell.draw(buffer, panels[side], screen as u16, gutter, self.columns);
                        }
                        sub += 1;
                        screen += 1;
                    }
                }
            }
            row += 1;
            sub = 0;
        }
    }

    fn footer(&self, buffer: &mut Buffer, area: Rect, shared: &Shared) {
        let position = match (self.line, self.document()) {
            (Some(line), Some(_)) => Some(("LINE", line + 1, self.layout.changed_rows())),
            (None, Some(_)) => Some(("hunk", self.hunk + 1, self.blocks().len())),
            _ => None,
        };
        let (mut position, short) = if self.identical() {
            (" identical".to_owned(), " identical".to_owned())
        } else {
            position.map_or_else(Default::default, |(word, at, of)| {
                (format!(" {word} {at} of {of}"), format!(" {at}/{of}"))
            })
        };
        let keymap = &shared.keymap;
        let toast = shared.toast_beyond_scan().or(shared.activity());
        let right = match toast {
            Some(toast) => {
                let toast = text::escape(toast);
                let fitted = text::message(&toast, usize::from(area.width)).into_owned();
                Line::from(Span::styled(fitted, theme::dim()))
            }
            None => {
                let wrap = keymap.help_key("fileDiffToggleWrap");
                let keys = [
                    keymap.help_key("fileDiffIncreaseContext"),
                    keymap.help_key("fileDiffDecreaseContext"),
                ];
                let keys = keys
                    .into_iter()
                    .filter(|key| !key.is_empty())
                    .collect::<Vec<_>>()
                    .join("/");
                let bracketed = |key: &str| match key {
                    "" => String::new(),
                    key => format!(" ({key})"),
                };
                let wrap_style = if self.wrap {
                    Style::new().fg(theme::STATUS_BAR_MODE)
                } else {
                    theme::dim()
                };
                Line::from(vec![
                    Span::styled(format!("wrap{} ", bracketed(wrap)), wrap_style),
                    Span::styled(
                        format!("context {}{} ", self.context, bracketed(&keys)),
                        theme::dim(),
                    ),
                ])
            }
        };
        let mut reserved = 0;
        if toast.is_none() && position.len() + right.width() > usize::from(area.width) {
            position = short;
            reserved = position.len() as u16;
        }
        let width = (right.width() as u16).min(area.width.saturating_sub(reserved));
        buffer.set_stringn(
            area.x,
            area.y,
            position,
            usize::from(area.width - width),
            theme::dim(),
        );
        buffer.set_line(area.x + area.width - width, area.y, &right, width);
    }
}

fn cached_words(
    cache: &mut HashMap<(usize, usize), Rc<Words>>,
    document: &Document,
    left: usize,
    right: usize,
) -> Rc<Words> {
    if cache.len() >= CACHED_LINES {
        cache.clear();
    }
    cache
        .entry((left, right))
        .or_insert_with(|| Rc::new(document.words(left, right)))
        .clone()
}

impl View for FileScreen {
    fn mode(&self) -> Option<Mode> {
        Some(Mode::File)
    }

    fn covers_screen(&self) -> bool {
        true
    }

    fn draw(&mut self, canvas: &mut Canvas) {
        let shared = canvas.shared;
        let area = canvas.area;
        let bars = 1 + u16::from(shared.config.show_hints);
        let panels = Rect {
            height: area.height.saturating_sub(bars),
            ..area
        };
        let (halves, margin) = widgets::panels(panels, self.pair.third.is_some());
        let inner = {
            let [left, right] = halves;
            let inner = [(Side::Left, left), (Side::Right, right)].map(|(side, panel)| {
                let title = text::escape(&self.pair.paths[side].to_string_lossy()).into_owned();
                let title = text::keep_end(&title, usize::from(panel.width.saturating_sub(5)));
                let color = theme::border(shared.focus == side);
                widgets::panel(canvas.buffer, panel, &title, color)
            });
            Sides::new(inner[0], inner[1])
        };
        let margin = margin.map(|area| {
            let title = shared.third().map(|root| shared.short_name(root));
            let title = title.unwrap_or_default();
            widgets::panel(canvas.buffer, area, &title, theme::BORDER_UNFOCUSED)
        });
        if let Some(margin) = margin {
            match &self.beside {
                None => widgets::margin_note(canvas.buffer, margin, "Loading...", None),
                Some(Beside::Failed(why)) => {
                    widgets::margin_note(canvas.buffer, margin, "", Some(why));
                }
                Some(Beside::Whole(standing)) => {
                    widgets::standing(canvas.buffer, margin, Some(*standing));
                }
                Some(Beside::Hunks { .. }) => {}
            }
        }

        let digits = |number: usize| number.checked_ilog10().map_or(1, |log| log as usize + 1);
        let gutter = digits(self.layout.last_line());
        let columns = usize::from(inner[Side::Right].width).saturating_sub(gutter + 2);
        let height = usize::from(inner[Side::Left].height);
        let resized = (columns, height) != (self.columns, self.height);
        if resized {
            if columns != self.columns {
                self.breaks = Breaks::default();
            }
            (self.columns, self.height) = (columns, height);
            self.reveal = true;
        }

        let message = match &self.content {
            None => Some("Loading..."),
            Some(Content::Message(message)) => Some(message.as_str()),
            Some(Content::Diff(_)) => None,
        };
        match message {
            Some(message) => widgets::centered(
                canvas.buffer,
                // A row above the middle of an even height, as the old app centred.
                Rect {
                    height: inner[Side::Left].height.saturating_sub(1).max(1),
                    ..inner[Side::Left]
                }
                .intersection(inner[Side::Left]),
                &text::escape(message),
                Style::new().fg(theme::WARNING),
            ),
            None => {
                self.settle_scroll();
                if self.scrolled > 0 {
                    let widest = self.widest(self.scrolled + self.columns);
                    self.scrolled = self.scrolled.min(widest.saturating_sub(self.columns));
                }
                self.draw_rows(canvas.buffer, (inner, margin), gutter, shared.focus);
            }
        }

        let line = |index| {
            Rect {
                y: area.y + panels.height + index,
                height: 1,
                ..area
            }
            .intersection(area)
        };
        if !line(0).is_empty() {
            self.footer(canvas.buffer, line(0), shared);
        }
        if shared.config.show_hints && !line(1).is_empty() {
            widgets::hints(
                canvas.buffer,
                line(1),
                &shared.keymap,
                FILE_HINTS,
                self.pair.third.is_some(),
            );
        }
    }

    fn intercept(&mut self, key: KeyEvent) -> bool {
        let leaves_line_mode = self.line.is_some() && key.code == KeyCode::Esc;
        if leaves_line_mode {
            self.toggle_line_mode();
        }
        leaves_line_mode
    }

    fn command(&mut self, command: Command, context: &mut Context) {
        self.pending = None;
        match command {
            Command::CloseFile => context.push(Action::Close),
            Command::FocusSide(side) => context.shared.focus = side,
            Command::SwitchPanel => context.shared.focus = context.shared.focus.other(),
            Command::ToggleDiffWrap => {
                self.wrap = !self.wrap;
                self.scrolled = 0;
                self.top.sub = 0;
                self.reveal = true;
            }
            Command::ToggleLineMode => self.toggle_line_mode(),
            Command::IncreaseDiffContext => self.set_context(self.context.saturating_add(1)),
            Command::DecreaseDiffContext => self.set_context(self.context.saturating_sub(1)),
            Command::CopyHunkTo(side) => self.copy(side, context.shared),
            Command::CopyHunkFromFocused => {
                self.copy(context.shared.focus.other(), context.shared);
            }
            Command::ExchangeThird => self.exchange(context.shared),
            Command::YankHunk => self.yank(context.shared),
            Command::ScrollColumns(to) => self.pan(to),
            Command::Undo => {
                self.awaiting = Some(context.shared.disk_version());
                context.shared.undo();
            }
            Command::Redo => {
                self.awaiting = Some(context.shared.disk_version());
                context.shared.redo();
            }
            Command::Refresh => {
                self.read_at = None;
                self.real = None;
            }
            Command::OpenInEditor => self.edit(context),
            _ => {
                if let Some(dialog) = dialogs::open(command, context.shared) {
                    context.push(Action::Open(dialog));
                }
            }
        }
    }

    fn key(&mut self, key: KeyEvent, _context: &mut Context) {
        let pending = self.pending.take();
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char(char @ ('e' | 'y')) if control => self.scroll(char),
            _ if control || key.modifiers.contains(KeyModifiers::ALT) => {}
            KeyCode::Char(char @ ('z' | 't' | 'b')) if pending == Some('z') => self.scroll(char),
            KeyCode::Char('z') => self.pending = Some('z'),
            KeyCode::Char('j') | KeyCode::Down => self.go(Motion::Down),
            KeyCode::Char('k') | KeyCode::Up => self.go(Motion::Up),
            KeyCode::Char('G') => self.go(Motion::Bottom),
            KeyCode::Char('g') if self.line.is_some() || pending == Some('g') => {
                self.go(Motion::Top);
            }
            KeyCode::Char('g') => self.pending = Some('g'),
            _ => {}
        }
    }

    fn poll(&mut self, context: &mut Context) -> bool {
        if std::mem::take(&mut self.edited) {
            self.read_at = None;
            if let Some(node) = self.pair.node {
                context.shared.refresh(node);
            }
        }
        let version = context.shared.disk_version();
        if self.read_at != Some(version) {
            self.read_at = Some(version);
            self.start(context.shared);
        }
        let Some(result) = self.job.as_ref().and_then(Job::poll) else {
            return self.poll_third();
        };
        self.job = None;
        if let Ok(loaded) = result {
            self.show(loaded);
            if self.read_at > self.awaiting {
                self.awaiting = None;
            }
            if self.coming().is_some() {
                self.read_at = None;
            }
            self.start_third(context.shared);
        }
        true
    }

    fn holds_keys(&self) -> bool {
        self.next.is_some()
    }

    fn comparison_changed(&mut self, moved: &dyn Fn(NodeId) -> Option<NodeId>, _shared: &Shared) {
        self.pair.node = self.pair.node.and_then(moved);
    }
}
