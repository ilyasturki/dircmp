use std::io;
use std::time::Duration;

use ratatui::crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

// The console may hand over the first characters of a paste some milliseconds before the rest.
const NEXT_KEY: Duration = Duration::from_millis(15);
const NEXT_REPEAT: Duration = Duration::from_millis(1);
// A long paste comes in pieces, whose last one may be as short as a shortcut.
const NEXT_PIECE: Duration = Duration::from_millis(30);
const FASTEST_KEY: Duration = Duration::from_millis(30);
const LONGEST_SHORTCUT: u32 = 2;

/// Turns characters that came together into a paste, for consoles that hand one over as keys.
/// `behind` is how long keys may have been waiting, `next` answers with the event that comes in
/// the time given.
pub(super) fn gather(
    first: Event,
    behind: Duration,
    mut next: impl FnMut(Duration) -> io::Result<Option<Event>>,
) -> io::Result<Vec<Event>> {
    let mut events = Vec::new();
    let mut run = Run::default();
    if !run.takes(&first) {
        return Ok(vec![first]);
    }
    events.push(first);
    let after = loop {
        let wait = if run.is_paste(behind) {
            NEXT_PIECE
        } else if run.repeats {
            NEXT_REPEAT
        } else {
            NEXT_KEY
        };
        match next(wait)? {
            Some(event) if run.takes(&event) => events.push(event),
            after => break after,
        }
    };
    if run.is_paste(behind) {
        events = vec![Event::Paste(run.text)];
    }
    events.extend(after);
    Ok(events)
}

#[derive(Default)]
struct Run {
    text: String,
    strokes: u32,
    held: Option<char>,
    varied: bool,
    repeats: bool,
}

