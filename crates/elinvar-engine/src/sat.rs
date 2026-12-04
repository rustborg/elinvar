//! The solver trait and Elinvar's own conflict-driven solver (LOGIC.md
//! section 12.8, DESIGN.md section 7.4).
//!
//! The solver follows the shape of MiniSat: two watched literals per
//! clause, learning from the first unique implication point, variable
//! activity, phase saving, and Luby restarts. It is deterministic: ties in
//! activity go to the lower variable, the first value tried is false, and
//! nothing is random. Time is read only to stop when a time budget runs out
//! (AGENTS.md law 17).

use std::time::{Duration, Instant};

/// A variable of the solver, numbered from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Var(pub u32);

/// A variable or its negation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Lit(u32);

impl Lit {
    /// The variable, true.
    pub fn positive(v: Var) -> Lit {
        Lit(v.0 * 2)
    }

    /// The variable, false.
    pub fn negative(v: Var) -> Lit {
        Lit(v.0 * 2 + 1)
    }

    /// `positive(v)` if `value`, else `negative(v)`.
    pub fn new(v: Var, value: bool) -> Lit {
        if value {
            Lit::positive(v)
        } else {
            Lit::negative(v)
        }
    }

    /// The variable.
    pub fn var(self) -> Var {
        Var(self.0 / 2)
    }

    /// Whether this is the negation of the variable.
    pub fn is_negative(self) -> bool {
        self.0 & 1 == 1
    }

    fn index(self) -> usize {
        self.0 as usize
    }
}

impl std::ops::Not for Lit {
    type Output = Lit;
    fn not(self) -> Lit {
        Lit(self.0 ^ 1)
    }
}

/// The result of a solve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Solved {
    /// The clauses and the assumptions have a model.
    Sat,
    /// They have none.
    Unsat,
    /// The budget ran out first.
    Unknown,
}

/// Which limit of a [`Budget`] ended a solve as [`Solved::Unknown`] (N26).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BudgetExhausted {
    /// The conflict limit was reached.
    Conflicts,
    /// The wall-clock time limit was reached.
    Time,
}

/// How much a solve may spend. `None` means no limit of that kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Budget {
    /// The number of conflicts.
    pub conflicts: Option<u64>,
    /// Wall-clock time. Running out can only turn an answer into unknown.
    pub time: Option<Duration>,
}

impl Budget {
    /// No limit.
    pub fn unlimited() -> Budget {
        Budget::default()
    }

    /// A limit on conflicts.
    pub fn conflicts(n: u64) -> Budget {
        Budget {
            conflicts: Some(n),
            time: None,
        }
    }

    /// The same budget with a time limit too.
    #[must_use]
    pub fn with_time(mut self, time: Duration) -> Budget {
        self.time = Some(time);
        self
    }
}

/// A SAT solver: the one public trait without two implementations, because
/// R9 asks for it (AGENTS.md law 25).
///
/// ```
/// use elinvar_engine::sat::{Budget, Cdcl, Lit, Solved, Solver};
///
/// let mut solver = Cdcl::new();
/// let a = solver.new_var();
/// let b = solver.new_var();
/// solver.add_clause(&[Lit::positive(a), Lit::positive(b)]);
/// solver.add_clause(&[Lit::negative(a)]);
/// assert_eq!(solver.solve(&[], &Budget::conflicts(100)), Solved::Sat);
/// assert!(!solver.value(a));
/// assert!(solver.value(b));
/// ```
pub trait Solver {
    /// A new variable.
    fn new_var(&mut self) -> Var;
    /// Adds a clause: at least one of its literals is true.
    fn add_clause(&mut self, clause: &[Lit]);
    /// Solves under assumptions. `Unknown` when the budget runs out.
    fn solve(&mut self, assumptions: &[Lit], budget: &Budget) -> Solved;
    /// The value of a variable in the model, after `Solved::Sat`.
    fn value(&self, var: Var) -> bool;
    /// Total conflicts spent by this solver, for statistics. Returns `0`
    /// when a solver does not report conflict counts.
    fn conflicts(&self) -> u64 {
        0
    }
    /// After `Solved::Unsat`, a subset of the assumptions passed to `solve`
    /// whose conjunction with the clauses is unsatisfiable. Returns an empty
    /// vector when the clauses alone are unsatisfiable or when a solver does
    /// not extract cores.
    fn unsat_core(&self) -> Vec<Lit> {
        Vec::new()
    }
    /// After `Solved::Unknown`, which limit of the [`Budget`] ended the search,
    /// if the solver tracks it (N26).
    fn unknown_reason(&self) -> Option<BudgetExhausted> {
        None
    }
}

const TRUE: u8 = 1;
const FALSE: u8 = 0;
const UNDEF: u8 = 2;

/// Clauses live one after another in one arena, as in MiniSat, so that
/// visiting one reads one place in memory: at a clause's offset its length,
/// then its LBD shifted left by one with whether it is learnt in the low
/// bit, then its literals. A learnt clause's LBD is the number of distinct
/// decision levels among its literals when it was learnt; lower is more
/// useful.
const HEADER: usize = 2;
const NO_REASON: u32 = u32::MAX;
const DEAD_CLAUSE: u32 = u32::MAX;
const BIN_FLAG: u32 = 1 << 31;
const CREF_MASK: u32 = !BIN_FLAG;

/// A clause watching a literal, with another of its literals: when that
/// one is true the clause is satisfied and need not be visited.
/// Packed into 8 bytes: the high bit of `cref_and_bin` marks a binary clause,
/// and the lower 31 bits hold the arena offset.
#[derive(Clone, Copy)]
struct Watcher {
    cref_and_bin: u32,
    blocker: Lit,
}

impl Watcher {
    #[inline]
    fn new(cref: usize, blocker: Lit, binary: bool) -> Watcher {
        debug_assert!(cref <= CREF_MASK as usize);
        Watcher {
            cref_and_bin: (cref as u32) | if binary { BIN_FLAG } else { 0 },
            blocker,
        }
    }

