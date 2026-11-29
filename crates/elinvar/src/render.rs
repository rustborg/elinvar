//! Graphviz `dot` and Mermaid rendering for instances, traces, and reports
//! (REQUIREMENTS.md section 3). Deterministic: nodes and edges follow
//! universe and declaration order (AGENTS.md law 16).

use crate::report::{Report, TraceReport};
use elinvar_logic::Instance;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Output diagram format for [`render_instance`], [`render_trace`], and
/// [`render_report`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DiagramFormat {
    /// Graphviz DOT (`digraph`).
    Dot,
    /// Mermaid flowchart (`flowchart LR`).
    Mermaid,
}

fn dot_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn mermaid_id(prefix: &str, atom: &str) -> String {
    let mut out = String::from(prefix);
    for c in atom.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else {
            let _ = write!(out, "_{:x}_", c as u32);
        }
    }
    out
}

fn mermaid_escape(s: &str) -> String {
    s.replace('"', "'")
}

/// Internal snapshot of one state's unary tags and relational edges, shared by
/// typed `Instance` rendering and JSON rendering.
struct Snapshot {
    /// Atom -> unary set names containing it, in declaration order.
    tags: BTreeMap<String, Vec<String>>,
    /// Directed edges `(from, to, label)`, in declaration and tuple order.
    edges: Vec<(String, String, String)>,
}

fn snapshot_of(instances: &[&Instance]) -> Snapshot {
    let mut tags: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut edges: Vec<(String, String, String)> = Vec::new();
    let mut active_atoms: BTreeSet<String> = BTreeSet::new();

    for inst in instances {
        for (rel, set) in inst.entries() {
            let rname = rel.name();
            match rel.arity() {
                1 => {
                    for tuple in set.iter() {
                        if let Some(a) = tuple.names().first() {
                            let name = (*a).to_string();
                            active_atoms.insert(name.clone());
                            let entry = tags.entry(name).or_default();
                            if !entry.iter().any(|x| x == rname) {
                                entry.push(rname.to_string());
                            }
                        }
                    }
                }
                2 => {
                    for tuple in set.iter() {
                        let ns = tuple.names();
                        if ns.len() == 2 {
                            let (a, b) = (ns[0].to_string(), ns[1].to_string());
                            active_atoms.insert(a.clone());
                            active_atoms.insert(b.clone());
                            edges.push((a, b, rname.to_string()));
                        }
                    }
                }
                _ => {
                    for tuple in set.iter() {
                        let ns = tuple.names();
                        if ns.len() >= 3 {
                            let from = ns[0].to_string();
                            let to = ns[ns.len() - 1].to_string();
                            let mid = ns[1..ns.len() - 1].join(", ");
                            active_atoms.insert(from.clone());
                            active_atoms.insert(to.clone());
                            edges.push((from, to, format!("{rname}[{mid}]")));
                        }
                    }
                }
            }
        }
    }
    for a in active_atoms {
        tags.entry(a).or_default();
    }
    Snapshot { tags, edges }
}

fn emit_dot_body(out: &mut String, snap: &Snapshot, prefix: &str, indent: &str) {
    for (atom, labels) in &snap.tags {
        let id = format!("{prefix}{atom}");
        let shown = if labels.is_empty() {
            dot_escape(atom)
        } else {
            format!(
                "{}\\n({})",
                dot_escape(atom),
                dot_escape(&labels.join(", "))
            )
        };
        let _ = writeln!(out, "{indent}\"{}\" [label=\"{shown}\"];", dot_escape(&id),);
    }
    for (from, to, label) in &snap.edges {
        let _ = writeln!(
            out,
            "{indent}\"{}\" -> \"{}\" [label=\"{}\"];",
            dot_escape(&format!("{prefix}{from}")),
            dot_escape(&format!("{prefix}{to}")),
            dot_escape(label)
        );
    }
}

fn emit_mermaid_body(out: &mut String, snap: &Snapshot, prefix: &str, indent: &str) {
    for (atom, labels) in &snap.tags {
        let id = mermaid_id(prefix, atom);
        let shown = if labels.is_empty() {
            atom.clone()
        } else {
            format!("{atom} ({})", labels.join(", "))
        };
        let _ = writeln!(out, "{indent}{id}[\"{}\"]", mermaid_escape(&shown));
    }
    for (from, to, label) in &snap.edges {
        let _ = writeln!(
            out,
            "{indent}{} -->|\"{}\"| {}",
            mermaid_id(prefix, from),
            mermaid_escape(label),
            mermaid_id(prefix, to)
        );
    }
}

