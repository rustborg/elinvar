//! Results as data, stories, shrinking, and `assert_holds` (LOGIC.md
//! section 14, R24 to R26, R31).

use crate::model::Command;
use crate::sat::{Budget, Cdcl, Solver};
use crate::solve::{HoldsCore, Next, Outcome, Stats, StepLabel, Verdict, shrink_tuples};
use elinvar_logic::{
    Error, Formula, FormulaKind, Instance, TemporalOp, Trace, TupleSet, evaluate_trace_at,
};
use serde::Serialize;
use serde::ser::{SerializeMap, Serializer};
use std::fmt::Write as _;

/// The version of the result's JSON schema (LOGIC.md 14.1).
pub const RESULT_VERSION: u32 = 1;

/// The JSON Schema of the result, version 1 (LOGIC.md 14.1).
/// `cargo x generate` writes it to `docs/schema/result-v1.json`.
pub const RESULT_SCHEMA: &str = r##"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://github.com/antimora/elinvar/docs/schema/result-v1.json",
  "title": "Elinvar result, version 1",
  "description": "The result of a run or check command (LOGIC.md section 14.1).",
  "type": "object",
  "required": ["elinvar", "command", "name", "verdict", "scope", "shrunk_to", "fully_shrunk",
               "instance", "trace", "broken_at", "note", "errors", "stats", "story"],
  "additionalProperties": false,
  "properties": {
    "elinvar": { "const": 1 },
    "command": { "enum": ["run", "check"] },
    "name": { "type": "string" },
    "verdict": {
      "description": "null when there are errors",
      "enum": ["found", "none", "counterexample", "holds", "vacuous", "unknown", null]
    },
    "scope": { "$ref": "#/$defs/sizes" },
    "shrunk_to": { "oneOf": [{ "$ref": "#/$defs/sizes" }, { "type": "null" }] },
    "fully_shrunk": { "type": "boolean" },
    "instance": { "oneOf": [{ "$ref": "#/$defs/instance" }, { "type": "null" }] },
    "trace": { "oneOf": [{ "$ref": "#/$defs/trace" }, { "type": "null" }] },
    "broken_at": { "type": ["integer", "null"], "minimum": 0 },
    "note": { "type": ["string", "null"] },
    "errors": { "type": "array", "items": { "$ref": "#/$defs/error" } },
    "warnings": { "type": "array", "items": { "$ref": "#/$defs/error" } },
    "stats": {
      "type": "object",
      "required": ["primary_variables", "gates", "conflicts"],
      "additionalProperties": false,
      "properties": {
        "primary_variables": { "type": "integer", "minimum": 0 },
        "gates": { "type": "integer", "minimum": 0 },
        "conflicts": { "type": "integer", "minimum": 0 }
      }
    },
    "core": {
      "description": "when --explain is requested on a holds or vacuous check, the minimal subset of rules that suffices to rule out counterexamples",
      "type": "object",
      "required": ["used", "unused"],
      "additionalProperties": false,
      "properties": {
        "used": { "type": "array", "items": { "type": "string" } },
        "unused": { "type": "array", "items": { "type": "string" } }
      }
    },
    "story": { "type": "string" }
  },
  "$defs": {
    "sizes": {
      "description": "atoms per top-level set, in declaration order, and steps for a model with changing relations",
      "type": "object",
      "additionalProperties": { "type": "integer", "minimum": 0 }
    },
    "tuples": {
      "type": "array",
      "items": { "type": "array", "items": { "type": "string" }, "minItems": 1 }
    },
    "instance": {
      "type": "object",
      "required": ["atoms", "relations"],
      "additionalProperties": false,
      "properties": {
        "atoms": { "type": "array", "items": { "type": "string" } },
        "bitwidth": {
          "description": "the bitwidth of the integers, present only with integer atoms (LOGIC.md 16.1)",
          "type": "integer", "minimum": 1, "maximum": 32
        },
        "ints": {
          "description": "each integer atom's integer, by atom name; present only with integer atoms",
          "type": "object",
          "additionalProperties": { "type": "integer" }
        },
        "relations": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["name", "arity", "tuples"],
            "additionalProperties": false,
            "properties": {
              "name": { "type": "string" },
              "arity": { "type": "integer", "minimum": 1 },
              "tuples": { "$ref": "#/$defs/tuples" }
            }
          }
        }
      }
    },
    "trace": {
      "type": "object",
      "required": ["fixed", "states", "loop_to", "steps"],
      "additionalProperties": false,
      "properties": {
        "fixed": { "$ref": "#/$defs/instance" },
        "states": { "type": "array", "items": { "$ref": "#/$defs/instance" }, "minItems": 1 },
        "loop_to": { "type": "integer", "minimum": 0 },
        "steps": {
          "type": "array",
          "items": {
            "type": "object",
            "required": ["step", "to", "action", "args", "changes"],
            "additionalProperties": false,
            "properties": {
              "step": { "type": "integer", "minimum": 0 },
              "to": { "type": "integer", "minimum": 0 },
              "action": { "type": ["string", "null"] },
              "args": { "type": "array", "items": { "type": "string" } },
              "changes": {
                "type": "array",
                "items": {
                  "type": "object",
                  "required": ["relation", "gained", "lost"],
                  "additionalProperties": false,
                  "properties": {
                    "relation": { "type": "string" },
                    "gained": { "$ref": "#/$defs/tuples" },
                    "lost": { "$ref": "#/$defs/tuples" }
                  }
                }
              }
            }
          }
        }
      }
    },
    "error": {
      "type": "object",
      "required": ["code", "message", "fix", "place"],
      "additionalProperties": false,
      "properties": {
        "code": { "type": "string", "pattern": "^[a-z]+\\.[a-z_]+$" },
        "message": { "type": "string" },
        "fix": { "type": "string" },
        "place": {
          "oneOf": [
            {
              "type": "object",
              "required": ["file", "line", "column"],
              "additionalProperties": false,
              "properties": {
                "file": { "type": "string" },
                "line": { "type": "integer", "minimum": 1 },
                "column": { "type": "integer", "minimum": 1 }
              }
            },
            { "type": "null" }
          ]
        }
      }
    }
  }
}
"##;