    #[inline]
    fn cref(self) -> usize {
        (self.cref_and_bin & CREF_MASK) as usize
    }

    #[inline]
    fn is_binary(self) -> bool {
        (self.cref_and_bin & BIN_FLAG) != 0
    }
}

#[inline]
fn value_of(values: &[u8], l: Lit) -> u8 {
    let v = values[l.var().0 as usize];
    if v == UNDEF {
        UNDEF
    } else {
        v ^ (l.is_negative() as u8)
    }
}

enum Search {
    Sat,
    Unsat,
    Unknown,
    Restart,
}

/// Elinvar's own conflict-driven solver.
pub struct Cdcl {
    ok: bool,
    arena: Vec<Lit>,
    /// The number of clauses in the arena.
    clause_count: usize,
    learnts: usize,
    max_learnts: f64,
    /// Buffers reused by clause minimization, conflict analysis, and clause addition.
    stack: Vec<Lit>,
    to_clear: Vec<Lit>,
    learnt_buf: Vec<Lit>,
    clause_buf: Vec<Lit>,
    /// For each literal, the clauses watching it: visited when it becomes
    /// false.
    watches: Vec<Vec<Watcher>>,
    values: Vec<u8>,
    level: Vec<u32>,
    reason: Vec<u32>,
    phase: Vec<bool>,
    activity: Vec<f64>,
    var_inc: f64,
    heap: Heap,
    trail: Vec<Lit>,
    trail_lim: Vec<usize>,
    qhead: usize,
    seen: Vec<bool>,
    /// Reusable stamp table for computing learnt-clause LBD without allocating.
    lbd_mark: Vec<u32>,
    lbd_stamp: u32,
    model: Vec<bool>,
    /// Subset of the last solve's assumptions that derived `Unsat`.
    conflict: Vec<Lit>,
    restarts: u32,
    reduces: u32,
    /// Which limit stopped the last solve when it returned `Solved::Unknown`.
    last_unknown: Option<BudgetExhausted>,
    /// Conflicts over the solver's life, for statistics.
    pub total_conflicts: u64,
}

impl Default for Cdcl {
    fn default() -> Cdcl {
        Cdcl::new()
    }
}

impl Cdcl {
    /// An empty solver.
    pub fn new() -> Cdcl {
        Cdcl {
            ok: true,
            arena: Vec::new(),
            clause_count: 0,
            learnts: 0,
            max_learnts: 0.0,
            stack: Vec::new(),
            to_clear: Vec::new(),
            learnt_buf: Vec::new(),
            clause_buf: Vec::new(),
            watches: Vec::new(),
            values: Vec::new(),
            level: Vec::new(),
            reason: Vec::new(),
            phase: Vec::new(),
            activity: Vec::new(),
            var_inc: 1.0,
            heap: Heap::default(),
            trail: Vec::new(),
            trail_lim: Vec::new(),
            qhead: 0,
            seen: Vec::new(),
            lbd_mark: Vec::new(),
            lbd_stamp: 0,
            model: Vec::new(),
            conflict: Vec::new(),
            restarts: 0,
            reduces: 0,
            last_unknown: None,
            total_conflicts: 0,
        }
    }

    /// The number of variables.
    pub fn num_vars(&self) -> usize {
        self.values.len()
    }

    fn lit_value(&self, l: Lit) -> u8 {
        value_of(&self.values, l)
    }

    fn decision_level(&self) -> usize {
        self.trail_lim.len()
    }

    #[inline]
    fn enqueue(&mut self, l: Lit, reason: u32) {
        let v = l.var().0 as usize;
        debug_assert_eq!(self.values[v], UNDEF);
        self.values[v] = if l.is_negative() { FALSE } else { TRUE };
        self.level[v] = self.decision_level() as u32;
        self.reason[v] = reason;
        self.trail.push(l);
    }

    fn cancel_until(&mut self, level: usize) {
        if self.decision_level() <= level {
            return;
        }
        let start = self.trail_lim[level];
        for i in (start..self.trail.len()).rev() {
            let l = self.trail[i];
            let v = l.var().0 as usize;
            self.phase[v] = !l.is_negative();
            self.values[v] = UNDEF;
            self.reason[v] = NO_REASON;
            self.heap.insert(v as u32, &self.activity);
        }
        self.trail.truncate(start);
        self.trail_lim.truncate(level);
        self.qhead = self.qhead.min(start);
    }

    /// Puts a clause in the arena; its offset.
    fn push_clause(&mut self, lits: &[Lit], learnt: bool, lbd: u32) -> usize {
        let cref = self.arena.len();
        assert!(
            cref <= CREF_MASK as usize,
            "clause arena exceeded 2^31 literals"
        );
        self.arena.push(Lit(lits.len() as u32));
        self.arena.push(Lit(lbd << 1 | u32::from(learnt)));
        self.arena.extend_from_slice(lits);
        self.clause_count += 1;
        cref
    }

    #[inline]
    fn clause_len(&self, cref: usize) -> usize {
        self.arena[cref].0 as usize
    }

    #[inline]
    fn lits(&self, cref: usize) -> &[Lit] {
        &self.arena[cref + HEADER..cref + HEADER + self.clause_len(cref)]
    }

    fn attach(&mut self, cref: usize) {
        let c = self.lits(cref);
        let (a, b) = (c[0], c[1]);
        let binary = c.len() == 2;
        self.watches[a.index()].push(Watcher::new(cref, b, binary));
        self.watches[b.index()].push(Watcher::new(cref, a, binary));
    }

