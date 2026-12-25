use ratatui::style::Style;
use ratatui::text::{Line, Span};

use super::rows::Row;
use crate::diff::{self, FileDifference};
use crate::engine::Stop;
use crate::format::{self, DateFormat};
use crate::model::{Comparison, Kind, NodeId, Status};
use crate::side::{Side, Sides};
use crate::text;
use crate::theme;
use crate::ui::{Job, Shared};

const MAX_COUNTED_SIZE: u64 = 1_000_000;
const SEPARATOR: &str = " · ";

#[derive(Default)]
pub(super) struct Details {
    node: Option<NodeId>,
    job: Option<Job<Result<FileDifference, Stop>>>,
    difference: Option<FileDifference>,
}

impl Details {
    pub fn forget(&mut self) {
        self.node = None;
    }

    pub fn follow(&mut self, focused: Option<NodeId>, shared: &Shared) -> bool {
        if self.node != focused {
            self.node = focused;
            self.difference = None;
            self.job = focused
                .zip(shared.comparison.as_ref())
                .and_then(|(id, comparison)| countable(id, comparison))
                .map(|paths| {
                    shared
                        .jobs
                        .start(move |task| diff::compare_files(&paths, task))
                });
        }
        let Some(result) = self.job.as_ref().and_then(Job::poll) else {
            return false;
        };
        self.job = None;
        self.difference = result.ok();
        true
    }

    /// Its path gives way to the rest when there are fewer than `columns`.
    pub fn line(
        &self,
        row: Row,
        comparison: &Comparison,
        third: &str,
        columns: usize,
    ) -> Line<'static> {
        let id = row.id;
        let mut parts: Vec<Vec<Span>> = Vec::new();
        let files = |count: u32| {
            format!(
                "{count} different file{}",
                if count == 1 { "" } else { "s" }
            )
        };
        let count = comparison.counts(id).total();
        match comparison.status(id) {
            _ if comparison.is_folder(id) && comparison.is_paired(id) => {
                let names = Sides::from_fn(|side| text::name(comparison.name(id, side)));
                let summary = if count == 0 {
                    "identical".to_owned()
                } else {
                    files(count)
                };
                parts.push(vec![
                    format!(
                        "paired: {}/ → {}/ ({summary})",
                        names[Side::Left],
                        names[Side::Right]
                    )
                    .into(),
                ]);
            }
            _ if comparison.is_only_third(id) => {
                parts.push(vec![format!("only in {third}").into()]);
            }
            Status::Identical if comparison.differences(id) > 0 => {
                parts.push(vec!["panels identical".into()]);
            }
            Status::Identical => parts.push(vec!["identical".into()]),
            Status::Only(side) => parts.push(vec![format!("only in {}", side.label()).into()]),
            Status::Modified if comparison.is_folder(id) => parts.push(vec![files(count).into()]),
            Status::Modified => match &self.difference {
                Some(FileDifference::Binary) => parts.push(vec!["binary files differ".into()]),
                Some(FileDifference::None) => {
                    let date = |side| {
                        comparison
                            .entry(id, side)
                            .map(|entry| comparison.tree(side).modified_ms(entry))
                            .map(|time| DateFormat::precise().format(time))
                            .unwrap_or_default()
                    };
                    parts.push(vec![
                        format!("{} → {}", date(Side::Left), date(Side::Right)).into(),
                    ]);
                }
                Some(FileDifference::Lines(counts)) => parts.push(vec![
                    Span::styled(
                        format!("+{}", counts.added),
                        Style::new().fg(theme::DIFF_ADDED_COUNT),
                    ),
                    " ".into(),
                    Span::styled(
                        format!("-{}", counts.removed),
                        Style::new().fg(theme::DIFF_REMOVED_COUNT),
                    ),
                ]),
                None if self.job.is_some() => parts.push(vec!["...".into()]),
                None => {}
            },
        }
        if let Some(sizes) = sizes(id, comparison) {
            parts.push(vec![sizes.into()]);
        }
        if row.depth > 0 {
            let side = comparison
                .entries(id)
                .first()
                .map_or(Side::Left, |(side, _)| side);
            let path = comparison.relative_path(id, side);
            let taken: usize = parts
                .iter()
                .map(|part| part.iter().map(Span::width).sum::<usize>() + text::width(SEPARATOR))
                .sum();
            let room = columns.saturating_sub(taken);
            let path = text::keep_end(&text::escape(&path.to_string_lossy()), room);
            if text::width(&path) > 1 {
                parts.insert(0, vec![path.into()]);
            }
        }
        let mut spans = Vec::new();
        for part in parts {
            if !spans.is_empty() {
                spans.push(SEPARATOR.into());
            }
            spans.extend(part);
        }
        Line::from(spans).style(theme::dim())
    }
}

fn countable(id: NodeId, comparison: &Comparison) -> Option<Sides<std::path::PathBuf>> {
    let small_files = Side::ALL.into_iter().all(|side| {
        comparison.entry(id, side).is_some_and(|entry| {
            let tree = comparison.tree(side);
            tree.kind(entry) == Kind::File && tree.size(entry) <= MAX_COUNTED_SIZE
        })
    });
    (small_files && comparison.status(id) == Status::Modified)
        .then(|| Sides::from_fn(|side| comparison.absolute_path(id, side)))
}

fn sizes(id: NodeId, comparison: &Comparison) -> Option<String> {
    if comparison.is_folder(id) {
        return None;
    }
    let size = |side| {
        comparison
            .entry(id, side)
            .map(|entry| comparison.tree(side).size(entry))
    };
    match (size(Side::Left), size(Side::Right)) {
        (Some(left), Some(right)) if left != right => {
            Some(format!("{} → {}", format::size(left), format::size(right)))
        }
        (Some(size), _) | (None, Some(size)) => Some(format::size(size)),
        (None, None) => {
            let (tree, entry) = comparison.third(id)?;
            Some(format::size(tree.size(entry)))
        }
    }
}