/// The default budget of shrinking, in conflicts over all its solves
/// (LOGIC.md 14.3).
pub const SHRINK_CONFLICTS: u64 = 1_000_000;

/// Sizes by name, in declaration order, written as a JSON object.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sizes(pub Vec<(String, usize)>);

impl Serialize for Sizes {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(self.0.len()))?;
        for (k, v) in &self.0 {
            map.serialize_entry(k, v)?;
        }
        map.end()
    }
}

/// What a changing relation gains and loses in one step.
#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
pub struct Change {
    /// The relation.
    pub relation: String,
    /// The tuples it gains.
    pub gained: TupleSet,
    /// The tuples it loses.
    pub lost: TupleSet,
}

/// One step of a trace: out of state `step`, to the next state or, for the
/// last, back to the loop target.
#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
pub struct StepReport {
    /// The state the step leaves.
    pub step: usize,
    /// The state it reaches.
    pub to: usize,
    /// The action, or `None` when nothing changed.
    pub action: Option<String>,
    /// The action's arguments.
    pub args: Vec<String>,
    /// What each changing relation gains and loses.
    pub changes: Vec<Change>,
}

/// A trace as the result gives it.
#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
pub struct TraceReport {
    /// The fixed relations.
    pub fixed: Instance,
    /// The states.
    pub states: Vec<Instance>,
    /// The state the last one loops back to.
    pub loop_to: usize,
    /// One per state.
    pub steps: Vec<StepReport>,
}