    /// Unit propagation. Returns a conflicting clause, if any.
    fn propagate(&mut self) -> Option<usize> {
        while self.qhead < self.trail.len() {
            let p = self.trail[self.qhead];
            self.qhead += 1;
            let false_lit = !p;
            let mut ws = std::mem::take(&mut self.watches[false_lit.index()]);
            let (mut i, mut j) = (0, 0);
            let mut conflict = None;
            while i < ws.len() {
                let w = ws[i];
                i += 1;
                let blocker = value_of(&self.values, w.blocker);
                if blocker == TRUE {
                    ws[j] = w;
                    j += 1;
                    continue;
                }
                let cref = w.cref();
                if w.is_binary() {
                    ws[j] = w;
                    j += 1;
                    if blocker == FALSE {
                        conflict = Some(cref);
                        let rem = ws.len() - i;
                        ws.copy_within(i.., j);
                        j += rem;
                        break;
                    } else {
                        // Analysis reads a reason's implied literal first.
                        let lits = &mut self.arena[cref + HEADER..cref + HEADER + 2];
                        if lits[0] != w.blocker {
                            lits.swap(0, 1);
                        }
                        self.enqueue(w.blocker, cref as u32);
                    }
                    continue;
                }
                let len = self.arena[cref].0 as usize;
                let lits = &mut self.arena[cref + HEADER..cref + HEADER + len];
                if lits[0] == false_lit {
                    lits.swap(0, 1);
                }
                let first = lits[0];
                let kept = Watcher::new(cref, first, false);
                if first != w.blocker && value_of(&self.values, first) == TRUE {
                    ws[j] = kept;
                    j += 1;
                    continue;
                }
                let mut moved = false;
                for k in 2..lits.len() {
                    if value_of(&self.values, lits[k]) != FALSE {
                        lits.swap(1, k);
                        self.watches[lits[1].index()].push(kept);
                        moved = true;
                        break;
                    }
                }
                if moved {
                    continue;
                }
                ws[j] = kept;
                j += 1;
                if value_of(&self.values, first) == FALSE {
                    conflict = Some(cref);
                    let rem = ws.len() - i;
                    ws.copy_within(i.., j);
                    j += rem;
                    break;
                } else {
                    self.enqueue(first, cref as u32);
                }
            }
            ws.truncate(j);
            self.watches[false_lit.index()] = ws;
            if conflict.is_some() {
                self.qhead = self.trail.len();
                return conflict;
            }
        }
        None
    }

    fn bump(&mut self, v: usize) {
        self.activity[v] += self.var_inc;
        if self.activity[v] > 1e100 {
            crate::simd::scale_f64(&mut self.activity, 1e-100);
            self.var_inc *= 1e-100;
        }
        self.heap.increased(v as u32, &self.activity);
    }

    /// First-UIP conflict analysis. Populates `self.learnt_buf` with the learnt
    /// clause (asserting literal first) and returns the level to go back to.
    fn analyze(&mut self, mut confl: usize) -> usize {
        let mut learnt = std::mem::take(&mut self.learnt_buf);
        learnt.clear();
        learnt.push(Lit(0));
        let mut path = 0usize;
        let mut p: Option<Lit> = None;
        let mut index = self.trail.len();
        loop {
            let start = usize::from(p.is_some());
            for k in start..self.clause_len(confl) {
                let q = self.arena[confl + HEADER + k];
                let v = q.var().0 as usize;
                if !self.seen[v] && self.level[v] > 0 {
                    self.bump(v);
                    self.seen[v] = true;
                    if self.level[v] as usize >= self.decision_level() {
                        path += 1;
                    } else {
                        learnt.push(q);
                    }
                }
            }
            loop {
                index -= 1;
                if self.seen[self.trail[index].var().0 as usize] {
                    break;
                }
            }
            let l = self.trail[index];
            let v = l.var().0 as usize;
            self.seen[v] = false;
            path -= 1;
            p = Some(l);
            if path == 0 {
                break;
            }
            let r = self.reason[v];
            debug_assert_ne!(
                r, NO_REASON,
                "a literal at the conflict level with a seen successor has a reason"
            );
            confl = r as usize;
        }
        learnt[0] = !p.expect("analysis visits at least one literal");
        self.minimize(&mut learnt);
        self.minimize_binary(&mut learnt);
        let mut back = 0;
        if learnt.len() > 1 {
            let mut max_i = 1;
            for i in 2..learnt.len() {
                if self.level[learnt[i].var().0 as usize]
                    > self.level[learnt[max_i].var().0 as usize]
                {
                    max_i = i;
                }
            }
            learnt.swap(1, max_i);
            back = self.level[learnt[1].var().0 as usize] as usize;
        }
        self.learnt_buf = learnt;
        back
    }

    fn abstract_level(&self, v: usize) -> u32 {
        1 << (self.level[v] & 31)
    }

    /// Recursive minimization, as MiniSat does it: drops each literal of the
    /// learnt clause that the others imply through reasons. Clears `seen`.
    fn minimize(&mut self, learnt: &mut Vec<Lit>) {
        let mut levels = 0u32;
        for l in &learnt[1..] {
            levels |= self.abstract_level(l.var().0 as usize);
        }
        let mut to_clear = std::mem::take(&mut self.to_clear);
        to_clear.clear();
        to_clear.extend_from_slice(learnt);
        let mut j = 1;
        for i in 1..learnt.len() {
            let l = learnt[i];
            let v = l.var().0 as usize;
            if self.reason[v] == NO_REASON || !self.redundant(l, levels, &mut to_clear) {
                learnt[j] = l;
                j += 1;
            }
        }
        learnt.truncate(j);
        for l in &to_clear {
            self.seen[l.var().0 as usize] = false;
        }
        self.to_clear = to_clear;
    }

    /// Binary-clause resolution minimization (Sorensson & Biere): if a binary
    /// clause `(learnt[0] or b)` exists in the database and `!b` is in
    /// `learnt[1..]`, resolving the two eliminates `!b` from `learnt`.
    fn minimize_binary(&self, learnt: &mut Vec<Lit>) {
        if learnt.len() <= 2 || learnt.len() > 30 {
            return;
        }
        let first = learnt[0];
        let ws = &self.watches[first.index()];
        for &w in ws {
            if !w.is_binary() {
                continue;
            }
            let target = !w.blocker;
            if let Some(pos) = learnt[1..].iter().position(|&l| l == target) {
                learnt.swap_remove(pos + 1);
                if learnt.len() <= 2 {
                    break;
                }
            }
        }
    }

