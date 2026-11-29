//! The verbs, shared by the command line and the MCP server (DESIGN.md
//! sections 9.3 and 9.7). Each returns its output as JSON and as text, and
//! the exit status the command line gives.

use elinvar::logic::{Error, Instance, Relation, Trace, Universe};
use elinvar::sat::Budget;
use elinvar::{DiagramFormat, DiffVerdict, Options, Report, Verdict, diff_models, render_instance};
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
}

fn status_of(r: &Report) -> u8 {
    if !r.errors.is_empty() {
        return 3;
    }
    match r.verdict {
        Some(Verdict::Holds | Verdict::Found) => 0,
        Some(Verdict::Counterexample | Verdict::None) => 1,
        Some(Verdict::Unknown | Verdict::Vacuous) => 2,
        Some(_) | None => 3,
    }
}

fn from_reports(reports: Vec<Report>) -> Output {
    let status = reports.iter().map(status_of).max().unwrap_or(0);
    let text = reports
        .iter()
        .map(|r| r.story.clone())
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
    from_reports(vec![Report::of_errors(verb, "", errors)])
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

/// Reads model text, finding the model's own modules beside it as Alloy
/// finds them; errors become `verb`'s result.
fn read_model(verb: &'static str, file: &str, text: &str) -> Result<AlsModel, Output> {
    let loader =
        |module: &str| std::fs::read_to_string(elinvar_als::module_file(file, text, module)).ok();
    elinvar_als::read_with_loader(file, text, Default::default(), &loader)
        .map_err(|errors| error_output(verb, errors))
}

/// `check` and `run`: every command of that kind in the text, or the one
/// named.
pub fn solve(
    verb: &'static str,
    file: &str,
    text: &str,
    name: Option<&str>,
    over: Overrides,
) -> Output {
    let model = match read_model(verb, file, text) {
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
    let reports = chosen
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
            if over.explain && check {
                cmd.report_explained()
            } else {
                cmd.report()
            }
        })
        .collect();
    from_reports(reports)
}

fn eval_error(message: String) -> Output {
    let e = coded("eval.result", message);
    Output {
        json: json!({ "errors": [e] }),
        text: format!("error[{}]: {}\n  fix: {}\n", e.code, e.message, e.fix),
        status: 3,
    }
}

/// The atom names of a JSON array; `missing` when it is not one.
fn atom_names<'v>(v: &'v Value, missing: &str) -> Result<Vec<&'v str>, String> {
    Ok(v.as_array()
        .ok_or(missing)?
        .iter()
        .filter_map(Value::as_str)
        .collect())
}

/// Each relation of an instance's JSON with its name and its tuples, as
/// atom names.
#[allow(clippy::type_complexity)]
fn relation_rows(v: &Value) -> Result<Vec<(&Value, &str, Vec<Vec<&str>>)>, String> {
    let mut out = Vec::new();
    for r in v["relations"]
        .as_array()
        .ok_or("an instance without relations")?
    {
        let name = r["name"].as_str().ok_or("a relation without a name")?;
        let tuples: Vec<Vec<&str>> = r["tuples"]
            .as_array()
            .ok_or("a relation without tuples")?
            .iter()
            .map(|t| {
                t.as_array()
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default()
            })
            .collect();
        out.push((r, name, tuples));
    }
    Ok(out)
}