/// The result of a command (LOGIC.md 14.1).
#[derive(Clone, Debug, Serialize)]
#[non_exhaustive]
#[must_use]
pub struct Report {
    /// The schema version.
    pub elinvar: u32,
    /// `run` or `check`.
    pub command: &'static str,
    /// The command's name.
    pub name: String,
    /// The verdict; `None` when there are errors.
    pub verdict: Option<Verdict>,
    /// The scope searched.
    pub scope: Sizes,
    /// For a counterexample, the scope it was shrunk to.
    pub shrunk_to: Option<Sizes>,
    /// Whether shrinking finished within its budget.
    pub fully_shrunk: bool,
    /// The instance, without changing relations.
    pub instance: Option<Instance>,
    /// The trace, with changing relations.
    pub trace: Option<TraceReport>,
    /// For a counterexample to `always P`, the first state where `P` fails.
    pub broken_at: Option<usize>,
    /// For `unknown`, which budget ran out and what is known.
    pub note: Option<String>,
    /// Every error.
    pub errors: Vec<Error>,
    /// Non-fatal warnings about the model or command (such as wrapped integer
    /// literals or step predicates leaving changing relations unconstrained).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<Error>,
    /// Statistics.
    pub stats: Stats,
    /// When requested on a `holds` or `vacuous` check, which named rules
    /// formed the minimal unsatisfiable core (REQUIREMENTS.md section 8).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core: Option<HoldsCore>,
    /// The text, made from the fields above.
    pub story: String,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.story)
    }
}

fn difference(a: &TupleSet, b: &TupleSet) -> TupleSet {
    let mut out = TupleSet::empty(a.universe(), a.arity())
        .expect("a tuple set's own arity and universe are valid");
    for i in a.indices().filter(|&i| !b.contains_index(i)) {
        out.insert_index(i)
            .expect("an index of a tuple set is an index of its arity");
    }
    out
}

fn trace_report(trace: &Trace, labels: &[StepLabel]) -> TraceReport {
    let states = trace.states();
    let steps = (0..states.len())
        .map(|k| {
            let to = if k + 1 < states.len() {
                k + 1
            } else {
                trace.loop_to()
            };
            let changes = states[k]
                .entries()
                .filter_map(|(r, now)| {
                    let next = states[to].get(r)?;
                    let gained = difference(next, now);
                    let lost = difference(now, next);
                    (!gained.is_empty() || !lost.is_empty()).then(|| Change {
                        relation: r.name().to_string(),
                        gained,
                        lost,
                    })
                })
                .collect();
            let label = labels.get(k);
            StepReport {
                step: k,
                to,
                action: label.and_then(|l| l.action.clone()),
                args: label.map(|l| l.args.clone()).unwrap_or_default(),
                changes,
            }
        })
        .collect();
    TraceReport {
        fixed: trace.fixed().clone(),
        states: states.to_vec(),
        loop_to: trace.loop_to(),
        steps,
    }
}

/// LOGIC.md 14.1: the first state where `P` fails, for `always P`, a
/// single-formula block holding it, or `A implies always P`.
fn broken_at(assertion: &Formula, trace: &Trace) -> Option<usize> {
    let mut a = assertion;
    loop {
        match a.kind() {
            FormulaKind::And(fs) if fs.len() == 1 => a = &fs[0],
            FormulaKind::Implies(_, rhs) => a = rhs,
            _ => break,
        }
    }
    let FormulaKind::Temporal(TemporalOp::Always, p) = a.kind() else {
        return None;
    };
    (0..trace.states().len()).find(|&k| evaluate_trace_at(trace, p, k, &[]) == Ok(false))
}

impl Report {
    /// The result of a command that could not run: its errors, and no
    /// verdict (LOGIC.md 14.1).
    pub fn of_errors(command: &'static str, name: &str, errors: Vec<Error>) -> Report {
        let mut report = Report::empty(command, name.to_string(), Sizes::default());
        report.errors = errors;
        report.story = story(&report);
        report
    }

    /// A result with nothing found yet and no story.
    fn empty(command: &'static str, name: String, scope: Sizes) -> Report {
        Report {
            elinvar: RESULT_VERSION,
            command,
            name,
            verdict: None,
            scope,
            shrunk_to: None,
            fully_shrunk: true,
            instance: None,
            trace: None,
            broken_at: None,
            note: None,
            errors: Vec::new(),
            warnings: Vec::new(),
            stats: Stats::default(),
            core: None,
            story: String::new(),
        }
    }
}