    fn redundant(&mut self, p: Lit, levels: u32, to_clear: &mut Vec<Lit>) -> bool {
        let mut stack = std::mem::take(&mut self.stack);
        stack.clear();
        stack.push(p);
        let top = to_clear.len();
        while let Some(q) = stack.pop() {
            let r = self.reason[q.var().0 as usize];
            debug_assert_ne!(r, NO_REASON, "only literals with a reason are pushed");
            let c = r as usize;
            for k in 1..self.clause_len(c) {
                let l = self.arena[c + HEADER + k];
                let v = l.var().0 as usize;
                if !self.seen[v] && self.level[v] > 0 {
                    if self.reason[v] != NO_REASON && self.abstract_level(v) & levels != 0 {
                        self.seen[v] = true;
                        stack.push(l);
                        to_clear.push(l);
                    } else {
                        for t in &to_clear[top..] {
                            self.seen[t.var().0 as usize] = false;
                        }
                        to_clear.truncate(top);
                        self.stack = stack;
                        return false;
                    }
                }
            }
        }
        self.stack = stack;
        true
    }

    fn pick_branch(&mut self) -> Option<Lit> {
        while let Some(v) = self.heap.pop(&self.activity) {
            if self.values[v as usize] == UNDEF {
                return Some(Lit::new(Var(v), self.phase[v as usize]));
            }
        }
        None
    }

    /// Drops half the learnt clauses with an LBD above 2, worst LBD first,
    /// then longest, then oldest, at level 0.
    fn reduce(&mut self) {
        debug_assert_eq!(self.decision_level(), 0);
        // Offsets grow with age, so ordering by offset is oldest first.
        let mut learnt: Vec<(u32, usize, usize)> = Vec::new();
        let mut c = 0;
        while c < self.arena.len() {
            let (len, flags) = (self.clause_len(c), self.arena[c + 1].0);
            if flags & 1 == 1 && len > 2 && flags >> 1 > 2 {
                learnt.push((flags >> 1, len, c));
            }
            c += HEADER + len;
        }
        learnt.sort_unstable();
        let dropped = learnt.len() - learnt.len() / 2;
        for &(_, _, c) in &learnt[learnt.len() / 2..] {
            self.arena[c + 1] = Lit(DEAD_CLAUSE);
        }
        let old = std::mem::take(&mut self.arena);
        self.arena = Vec::with_capacity(old.len());
        self.clause_count = 0;
        let mut c = 0;
        while c < old.len() {
            let len = old[c].0 as usize;
            if old[c + 1].0 != DEAD_CLAUSE {
                self.arena.extend_from_slice(&old[c..c + HEADER + len]);
                self.clause_count += 1;
            }
            c += HEADER + len;
        }
        self.learnts -= dropped;
        for w in &mut self.watches {
            w.clear();
        }
        self.reason.fill(NO_REASON);
        // Attach binary clauses first so unit propagation resolves all binary
        // implications and conflicts before scanning longer clauses.
        let mut c = 0;
        while c < self.arena.len() {
            let len = self.clause_len(c);
            if len == 2 {
                self.attach(c);
            }
            c += HEADER + len;
        }
        let mut c = 0;
        while c < self.arena.len() {
            let len = self.clause_len(c);
            if len > 2 {
                self.attach(c);
            }
            c += HEADER + len;
        }
        // A watch rebuilt on a literal already false at level 0 is only
        // safe once that literal is propagated again.
        self.qhead = 0;
        if self.propagate().is_some() {
            self.ok = false;
            return;
        }
        if (self.reduces & 3) == 0 {
            self.probe();
            if !self.ok {
                return;
            }
        }
        if (self.reduces & 1) == 0 {
            self.vivify();
        }
        self.reduces += 1;
    }

    /// Deterministic level-0 failed-literal probing: for unassigned variables
    /// with binary watches, temporarily assume each polarity; a conflict proves
    /// the opposite literal at level 0.
    fn probe(&mut self) {
        debug_assert_eq!(self.decision_level(), 0);
        const MAX_PROBES: usize = 128;
        let mut probed = 0usize;
        for v in 0..self.values.len() {
            if probed >= MAX_PROBES || !self.ok {
                break;
            }
            if self.values[v] != UNDEF {
                continue;
            }
            let pos = Lit::positive(Var(v as u32));
            let neg = !pos;
            let has_bin = self.watches[pos.index()]
                .first()
                .is_some_and(|w| w.is_binary())
                || self.watches[neg.index()]
                    .first()
                    .is_some_and(|w| w.is_binary());
            if !has_bin {
                continue;
            }
            probed += 1;
            for lit in [pos, neg] {
                if self.values[v] != UNDEF {
                    break;
                }
                self.trail_lim.push(self.trail.len());
                self.enqueue(lit, NO_REASON);
                let failed = self.propagate().is_some();
                self.cancel_until(0);
                if failed {
                    self.enqueue(!lit, NO_REASON);
                    if self.propagate().is_some() {
                        self.ok = false;
                        return;
                    }
                    break;
                }
            }
        }
    }

