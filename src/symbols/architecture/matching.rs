//! Match unambiguous definitions first. Never pick a nearby overload by line distance.
use super::Function;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn pair(before: &[Function], after: &[Function]) -> Vec<Option<usize>> {
    let mut result = vec![None; after.len()];
    let mut used = vec![false; before.len()];
    let key = |f: &Function| (f.def.path.clone(), f.def.owner.clone(), f.def.name.clone());
    let mut groups = BTreeMap::<_, (Vec<usize>, Vec<usize>)>::new();
    for (i, f) in before.iter().enumerate() {
        groups.entry(key(f)).or_default().0.push(i);
    }
    for (i, f) in after.iter().enumerate() {
        groups.entry(key(f)).or_default().1.push(i);
    }
    for (old, new) in groups.values() {
        if old.len() == new.len()
            && (old.len() == 1
                || old
                    .iter()
                    .zip(new)
                    .all(|(&i, &j)| before[i].body == after[j].body))
        {
            for (&i, &j) in old.iter().zip(new) {
                result[j] = Some(i);
                used[i] = true;
            }
        }
    }
    // Only a unique, unmatched name with substantial body overlap suggests a move.
    let mut candidates = BTreeMap::<_, (Vec<usize>, Vec<usize>)>::new();
    for (i, f) in before.iter().enumerate() {
        if !used[i] {
            candidates.entry(&f.def.name).or_default().0.push(i);
        }
    }
    for (i, f) in after.iter().enumerate() {
        if result[i].is_none() {
            candidates.entry(&f.def.name).or_default().1.push(i);
        }
    }
    for (old, new) in candidates.values() {
        if let ([i], [j]) = (old.as_slice(), new.as_slice())
            && before[*i].def.path != after[*j].def.path
            && similar(&before[*i].body, &after[*j].body)
        {
            result[*j] = Some(*i);
            used[*i] = true;
        }
    }
    // A unique unchanged, nontrivial body can also identify a rename in place.
    let mut bodies = BTreeMap::<_, (Vec<usize>, Vec<usize>)>::new();
    for (i, f) in before.iter().enumerate() {
        if !used[i] && f.body.len() >= 48 && f.body.len() < super::super::MAX_BODY {
            bodies
                .entry((&f.def.path, &f.def.owner, &f.body))
                .or_default()
                .0
                .push(i);
        }
    }
    for (i, f) in after.iter().enumerate() {
        if result[i].is_none()
            && let Some(group) = bodies.get_mut(&(&f.def.path, &f.def.owner, &f.body))
        {
            group.1.push(i);
        }
    }
    for (old, new) in bodies.values() {
        if let ([i], [j]) = (old.as_slice(), new.as_slice()) {
            result[*j] = Some(*i);
        }
    }
    result
}

fn words(s: &str) -> BTreeSet<&str> {
    s.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .collect()
}

fn similar(a: &str, b: &str) -> bool {
    let left = words(a);
    let right = words(b);
    let common = left.intersection(&right).count();
    let total = left.len() + right.len();
    // Short wrappers need a closer match. Allow a module qualifier to disappear.
    (common >= 5 && 4 * common >= total) || (common >= 3 && 8 * common >= 3 * total)
}
