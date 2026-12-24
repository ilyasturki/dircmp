use std::ops::{Index, IndexMut};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub const ALL: [Side; 2] = [Side::Left, Side::Right];

    pub fn other(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Side::Left => "left",
            Side::Right => "right",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Sides<T>([T; Side::ALL.len()]);

impl<T> Sides<T> {
    pub fn new(left: T, right: T) -> Self {
        Self([left, right])
    }

    pub fn from_fn(mut make: impl FnMut(Side) -> T) -> Self {
        Self(Side::ALL.map(&mut make))
    }

    pub fn try_from_fn<E>(mut make: impl FnMut(Side) -> Result<T, E>) -> Result<Self, E> {
        let [left, right] = Side::ALL.map(&mut make);
        Ok(Self([left?, right?]))
    }

    pub fn iter(&self) -> impl Iterator<Item = (Side, &T)> {
        Side::ALL.into_iter().zip(&self.0)
    }

    pub fn map<U>(self, make: impl FnMut(T) -> U) -> Sides<U> {
        Sides(self.0.map(make))
    }

    pub fn as_ref(&self) -> Sides<&T> {
        Sides(self.0.each_ref())
    }

    pub fn into_array(self) -> [T; Side::ALL.len()] {
        self.0
    }

    pub fn swap(&mut self) {
        self.0.swap(0, 1);
    }
}

impl<T> Sides<Option<T>> {
    pub fn first(&self) -> Option<(Side, &T)> {
        self.iter()
            .find_map(|(side, value)| value.as_ref().map(|value| (side, value)))
    }

    pub fn only(&self) -> Option<Side> {
        let mut present = self
            .iter()
            .filter(|(_, value)| value.is_some())
            .map(|(side, _)| side);
        match (present.next(), present.next()) {
            (Some(side), None) => Some(side),
            _ => None,
        }
    }
}

impl<T> Index<Side> for Sides<T> {
    type Output = T;

    fn index(&self, side: Side) -> &T {
        &self.0[side as usize]
    }
}

impl<T> IndexMut<Side> for Sides<T> {
    fn index_mut(&mut self, side: Side) -> &mut T {
        &mut self.0[side as usize]
    }
}