impl Command<'_> {
    fn scope_sizes(&self) -> Sizes {
        let mut sizes: Vec<(String, usize)> = self
            .top_sizes()
            .into_iter()
            .map(|(_, name, k, _)| (name, k))
            .collect();
        if self.model.has_changing() {
            sizes.push(("steps".to_string(), self.options.steps));
        }
        Sizes(sizes)
    }

    /// Runs the command with the default solver and returns its result,
    /// errors included as data.
    pub fn report(&self) -> Report {
        self.report_with(Cdcl::new)
    }

    /// Runs the command and shrinks any counterexample using a solver built
    /// by `make_solver` (R9, DESIGN.md section 7.4). Every instance or trace
    /// returned is still refereed by `elinvar-logic`.
    pub fn report_with<S, F>(&self, mut make_solver: F) -> Report
    where
        S: Solver + 'static,
        F: FnMut() -> S,
    {
        let mut report = Report::empty(
            if self.is_check { "check" } else { "run" },
            self.name.clone(),
            self.scope_sizes(),
        );
        report.warnings = self.warnings.clone();
        match self.solve_with(&mut make_solver) {
            Err(errors) => report.errors = errors,
            Ok(out) => {
                let out = if out.verdict == Verdict::Counterexample {
                    let (out, shrunk_to, fully) = self.shrink_with(out, &mut make_solver);
                    report.shrunk_to = Some(shrunk_to);
                    report.fully_shrunk = fully;
                    out
                } else {
                    out
                };
                report.verdict = Some(out.verdict);
                report.note = out.note.clone();
                report.stats = out.stats;
                report.instance = out.instance.clone();
                if let Some(trace) = &out.trace {
                    if self.is_check {
                        report.broken_at = broken_at(&self.formula, trace);
                    }
                    report.trace = Some(trace_report(trace, &out.labels));
                }
            }
        }
        report.story = story(&report);
        report
    }

    /// Runs the command and, when a `check` concludes `holds` or `vacuous`,
    /// also extracts the minimal unsatisfiable core of named rules that
    /// established it (REQUIREMENTS.md section 8).
    pub fn report_explained(&self) -> Report {
        let mut report = self.report();
        let explained = match report.verdict {
            Some(Verdict::Vacuous) => self.explain_vacuous().ok().flatten(),
            Some(Verdict::Holds) => self.explain_assertion().ok().flatten(),
            _ => None,
        };
        if let Some(core) = explained {
            report.core = Some(core);
            report.story = story(&report);
        }
        report
    }

    /// LOGIC.md 14.3: fewer atoms, then fewer tuples.
    fn shrink_with<S, F>(&self, found: Outcome, make_solver: &mut F) -> (Outcome, Sizes, bool)
    where
        S: Solver + 'static,
        F: FnMut() -> S,
    {
        let mut best = found;
        let mut cmd = self.clone();
        let mut spent = 0u64;
        let mut fully = true;
        let left = |spent: u64| Budget::conflicts(SHRINK_CONFLICTS.saturating_sub(spent).max(1));
        let sets = cmd.top_sizes();
        'sets: for (set, _, start, exact) in sets {
            if exact {
                continue;
            }
            let mut k = start;
            while k > 0 {
                let mut trial = cmd.with_scope(&set, k - 1);
                trial.options = trial.options.budget(left(spent));
                match trial.solve_with(&mut *make_solver) {
                    Ok(out) => {
                        spent += out.stats.conflicts;
                        match out.verdict {
                            Verdict::Counterexample => {
                                best = out;
                                cmd = trial;
                                k -= 1;
                            }
                            Verdict::Unknown => {
                                fully = false;
                                break 'sets;
                            }
                            _ => break,
                        }
                    }
                    Err(_) => break,
                }
                if spent >= SHRINK_CONFLICTS {
                    fully = false;
                    break 'sets;
                }
            }
        }
        if fully && let Ok(bounds) = cmd.bounds() {
            let negated = cmd.facts_for(Some(&bounds)).and(&self.formula.not());
            let (states, loop_to) = best
                .trace
                .as_ref()
                .map_or((1, 0), |t| (t.states().len(), t.loop_to()));
            let budget = SHRINK_CONFLICTS.saturating_sub(spent);
            match shrink_tuples(
                &bounds,
                &negated,
                states,
                loop_to,
                budget,
                Box::new(make_solver()),
            ) {
                Some((next, used, finished)) => {
                    spent += used;
                    fully = finished;
                    match next {
                        Next::Instance(i) => best.instance = Some(i),
                        Next::Trace(t) => {
                            best.labels = self.model.labels(&t);
                            best.trace = Some(t);
                        }
                        Next::Done | Next::Unknown => {}
                    }
                }
                // `best` is an instance of these bounds, so no instance at
                // all means the budget ran out before the first one: the
                // tuples were not shrunk (AGENTS.md law 14).
                None => fully = false,
            }
        }
        best.stats.conflicts += spent;
        let sizes = Sizes(
            cmd.top_sizes()
                .into_iter()
                .map(|(_, name, k, _)| (name, k))
                .collect(),
        );
        (best, sizes, fully)
    }

    /// Runs the check and returns if it holds; otherwise panics with the
    /// story as the message (LOGIC.md 14.4, R26).
    #[track_caller]
    pub fn assert_holds(&self) {
        let report = self.report();
        if report.verdict != Some(Verdict::Holds) {
            panic!("{}", report.story);
        }
    }
}

