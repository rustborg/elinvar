//! Reads a documented subset of Alloy 6 into an Elinvar model (LOGIC.md
//! section 15). Model text is data: reading it never runs code or reaches
//! the network (AGENTS.md law 11).
//!
//! ```
//! let text = "sig Person { knows: set Person }
//!             assert NoSelf { no p: Person | p in p.knows }
//!             check NoSelf for 3";
//! let model = elinvar_als::read("example.als", text).unwrap();
//! let check = &model.commands[0];
//! let report = model.command(check).report();
//! assert_eq!(report.verdict, Some(elinvar_engine::Verdict::Counterexample));
//! ```

mod parse;
mod read;
mod sql;

pub use read::{
    ALS_CODES, AlsModel, CommandSpec, Evaluable, Loader, ReadOptions, module_file, read, read_with,
    read_with_expression, read_with_expression_loader, read_with_function,
    read_with_function_loader, read_with_loader,
};
pub use sql::{
    SqlAfterTrigger, SqlBeforeUpdateOfTrigger, SqlColInfo, SqlColKind, SqlDateShift, SqlDefault,
    SqlDiffPlan, SqlFkTarget, SqlImport, SqlImportOptions, SqlIntRegion, SqlOnDelete, SqlOrdShift,
    SqlPartialUnique, SqlSkipped, SqlTextCheck, SqlTextCheckKind, SqlTriggerEvent, SqlTriggerValue,
    SqlTriggerWhen, changed_sql_tables, diff_sql_plan, eval_sql_text_check, import_sql,
    import_sql_pair, import_sql_with,
};
