#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub row: usize,
    pub sub: usize,
}

// Rows of uneven heights, measured only where a move passes.
pub struct Rows<H> {
    pub count: usize,
    pub height: H,
}

impl<H: FnMut(usize) -> usize> Rows<H> {
    pub fn clamp(&mut self, position: Position) -> Position {
        if self.count == 0 {
            return Position::default();
        }
        let row = position.row.min(self.count - 1);
        let sub = position.sub.min((self.height)(row) - 1);
        Position { row, sub }
    }

    pub fn last(&mut self) -> Position {
        self.clamp(Position {
            row: usize::MAX,
            sub: usize::MAX,
        })
    }

    pub fn forward(&mut self, mut from: Position, mut steps: usize) -> Position {
        while steps > 0 && from.row < self.count {
            let left = (self.height)(from.row) - 1 - from.sub;
            if steps <= left {
                from.sub += steps;
                return from;
            }
            if from.row + 1 == self.count {
                from.sub += left;
                return from;
            }
            steps -= left + 1;
            from = Position {
                row: from.row + 1,
                sub: 0,
            };
        }
        from
    }

    pub fn back(&mut self, mut from: Position, mut steps: usize) -> Position {
        while steps > from.sub {
            if from.row == 0 {
                return Position::default();
            }
            steps -= from.sub + 1;
            from.row -= 1;
            from.sub = (self.height)(from.row) - 1;
        }
        from.sub -= steps;
        from
    }

    // Screen rows from `from` down to `to`, counted no further than `most`.
    pub fn distance(&mut self, from: Position, to: Position, most: usize) -> usize {
        let mut row = from.row;
        let mut distance = 0;
        while row < to.row && distance <= most + from.sub {
            distance += (self.height)(row);
            row += 1;
        }
        (distance + to.sub).saturating_sub(from.sub).min(most)
    }

    // The top that leaves the last row at the bottom of the window.
    pub fn bottom(&mut self, window: usize) -> Position {
        let last = self.last();
        self.back(last, window.saturating_sub(1))
    }

    // Keeps the range with its context in view, centred when it has to move.
    pub fn reveal(
        &mut self,
        top: Position,
        first: Position,
        last: Position,
        window: usize,
        context: usize,
    ) -> Position {
        let start = self.back(first, context);
        let end = self.forward(last, context);
        if start >= top && end >= top && self.distance(top, end, window) < window {
            return top;
        }
        let length = self.distance(start, end, window) + 1;
        let wanted = if length > window {
            start
        } else {
            self.back(start, (window - length).div_ceil(2))
        };
        wanted.min(self.bottom(window))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(row: usize, sub: usize) -> Position {
        Position { row, sub }
    }

    fn rows(count: usize) -> Rows<impl FnMut(usize) -> usize> {
        Rows {
            count,
            height: |row| if row == 2 { 3 } else { 1 },
        }
    }

    #[test]
    fn moves_count_the_screen_rows_of_wrapped_lines() {
        let mut rows = rows(5);
        assert_eq!(rows.forward(at(1, 0), 2), at(2, 1));
        assert_eq!(rows.forward(at(0, 0), 99), at(4, 0));
        assert_eq!(rows.back(at(3, 0), 2), at(2, 1));
        assert_eq!(rows.back(at(2, 1), 99), at(0, 0));
        assert_eq!(rows.distance(at(1, 0), at(3, 0), 99), 4);
        assert_eq!(rows.distance(at(0, 0), at(4, 0), 2), 2);
        assert_eq!(rows.bottom(3), at(2, 2));
    }

    #[test]
    fn a_range_out_of_view_is_centred() {
        let mut rows = Rows {
            count: 100,
            height: |_| 1,
        };
        let top = at(0, 0);
        assert_eq!(rows.reveal(top, at(3, 0), at(4, 0), 10, 3), top);
        assert_eq!(rows.reveal(top, at(50, 0), at(51, 0), 10, 3), at(46, 0));
        assert_eq!(rows.reveal(top, at(50, 0), at(70, 0), 10, 3), at(47, 0));
        assert_eq!(rows.reveal(top, at(98, 0), at(99, 0), 10, 3), at(90, 0));
    }
}
