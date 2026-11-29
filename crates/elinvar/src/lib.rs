//! Elinvar: find the holes in a design before you build it.
//!
//! A relational model finder: given bounds on relations and a formula,
//! `run` finds an instance and `check` finds a counterexample, through a
//! boolean circuit and a SAT solver. Every instance is refereed by the
//! evaluator of `elinvar-logic` before it is returned (AGENTS.md law 13).

mod circuit;
mod model;
pub mod sat;
mod skolem;
mod solve;
mod symmetry;
mod translate;

pub use elinvar_logic as logic;
pub use model::{Action, Command, MODEL_CODES, Model, Step};
pub use solve::{
    Finder, Next, Options, Outcome, Stats, StepLabel, Verdict, check, count, run, tuples_named,
};