fn tuples_text(t: &TupleSet) -> String {
    let parts: Vec<String> = t.iter().map(|x| x.names().join(" -> ")).collect();
    format!("{{{}}}", parts.join(", "))
}

fn is_ordering_relation(name: &str) -> bool {
    name == "first" || name == "next" || name.ends_with("/first") || name.ends_with("/next")
}

fn instance_lines(out: &mut String, instance: &Instance, indent: &str, brief: bool) {
    let mut empty_names: Vec<&str> = Vec::new();
    let mut order_lines: Vec<(&str, &TupleSet)> = Vec::new();
    for (r, t) in instance.entries() {
        if let Some(name) = r.name().strip_prefix('$') {
            let atoms: Vec<String> = t.iter().map(|x| x.names().join(" -> ")).collect();
            let _ = writeln!(out, "{indent}witness {name} = {}", atoms.join(", "));
        } else if is_ordering_relation(r.name()) {
            if !brief && !t.is_empty() {
                order_lines.push((r.name(), t));
            }
        } else if t.is_empty() {
            if !brief {
                empty_names.push(r.name());
            }
        } else {
            let _ = writeln!(out, "{indent}{} = {}", r.name(), tuples_text(t));
        }
    }
    if !order_lines.is_empty() {
        let parts: Vec<String> = order_lines
            .into_iter()
            .map(|(n, t)| format!("{n} = {}", tuples_text(t)))
            .collect();
        let _ = writeln!(out, "{indent}order: {}", parts.join("; "));
    }
    if !empty_names.is_empty() {
        let _ = writeln!(out, "{indent}empty: {}", empty_names.join(", "));
    }
}