    /// Unit propagation that skips a single clause `ignore` (used only during
    /// clause vivification so normal `propagate` has no extra branch).
    fn propagate_ignoring(&mut self, ignore: usize) -> Option<usize> {
        while self.qhead < self.trail.len() {
            let p = self.trail[self.qhead];
            self.qhead += 1;
            let false_lit = !p;
            let mut ws = std::mem::take(&mut self.watches[false_lit.index()]);
            let (mut i, mut j) = (0, 0);
            let mut conflict = None;
            while i < ws.len() {
                let w = ws[i];
                i += 1;
                let cref = w.cref();
                if cref == ignore {
                    ws[j] = w;
                    j += 1;
                    continue;
                }
                let blocker = value_of(&self.values, w.blocker);
                if blocker == TRUE {
                    ws[j] = w;
                    j += 1;
                    continue;
                }
                if w.is_binary() {
                    ws[j] = w;
                    j += 1;
                    if blocker == FALSE {
                        conflict = Some(cref);
                        let rem = ws.len() - i;
                        ws.copy_within(i.., j);
                        j += rem;
                        break;
                    } else {
                        let lits = &mut self.arena[cref + HEADER..cref + HEADER + 2];
                        if lits[0] != w.blocker {
                            lits.swap(0, 1);
                        }
                        self.enqueue(w.blocker, cref as u32);
                    }
                    continue;
                }
                let len = self.arena[cref].0 as usize;
                let lits = &mut self.arena[cref + HEADER..cref + HEADER + len];
                if lits[0] == false_lit {
                    lits.swap(0, 1);
                }
                let first = lits[0];
                let kept = Watcher::new(cref, first, false);
                if first != w.blocker && value_of(&self.values, first) == TRUE {
                    ws[j] = kept;
                    j += 1;
                    continue;
                }
                let mut moved = false;
                for k in 2..lits.len() {
                    if value_of(&self.values, lits[k]) != FALSE {
                        lits.swap(1, k);
                        self.watches[lits[1].index()].push(kept);
                        moved = true;
                        break;
                    }
                }
                if moved {
                    continue;
                }
                ws[j] = kept;
                j += 1;
                if value_of(&self.values, first) == FALSE {
                    conflict = Some(cref);
                    let rem = ws.len() - i;
                    ws.copy_within(i.., j);
                    j += rem;
                    break;
                } else {
                    self.enqueue(first, cref as u32);
                }
            }
            ws.truncate(j);
            self.watches[false_lit.index()] = ws;
            if conflict.is_some() {
                self.qhead = self.trail.len();
                return conflict;
            }
        }
        None
    }

    /// Shortens high-quality learnt clauses (LBD <= 4, len >= 3) at level 0
    /// by temporarily assuming the negation of each literal and checking
    /// whether remaining literals are already implied or conflicting.
    fn vivify(&mut self) {
        debug_assert_eq!(self.decision_level(), 0);
        const MAX_CANDIDATES: usize = 128;
        let mut candidates: Vec<(u32, usize)> = Vec::new();
        let mut c = 0;
        while c < self.arena.len() {
            let len = self.clause_len(c);
            let flags = self.arena[c + 1].0;
            if (flags & 1) == 1 && len >= 3 && (flags >> 1) <= 4 {
                candidates.push((flags >> 1, c));
            }
            c += HEADER + len;
        }
        // Best LBD first, then oldest (lowest offset): deterministic.
        candidates.sort_unstable();
        candidates.truncate(MAX_CANDIDATES);
        let mut lits = Vec::new();
        let mut kept = Vec::new();
        for (old_lbd, cref) in candidates {
            if !self.ok {
                return;
            }
            let len = self.clause_len(cref);
            lits.clear();
            lits.extend_from_slice(&self.arena[cref + HEADER..cref + HEADER + len]);
            if lits.iter().any(|&l| self.lit_value(l) == TRUE) {
                continue;
            }
            kept.clear();
            for &l in &lits {
                match self.lit_value(l) {
                    TRUE => {
                        kept.push(l);
                        break;
                    }
                    FALSE => {}
                    _ => {
                        kept.push(l);
                        self.trail_lim.push(self.trail.len());
                        self.enqueue(!l, NO_REASON);
                        if self.propagate_ignoring(cref).is_some() {
                            break;
                        }
                    }
                }
            }
            self.cancel_until(0);
            if kept.len() < lits.len() {
                match kept.len() {
                    0 => {
                        self.ok = false;
                        return;
                    }
                    1 => {
                        if self.lit_value(kept[0]) == FALSE {
                            self.ok = false;
                            return;
                        }
                        if self.lit_value(kept[0]) == UNDEF {
                            self.enqueue(kept[0], NO_REASON);
                            if self.propagate().is_some() {
                                self.ok = false;
                                return;
                            }
                        }
                    }
                    _ => {
                        // Demote the subsumed longer clause so the next `reduce`
                        // evicts it first.
                        self.arena[cref + 1] = Lit(((u32::MAX >> 2) << 1) | 1);
                        let new_lbd = old_lbd.min(kept.len() as u32);
                        let new_cref = self.push_clause(&kept, true, new_lbd);
                        self.learnts += 1;
                        self.attach(new_cref);
                    }
                }
            }
        }
    }

    fn compute_lbd(&mut self, lits: &[Lit]) -> u32 {
        self.lbd_stamp = self.lbd_stamp.wrapping_add(1);
        if self.lbd_stamp == 0 {
            self.lbd_mark.fill(0);
            self.lbd_stamp = 1;
        }
        let stamp = self.lbd_stamp;
        let mut count = 0u32;
        for &l in lits {
            let lvl = self.level[l.var().0 as usize] as usize;
            if lvl >= self.lbd_mark.len() {
                self.lbd_mark.resize(lvl + 1, 0);
            }
            if self.lbd_mark[lvl] != stamp {
                self.lbd_mark[lvl] = stamp;
                count += 1;
            }
        }
        count
    }

    /// Traces a falsified assumption `a` (where `!a` is currently true on the
    /// trail) back through the implication graph to the subset of `assumptions`
    /// that implied `!a`.
    fn analyze_final(&mut self, a: Lit, assumptions: &[Lit]) {
        self.conflict.clear();
        let mut core = vec![a];
        if self.decision_level() == 0 {
            self.conflict = core;
            return;
        }
        let p = !a;
        let pv = p.var().0 as usize;
        if self.level[pv] > 0 {
            self.seen[pv] = true;
            let mut marked = vec![pv];
            let stop = self.trail_lim[0];
            for i in (stop..self.trail.len()).rev() {
                let lit = self.trail[i];
                let x = lit.var().0 as usize;
                if !self.seen[x] {
                    continue;
                }
                match self.reason[x] {
                    NO_REASON => core.push(lit),
                    r => {
                        let cref = r as usize;
                        let start = cref + HEADER;
                        let end = start + self.clause_len(cref);
                        for j in start..end {
                            let q = self.arena[j];
                            let qv = q.var().0 as usize;
                            if qv != x && self.level[qv] > 0 && !self.seen[qv] {
                                self.seen[qv] = true;
                                marked.push(qv);
                            }
                        }
                    }
                }
            }
            for v in marked {
                self.seen[v] = false;
            }
        }
        // Keep assumption order and drop duplicates: each core literal is
        // taken once, by its first assumption.
        let mut core: std::collections::BTreeSet<Lit> = core.into_iter().collect();
        for &assump in assumptions {
            if core.remove(&assump) {
                self.conflict.push(assump);
            }
        }
    }

