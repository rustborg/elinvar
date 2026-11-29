//! The verbs, shared by the command line and the MCP server (DESIGN.md
//! sections 9.3 and 9.7). Each returns its output as JSON and as text, and
//! the exit status the command line gives.

use elinvar::logic::{Error, Instance, Relation, Trace, Universe};
use elinvar::sat::Budget;
use elinvar::{
    DiagramFormat, DiffVerdict, Options, Report, Verdict, diff_models_with_bitwidth,
    render_instance, render_report, render_states, story_brief,
};
use elinvar_als::{AlsModel, Evaluable};
use serde_json::{Value, json};

/// What a verb produced.
pub struct Output {
    pub json: Value,
    pub text: String,
    /// 0 every promise holds or the instance was found; 1 a counterexample
    /// or no instance; 2 unknown or vacuous; 3 errors (DESIGN.md 9.3).
    pub status: u8,
}

/// Overrides of what the file says.
#[derive(Clone, Copy, Debug, Default)]
pub struct Overrides {
    pub scope: Option<usize>,
    pub steps: Option<usize>,
    pub budget: Option<u64>,
    pub explain: bool,
    pub brief: bool,
    /// Optional k-induction override (`--induction` / `--induction K`, N9).
    pub inductive: Option<usize>,
}

fn status_of(r: &Report) -> u8 {
    if !r.errors.is_empty() {
        return 3;
    }
    // W16: when a command carries `expect 0` or `expect 1`, meeting the
    // expectation exits 0 and missing it exits 1 (unknown stays 2).
    if r.expect.is_some() {
        return match r.expect_met {
            Some(true) => 0,
            Some(false) => 1,
            None => 2,
        };
    }
    match r.verdict {
        Some(Verdict::Holds | Verdict::Proved | Verdict::Found) => 0,
        Some(Verdict::Counterexample | Verdict::None) => 1,
        Some(Verdict::Unknown | Verdict::Vacuous) => 2,
        Some(_) | None => 3,
    }
}

