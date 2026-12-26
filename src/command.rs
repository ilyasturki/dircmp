use crate::side::Side;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Up,
    Down,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Half,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Top,
    Center,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Quit,
    Move(Motion),
    Page(Motion, Page),
    Scroll(Motion),
    PlaceCursor(Anchor),
    JumpToChange(Motion),
    FocusSide(Side),
    SwitchPanel,
    SwapPanels,
    ExchangeThird,
    Enter,
    OpenFile,
    CloseFile,
    CollapseParent,
    CollapseAll,
    ExpandAll,
    ExpandFocused,
    YankPath,
    CopyTo(Side),
    CopyFromFocused,
    Delete,
    CopyHunkTo(Side),
    CopyHunkFromFocused,
    YankHunk,
    ScrollColumns(Side),
    IncreaseDiffContext,
    DecreaseDiffContext,
    ToggleLineMode,
    ToggleDiffWrap,
    OpenInEditor,
    Undo,
    Redo,
    OpenHistory,
    OpenComparison,
    Refresh,
    MarkPair,
    Unpair,
    ClearPairMark,
    ToggleIgnore,
    ToggleCompareDates,
    ToggleShowDates,
    ToggleSortDirection,
    OpenSearch,
    OpenFilter,
    OpenSort,
    OpenIgnore,
    OpenQuickIgnore,
    OpenContextMenu,
    OpenPreferences,
    OpenHelp,
    OpenKeybindings,
    OpenReleaseNotes,
}