    fn search(
        &mut self,
        limit: u64,
        assumptions: &[Lit],
        budget: &Budget,
        spent: &mut u64,
        start: Instant,
    ) -> Search {
        if budget.time.is_some_and(|t| start.elapsed() >= t) {
            self.last_unknown = Some(BudgetExhausted::Time);
            return Search::Unknown;
        }
        let mut conflicts = 0u64;
        loop {
            if let Some(confl) = self.propagate() {
                conflicts += 1;
                *spent += 1;
                self.total_conflicts += 1;
                if self.decision_level() == 0 {
                    self.ok = false;
                    self.conflict.clear();
                    return Search::Unsat;
                }
                let back = self.analyze(confl);
                self.cancel_until(back);
                if self.learnt_buf.len() == 1 {
                    let unit = self.learnt_buf[0];
                    self.enqueue(unit, NO_REASON);
                } else {
                    let learnt = std::mem::take(&mut self.learnt_buf);
                    let first = learnt[0];
                    let lbd = self.compute_lbd(&learnt);
                    let cref = self.push_clause(&learnt, true, lbd);
                    self.learnt_buf = learnt;
                    self.learnts += 1;
                    self.attach(cref);
                    self.enqueue(first, cref as u32);
                }
                self.var_inc /= 0.95;
                if budget.conflicts.is_some_and(|c| *spent >= c) {
                    self.last_unknown = Some(BudgetExhausted::Conflicts);
                    return Search::Unknown;
                }
                if budget
                    .time
                    .is_some_and(|t| (*spent & 15) == 0 && start.elapsed() >= t)
                {
                    self.last_unknown = Some(BudgetExhausted::Time);
                    return Search::Unknown;
                }
            } else {
                if conflicts >= limit {
                    self.cancel_until(0);
                    return Search::Restart;
                }
                let mut next = None;
                while self.decision_level() < assumptions.len() {
                    let a = assumptions[self.decision_level()];
                    match self.lit_value(a) {
                        TRUE => self.trail_lim.push(self.trail.len()),
                        FALSE => {
                            self.analyze_final(a, assumptions);
                            return Search::Unsat;
                        }
                        _ => {
                            next = Some(a);
                            break;
                        }
                    }
                }
                let next = match next {
                    Some(a) => a,
                    None => match self.pick_branch() {
                        Some(l) => l,
                        None => return Search::Sat,
                    },
                };
                self.trail_lim.push(self.trail.len());
                self.enqueue(next, NO_REASON);
            }
        }
    }
}

/// The Luby sequence 1, 1, 2, 1, 1, 2, 4, ...: element `x`, from 0.
fn luby(mut x: u32) -> u64 {
    let mut size = 1u64;
    let mut seq = 0u32;
    while size < u64::from(x) + 1 {
        seq += 1;
        size = 2 * size + 1;
    }
    while size - 1 != u64::from(x) {
        size = (size - 1) >> 1;
        seq -= 1;
        x %= size as u32;
    }
    1u64 << seq
}

impl Solver for Cdcl {
    fn new_var(&mut self) -> Var {
        let v = self.values.len() as u32;
        self.values.push(UNDEF);
        self.level.push(0);
        self.reason.push(NO_REASON);
        self.phase.push(false);
        self.activity.push(0.0);
        self.seen.push(false);
        self.watches.push(Vec::new());
        self.watches.push(Vec::new());
        self.heap.insert(v, &self.activity);
        Var(v)
    }

    fn add_clause(&mut self, clause: &[Lit]) {
        if !self.ok {
            return;
        }
        self.cancel_until(0);
        let mut lits = std::mem::take(&mut self.clause_buf);
        lits.clear();
        lits.extend_from_slice(clause);
        lits.sort_unstable();
        lits.dedup();
        let mut kept = 0usize;
        for i in 0..lits.len() {
            let l = lits[i];
            if i + 1 < lits.len() && lits[i + 1] == !l {
                self.clause_buf = lits;
                return; // a tautology: l and not l, adjacent after sorting
            }
            match self.lit_value(l) {
                TRUE => {
                    self.clause_buf = lits;
                    return;
                }
                FALSE => {}
                _ => {
                    lits[kept] = l;
                    kept += 1;
                }
            }
        }
        lits.truncate(kept);
        match lits.len() {
            0 => self.ok = false,
            1 => {
                let unit = lits[0];
                self.clause_buf = lits;
                self.enqueue(unit, NO_REASON);
                if self.propagate().is_some() {
                    self.ok = false;
                }
                return;
            }
            _ => {
                let cref = self.push_clause(&lits, false, 0);
                self.clause_buf = lits;
                self.attach(cref);
                return;
            }
        }
        self.clause_buf = lits;
    }

    fn solve(&mut self, assumptions: &[Lit], budget: &Budget) -> Solved {
        self.model.clear();
        self.conflict.clear();
        self.last_unknown = None;
        if !self.ok {
            return Solved::Unsat;
        }
        if budget.time.is_some_and(|t| t.is_zero()) {
            self.last_unknown = Some(BudgetExhausted::Time);
            return Solved::Unknown;
        }
        self.cancel_until(0);
        let start = Instant::now();
        if self.max_learnts == 0.0 {
            self.max_learnts = (self.clause_count as f64 / 3.0).max(1000.0);
        }
        let mut spent = 0u64;
        let result = loop {
            let limit = luby(self.restarts) * 100;
            match self.search(limit, assumptions, budget, &mut spent, start) {
                Search::Sat => {
                    self.model = self.values.iter().map(|&v| v == TRUE).collect();
                    break Solved::Sat;
                }
                Search::Unsat => break Solved::Unsat,
                Search::Unknown => break Solved::Unknown,
                Search::Restart => {
                    self.restarts += 1;
                    if self.learnts as f64 > self.max_learnts {
                        self.reduce();
                        if !self.ok {
                            break Solved::Unsat;
                        }
                        self.max_learnts *= 1.1;
                    }
                }
            }
        };
        self.cancel_until(0);
        result
    }