fn from_reports(reports: Vec<Report>, brief: bool) -> Output {
    let status = reports.iter().map(status_of).max().unwrap_or(0);
    let text = reports
        .iter()
        .map(|r| {
            if brief {
                story_brief(r)
            } else {
                r.story.clone()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let json = if reports.len() == 1 {
        serde_json::to_value(&reports[0]).unwrap_or(Value::Null)
    } else {
        serde_json::to_value(&reports).unwrap_or(Value::Null)
    };
    Output { json, text, status }
}

fn error_output(verb: &'static str, errors: Vec<Error>) -> Output {
    if matches!(verb, "check" | "run") {
        return from_reports(vec![Report::of_errors(verb, "", errors)], false);
    }
    let text = errors
        .iter()
        .map(|e| format!("{e}\n  fix: {}\n", e.fix))
        .collect::<String>();
    Output {
        json: json!({
            "elinvar": 1,
            "command": verb,
            "errors": errors,
            "story": text,
        }),
        text,
        status: 3,
    }
}

/// An error of `code`, with the fix its table gives.
fn coded(code: &'static str, message: String) -> Error {
    let fix = all_codes()
        .into_iter()
        .find(|c| c.code == code)
        .map(|c| c.fix)
        .expect("every code the command line gives is listed");
    Error::with_fix(code, message, fix)
}

/// Reads model text, finding local modules beside `file` only when
/// `allow_local_modules` is true (never for inline MCP or stdin inputs).
fn read_model(
    verb: &'static str,
    file: &str,
    text: &str,
    allow_local_modules: bool,
) -> Result<AlsModel, Output> {
    if !allow_local_modules {
        return elinvar_als::read(file, text).map_err(|errors| error_output(verb, errors));
    }
    let loader =
        |module: &str| std::fs::read_to_string(elinvar_als::module_file(file, text, module)).ok();
    elinvar_als::read_with_loader(file, text, Default::default(), &loader)
        .map_err(|errors| error_output(verb, errors))
}

/// `check` and `run`: every command of that kind in the file, or the one
/// named. Loads local `.als` modules beside `file`.
pub fn solve(
    verb: &'static str,
    file: &str,
    text: &str,
    name: Option<&str>,
    over: Overrides,
) -> Output {
    solve_with_modules(verb, file, text, name, over, true)
}

/// `check` and `run` on inline model text (stdin or MCP), without reading
/// local `.als` modules from disk.
pub fn solve_inline(
    verb: &'static str,
    file: &str,
    text: &str,
    name: Option<&str>,
    over: Overrides,
) -> Output {
    solve_with_modules(verb, file, text, name, over, false)
}

fn solve_with_modules(
    verb: &'static str,
    file: &str,
    text: &str,
    name: Option<&str>,
    over: Overrides,
    allow_local_modules: bool,
) -> Output {
    let model = match read_model(verb, file, text, allow_local_modules) {
        Ok(m) => m,
        Err(out) => return out,
    };
    let check = verb == "check";
    let chosen: Vec<_> = model
        .commands
        .iter()
        .filter(|c| c.check == check && name.is_none_or(|n| c.name == n))
        .collect();
    if chosen.is_empty() {
        let what = match name {
            Some(n) => format!("the file has no {verb} command named `{n}`"),
            None => format!("the file has no {verb} command"),
        };
        return error_output(verb, vec![coded("als.no_command", what)]);
    }
    // Each command is solved on its own thread; its report depends on it
    // alone, and the reports come back in the file's order (AGENTS.md law 16).
    use rayon::prelude::*;
    let reports: Vec<Report> = chosen
        .into_par_iter()
        .map(|spec| {
            let mut cmd = model.command(spec);
            if let Some(k) = over.scope {
                cmd = cmd.scope(k);
            }
            if let Some(n) = over.steps {
                cmd = cmd.steps(n);
            }
            if let Some(b) = over.budget {
                cmd = cmd.budget(Budget::conflicts(b));
            }
            if let Some(k) = over.inductive
                && check
            {
                cmd = cmd.by_induction(k);
            }
            if over.explain && check {
                cmd.report_explained()
            } else {
                cmd.report()
            }
        })
        .collect();
    let mut out = from_reports(reports.clone(), over.brief);
    // N14: across multiple explained checks, report rules/guards needed by no promise.
    if over.explain && check && reports.len() >= 2 {
        let cores: Vec<_> = reports.iter().filter_map(|r| r.core.as_ref()).collect();
        if cores.len() >= 2 {
            let never_used: Vec<&str> = cores[0]
                .unused
                .iter()
                .map(String::as_str)
                .filter(|rule| {
                    cores[1..]
                        .iter()
                        .all(|c| c.unused.iter().any(|u| u == rule))
                })
                .collect();
            if !never_used.is_empty() {
                out.text.push_str(&format!(
                    "\nunused by any check: {}\n",
                    never_used.join(", ")
                ));
            }
        }
    }
    out
}

fn eval_error(message: String) -> Output {
    let e = coded("eval.result", message);
    Output {
        json: json!({ "elinvar": 1, "errors": [e] }),
        text: format!("error[{}]: {}\n  fix: {}\n", e.code, e.message, e.fix),
        status: 3,
    }
}

/// The atom names of a JSON array; `missing` when it is not one. A name
/// that is not a string is an error, never left out (AGENTS.md law 20).
fn atom_names<'v>(v: &'v Value, missing: &str) -> Result<Vec<&'v str>, String> {
    v.as_array()
        .ok_or(missing)?
        .iter()
        .map(|a| {
            a.as_str()
                .ok_or_else(|| format!("an atom name that is not a string: {a}"))
        })
        .collect()
}

/// The tuples of a relation's JSON, as atom names.
fn tuple_rows(r: &Value) -> Result<Vec<Vec<&str>>, String> {
    r["tuples"]
        .as_array()
        .ok_or("a relation without tuples")?
        .iter()
        .map(|t| {
            t.as_array()
                .ok_or_else(|| format!("a tuple that is not a list of atom names: {t}"))?
                .iter()
                .map(|a| {
                    a.as_str()
                        .ok_or_else(|| format!("a tuple that is not a list of atom names: {t}"))
                })
                .collect()
        })
        .collect()
}

/// Rebuilds an instance from its JSON, matching relations by name; names
/// the model does not have, such as witnesses, are left out before their
/// tuples are read.
fn instance(u: &Universe, v: &Value, relations: &[Relation]) -> Result<Instance, String> {
    let mut i = Instance::new(u);
    for r in v["relations"]
        .as_array()
        .ok_or("an instance without relations")?
    {
        let name = r["name"].as_str().ok_or("a relation without a name")?;
        let Some(rel) = relations.iter().find(|x| x.name() == name) else {
            continue;
        };
        let tuples = tuple_rows(r)?;
        let refs: Vec<&[&str]> = tuples.iter().map(Vec::as_slice).collect();
        let set = u
            .tuple_set(rel.arity(), &refs)
            .map_err(|e| e.message.clone())?;
        i.set(rel, set).map_err(|e| e.message)?;
    }
    Ok(i)
}

/// The instance or trace of a result, its relations matched by name to
/// `relations`.
pub fn trace_of(result: &Value, relations: &[Relation]) -> Result<Trace, String> {
    let (atoms_of, fixed_v, states_v, loop_to) = if result["trace"].is_object() {
        let t = &result["trace"];
        (
            &t["fixed"]["atoms"],
            &t["fixed"],
            t["states"].as_array().cloned().unwrap_or_default(),
            t["loop_to"].as_u64().unwrap_or(0) as usize,
        )
    } else if result["instance"].is_object() {
        let i = &result["instance"];
        (&i["atoms"], i, Vec::new(), 0)
    } else {
        return Err("the result has no instance and no trace".to_string());
    };
    let atoms = atom_names(atoms_of, "the result has no atoms")?;
    let mut u = Universe::new(atoms).map_err(|e| e.message)?;
    // LOGIC.md 16.1: a result with integer atoms names their integers.
    if let Some(map) = fixed_v.get("ints").and_then(Value::as_object) {
        let width = fixed_v["bitwidth"].as_u64().unwrap_or(4) as u32;
        let pairs: Vec<(&str, i64)> = map
            .iter()
            .filter_map(|(k, v)| v.as_i64().map(|i| (k.as_str(), i)))
            .collect();
        u = u.with_ints(width, &pairs).map_err(|e| e.message)?;
    }
    let fixed = instance(&u, fixed_v, relations)?;
    if states_v.is_empty() {
        return Ok(Trace::of_instance(&fixed));
    }
    let states = states_v
        .iter()
        .map(|s| instance(&u, s, relations))
        .collect::<Result<Vec<_>, _>>()?;
    Trace::new(fixed, states, loop_to).map_err(|e| e.message)
}

/// `eval`: an expression or formula on a result's instance or trace, at a
/// state, without solving again (DESIGN.md 9.1). Loads local `.als` modules
/// beside `file`.
pub fn eval(file: &str, text: &str, result: &Value, expression: &str, state: usize) -> Output {
    eval_with_modules(file, text, result, expression, state, true)
}

/// `eval` on inline model text (stdin or MCP), without reading local `.als`
/// modules from disk.
pub fn eval_inline(
    file: &str,
    text: &str,
    result: &Value,
    expression: &str,
    state: usize,
) -> Output {
    eval_with_modules(file, text, result, expression, state, false)
}

fn eval_with_modules(
    file: &str,
    text: &str,
    result: &Value,
    expression: &str,
    state: usize,
    allow_local_modules: bool,
) -> Output {
    let parsed = if allow_local_modules {
        let loader = |module: &str| {
            std::fs::read_to_string(elinvar_als::module_file(file, text, module)).ok()
        };
        elinvar_als::read_with_expression_loader(file, text, expression, &loader)
    } else {
        elinvar_als::read_with_expression(file, text, expression)
    };
    let (model, term) = match parsed {
        Ok(x) => x,
        Err(errors) => return error_output("eval", errors),
    };
    let relations = model.model.relations();
    let trace = match trace_of(result, &relations) {
        Ok(t) => t,
        Err(m) => return eval_error(m),
    };
    let value = match &term {
        Evaluable::Expr(e) => elinvar::logic::evaluate_trace_expr_at(&trace, e, state)
            .map(|t| serde_json::to_value(&t).unwrap_or(Value::Null)),
        Evaluable::Formula(f) => {
            elinvar::logic::evaluate_trace_at(&trace, f, state, &[]).map(Value::Bool)
        }
        Evaluable::Int(n) => {
            elinvar::logic::evaluate_trace_int_at(&trace, n, state).map(|v| json!(v))
        }
        _ => return eval_error("unsupported evaluable term".to_string()),
    };
    match value {
        Ok(v) => {
            let text = match &v {
                Value::Bool(b) => format!("{b}\n"),
                Value::Array(tuples) => {
                    let parts: Vec<String> = tuples
                        .iter()
                        .map(|t| {
                            t.as_array()
                                .map(|a| {
                                    a.iter()
                                        .filter_map(Value::as_str)
                                        .collect::<Vec<_>>()
                                        .join(" -> ")
                                })
                                .unwrap_or_default()
                        })
                        .collect();
                    format!("{{{}}}\n", parts.join(", "))
                }
                other => format!("{other}\n"),
            };
            Output {
                json: json!({ "elinvar": 1, "expression": expression, "state": state, "value": v }),
                text,
                status: 0,
            }
        }
        Err(errors) => error_output("eval", errors),
    }
}

/// `diff`: compares two Alloy models sharing the same signatures and fields,
/// finding minimal shrunk cases allowed by one and forbidden by the other
/// (REQUIREMENTS.md section 8).
pub fn diff(
    old_file: &str,
    old_text: &str,
    new_file: &str,
    new_text: &str,
    over: Overrides,
) -> Output {
    diff_with_modules(old_file, old_text, true, new_file, new_text, true, over)
}

/// `diff` on inline model text (MCP), without reading local `.als` modules
/// from disk.
pub fn diff_inline(
    old_file: &str,
    old_text: &str,
    new_file: &str,
    new_text: &str,
    over: Overrides,
) -> Output {
    diff_with_modules(old_file, old_text, false, new_file, new_text, false, over)
}

fn is_sql_path(path: &str) -> bool {
    path.rsplit('.')
        .next()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("sql"))
}

