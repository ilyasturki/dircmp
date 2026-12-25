use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use super::{Request, Stop, Task, compare, failed, refresh, scan};
use crate::model::{Comparison, Margin, Root, Stale};
use crate::side::{Side, Sides};

pub type Beside = Sides<Arc<Comparison>>;

pub fn read_third(
    shown: &Comparison,
    third: &Arc<Root>,
    request: &Request,
    task: &Task,
) -> Result<Beside, Stop> {
    let against = |side: Side| Request {
        roots: Sides::new(request.roots[side].clone(), third.clone()),
        ..request.clone()
    };
    if let Some(margin) = shown.margin()
        && let Stale::Paths(paths) = margin.stale()
    {
        std::fs::read_dir(&third.path).map_err(|error| failed(&third.path, &error))?;
        let mut apart = margin.apart().clone();
        let refreshed = Side::ALL.into_iter().try_fold(true, |done, side| {
            let comparison = Arc::make_mut(&mut apart[side]);
            Ok::<_, Stop>(done && refresh_each(comparison, &against(side), paths, task)?)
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

pub fn refresh_paths(
    shown: &Comparison,
    request: &Request,
    paths: &BTreeSet<PathBuf>,
    task: &Task,
) -> Result<Comparison, Stop> {
    let margin = shown.margin();
    let mut plain =
        margin.map_or_else(|| shown.clone(), |margin| Comparison::clone(margin.plain()));
    if !refresh_each(&mut plain, request, paths, task)? {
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
    task: &Task,
) -> Result<bool, Stop> {
    let mut read = Vec::new();
    for path in paths {
        for side in Side::ALL {
            let absolute = request.roots[side].path.join(path);
            let Some(mut scope) = comparison.scope_at(side, &absolute) else {
                return Ok(false);
            };
            comparison.widen(&mut scope, &[]);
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

// `request` names the pair to be shown, with the third in the right panel.
pub fn exchange(
    margin: &Margin,
    request: &Request,
    queued: &BTreeSet<PathBuf>,
    task: &Task,
) -> Result<Comparison, Stop> {
    let none = BTreeSet::new();
    let (late, stale) = match margin.stale() {
        Stale::All => (&none, Stale::All),
        Stale::Paths(late) => (late, Stale::Paths(late | queued)),
    };
    let [left, right] = margin.apart().clone().into_array();
    let mut right = Comparison::clone(&right);
    right.swap_sides();
    let shown = Margin::around(
        left,
        Sides::new(margin.plain().clone(), Arc::new(right)),
        stale,
    );
    // The panels take over the third's comparison, which has not read the late paths.
    refresh_paths(&shown, request, late, task)
}