/// Rebuilds an instance from its JSON, matching relations by name; names
/// the model does not have, such as witnesses, are left out.
fn instance(u: &Universe, v: &Value, relations: &[Relation]) -> Result<Instance, String> {
    let mut i = Instance::new(u);
    for (_, name, tuples) in relation_rows(v)? {
        let Some(rel) = relations.iter().find(|x| x.name() == name) else {
            continue;
        };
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
/// state, without solving again (DESIGN.md 9.1).
pub fn eval(file: &str, text: &str, result: &Value, expression: &str, state: usize) -> Output {
    let (model, term) = match elinvar_als::read_with_expression(file, text, expression) {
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
    let old_model = match read_model("diff", old_file, old_text) {
        Ok(m) => m,
        Err(out) => return out,
    };
    let new_model = match read_model("diff", new_file, new_text) {
        Ok(m) => m,
        Err(out) => return out,
    };
    let scope = over.scope.unwrap_or(3);
    let mut opts = Options::default();
    if let Some(n) = over.steps {
        opts = opts.steps(n);
    }
    if let Some(b) = over.budget {
        opts = opts.budget(Budget::conflicts(b));
    }
    let report = diff_models(&old_model.model, &new_model.model, scope, &opts);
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
    let json = serde_json::to_value(&report).unwrap_or(Value::Null);
    Output {
        json,
        text: report.story,
        status,
    }
}

/// `import`: turns SQL DDL (`CREATE TABLE`, foreign keys, `UNIQUE`, `NOT NULL`,
/// `CHECK`) into an Alloy 6 model in Elinvar's subset (REQUIREMENTS.md section 8).
pub fn import_sql(file: &str, sql: &str) -> Output {
    match elinvar_als::import_sql(file, sql) {
        Ok(imp) => Output {
            json: json!({
                "elinvar": 1,
                "tables": imp.tables,
                "model": imp.model,
            }),
            text: imp.model,
            status: 0,
        },
        Err(errors) => error_output("import", errors),
    }
}

/// Rebuilds an `Instance` from JSON without needing the model file, using the
/// relation names and arities recorded in the JSON.
fn instance_from_json(v: &Value) -> Result<Instance, String> {
    let atoms = atom_names(&v["atoms"], "an instance without atoms")?;
    let u = Universe::new(atoms).map_err(|e| e.message)?;
    let mut inst = Instance::new(&u);
    for (r, name, tuples) in relation_rows(v)? {
        let arity = r["arity"].as_u64().ok_or("a relation without arity")? as usize;
        let rel = Relation::new(name, arity);
        let refs: Vec<&[&str]> = tuples.iter().map(Vec::as_slice).collect();
        let set = u.tuple_set(arity, &refs).map_err(|e| e.message)?;
        inst.set(&rel, set).map_err(|e| e.message)?;
    }
    Ok(inst)
}

/// `fixed` with the relations of one state of its trace added, over
/// `fixed`'s universe.
fn with_state(fixed: &Instance, state: &Instance) -> Result<Instance, String> {
    let mut combined = fixed.clone();
    for (r, ts) in state.entries() {
        let tuples: Vec<_> = ts.iter().collect();
        let names: Vec<Vec<&str>> = tuples.iter().map(|t| t.names()).collect();
        let rows: Vec<&[&str]> = names.iter().map(Vec::as_slice).collect();
        let set = combined
            .universe()
            .tuple_set(r.arity(), &rows)
            .map_err(|e| e.message)?;
        combined
            .set(&Relation::new(r.name(), r.arity()), set)
            .map_err(|e| e.message)?;
    }
    Ok(combined)
}

/// A diagram format by its name, as `--format` and the MCP `render` tool
/// take it.
pub fn diagram_format(name: &str) -> Option<DiagramFormat> {
    match name {
        "dot" => Some(DiagramFormat::Dot),
        "mermaid" => Some(DiagramFormat::Mermaid),
        _ => None,
    }
}

fn format_name(format: DiagramFormat) -> &'static str {
    match format {
        DiagramFormat::Mermaid => "mermaid",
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
                let mut out = String::new();
                if let Some(k) = state {
                    out = render_instance(&with_state(&fixed, &states[k])?, format);
                } else {
                    match format {
                        DiagramFormat::Dot => {
                            out.push_str("digraph elinvar {\n  rankdir=LR;\n  node [shape=box];\n")
                        }
                        DiagramFormat::Mermaid => out.push_str("flowchart LR\n"),
                        _ => out.push_str("digraph elinvar {\n"),
                    }
                    for (k, st) in states.iter().enumerate() {
                        let sub = render_instance(&with_state(&fixed, st)?, format);
                        match format {
                            DiagramFormat::Dot => {
                                out.push_str(&format!(
                                    "  subgraph cluster_state_{k} {{\n    label=\"state {k}\";\n"
                                ));
                                for line in sub.lines().skip(3) {
                                    if line.trim() == "}" {
                                        continue;
                                    }
                                    // Prefix node ids with state index so subgraphs stay disjoint.
                                    let prefixed = line.replacen('"', &format!("\"s{k}_"), 1);
                                    let prefixed =
                                        prefixed.replacen("-> \"", &format!("-> \"s{k}_"), 1);
                                    out.push_str("  ");
                                    out.push_str(&prefixed);
                                    out.push('\n');
                                }
                                out.push_str("  }\n");
                            }
                            DiagramFormat::Mermaid => {
                                out.push_str(&format!("  subgraph state_{k}[\"state {k}\"]\n"));
                                for line in sub.lines().skip(1) {
                                    out.push_str("  ");
                                    out.push_str(&line.replace("n_", &format!("s{k}_")));
                                    out.push('\n');
                                }
                                out.push_str("  end\n");
                            }
                            _ => {}
                        }
                    }
                    if format == DiagramFormat::Dot {
                        out.push_str("}\n");
                    }
                }
                Ok(out)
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
                json: json!({ "error": format!("no code or subject `{code}`") }),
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