fn import_sql_strict_for_diff(file: &str, sql: &str) -> Result<AlsModel, Output> {
    let imp = elinvar_als::import_sql(file, sql).map_err(|e| error_output("diff", e))?;
    if !imp.skipped.is_empty() {
        let errors: Vec<Error> = imp
            .skipped
            .iter()
            .map(|s| {
                Error::with_fix(
                    "sql.skipped",
                    format!("not read: {} ({})", s.sql, s.reason),
                    "rewrite or remove the unsupported SQL rule before diffing schemas so an unread rule is not mistaken for a migration change",
                )
                .at(s.place.clone())
            })
            .collect();
        return Err(error_output("diff", errors));
    }
    elinvar_als::read(file, &imp.model).map_err(|e| error_output("diff", e))
}

/// `diff` where either side may come from stdin (`allow_local == false`).
/// If both file paths end in `.sql`, both schemas are imported strictly
/// (N1: any skipped rule is an error) and compared as models (W8).
pub fn diff_with_modules(
    old_file: &str,
    old_text: &str,
    old_local: bool,
    new_file: &str,
    new_text: &str,
    new_local: bool,
    over: Overrides,
) -> Output {
    let sql_mode = is_sql_path(old_file) && is_sql_path(new_file);
    let old_model = if sql_mode {
        match import_sql_strict_for_diff(old_file, old_text) {
            Ok(m) => m,
            Err(out) => return out,
        }
    } else {
        match read_model("diff", old_file, old_text, old_local) {
            Ok(m) => m,
            Err(out) => return out,
        }
    };
    let new_model = if sql_mode {
        match import_sql_strict_for_diff(new_file, new_text) {
            Ok(m) => m,
            Err(out) => return out,
        }
    } else {
        match read_model("diff", new_file, new_text, new_local) {
            Ok(m) => m,
            Err(out) => return out,
        }
    };
    let scope = over.scope.unwrap_or(3);
    let mut opts = Options::default();
    if let Some(n) = over.steps {
        opts = opts.steps(n);
    }
    if let Some(b) = over.budget {
        opts = opts.budget(Budget::conflicts(b));
    }
    let old_bw = old_model
        .commands
        .iter()
        .filter_map(|c| c.bitwidth())
        .max()
        .unwrap_or(elinvar::logic::DEFAULT_BITWIDTH);
    let new_bw = new_model
        .commands
        .iter()
        .filter_map(|c| c.bitwidth())
        .max()
        .unwrap_or(elinvar::logic::DEFAULT_BITWIDTH);
    let bw = old_bw.max(new_bw);
    let report = diff_models_with_bitwidth(&old_model.model, &new_model.model, scope, bw, &opts);
    let status = if !report.errors.is_empty() {
        3
    } else {
        match report.verdict {
            Some(DiffVerdict::Equivalent) => 0,
            Some(DiffVerdict::Tightened | DiffVerdict::Loosened | DiffVerdict::Diverged) => 1,
            Some(DiffVerdict::Unknown) => 2,
            Some(_) | None => 3,
        }
    };
    let mut text = report.story.clone();
    if sql_mode && report.errors.is_empty() {
        if let Some(r) = &report.only_in_old
            && let Ok(sql_out) = render_report(r, None, DiagramFormat::Sql)
        {
            text.push_str("\n-- SQL rows allowed by old, refused by new:\n");
            text.push_str(&sql_out);
        }
        if let Some(r) = &report.only_in_new
            && let Ok(sql_out) = render_report(r, None, DiagramFormat::Sql)
        {
            text.push_str("\n-- SQL rows allowed by new, refused by old:\n");
            text.push_str(&sql_out);
        }
    }
    let json = serde_json::to_value(&report).unwrap_or(Value::Null);
    Output { json, text, status }
}