/// Renders a single static [`Instance`] as Graphviz DOT or Mermaid.
#[must_use]
pub fn render_instance(instance: &Instance, format: DiagramFormat) -> String {
    let snap = snapshot_of(&[instance]);
    let mut out = String::new();
    match format {
        DiagramFormat::Dot => {
            out.push_str("digraph elinvar {\n  rankdir=LR;\n  node [shape=box];\n");
            emit_dot_body(&mut out, &snap, "", "  ");
            out.push_str("}\n");
        }
        DiagramFormat::Mermaid => {
            out.push_str("flowchart LR\n");
            emit_mermaid_body(&mut out, &snap, "n_", "  ");
        }
    }
    out
}

/// Renders a sequence of trace `states` sharing `fixed` relations (one state if
/// `state` is `Some`, or every state as a subgraph if `state` is `None`).
#[must_use]
pub fn render_states(
    fixed: &Instance,
    states: &[Instance],
    state: Option<usize>,
    format: DiagramFormat,
) -> String {
    render_states_with_notes(fixed, states, &[], state, format)
}

fn render_states_with_notes(
    fixed: &Instance,
    states: &[Instance],
    notes: &[String],
    state: Option<usize>,
    format: DiagramFormat,
) -> String {
    let mut out = String::new();
    if let Some(k) = state {
        let mut list = vec![fixed];
        if let Some(s) = states.get(k) {
            list.push(s);
        }
        let snap = snapshot_of(&list);
        match format {
            DiagramFormat::Dot => {
                let _ = writeln!(
                    out,
                    "digraph elinvar {{\n  label=\"state {k}\";\n  rankdir=LR;\n  node [shape=box];"
                );
                emit_dot_body(&mut out, &snap, "", "  ");
                out.push_str("}\n");
            }
            DiagramFormat::Mermaid => {
                let _ = writeln!(out, "flowchart LR\n  subgraph state_{k}[\"state {k}\"]");
                emit_mermaid_body(&mut out, &snap, &format!("s{k}_"), "    ");
                out.push_str("  end\n");
            }
        }
        return out;
    }

    match format {
        DiagramFormat::Dot => {
            out.push_str("digraph elinvar {\n  rankdir=LR;\n  node [shape=box];\n");
            for (k, s) in states.iter().enumerate() {
                let snap = snapshot_of(&[fixed, s]);
                let step_note = notes.get(k).map(String::as_str).unwrap_or("");
                let _ = writeln!(
                    out,
                    "  subgraph cluster_state_{k} {{\n    label=\"state {k}{}\";",
                    dot_escape(step_note)
                );
                emit_dot_body(&mut out, &snap, &format!("s{k}_"), "    ");
                out.push_str("  }\n");
            }
            out.push_str("}\n");
        }
        DiagramFormat::Mermaid => {
            out.push_str("flowchart LR\n");
            for (k, s) in states.iter().enumerate() {
                let snap = snapshot_of(&[fixed, s]);
                let _ = writeln!(out, "  subgraph state_{k}[\"state {k}\"]");
                emit_mermaid_body(&mut out, &snap, &format!("s{k}_"), "    ");
                out.push_str("  end\n");
            }
        }
    }
    out
}

/// Renders a [`TraceReport`] (one state if `state` is `Some`, or every state
/// as a subgraph with step labels if `state` is `None`).
#[must_use]
pub fn render_trace(trace: &TraceReport, state: Option<usize>, format: DiagramFormat) -> String {
    let notes: Vec<String> = (0..trace.states.len())
        .map(|k| {
            trace
                .steps
                .get(k)
                .and_then(|st| {
                    st.action
                        .as_ref()
                        .map(|a| format!(" - next: {a}({})", st.args.join(", ")))
                })
                .unwrap_or_default()
        })
        .collect();
    render_states_with_notes(&trace.fixed, &trace.states, &notes, state, format)
}

/// Renders a [`Report`]'s instance or trace as Graphviz DOT or Mermaid.
pub fn render_report(
    report: &Report,
    state: Option<usize>,
    format: DiagramFormat,
) -> Result<String, String> {
    if let Some(inst) = &report.instance {
        return Ok(render_instance(inst, format));
    }
    if let Some(trace) = &report.trace {
        if let Some(k) = state
            && k >= trace.states.len()
        {
            return Err(format!(
                "state {k} is out of range (trace has {} states)",
                trace.states.len()
            ));
        }
        return Ok(render_trace(trace, state, format));
    }
    Err("the report has no instance and no trace to render".to_string())
}