    fn value(&self, var: Var) -> bool {
        self.model.get(var.0 as usize).copied().unwrap_or(false)
    }

    fn conflicts(&self) -> u64 {
        self.total_conflicts
    }

    fn unsat_core(&self) -> Vec<Lit> {
        self.conflict.clone()
    }

    fn unknown_reason(&self) -> Option<BudgetExhausted> {
        self.last_unknown
    }
}

const NOT_IN_HEAP: u32 = u32::MAX;

/// A binary heap of variables, highest activity first, the lower variable
/// first on a tie.
#[derive(Default)]
struct Heap {
    heap: Vec<u32>,
    position: Vec<u32>,
}

impl Heap {
    #[inline]
    fn before(a: u32, b: u32, activity: &[f64]) -> bool {
        let (x, y) = (activity[a as usize], activity[b as usize]);
        x > y || (x == y && a < b)
    }

    fn insert(&mut self, v: u32, activity: &[f64]) {
        if self.position.len() <= v as usize {
            self.position.resize(v as usize + 1, NOT_IN_HEAP);
        }
        if self.position[v as usize] != NOT_IN_HEAP {
            return;
        }
        self.heap.push(v);
        let i = self.heap.len() - 1;
        self.position[v as usize] = i as u32;
        self.up(i, activity);
    }

    fn increased(&mut self, v: u32, activity: &[f64]) {
        if let Some(&pos) = self.position.get(v as usize)
            && pos != NOT_IN_HEAP
        {
            self.up(pos as usize, activity);
        }
    }

    fn pop(&mut self, activity: &[f64]) -> Option<u32> {
        if self.heap.is_empty() {
            return None;
        }
        let top = self.heap[0];
        let last = self.heap.pop().expect("the heap is not empty");
        self.position[top as usize] = NOT_IN_HEAP;
        if !self.heap.is_empty() {
            self.heap[0] = last;
            self.position[last as usize] = 0;
            self.down(0, activity);
        }
        Some(top)
    }

    fn up(&mut self, mut i: usize, activity: &[f64]) {
        let v = self.heap[i];
        while i > 0 {
            let parent = (i - 1) / 2;
            if !Heap::before(v, self.heap[parent], activity) {
                break;
            }
            self.heap[i] = self.heap[parent];
            self.position[self.heap[i] as usize] = i as u32;
            i = parent;
        }
        self.heap[i] = v;
        self.position[v as usize] = i as u32;
    }