fn sizes_text(sizes: &Sizes) -> String {
    sizes
        .0
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// LOGIC.md 14.2: the text of a result, made from its data.
pub fn story(r: &Report) -> String {
    format_story(r, false)
}

/// A brief version of [`story`] that omits empty relations and library
/// ordering relations (`first`, `next`), showing only signatures and fields
/// that hold atoms or tuples.
pub fn story_brief(r: &Report) -> String {
    format_story(r, true)
}

fn format_story(r: &Report, brief: bool) -> String {
    let mut out = String::new();
    let title = if r.name.is_empty() {
        r.command.to_string()
    } else {
        format!("{} {}", r.command, r.name)
    };
    if !r.errors.is_empty() {
        let _ = writeln!(out, "{title}: ERRORS");
        for e in &r.errors {
            let place = e
                .place
                .as_ref()
                .map(|p| format!("{p}: "))
                .unwrap_or_default();
            let _ = writeln!(out, "  {place}error[{}]: {}", e.code, e.message);
            let _ = writeln!(out, "    fix: {}", e.fix);
        }
        return out;
    }
    let searched = format!("searched every case up to {}", sizes_text(&r.scope));
    match r.verdict {
        Some(Verdict::Holds) => {
            let _ = writeln!(out, "{title}: holds");
            let _ = writeln!(out, "  {searched}; a larger case might still break it.");
            if let Some(core) = &r.core {
                let used = if core.used.is_empty() {
                    "(none: assertion holds from bounds alone)".to_string()
                } else {
                    core.used.join(", ")
                };
                let _ = writeln!(out, "  used rules: {used}");
                if !core.unused.is_empty() {
                    let _ = writeln!(out, "  unused rules: {}", core.unused.join(", "));
                }
            }
        }
        Some(Verdict::Vacuous) => {
            let _ = writeln!(out, "{title}: VACUOUS");
            let _ = writeln!(
                out,
                "  the rules allow no case at all up to {}, so nothing can break the promise.",
                sizes_text(&r.scope)
            );
            if let Some(core) = &r.core
                && !core.used.is_empty()
            {
                let _ = writeln!(out, "  conflicting rules: {}", core.used.join(", "));
            }
        }
        Some(Verdict::None) => {
            let _ = writeln!(out, "{title}: no instance");
            let _ = writeln!(out, "  {searched}.");
        }
        Some(Verdict::Unknown) | None => {
            let _ = writeln!(out, "{title}: UNKNOWN");
            if let Some(n) = &r.note {
                let _ = writeln!(out, "  {n}");
            }
        }
        Some(Verdict::Found) | Some(Verdict::Counterexample) => {
            let word = if r.verdict == Some(Verdict::Found) {
                "found"
            } else {
                "COUNTEREXAMPLE"
            };
            let (prep, size) = match &r.shrunk_to {
                Some(s) => ("with", s),
                None => ("in scope", &r.scope),
            };
            match &r.trace {
                None => {
                    let _ = writeln!(out, "{title}: {word} {prep} {}", sizes_text(size));
                    if let Some(i) = &r.instance {
                        instance_lines(&mut out, i, "  ", brief);
                    }
                }
                Some(t) => {
                    let _ = writeln!(
                        out,
                        "{title}: {word} in {} states, {prep} {}",
                        t.states.len(),
                        sizes_text(size)
                    );
                    let _ = writeln!(out, "  start");
                    instance_lines(&mut out, &t.fixed, "    ", brief);
                    if let Some(s0) = t.states.first() {
                        for (r, ts) in s0.entries().filter(|(_, ts)| !ts.is_empty()) {
                            let _ = writeln!(out, "    {} = {}", r.name(), tuples_text(ts));
                        }
                    }
                    for s in &t.steps {
                        // A model without actions has no names for its steps;
                        // "nothing" is said only when nothing changes.
                        let action = match &s.action {
                            Some(a) if s.args.is_empty() => format!("  {a}"),
                            Some(a) => format!("  {a}({})", s.args.join(", ")),
                            None if s.changes.is_empty() => "  nothing changes".to_string(),
                            None => String::new(),
                        };
                        let changes: Vec<String> = s
                            .changes
                            .iter()
                            .map(|c| {
                                let mut parts = Vec::new();
                                if !c.gained.is_empty() {
                                    parts.push(format!(
                                        "{} gains {}",
                                        c.relation,
                                        tuples_text(&c.gained)
                                    ));
                                }
                                if !c.lost.is_empty() {
                                    parts.push(format!(
                                        "{} loses {}",
                                        c.relation,
                                        tuples_text(&c.lost)
                                    ));
                                }
                                parts.join(", ")
                            })
                            .collect();
                        let loops = if s.to <= s.step {
                            format!(", back to state {}", s.to)
                        } else {
                            String::new()
                        };
                        let _ = writeln!(
                            out,
                            "  step {}{action}{}{loops}",
                            s.step + 1,
                            if changes.is_empty() {
                                String::new()
                            } else {
                                format!("  {}", changes.join("; "))
                            }
                        );
                    }
                    if let Some(k) = r.broken_at {
                        let _ = writeln!(out, "  broken at state {k}, as step {} begins", k + 1);
                    }
                }
            }
            if r.verdict == Some(Verdict::Counterexample) {
                let _ = writeln!(out, "  {searched}.");
                if !r.fully_shrunk {
                    let _ = writeln!(out, "  (not fully shrunk: shrinking ran out of its budget)");
                }
            }
        }
    }
    for w in &r.warnings {
        let place = w
            .place
            .as_ref()
            .map(|p| format!("{p}: "))
            .unwrap_or_default();
        let _ = writeln!(out, "  {place}warning[{}]: {}", w.code, w.message);
        let _ = writeln!(out, "    fix: {}", w.fix);
    }
    out
}
