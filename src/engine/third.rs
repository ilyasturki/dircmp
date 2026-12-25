use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use super::{Request, Stop, Task, compare, failed, refresh, scan};
use crate::model::{Comparison, Margin, Root, Stale};
use crate::side::{Side, Sides};

/// A third folder's comparisons: against the left side, against the right one.
pub type Beside = Sides<Arc<Comparison>>;

/// Reads what the third folder's comparisons lack: everything, or what `Stale` names.
pub fn read_third(
    shown: &Comparison,
    third: &Arc<Root>,
    request: &Request,
    task: &Task,
) -> Result<Beside, Stop> {
    let against = |side: Side| Request {
        roots: Sides::new(request.roots[side].clone(), third.clone()),
        pairs: Vec::new(),
        ..request.clone()
    };
    if let Some(margin) = shown.margin()
        && let Stale::Paths(paths) = margin.stale()
    {
        std::fs::read_dir(&third.path).map_err(|error| failed(&third.path, &error))?;
        let mut apart = margin.apart().clone();
        let refreshed = Side::ALL.into_iter().try_fold(true, |done, side| {
            let comparison = Arc::make_mut(&mut apart[side]);
            Ok::<_, Stop>(done && refresh_each(comparison, &against(side), paths, &[], task)?)
        })?;
        if refreshed {
            return Ok(apart);
        }
    }
    let trees = shown.shared_trees();
    let tree = Arc::new(scan(third, &request.scan, task)?);
    // One after the other: the second finds the third's files in the system's cache.
    Sides::try_from_fn(|side| {
        let pair = Sides::new(trees[side].clone(), tree.clone());
        compare(pair, &[], request.compare, task).map(Arc::new)
    })
}

/// Reads `paths` again on the two sides shown; the third's comparisons are marked as late on them.
pub fn refresh_paths(
    shown: &Comparison,
    request: &Request,
    paths: &BTreeSet<PathBuf>,
    linked: &[(Sides<PathBuf>, Sides<OsString>)],
    task: &Task,
) -> Result<Comparison, Stop> {
    let margin = shown.margin();
    let mut plain =
        margin.map_or_else(|| shown.clone(), |margin| Comparison::clone(margin.plain()));
    if !refresh_each(&mut plain, request, paths, linked, task)? {
        plain = super::run(request, task)?;
    }
    let Some(margin) = margin else {
        return Ok(plain);
    };
    let stale = match margin.stale() {
        Stale::All => Stale::All,
        Stale::Paths(late) => Stale::Paths(late | paths),
    };
    Ok(Margin::around(
        Arc::new(plain),
        margin.apart().clone(),
        stale,
    ))
}

fn refresh_each(
    comparison: &mut Comparison,
    request: &Request,
    paths: &BTreeSet<PathBuf>,
    linked: &[(Sides<PathBuf>, Sides<OsString>)],
    task: &Task,
) -> Result<bool, Stop> {
    let mut read = Vec::new();
    for path in paths {
        for side in Side::ALL {
            let absolute = request.roots[side].path.join(path);
            let Some(mut scope) = comparison.scope_at(side, &absolute) else {
                return Ok(false);
            };
            let names: Vec<_> = linked
                .iter()
                .filter(|(parent, _)| *parent == scope.parent)
                .map(|(_, names)| names.clone())
                .collect();
            comparison.widen(&mut scope, &names);
            if read.contains(&scope) {
                continue;
            }
            read.push(scope.clone());
            let patch = refresh(request, scope, task)?;
            if comparison.apply(patch).is_none() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The folder in the margin takes the right side's place, and the right side's goes to the margin.
pub fn exchange(margin: &Margin, stale: Stale) -> Comparison {
    let [left, right] = margin.apart().clone().into_array();
    let mut right = Comparison::clone(&right);
    right.swap_sides();
    Margin::around(
        left,
        Sides::new(margin.plain().clone(), Arc::new(right)),
        stale,
    )
}

pub fn swap(margin: &Margin) -> Comparison {
    let mut plain = Comparison::clone(margin.plain());
    plain.swap_sides();
    let mut apart = margin.apart().clone();
    apart.swap();
    Margin::around(Arc::new(plain), apart, margin.stale().clone())
}

pub fn redate(margin: &Margin, dates: bool) -> Comparison {
    let mut plain = Comparison::clone(margin.plain());
    plain.set_compare_dates(dates);
    let beside = dated(margin.apart(), dates);
    Margin::around(Arc::new(plain), beside, margin.stale().clone())
}

pub fn dated(beside: &Beside, dates: bool) -> Beside {
    beside.clone().map(|mut comparison| {
        if comparison.options().dates != dates {
            Arc::make_mut(&mut comparison).set_compare_dates(dates);
        }
        comparison
    })
}
