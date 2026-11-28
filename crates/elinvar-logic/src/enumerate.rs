//! Brute-force enumeration of the instances within bounds (LOGIC.md
//! section 8). No solver: the independent count the solver is compared
//! with (R18).

use crate::ast::Formula;
use crate::bounds::{Bounds, Instance};
use crate::check::{Against, check_formula};
use crate::error::Error;
use crate::eval::evaluate_checked;
use crate::universe::TupleSet;

/// Every instance within bounds, in the order of LOGIC.md section 8.
#[derive(Debug)]
pub struct Instances<'a> {
    bounds: &'a Bounds,
    /// The free tuples: (relation position, tuple index), relation by
    /// relation in declaration order and by index within a relation.
    free: Vec<(usize, u64)>,
    next: u64,
    end: u64,
}

impl Instances<'_> {
    /// The number of free tuples, `m`.
    pub fn free_tuples(&self) -> usize {
        self.free.len()
    }

    /// The number of instances, `2^m`.
    pub fn total(&self) -> u64 {
        self.end
    }
}

/// Every instance within `bounds`, if there are at most `cap` free tuples.
///
/// Errors: `enumerate.too_large` when `m` is above `cap` or above 63.
pub fn instances(bounds: &Bounds, cap: usize) -> Result<Instances<'_>, Error> {
    let mut free = Vec::new();
    for (pos, (_, lower, upper)) in bounds.entries().enumerate() {
        for i in upper.indices() {
            if !lower.indices.contains(&i) {
                free.push((pos, i));
            }
        }
    }
    let m = free.len();
    if m > cap || m > 63 {
        return Err(Error::new(
            "enumerate.too_large",
            format!("{m} free tuples, and the cap is {}", cap.min(63)),
        ));
    }
    Ok(Instances {
        bounds,
        free,
        next: 0,
        end: 1u64 << m,
    })
}

impl Iterator for Instances<'_> {
    type Item = Instance;

    fn next(&mut self) -> Option<Instance> {
        if self.next >= self.end {
            return None;
        }
        let j = self.next;
        self.next += 1;
        let universe = self.bounds.universe();
        let mut instance = Instance::new(universe);
        for (pos, (r, lower, _)) in self.bounds.entries().enumerate() {
            let mut indices = lower.indices.clone();
            for (bit, &(p, i)) in self.free.iter().enumerate() {
                if p == pos && (j >> bit) & 1 == 1 {
                    indices.insert(i);
                }
            }
            instance.push_unchecked(r, TupleSet::from_indices(universe, r.arity(), indices));
        }
        Some(instance)
    }
}

/// The number of instances within `bounds` under which `formula` is true
/// (LOGIC.md section 8).
pub fn count(bounds: &Bounds, formula: &Formula, cap: usize) -> Result<u64, Vec<Error>> {
    let errors = check_formula(formula, Against::Bounds(bounds));
    if !errors.is_empty() {
        return Err(errors);
    }
    let all = instances(bounds, cap).map_err(|e| vec![e])?;
    let mut n = 0;
    for instance in all {
        if evaluate_checked(&instance, formula) {
            n += 1;
        }
    }
    Ok(n)
}