/// `import`: turns SQL DDL (`CREATE TABLE`, `CREATE UNIQUE INDEX`, foreign
/// keys, `UNIQUE`, `NOT NULL`, `CHECK`) into an Alloy 6 model in Elinvar's
/// subset (REQUIREMENTS.md section 8).
pub fn import_sql(file: &str, sql: &str) -> Output {
    import_sql_with(file, sql, &elinvar_als::SqlImportOptions::default(), false).0
}

/// `import` with options and `--strict` handling. Also returns an optional
/// one-line stderr summary when rules were skipped in non-strict mode.
pub fn import_sql_with(
    file: &str,
    sql: &str,
    opts: &elinvar_als::SqlImportOptions,
    strict: bool,
) -> (Output, Option<String>) {
    match elinvar_als::import_sql_with(file, sql, opts) {
        Ok(imp) => {
            if strict && !imp.skipped.is_empty() {
                let errors: Vec<Error> = imp
                    .skipped
                    .iter()
                    .map(|s| {
                        Error::with_fix(
                            "sql.skipped",
                            format!("not read: {} ({})", s.sql, s.reason),
                            "rewrite or remove the unsupported SQL rule, or drop `--strict` to inspect the skipped comments",
                        )
                        .at(s.place.clone())
                    })
                    .collect();
                return (error_output("import", errors), None);
            }
            let skipped_json: Vec<Value> = imp
                .skipped
                .iter()
                .map(|s| {
                    json!({
                        "place": s.place,
                        "sql": s.sql,
                        "reason": s.reason,
                    })
                })
                .collect();
            let ignored_json: Vec<Value> = imp
                .ignored
                .iter()
                .map(|s| {
                    json!({
                        "place": s.place,
                        "sql": s.sql,
                        "reason": s.reason,
                    })
                })
                .collect();
            let note = if imp.skipped.is_empty() {
                None
            } else {
                let n = imp.skipped.len();
                let word = if n == 1 { "rule" } else { "rules" };
                let extra = if imp.ignored.is_empty() {
                    String::new()
                } else {
                    format!(", {} non-rule statement(s) ignored", imp.ignored.len())
                };
                Some(format!(
                    "elinvar import: skipped {n} {word}{extra} (see comments or --json)"
                ))
            };
            (
                Output {
                    json: json!({
                        "elinvar": 1,
                        "tables": imp.tables,
                        "skipped": skipped_json,
                        "ignored": ignored_json,
                        "model": imp.model,
                    }),
                    text: imp.model,
                    status: 0,
                },
                note,
            )
        }
        Err(errors) => (error_output("import", errors), None),
    }
}