    fn down(&mut self, mut i: usize, activity: &[f64]) {
        let v = self.heap[i];
        loop {
            let left = 2 * i + 1;
            if left >= self.heap.len() {
                break;
            }
            let right = left + 1;
            let child = if right < self.heap.len()
                && Heap::before(self.heap[right], self.heap[left], activity)
            {
                right
            } else {
                left
            };
            if !Heap::before(self.heap[child], v, activity) {
                break;
            }
            self.heap[i] = self.heap[child];
            self.position[self.heap[i] as usize] = i as u32;
            i = child;
        }
        self.heap[i] = v;
        self.position[v as usize] = i as u32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lits(s: &mut Cdcl, n: usize) -> Vec<Var> {
        (0..n).map(|_| s.new_var()).collect()
    }

    #[test]
    fn luby_sequence() {
        let got: Vec<u64> = (0..15).map(luby).collect();
        assert_eq!(got, [1, 1, 2, 1, 1, 2, 4, 1, 1, 2, 1, 1, 2, 4, 8]);
    }

    #[test]
    fn simple_sat_and_unsat() {
        let mut s = Cdcl::new();
        let v = lits(&mut s, 2);
        let (a, b) = (Lit::positive(v[0]), Lit::positive(v[1]));
        s.add_clause(&[a, b]);
        s.add_clause(&[!a, b]);
        assert_eq!(s.solve(&[], &Budget::unlimited()), Solved::Sat);
        assert!(s.value(v[1]));
        assert_eq!(s.solve(&[!b], &Budget::unlimited()), Solved::Unsat);
        // Assumptions do not stick.
        assert_eq!(s.solve(&[], &Budget::unlimited()), Solved::Sat);
        s.add_clause(&[!b]);
        assert_eq!(s.solve(&[], &Budget::unlimited()), Solved::Unsat);
    }

    /// The pigeonhole principle: n + 1 pigeons do not fit in n holes.
    fn pigeons(s: &mut Cdcl, holes: usize) {
        let pigeons = holes + 1;
        let p: Vec<Vec<Var>> = (0..pigeons).map(|_| lits(s, holes)).collect();
        for row in &p {
            let clause: Vec<Lit> = row.iter().map(|&v| Lit::positive(v)).collect();
            s.add_clause(&clause);
        }
        for h in 0..holes {
            for (i, a) in p.iter().enumerate() {
                for b in &p[i + 1..] {
                    s.add_clause(&[Lit::negative(a[h]), Lit::negative(b[h])]);
                }
            }
        }
    }

    #[test]
    fn pigeonhole_is_unsat() {
        for holes in 1..=6 {
            let mut s = Cdcl::new();
            pigeons(&mut s, holes);
            assert_eq!(s.solve(&[], &Budget::unlimited()), Solved::Unsat, "{holes}");
        }
    }

    #[test]
    fn budget_gives_unknown_and_leaves_the_solver_usable() {
        let mut s = Cdcl::new();
        pigeons(&mut s, 8);
        assert_eq!(s.solve(&[], &Budget::conflicts(10)), Solved::Unknown);
        assert_eq!(s.solve(&[], &Budget::unlimited()), Solved::Unsat);
    }

    /// Every model of a small formula, by blocking clauses, against brute
    /// force.
    #[test]
    fn enumerates_every_model() {
        // (a or b) and (not a or c) and (not b or not c) over a, b, c.
        let clauses: [&[(usize, bool)]; 3] = [
            &[(0, true), (1, true)],
            &[(0, false), (2, true)],
            &[(1, false), (2, false)],
        ];
        let mut brute = 0;
        for m in 0..8u32 {
            let val = |i: usize| (m >> i) & 1 == 1;
            if clauses
                .iter()
                .all(|c| c.iter().any(|&(i, pos)| val(i) == pos))
            {
                brute += 1;
            }
        }
        let mut s = Cdcl::new();
        let v = lits(&mut s, 3);
        for c in clauses {
            let c: Vec<Lit> = c.iter().map(|&(i, pos)| Lit::new(v[i], pos)).collect();
            s.add_clause(&c);
        }
        let mut found = 0;
        while s.solve(&[], &Budget::unlimited()) == Solved::Sat {
            found += 1;
            let block: Vec<Lit> = v.iter().map(|&x| Lit::new(x, !s.value(x))).collect();
            s.add_clause(&block);
        }
        assert_eq!(found, brute);
    }

    #[test]
    fn unsat_core_extracts_conflicting_assumptions() {
        let mut s = Cdcl::new();
        let v = lits(&mut s, 5);
        // v0 -> v1, v1 -> !v2; v3 and v4 are unrelated.
        s.add_clause(&[Lit::negative(v[0]), Lit::positive(v[1])]);
        s.add_clause(&[Lit::negative(v[1]), Lit::negative(v[2])]);
        let assumptions = [
            Lit::positive(v[3]),
            Lit::positive(v[0]),
            Lit::positive(v[4]),
            Lit::positive(v[2]),
        ];
        assert_eq!(s.solve(&assumptions, &Budget::unlimited()), Solved::Unsat);
        let core = s.unsat_core();
        assert_eq!(core, vec![Lit::positive(v[0]), Lit::positive(v[2])]);
        // Confirm the extracted core alone is unsatisfiable.
        assert_eq!(s.solve(&core, &Budget::unlimited()), Solved::Unsat);

        // Directly contradictory assumptions.
        let dup = [
            Lit::positive(v[3]),
            Lit::positive(v[4]),
            Lit::negative(v[4]),
        ];
        assert_eq!(s.solve(&dup, &Budget::unlimited()), Solved::Unsat);
        let core = s.unsat_core();
        assert_eq!(core, vec![Lit::positive(v[4]), Lit::negative(v[4])]);

        // An assumption given twice is in the core once, in assumption order.
        let twice = [
            Lit::positive(v[0]),
            Lit::positive(v[0]),
            Lit::positive(v[2]),
        ];
        assert_eq!(s.solve(&twice, &Budget::unlimited()), Solved::Unsat);
        assert_eq!(
            s.unsat_core(),
            vec![Lit::positive(v[0]), Lit::positive(v[2])]
        );
    }

    #[test]
    fn unknown_reason_distinguishes_conflicts_from_time() {
        // Pigeonhole 5 into 4 takes many conflicts.
        let mut s = Cdcl::new();
        let vars: Vec<Vec<Var>> = (0..5)
            .map(|_| (0..4).map(|_| s.new_var()).collect())
            .collect();
        for row in &vars {
            let clause: Vec<Lit> = row.iter().map(|&v| Lit::positive(v)).collect();
            s.add_clause(&clause);
        }
        for (p1, r1) in vars.iter().enumerate() {
            for r2 in &vars[(p1 + 1)..] {
                for (&a, &b) in r1.iter().zip(r2.iter()) {
                    s.add_clause(&[Lit::negative(a), Lit::negative(b)]);
                }
            }
        }
        let b_time = Budget::conflicts(1_000_000).with_time(Duration::ZERO);
        assert_eq!(s.solve(&[], &b_time), Solved::Unknown);
        assert_eq!(s.unknown_reason(), Some(BudgetExhausted::Time));

        let b_confl = Budget::conflicts(2).with_time(Duration::from_secs(60));
        assert_eq!(s.solve(&[], &b_confl), Solved::Unknown);
        assert_eq!(s.unknown_reason(), Some(BudgetExhausted::Conflicts));
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    #[kani::proof]
    fn kani_lit_and_watcher_roundtrip() {
        let v: u32 = kani::any();
        kani::assume(v < (1 << 20));
        let val: bool = kani::any();
        let lit = Lit::new(Var(v), val);
        assert_eq!(lit.var(), Var(v));
        assert_eq!(!lit.is_negative(), val);
        assert_eq!(!(!lit), lit);

        let cref: usize = kani::any();
        kani::assume(cref <= CREF_MASK as usize);
        let binary: bool = kani::any();
        let w = Watcher::new(cref, lit, binary);
        assert_eq!(w.cref(), cref);
        assert_eq!(w.is_binary(), binary);
        assert_eq!(w.blocker, lit);
    }

    #[kani::proof]
    #[kani::unwind(6)]
    fn kani_heap_order_and_invariants() {
        let a0: u8 = kani::any();
        let a1: u8 = kani::any();
        let a2: u8 = kani::any();
        let act = [f64::from(a0), f64::from(a1), f64::from(a2)];
        let mut h = Heap::default();
        h.insert(0, &act);
        h.insert(1, &act);
        h.insert(2, &act);
        let first = h.pop(&act).expect("3 items");
        let second = h.pop(&act).expect("2 items");
        let third = h.pop(&act).expect("1 item");
        assert!(h.pop(&act).is_none());
        // Strict deterministic order: highest activity first, lowest var on tie.
        assert!(Heap::before(first, second, &act));
        assert!(Heap::before(second, third, &act));
        assert!(first != second && second != third && first != third);
    }
}