impl Run {
    fn takes(&mut self, event: &Event) -> bool {
        let Event::Key(key) = event else {
            return false;
        };
        if key.kind == KeyEventKind::Release {
            self.held = None;
            return true;
        }
        let alone = !(key.modifiers).intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        // AltGr is both.
        let types = alone || (key.modifiers).contains(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let char = match key.code {
            KeyCode::Char(char) if types => char,
            KeyCode::Enter => '\n',
            KeyCode::Tab if alone => '\t',
            _ => return false,
        };
        self.varied |= self
            .text
            .chars()
            .next_back()
            .is_some_and(|last| last != char);
        self.text.push(char);
        // Held down, a key repeats without being released.
        self.repeats = self.held.replace(char) == Some(char);
        if !self.repeats {
            self.strokes += 1;
        }
        true
    }

    fn is_paste(&self, behind: Duration) -> bool {
        let typed = behind.as_millis() / FASTEST_KEY.as_millis();
        self.varied && u128::from(self.strokes) > u128::from(LONGEST_SHORTCUT) + typed
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use ratatui::crossterm::event::KeyEvent;

    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> Event {
        Event::Key(KeyEvent::new_with_kind(code, modifiers, kind))
    }

    fn down(char: char) -> Event {
        let code = match char {
            '\n' => KeyCode::Enter,
            '\t' => KeyCode::Tab,
            char => KeyCode::Char(char),
        };
        key(code, KeyModifiers::NONE, KeyEventKind::Press)
    }

    fn up(char: char) -> Event {
        key(
            KeyCode::Char(char),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        )
    }

    fn strokes(text: &str) -> Vec<Event> {
        text.chars()
            .flat_map(|char| [down(char), up(char)])
            .collect()
    }

    // Each event with the time since the one before; what is read together comes out as one item.
    fn read(events: Vec<(u64, Event)>, behind: u64) -> Vec<Vec<Event>> {
        let mut waiting = VecDeque::from(events);
        let mut read = Vec::new();
        while let Some((_, first)) = waiting.pop_front() {
            let next = |wait: Duration| {
                Ok(waiting
                    .pop_front_if(|(gap, _)| Duration::from_millis(*gap) <= wait)
                    .map(|(_, event)| event))
            };
            read.push(gather(first, Duration::from_millis(behind), next).unwrap());
        }
        read
    }

    fn at_once(events: Vec<Event>) -> Vec<(u64, Event)> {
        events.into_iter().map(|event| (0, event)).collect()
    }

    fn presses(read: &[Vec<Event>]) -> String {
        let events = read.iter().flatten();
        events
            .filter_map(|event| match event {
                Event::Key(key) if key.kind == KeyEventKind::Release => None,
                Event::Key(key) => key.code.as_char(),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn characters_that_come_together_are_a_paste() {
        for text in [
            "dyq",
            "<div>",
            "all",
            "> a quoted reply\nq\n",
            "\tdy",
            "été 漢字",
        ] {
            let paste = vec![vec![Event::Paste(text.to_owned())]];
            assert_eq!(read(at_once(strokes(text)), 0), paste, "{text:?}");
        }
    }

    #[test]
    fn shortcuts_and_held_keys_stay_keys() {
        for typed in ["gg", "zR", "]c", "[c", "zM", "q", "qqq"] {
            assert_eq!(presses(&read(at_once(strokes(typed)), 0)), typed);
        }
        let mut held: Vec<Event> = "jjjjjjjj".chars().map(down).collect();
        assert_eq!(presses(&read(at_once(held.clone()), 0)), "jjjjjjjj");
        held.extend([up('j'), down('k')]);
        assert_eq!(presses(&read(at_once(held), 0)), "jjjjjjjjk");
    }

    #[test]
    fn keys_typed_one_by_one_stay_keys() {
        let typed = strokes("dyq]c").into_iter().map(|event| (20, event));
        assert_eq!(presses(&read(typed.collect(), 0)), "dyq]c");
    }

    #[test]
    fn keys_typed_while_the_app_was_busy_stay_keys() {
        assert_eq!(presses(&read(at_once(strokes("]c]c")), 100)), "]c]c");
        let long = "far more than fingers type in that time";
        let paste = vec![vec![Event::Paste(long.to_owned())]];
        assert_eq!(read(at_once(strokes(long)), 100), paste);
    }

    #[test]
    fn the_last_piece_of_a_paste_belongs_to_it() {
        let mut pieces = at_once(strokes("a long tex"));
        pieces.push((20, down('d')));
        pieces.push((0, up('d')));
        assert_eq!(
            read(pieces, 0),
            [vec![Event::Paste("a long texd".to_owned())]]
        );
    }

    #[test]
    fn a_paste_whose_first_characters_come_ahead_runs_no_key() {
        for ahead in 1..=2 {
            let mut pieces = at_once(strokes("> a quoted reply"));
            pieces[2 * ahead].0 = 10;
            assert_eq!(
                read(pieces, 0),
                [vec![Event::Paste("> a quoted reply".to_owned())]]
            );
        }
    }

    #[test]
    fn a_key_held_down_acts_as_it_repeats() {
        let held = "jjjjjjjj".chars().map(|char| (10, down(char)));
        assert!(read(held.collect(), 0).iter().all(|read| read.len() <= 2));
    }

    #[test]
    fn a_key_that_types_nothing_ends_a_paste_and_still_acts() {
        for after in [
            key(
                KeyCode::Char('c'),
                KeyModifiers::CONTROL,
                KeyEventKind::Press,
            ),
            key(KeyCode::Esc, KeyModifiers::NONE, KeyEventKind::Press),
            Event::Resize(80, 24),
        ] {
            let mut events = strokes("text");
            events.push(after.clone());
            let expected = vec![vec![Event::Paste("text".to_owned()), after.clone()]];
            assert_eq!(read(at_once(events), 0), expected);
            assert_eq!(read(vec![(0, after.clone())], 0), [vec![after]]);
        }
    }

    #[test]
    fn characters_typed_with_alt_gr_are_pasted_too() {
        let alt_gr = KeyModifiers::CONTROL | KeyModifiers::ALT;
        let events = "@#{"
            .chars()
            .map(|char| key(KeyCode::Char(char), alt_gr, KeyEventKind::Press));
        assert_eq!(
            read(at_once(events.collect()), 0),
            [vec![Event::Paste("@#{".to_owned())]]
        );
    }
}