/// Rebuilds an `Instance` from JSON without needing the model file, using the
/// relation names and arities recorded in the JSON.
fn instance_from_json(v: &Value) -> Result<Instance, String> {
    let atoms = atom_names(&v["atoms"], "an instance without atoms")?;
    let u = Universe::new(atoms).map_err(|e| e.message)?;
    let mut inst = Instance::new(&u);
    for r in v["relations"]
        .as_array()
        .ok_or("an instance without relations")?
    {
        let name = r["name"].as_str().ok_or("a relation without a name")?;
        let arity = r["arity"].as_u64().ok_or("a relation without arity")? as usize;
        let rel = Relation::new(name, arity);
        let tuples = tuple_rows(r)?;
        let refs: Vec<&[&str]> = tuples.iter().map(Vec::as_slice).collect();
        let set = u.tuple_set(arity, &refs).map_err(|e| e.message)?;
        inst.set(&rel, set).map_err(|e| e.message)?;
    }
    Ok(inst)
}

/// A diagram or replay format by its name, as `--format` and the MCP `render`
/// tool take it.
pub fn diagram_format(name: &str) -> Option<DiagramFormat> {
    match name {
        "dot" => Some(DiagramFormat::Dot),
        "mermaid" => Some(DiagramFormat::Mermaid),
        "sql" => Some(DiagramFormat::Sql),
        _ => None,
    }
}

fn format_name(format: DiagramFormat) -> &'static str {
    match format {
        DiagramFormat::Mermaid => "mermaid",
        DiagramFormat::Sql => "sql",
        _ => "dot",
    }
}

/// `render`: turns a result JSON's instance or trace into Graphviz DOT or
/// Mermaid (REQUIREMENTS.md section 3).
pub fn render(result: &Value, format: DiagramFormat, state: Option<usize>) -> Output {
    let rendered = if result["instance"].is_object() {
        instance_from_json(&result["instance"]).map(|i| render_instance(&i, format))
    } else if result["trace"].is_object() {
        let t = &result["trace"];
        let states_v = t["states"].as_array().cloned().unwrap_or_default();
        if let Some(k) = state
            && k >= states_v.len()
        {
            Err(format!(
                "state {k} is out of range (trace has {} states)",
                states_v.len()
            ))
        } else {
            (|| -> Result<String, String> {
                let fixed = instance_from_json(&t["fixed"])?;
                let mut states = Vec::with_capacity(states_v.len());
                for s in &states_v {
                    states.push(instance_from_json(s)?);
                }
                Ok(render_states(&fixed, &states, state, format))
            })()
        }
    } else {
        Err("the result has no instance and no trace to render".to_string())
    };
    match rendered {
        Ok(diagram) => Output {
            json: json!({
                "elinvar": 1,
                "format": format_name(format),
                "state": state,
                "diagram": diagram,
            }),
            text: diagram,
            status: 0,
        },
        Err(m) => eval_error(m),
    }
}

/// Every code: the logic's, the engine's, and the reader's.
fn all_codes() -> Vec<&'static elinvar::logic::Code> {
    elinvar::codes().chain(elinvar_als::ALS_CODES).collect()
}

/// The agent guide embedded in the binary (`elinvar explain skill`), kept in
/// sync with `skills/elinvar/SKILL.md` by `cargo x generate`.
pub const SKILL: &str = include_str!("SKILL.md");

/// `explain`: a code, a schema, the embedded skill guide, or the list of codes.
pub fn explain(subject: Option<&str>) -> Output {
    match subject {
        None => {
            let codes = all_codes();
            let text = codes
                .iter()
                .map(|c| format!("{:<32} {}\n", c.code, c.when))
                .collect::<String>();
            Output {
                json: serde_json::to_value(&codes).unwrap_or(Value::Null),
                text,
                status: 0,
            }
        }
        Some("schema:result") => Output {
            json: serde_json::from_str(elinvar::RESULT_SCHEMA).unwrap_or(Value::Null),
            text: elinvar::RESULT_SCHEMA.to_string(),
            status: 0,
        },
        Some("skill") => Output {
            json: json!({
                "elinvar": 1,
                "subject": "skill",
                "content": SKILL,
            }),
            text: SKILL.to_string(),
            status: 0,
        },
        Some(code) => match all_codes().into_iter().find(|c| c.code == code) {
            Some(c) => Output {
                json: serde_json::to_value(c).unwrap_or(Value::Null),
                text: format!("{}\n  when: {}\n  fix: {}\n", c.code, c.when, c.fix),
                status: 0,
            },
            None => Output {
                json: json!({ "elinvar": 1, "error": format!("no code or subject `{code}`") }),
                text: format!(
                    "no code or subject `{code}`; `elinvar explain` lists every code, \
                     `elinvar explain schema:result` prints the result's schema, and \
                     `elinvar explain skill` prints the agent guide\n"
                ),
                status: 3,
            },
        },
    }
}

/// The agent suite's replay (DESIGN.md section 9.8): whether `result`, an
/// agent's answer, is a real counterexample to command `name` of the
/// reference model.
pub fn replay(file: &str, text: &str, name: &str, result: &Value) -> Result<bool, String> {
    let model = elinvar_als::read(file, text).map_err(|e| format!("{e:?}"))?;
    let spec = model
        .find(name)
        .ok_or_else(|| format!("the reference has no command `{name}`"))?;
    if result["verdict"] != "counterexample" && result["verdict"] != "found" {
        return Ok(false);
    }
    let trace = trace_of(result, &model.model.relations())?;
    model
        .command(spec)
        .witnessed_by(&trace)
        .map_err(|e| format!("{e:?}"))
}
