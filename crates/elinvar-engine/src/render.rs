//! Graphviz `dot` and Mermaid rendering for instances, traces, and reports
//! (REQUIREMENTS.md section 3). Deterministic: nodes and edges follow
//! universe and declaration order (AGENTS.md law 16).

use crate::report::{Report, TraceReport};
use elinvar_logic::Instance;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Output format for [`render_instance`], [`render_trace`], and
/// [`render_report`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DiagramFormat {
    /// Graphviz DOT (`digraph`).
    Dot,
    /// Mermaid flowchart (`flowchart LR`).
    Mermaid,
    /// Executable SQL (`INSERT`, `UPDATE`, `DELETE`) statements to replay an
    /// instance or trace on a real database.
    Sql,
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

/// Renders a single static [`Instance`] as Graphviz DOT, Mermaid, or SQL.
#[must_use]
pub fn render_instance(instance: &Instance, format: DiagramFormat) -> String {
    if format == DiagramFormat::Sql {
        return render_sql_states(
            instance,
            &[],
            &[],
            None,
            None,
            SqlStop::All,
            &BTreeMap::new(),
            &BTreeMap::new(),
        );
    }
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
        DiagramFormat::Sql => unreachable!("handled above"),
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
    if format == DiagramFormat::Sql {
        return render_sql_states(
            fixed,
            states,
            notes,
            state,
            None,
            SqlStop::All,
            &BTreeMap::new(),
            &BTreeMap::new(),
        );
    }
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
            DiagramFormat::Sql => unreachable!("handled above"),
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
        DiagramFormat::Sql => unreachable!("handled above"),
    }
    out
}

fn is_sql_helper_sig(name: &str) -> bool {
    matches!(
        name,
        "Int"
            | "seq/Int"
            | "SqlBool"
            | "SqlTrue"
            | "SqlFalse"
            | "first"
            | "next"
            | "SqlDateFn"
            | "SqlOrdFn"
    ) || name.starts_with('$')
        || name.ends_with("/first")
        || name.ends_with("/next")
        || name.ends_with("_row")
        || name.ends_with("_retired")
        || name.ends_with("_enum")
        || name.ends_with("_val")
        || name.ends_with("_ord")
        || name.contains("_ord_")
        || name.contains("_val_chk_")
        || name.contains("_ord_chk_")
        || (name.contains("_chk_") && (name.contains("_val") || name.contains("_ord")))
}

fn sql_quote_str(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn strip_sql_suffix(name: &str) -> &str {
    name.strip_suffix("_sql").unwrap_or(name)
}

struct SqlMeta {
    /// Table names in declaration order.
    tables: Vec<String>,
    /// Atom -> table name (from unary table sets and `*_row` pools).
    atom_table: BTreeMap<String, String>,
    /// Atom -> SQL literal for booleans, enum/domain singletons, and ordered values.
    special_lits: BTreeMap<String, String>,
    /// Atom -> SQL literal hint decoded from W26 `_chk_*_s_*` subset sigs
    /// (lower priority than explicit `--values` / `sample_values`, B70).
    chk_sample_lits: BTreeMap<String, String>,
    /// Atom -> fallback SQL literal for ordered (`first`/`next`) sigs
    /// (lower priority than explicit `--values` and `_chk_*_s_*` hints, B70).
    ord_rank_lits: BTreeMap<String, String>,
    /// Table -> ordered column names (Alloy relation names, plus clean SQL column names).
    table_cols: BTreeMap<String, Vec<(String, String)>>,
    /// Foreign-key edges: `child_table -> BTreeSet<parent_table>`.
    fk_deps: BTreeMap<String, BTreeSet<String>>,
    /// Deterministic 1-based fallback ID for row atoms in tables without an `id` column.
    fallback_ids: BTreeMap<String, usize>,
}

fn build_sql_meta(fixed: &Instance, states: &[Instance]) -> SqlMeta {
    let mut unary_sets: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut unary_order: Vec<String> = Vec::new();
    let mut binary_order: Vec<String> = Vec::new();
    let mut binary_pairs: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();

    for inst in std::iter::once(fixed).chain(states.iter()) {
        for (rel, set) in inst.entries() {
            let rname = rel.name().to_string();
            if rel.arity() == 1 {
                if !unary_sets.contains_key(&rname) {
                    unary_order.push(rname.clone());
                }
                let entry = unary_sets.entry(rname).or_default();
                for t in set.iter() {
                    if let Some(&a) = t.names().first()
                        && !entry.iter().any(|x| x == a)
                    {
                        entry.push(a.to_string());
                    }
                }
            } else if rel.arity() == 2 {
                if !binary_pairs.contains_key(&rname) {
                    binary_order.push(rname.clone());
                }
                let entry = binary_pairs.entry(rname).or_default();
                for t in set.iter() {
                    let ns = t.names();
                    if ns.len() == 2 {
                        let pair = (ns[0].to_string(), ns[1].to_string());
                        if !entry.contains(&pair) {
                            entry.push(pair);
                        }
                    }
                }
            }
        }
    }

    let mut special_lits: BTreeMap<String, String> = BTreeMap::new();
    let mut value_sub_sigs: BTreeSet<String> = BTreeSet::new();

    // Booleans.
    if let Some(atoms) = unary_sets.get("SqlTrue") {
        for a in atoms {
            special_lits.insert(a.clone(), "1".to_string());
        }
    }
    if let Some(atoms) = unary_sets.get("SqlFalse") {
        for a in atoms {
            special_lits.insert(a.clone(), "0".to_string());
        }
    }

    // B70: decode region-abstracted integer enum atoms (`*_int_enum_{lt,eq,btw,gt}_*`)
    // into concrete SQL integers so replayed SQL satisfies `CHECK` bounds.
    let parse_region_num = |s: &str| -> Option<i64> {
        if let Some(rest) = s.strip_prefix("neg_") {
            rest.parse::<i64>().ok().map(|n| -n)
        } else {
            s.parse::<i64>().ok()
        }
    };
    let decode_int_region = |tag: &str| -> Option<i64> {
        if let Some(rest) = tag.strip_prefix("eq_") {
            parse_region_num(rest)
        } else if let Some(rest) = tag.strip_prefix("lt_") {
            parse_region_num(rest).map(|n| n.saturating_sub(1))
        } else if let Some(rest) = tag.strip_prefix("gt_") {
            parse_region_num(rest).map(|n| n.saturating_add(1))
        } else if let Some(rest) = tag.strip_prefix("btw_") {
            // Split `lo_hi` where either side may start with `neg_`.
            let (lo, rem) = if let Some(after_neg) = rest.strip_prefix("neg_") {
                let (d, r) = after_neg.split_once('_')?;
                (-d.parse::<i64>().ok()?, r)
            } else {
                let (d, r) = rest.split_once('_')?;
                (d.parse::<i64>().ok()?, r)
            };
            let hi = parse_region_num(rem)?;
            Some(lo.saturating_add(1).min(hi))
        } else {
            None
        }
    };

    // Enum and domain literal singletons (`{prefix}_int_enum`, `{prefix}_enum`, `{prefix}_val`).
    let int_region_parents: Vec<(String, BTreeSet<String>)> = unary_sets
        .iter()
        .filter(|(k, _)| k.ends_with("_int_enum"))
        .map(|(k, v)| (format!("{k}_"), v.iter().cloned().collect()))
        .collect();
    let value_parents: Vec<(String, String, BTreeSet<String>)> = unary_sets
        .iter()
        .filter(|(k, _)| (k.ends_with("_enum") && !k.ends_with("_int_enum")) || k.ends_with("_val"))
        .map(|(k, v)| {
            let prefix = k
                .strip_suffix("_enum")
                .or_else(|| k.strip_suffix("_val"))
                .unwrap_or(k);
            (
                format!("{k}_"),
                format!("{prefix}_"),
                v.iter().cloned().collect(),
            )
        })
        .collect();
    for (name, atoms) in &unary_sets {
        if is_sql_helper_sig(name) || atoms.is_empty() {
            continue;
        }
        let mut matched_region = false;
        for (prefix, parent_atoms) in &int_region_parents {
            if let Some(tag) = name.strip_prefix(prefix.as_str())
                && atoms.iter().all(|a| parent_atoms.contains(a))
                && let Some(val) = decode_int_region(tag)
            {
                value_sub_sigs.insert(name.clone());
                for a in atoms {
                    special_lits.insert(a.clone(), val.to_string());
                }
                matched_region = true;
                break;
            }
        }
        if matched_region {
            continue;
        }
        for (full_prefix, short_prefix, parent_atoms) in &value_parents {
            if let Some(raw_val) = name
                .strip_prefix(full_prefix.as_str())
                .or_else(|| name.strip_prefix(short_prefix.as_str()))
                && atoms.iter().all(|a| parent_atoms.contains(a))
            {
                value_sub_sigs.insert(name.clone());
                let clean = strip_sql_suffix(raw_val);
                for a in atoms {
                    special_lits.insert(a.clone(), sql_quote_str(clean));
                }
                break;
            }
        }
    }

    // B70: decode hex sample hints on W26 text-check subset sigs (`*_chk_<n>_s_<hex>_...`)
    // so `GLOB`/`length`/`lower`/`upper` columns render replayable strings in `render --format sql`.
    let decode_hex_str = |hex: &str| -> Option<String> {
        if hex.is_empty() || !hex.len().is_multiple_of(2) {
            return None;
        }
        let mut bytes = Vec::with_capacity(hex.len() / 2);
        for chunk in hex.as_bytes().as_chunks::<2>().0 {
            let s = std::str::from_utf8(chunk).ok()?;
            bytes.push(u8::from_str_radix(s, 16).ok()?);
        }
        String::from_utf8(bytes).ok()
    };
    let mut chk_sample_lits: BTreeMap<String, String> = BTreeMap::new();
    for (name, atoms) in &unary_sets {
        if let Some((_, rest)) = name.split_once("_chk_")
            && let Some((_, hex_list)) = rest.split_once("_s_")
        {
            let decoded: Vec<String> = hex_list.split('_').filter_map(decode_hex_str).collect();
            if !decoded.is_empty() {
                for (i, a) in atoms.iter().enumerate() {
                    chk_sample_lits
                        .entry(a.clone())
                        .or_insert_with(|| sql_quote_str(&decoded[i % decoded.len()]));
                }
            }
        }
    }

    // Ordered signatures via `first` / `next` (or `alias/first`, `alias/next`).
    // Stored in `ord_rank_lits` so explicit `--values` and `_chk_*_s_*` hints
    // take precedence over bare integer ranks (B70).
    let mut ord_rank_lits: BTreeMap<String, String> = BTreeMap::new();
    let mut ordered_helper_sigs: BTreeSet<String> = BTreeSet::new();
    for (uname, atoms) in &unary_sets {
        if uname == "first" || uname.ends_with("/first") {
            if let Some(prefix) = uname.strip_suffix("/first") {
                ordered_helper_sigs.insert(prefix.to_string());
            }
            let next_name = if let Some(prefix) = uname.strip_suffix("/first") {
                format!("{prefix}/next")
            } else {
                "next".to_string()
            };
            let next_map: BTreeMap<&str, &str> = binary_pairs
                .get(&next_name)
                .map(|ps| ps.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect())
                .unwrap_or_default();
            if let Some(mut cur) = atoms.first().map(String::as_str) {
                let mut rank = 1usize;
                let mut seen = BTreeSet::new();
                while seen.insert(cur) {
                    if !special_lits.contains_key(cur) {
                        ord_rank_lits
                            .entry(cur.to_string())
                            .or_insert_with(|| rank.to_string());
                    }
                    rank += 1;
                    match next_map.get(cur) {
                        Some(&nxt) => cur = nxt,
                        None => break,
                    }
                }
            }
        }
    }

    // Table signatures and atom -> table mapping (including `{table}_row` pools).
    let mut tables: Vec<String> = Vec::new();
    let mut atom_table: BTreeMap<String, String> = BTreeMap::new();
    for name in &unary_order {
        if is_sql_helper_sig(name)
            || value_sub_sigs.contains(name)
            || ordered_helper_sigs.contains(name)
        {
            continue;
        }
        tables.push(name.clone());
        if let Some(atoms) = unary_sets.get(name) {
            for a in atoms {
                atom_table.insert(a.clone(), name.clone());
            }
        }
        let pool_name = format!("{name}_row");
        if let Some(pool_atoms) = unary_sets.get(&pool_name) {
            for a in pool_atoms {
                atom_table.insert(a.clone(), name.clone());
            }
        }
    }

    // Associate binary relations with tables and detect FK dependencies.
    let mut table_cols: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    let mut fk_deps: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for t in &tables {
        table_cols.insert(t.clone(), Vec::new());
        fk_deps.insert(t.clone(), BTreeSet::new());
    }
    for rel_name in &binary_order {
        if rel_name == "next" || rel_name.ends_with("/next") || rel_name.starts_with('$') {
            continue;
        }
        let Some(pairs) = binary_pairs.get(rel_name) else {
            continue;
        };
        let explicit_owner = rel_name
            .split_once('.')
            .and_then(|(t, col)| tables.iter().any(|x| x == t).then_some((t, col)));
        let mut owners: BTreeSet<String> = BTreeSet::new();
        if let Some((t, _)) = explicit_owner {
            owners.insert(t.to_string());
        } else {
            for (lhs, _) in pairs {
                if let Some(t) = atom_table.get(lhs) {
                    owners.insert(t.clone());
                }
            }
        }
        for owner in owners {
            let col_raw = explicit_owner.map(|(_, c)| c).unwrap_or(rel_name.as_str());
            let col_clean = strip_sql_suffix(col_raw).to_string();
            let entry = table_cols.entry(owner.clone()).or_default();
            if !entry.iter().any(|(r, _)| r == rel_name) {
                entry.push((rel_name.clone(), col_clean));
            }
            for (lhs, rhs) in pairs {
                if atom_table.get(lhs).is_some_and(|t| t == &owner)
                    && let Some(target) = atom_table.get(rhs)
                    && target != &owner
                {
                    fk_deps
                        .entry(owner.clone())
                        .or_default()
                        .insert(target.clone());
                }
            }
        }
    }

    // Topological sort of tables (parents before children), preserving
    // declaration order for ties (AGENTS.md law 16).
    let mut sorted = Vec::with_capacity(tables.len());
    let mut placed: BTreeSet<String> = BTreeSet::new();
    while sorted.len() < tables.len() {
        let mut progressed = false;
        for t in &tables {
            if placed.contains(t) {
                continue;
            }
            let ready = fk_deps
                .get(t)
                .is_none_or(|deps| deps.iter().all(|d| placed.contains(d)));
            if ready {
                placed.insert(t.clone());
                sorted.push(t.clone());
                progressed = true;
            }
        }
        if !progressed {
            // Break FK cycles deterministically by declaration order.
            for t in &tables {
                if placed.insert(t.clone()) {
                    sorted.push(t.clone());
                    break;
                }
            }
        }
    }

    let mut fallback_ids = BTreeMap::new();
    for (idx, a) in atom_table.keys().enumerate() {
        fallback_ids.insert(a.clone(), idx + 1);
    }

    SqlMeta {
        tables: sorted,
        atom_table,
        special_lits,
        chk_sample_lits,
        ord_rank_lits,
        table_cols,
        fk_deps,
        fallback_ids,
    }
}

/// Extracted row values at a single state: `table -> row_atom -> col_name -> raw_atom`.
type StateRows = BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>>;

fn extract_state_rows(meta: &SqlMeta, fixed: &Instance, state: Option<&Instance>) -> StateRows {
    let mut rows: StateRows = BTreeMap::new();
    for t in &meta.tables {
        rows.insert(t.clone(), BTreeMap::new());
    }
    let insts: Vec<&Instance> = match state {
        Some(s) => vec![fixed, s],
        None => vec![fixed],
    };
    // Live rows of each table in this state.
    for inst in &insts {
        for (rel, set) in inst.entries() {
            if rel.arity() == 1
                && let Some(trows) = rows.get_mut(rel.name())
            {
                for tup in set.iter() {
                    if let Some(&a) = tup.names().first() {
                        trows.entry(a.to_string()).or_default();
                    }
                }
            }
        }
    }
    // Column values for live rows.
    for inst in &insts {
        for (rel, set) in inst.entries() {
            if rel.arity() != 2 {
                continue;
            }
            let rname = rel.name();
            for tup in set.iter() {
                let ns = tup.names();
                if ns.len() != 2 {
                    continue;
                }
                let (lhs, rhs) = (ns[0], ns[1]);
                let owner = rname
                    .split_once('.')
                    .map(|(t, _)| t)
                    .or_else(|| meta.atom_table.get(lhs).map(String::as_str));
                let Some(owner) = owner else { continue };
                let Some(cols) = meta.table_cols.get(owner) else {
                    continue;
                };
                let Some((_, col_clean)) = cols.iter().find(|(r, _)| r == rname) else {
                    continue;
                };
                if let Some(trows) = rows.get_mut(owner)
                    && let Some(row_map) = trows.get_mut(lhs)
                {
                    row_map.insert(col_clean.clone(), rhs.to_string());
                }
            }
        }
    }
    rows
}

#[allow(clippy::too_many_arguments)]
fn format_sql_val(
    meta: &SqlMeta,
    rows: &StateRows,
    prev_rows: Option<&StateRows>,
    table: &str,
    col: &str,
    raw: &str,
    sample_values: &BTreeMap<String, Vec<String>>,
) -> String {
    if let Some(lit) = meta.special_lits.get(raw) {
        return lit.clone();
    }
    if raw.parse::<i64>().is_ok() {
        return raw.to_string();
    }
    if let Some(target_table) = meta.atom_table.get(raw) {
        // Resolve FK row atom to the referenced row's PK (`id`, or first present
        // column on tables with non-`id` / `WITHOUT ROWID` PKs).
        for src in [Some(rows), prev_rows].into_iter().flatten() {
            if let Some(tcols) = src.get(target_table).and_then(|m| m.get(raw)) {
                let pk_pair = tcols.get("id").map(|v| ("id", v)).or_else(|| {
                    meta.table_cols.get(target_table).and_then(|defs| {
                        defs.iter()
                            .find_map(|(_, cn)| tcols.get(cn).map(|v| (cn.as_str(), v)))
                    })
                });
                if let Some((pk_col, id_raw)) = pk_pair {
                    if id_raw.parse::<i64>().is_ok() {
                        return id_raw.clone();
                    }
                    if let Some(lit) = meta.special_lits.get(id_raw) {
                        return lit.clone();
                    }
                    return format_sql_val(
                        meta,
                        rows,
                        prev_rows,
                        target_table,
                        pk_col,
                        id_raw,
                        sample_values,
                    );
                }
            }
        }
        if let Some(&fid) = meta.fallback_ids.get(raw) {
            return fid.to_string();
        }
    }
    // B16: use inferred shape samples or user-supplied `--values table.col=V`
    // for uninterpreted domain atoms (`people_country_val2` -> `'US'`).
    let key = format!("{table}.{col}").to_ascii_lowercase();
    if let Some(samples) = sample_values.get(&key)
        && !samples.is_empty()
    {
        let idx: usize = raw
            .rsplit(|c: char| !c.is_ascii_digit())
            .next()
            .and_then(|d| d.parse().ok())
            .unwrap_or(0);
        return sql_quote_str(&samples[idx % samples.len()]);
    }
    if let Some(lit) = meta.chk_sample_lits.get(raw) {
        return lit.clone();
    }
    if let Some(lit) = meta.ord_rank_lits.get(raw) {
        return lit.clone();
    }
    sql_quote_str(raw)
}

#[allow(clippy::too_many_arguments)]
fn emit_insert_stmt(
    out: &mut String,
    meta: &SqlMeta,
    rows: &StateRows,
    table: &str,
    row_atom: &str,
    row_cols: &BTreeMap<String, String>,
    sample_values: &BTreeMap<String, Vec<String>>,
) {
    let cols = meta.table_cols.get(table).map(Vec::as_slice).unwrap_or(&[]);
    if cols.is_empty() {
        let _ = writeln!(out, "INSERT INTO {table} DEFAULT VALUES; -- {row_atom}");
        return;
    }
    let col_names: Vec<&str> = cols.iter().map(|(_, c)| c.as_str()).collect();
    let vals: Vec<String> = cols
        .iter()
        .map(|(_, c)| match row_cols.get(c) {
            Some(v) => format_sql_val(meta, rows, None, table, c, v, sample_values),
            None => "NULL".to_string(),
        })
        .collect();
    let _ = writeln!(
        out,
        "INSERT INTO {table} ({}) VALUES ({});",
        col_names.join(", "),
        vals.join(", ")
    );
}

fn where_clause(
    meta: &SqlMeta,
    rows: &StateRows,
    table: &str,
    row_cols: &BTreeMap<String, String>,
    sample_values: &BTreeMap<String, Vec<String>>,
) -> String {
    if let Some(id_val) = row_cols.get("id") {
        return format!(
            "id = {}",
            format_sql_val(meta, rows, None, table, "id", id_val, sample_values)
        );
    }
    let cols = meta.table_cols.get(table).map(Vec::as_slice).unwrap_or(&[]);
    let parts: Vec<String> = cols
        .iter()
        .map(|(_, c)| match row_cols.get(c) {
            Some(v) => format!(
                "{c} = {}",
                format_sql_val(meta, rows, None, table, c, v, sample_values)
            ),
            None => format!("{c} IS NULL"),
        })
        .collect();
    if parts.is_empty() {
        "1 = 1".to_string()
    } else {
        parts.join(" AND ")
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_sql_step_diff(
    out: &mut String,
    meta: &SqlMeta,
    prev: &StateRows,
    next: &StateRows,
    sample_values: &BTreeMap<String, Vec<String>>,
    trigger_targets: &BTreeMap<String, Vec<String>>,
) -> bool {
    // B24: if a table changed in this step and has an AFTER trigger that
    // automatically inserts into a target table, suppress the duplicate
    // `INSERT INTO target` because the database executes it automatically.
    let mut suppressed_insert_tables: BTreeSet<String> = BTreeSet::new();
    if !trigger_targets.is_empty() {
        let empty = BTreeMap::new();
        for t in &meta.tables {
            let pmap = prev.get(t).unwrap_or(&empty);
            let nmap = next.get(t).unwrap_or(&empty);
            let has_insert = nmap.keys().any(|r| !pmap.contains_key(r));
            let has_delete = pmap.keys().any(|r| !nmap.contains_key(r));
            let has_update = !has_insert
                && !has_delete
                && nmap.iter().any(|(r, new_cols)| {
                    pmap.get(r).is_some_and(|old_cols| {
                        let cols = meta.table_cols.get(t).map(Vec::as_slice).unwrap_or(&[]);
                        cols.iter().any(|(_, c)| old_cols.get(c) != new_cols.get(c))
                    })
                });
            if has_insert || has_update || has_delete {
                let t_low = t.to_ascii_lowercase();
                if let Some(targets) = trigger_targets.get(&t_low) {
                    for tgt in targets {
                        if tgt != &t_low {
                            suppressed_insert_tables.insert(tgt.clone());
                        }
                    }
                }
            }
        }
    }

    let mut emitted = false;
    // 1. Inserts (parent-first topological order).
    for t in &meta.tables {
        if suppressed_insert_tables.contains(&t.to_ascii_lowercase()) {
            continue;
        }
        let empty = BTreeMap::new();
        let pmap = prev.get(t).unwrap_or(&empty);
        let nmap = next.get(t).unwrap_or(&empty);
        for (row_atom, row_cols) in nmap {
            if !pmap.contains_key(row_atom) {
                emit_insert_stmt(out, meta, next, t, row_atom, row_cols, sample_values);
                emitted = true;
            }
        }
    }
    // 2. Updates.
    for t in &meta.tables {
        let empty = BTreeMap::new();
        let pmap = prev.get(t).unwrap_or(&empty);
        let nmap = next.get(t).unwrap_or(&empty);
        let cols = meta.table_cols.get(t).map(Vec::as_slice).unwrap_or(&[]);
        for (row_atom, new_cols) in nmap {
            let Some(old_cols) = pmap.get(row_atom) else {
                continue;
            };
            let mut sets = Vec::new();
            for (_, c) in cols {
                let old_v = old_cols
                    .get(c)
                    .map(|v| format_sql_val(meta, prev, None, t, c, v, sample_values))
                    .unwrap_or_else(|| "NULL".to_string());
                let new_v = new_cols
                    .get(c)
                    .map(|v| format_sql_val(meta, next, Some(prev), t, c, v, sample_values))
                    .unwrap_or_else(|| "NULL".to_string());
                if old_v != new_v {
                    sets.push(format!("{c} = {new_v}"));
                }
            }
            if !sets.is_empty() {
                let wh = where_clause(meta, prev, t, old_cols, sample_values);
                let _ = writeln!(out, "UPDATE {t} SET {} WHERE {wh};", sets.join(", "));
                emitted = true;
            }
        }
    }
    // 3. Deletes (child-first reverse topological order).
    for t in meta.tables.iter().rev() {
        let empty = BTreeMap::new();
        let pmap = prev.get(t).unwrap_or(&empty);
        let nmap = next.get(t).unwrap_or(&empty);
        for (row_atom, old_cols) in pmap {
            if !nmap.contains_key(row_atom) {
                let wh = where_clause(meta, prev, t, old_cols, sample_values);
                let _ = writeln!(out, "DELETE FROM {t} WHERE {wh};");
                emitted = true;
            }
        }
    }
    emitted
}

#[derive(Clone, Copy)]
enum SqlStop {
    All,
    /// Stop right after executing transition `k -> next(k)` (B20).
    AfterStep(usize),
    /// Stop upon arriving at state `k`, before executing any transition out of state `k` (B20/B21).
    AtState(usize),
}

#[allow(clippy::too_many_arguments)]
fn render_sql_states(
    fixed: &Instance,
    states: &[Instance],
    notes: &[String],
    state: Option<usize>,
    loop_to: Option<usize>,
    stop: SqlStop,
    sample_values: &BTreeMap<String, Vec<String>>,
    trigger_targets: &BTreeMap<String, Vec<String>>,
) -> String {
    let meta = build_sql_meta(fixed, states);
    let mut out = String::from("PRAGMA foreign_keys = ON;\n");
    if states.is_empty() {
        let rows = extract_state_rows(&meta, fixed, None);
        for t in &meta.tables {
            if let Some(trows) = rows.get(t) {
                for (row_atom, row_cols) in trows {
                    emit_insert_stmt(&mut out, &meta, &rows, t, row_atom, row_cols, sample_values);
                }
            }
        }
        return out;
    }

    if let Some(k) = state {
        let rows = extract_state_rows(&meta, fixed, states.get(k));
        let _ = writeln!(out, "-- state {k}");
        for t in &meta.tables {
            if let Some(trows) = rows.get(t) {
                for (row_atom, row_cols) in trows {
                    emit_insert_stmt(&mut out, &meta, &rows, t, row_atom, row_cols, sample_values);
                }
            }
        }
        return out;
    }

    // Full trace: initial state as INSERTs, then step-by-step INSERT / UPDATE / DELETE.
    let mut prev = extract_state_rows(&meta, fixed, states.first());
    out.push_str("-- state 0 (start)\n");
    for t in &meta.tables {
        if let Some(trows) = prev.get(t) {
            for (row_atom, row_cols) in trows {
                emit_insert_stmt(&mut out, &meta, &prev, t, row_atom, row_cols, sample_values);
            }
        }
    }

    let forward_limit = match stop {
        SqlStop::All => states.len().saturating_sub(1),
        SqlStop::AfterStep(target_k) => (target_k + 1).min(states.len().saturating_sub(1)),
        SqlStop::AtState(target_k) => target_k.min(states.len().saturating_sub(1)),
    };

    for k in 0..forward_limit {
        let next = extract_state_rows(&meta, fixed, states.get(k + 1));
        let note = notes.get(k).map(String::as_str).unwrap_or("");
        let _ = writeln!(out, "-- step {}{note}", k + 1);
        let emitted = emit_sql_step_diff(
            &mut out,
            &meta,
            &prev,
            &next,
            sample_values,
            trigger_targets,
        );
        if !emitted {
            out.push_str("-- (no row changes)\n");
        }
        prev = next;
    }
    // Emit the lasso loop-back edge only when rendering the full trace or when
    // the step under test itself fired on the loop-back transition (B20).
    let emit_loop = match stop {
        SqlStop::All => true,
        SqlStop::AfterStep(target_k) => target_k + 1 == states.len(),
        SqlStop::AtState(_) => false,
    };
    if emit_loop
        && let Some(lt) = loop_to
        && states.len() >= 2
        && lt + 1 < states.len()
    {
        let target = extract_state_rows(&meta, fixed, states.get(lt));
        let mut loop_buf = String::new();
        if emit_sql_step_diff(
            &mut loop_buf,
            &meta,
            &prev,
            &target,
            sample_values,
            trigger_targets,
        ) {
            let note = notes
                .get(states.len() - 1)
                .map(String::as_str)
                .unwrap_or("");
            let _ = writeln!(out, "-- step {}{note} (back to state {lt})", states.len());
            out.push_str(&loop_buf);
        }
    }
    let _ = &meta.fk_deps;
    out
}

/// Renders a sequence of trace `states` sharing `fixed` relations as executable
/// SQL using `sample_values` (`"table.col"` -> sample strings) for uninterpreted
/// text columns (B16).
#[must_use]
pub fn render_states_sql_with_values(
    fixed: &Instance,
    states: &[Instance],
    state: Option<usize>,
    sample_values: &BTreeMap<String, Vec<String>>,
) -> String {
    render_sql_states(
        fixed,
        states,
        &[],
        state,
        None,
        SqlStop::All,
        sample_values,
        &BTreeMap::new(),
    )
}

/// Renders a single static [`Instance`] as executable SQL using `sample_values`
/// (`"table.col"` -> sample strings) for uninterpreted text columns (B16).
#[must_use]
pub fn render_instance_sql_with_values(
    instance: &Instance,
    sample_values: &BTreeMap<String, Vec<String>>,
) -> String {
    render_sql_states(
        instance,
        &[],
        &[],
        None,
        None,
        SqlStop::All,
        sample_values,
        &BTreeMap::new(),
    )
}

fn trace_step_notes(trace: &TraceReport) -> Vec<String> {
    (0..trace.states.len())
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
        .collect()
}

/// Renders a [`Report`]'s instance or trace as executable SQL using optional
/// `sample_values` (`"table.col"` -> sample strings) for uninterpreted text
/// columns (B16).
pub fn render_report_sql_with_values(
    report: &Report,
    state: Option<usize>,
    sample_values: &BTreeMap<String, Vec<String>>,
) -> Result<String, String> {
    if let Some(inst) = &report.instance {
        return Ok(render_sql_states(
            inst,
            &[],
            &[],
            None,
            None,
            SqlStop::All,
            sample_values,
            &BTreeMap::new(),
        ));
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
        let notes = trace_step_notes(trace);
        return Ok(render_sql_states(
            &trace.fixed,
            &trace.states,
            &notes,
            state,
            Some(trace.loop_to),
            SqlStop::All,
            sample_values,
            &BTreeMap::new(),
        ));
    }
    Err("the report has no instance and no trace to render".to_string())
}

/// Renders a `tests --sql` allowed-step script, stopping right after
/// `target_step` so no trailing loop-back or extra statements appear after the
/// statement under test (B20, B24).
pub(crate) fn render_allowed_sql_with_values(
    report: &Report,
    step_name: &str,
    target_step: Option<usize>,
    sample_values: &BTreeMap<String, Vec<String>>,
    trigger_targets: &BTreeMap<String, Vec<String>>,
) -> Result<String, String> {
    let mut sql = if let Some(trace) = &report.trace {
        let notes = trace_step_notes(trace);
        let stop = target_step.map_or(SqlStop::All, SqlStop::AfterStep);
        render_sql_states(
            &trace.fixed,
            &trace.states,
            &notes,
            None,
            Some(trace.loop_to),
            stop,
            sample_values,
            trigger_targets,
        )
    } else {
        render_report_sql_with_values(report, None, sample_values)?
    };
    let _ = writeln!(sql, "-- expect: ALLOWED ({step_name})");
    Ok(sql)
}

fn pick_witness_row<'a>(
    trows: &'a BTreeMap<String, BTreeMap<String, String>>,
    witness_row: Option<&str>,
) -> Option<&'a BTreeMap<String, String>> {
    witness_row
        .and_then(|w| trows.get(w))
        .or_else(|| trows.values().next())
}

fn synthesize_refused_stmt(
    out: &mut String,
    meta: &SqlMeta,
    rows: &StateRows,
    step_name: &str,
    guard_label: &str,
    witness_row: Option<&str>,
    sample_values: &BTreeMap<String, Vec<String>>,
) {
    if let Some(table) = step_name.strip_prefix("update_") {
        if let Some(trows) = rows.get(table)
            && let Some(row_cols) = pick_witness_row(trows, witness_row)
            && let Some(cols) = meta.table_cols.get(table)
            && let Some((_, chosen_col)) = cols
                .iter()
                .find(|(_, c)| c != "id" && guard_label.contains(c.as_str()))
                .or_else(|| cols.iter().find(|(_, c)| c != "id"))
                .or(cols.first())
        {
            let val = row_cols
                .get(chosen_col)
                .map(|v| format_sql_val(meta, rows, None, table, chosen_col, v, sample_values))
                .unwrap_or_else(|| "NULL".to_string());
            let wh = where_clause(meta, rows, table, row_cols, sample_values);
            let _ = writeln!(out, "UPDATE {table} SET {chosen_col} = {val} WHERE {wh};");
        }
    } else if let Some(table) = step_name.strip_prefix("delete_")
        && let Some(trows) = rows.get(table)
        && let Some(row_cols) = pick_witness_row(trows, witness_row)
    {
        let wh = where_clause(meta, rows, table, row_cols, sample_values);
        let _ = writeln!(out, "DELETE FROM {table} WHERE {wh};");
    }
}

/// Renders a `tests --sql` refusal script (B16, B20, B21):
/// - stops right after the step under test (no trailing loop-back statements);
/// - checks only the step under test itself (never earlier setup steps) when
///   deciding whether a no-op `UPDATE`/`DELETE` must be synthesized;
/// - targets the exact `witness_row` atom that violated the guard.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_refused_sql_with_values(
    report: &Report,
    step_name: &str,
    guard_label: &str,
    target_step: Option<usize>,
    pre_state_only: bool,
    witness_row: Option<&str>,
    sample_values: &BTreeMap<String, Vec<String>>,
    trigger_targets: &BTreeMap<String, Vec<String>>,
) -> Result<String, String> {
    let Some(trace) = &report.trace else {
        let mut sql = render_report_sql_with_values(report, None, sample_values)?;
        let _ = writeln!(sql, "-- expect: REFUSED by {step_name}: `{guard_label}`");
        return Ok(sql);
    };
    let k = target_step
        .unwrap_or(trace.states.len().saturating_sub(1))
        .min(trace.states.len().saturating_sub(1));
    let notes = trace_step_notes(trace);
    let mut sql = render_sql_states(
        &trace.fixed,
        &trace.states,
        &notes,
        None,
        Some(trace.loop_to),
        SqlStop::AtState(k),
        sample_values,
        trigger_targets,
    );
    let meta = build_sql_meta(&trace.fixed, &trace.states);
    let prev = extract_state_rows(&meta, &trace.fixed, trace.states.get(k));

    if pre_state_only {
        // Pre-state fallback (e.g. RESTRICT FK check on `delete_T`): `state[k]`
        // already satisfies `!guard`, so synthesize the refused statement on
        // the exact witness row.
        let _ = writeln!(sql, "-- step {} (refused)", k + 1);
        synthesize_refused_stmt(
            &mut sql,
            &meta,
            &prev,
            step_name,
            guard_label,
            witness_row,
            sample_values,
        );
    } else {
        // Relaxed-guard trace: render ONLY step `k -> next_k` and verify that
        // this step itself (not an earlier setup step) emits the statement
        // under test.
        let next_k = if k + 1 < trace.states.len() {
            k + 1
        } else {
            trace.loop_to
        };
        let next = extract_state_rows(&meta, &trace.fixed, trace.states.get(next_k));
        let mut step_buf = String::new();
        let emitted = emit_sql_step_diff(
            &mut step_buf,
            &meta,
            &prev,
            &next,
            sample_values,
            trigger_targets,
        );

        let needs_synth = if let Some(table) = step_name.strip_prefix("update_") {
            !step_buf
                .lines()
                .any(|l| l.trim_start().starts_with(&format!("UPDATE {table} ")))
        } else if let Some(table) = step_name.strip_prefix("delete_") {
            !step_buf
                .lines()
                .any(|l| l.trim_start().starts_with(&format!("DELETE FROM {table} ")))
        } else {
            false
        };

        let note = notes.get(k).map(String::as_str).unwrap_or("");
        let _ = writeln!(sql, "-- step {}{note}", k + 1);
        if needs_synth {
            sql.push_str(&step_buf);
            synthesize_refused_stmt(
                &mut sql,
                &meta,
                &prev,
                step_name,
                guard_label,
                witness_row,
                sample_values,
            );
        } else if emitted {
            sql.push_str(&step_buf);
        } else {
            sql.push_str("-- (no row changes)\n");
        }
    }

    let _ = writeln!(sql, "-- expect: REFUSED by {step_name}: `{guard_label}`");
    Ok(sql)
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

/// Renders a [`Model`](crate::Model)'s structure (signatures, fields, and
/// registered step predicates with their guards) as Mermaid or Graphviz DOT
/// (W14).
#[must_use]
pub fn render_model(model: &crate::Model, format: DiagramFormat) -> String {
    let sets = model.set_summaries();
    let rels = model.relation_summaries();
    let steps = model.step_specs();
    match format {
        DiagramFormat::Mermaid => {
            let mut out = String::from("flowchart LR\n");
            for (name, _, changing) in &sets {
                let id = mermaid_id("sig_", name);
                let label = if *changing {
                    format!("var {name}")
                } else {
                    name.clone()
                };
                let _ = writeln!(out, "  {id}[\"{}\"]", mermaid_escape(&label));
            }
            for (name, parent, _) in &sets {
                if let Some(p) = parent {
                    let _ = writeln!(
                        out,
                        "  {} -.->|\"extends\"| {}",
                        mermaid_id("sig_", name),
                        mermaid_id("sig_", p)
                    );
                }
            }
            for (name, cols, changing) in &rels {
                if cols.len() >= 2 {
                    let from = mermaid_id("sig_", &cols[0]);
                    let to = mermaid_id("sig_", &cols[cols.len() - 1]);
                    let mut label = if *changing {
                        format!("var {name}")
                    } else {
                        name.clone()
                    };
                    if cols.len() > 2 {
                        let mid = cols[1..cols.len() - 1].join(", ");
                        label = format!("{label} [{mid}]");
                    }
                    let _ = writeln!(out, "  {from} -->|\"{}\"| {to}", mermaid_escape(&label));
                }
            }
            if !steps.is_empty() {
                out.push_str("  subgraph Steps\n");
                for (i, sp) in steps.iter().enumerate() {
                    let sid = format!("step_{i}");
                    let guards = if sp.guards.is_empty() {
                        "(no guards)".to_string()
                    } else {
                        sp.guards
                            .iter()
                            .map(|g| g.label.as_str())
                            .collect::<Vec<_>>()
                            .join("; ")
                    };
                    let _ = writeln!(
                        out,
                        "    {sid}[\"{}: {}\"]",
                        mermaid_escape(&sp.name),
                        mermaid_escape(&guards)
                    );
                }
                out.push_str("  end\n");
            }
            out
        }
        DiagramFormat::Dot | DiagramFormat::Sql => {
            let mut out = String::from("digraph model {\n  rankdir=LR;\n");
            for (name, _, changing) in &sets {
                let label = if *changing {
                    format!("var {name}")
                } else {
                    name.clone()
                };
                let _ = writeln!(
                    out,
                    "  \"sig_{}\" [shape=box, label=\"{}\"];",
                    dot_escape(name),
                    dot_escape(&label)
                );
            }
            for (name, parent, _) in &sets {
                if let Some(p) = parent {
                    let _ = writeln!(
                        out,
                        "  \"sig_{}\" -> \"sig_{}\" [style=dashed, label=\"extends\"];",
                        dot_escape(name),
                        dot_escape(p)
                    );
                }
            }
            for (name, cols, changing) in &rels {
                if cols.len() >= 2 {
                    let label = if *changing {
                        format!("var {name}")
                    } else {
                        name.clone()
                    };
                    let _ = writeln!(
                        out,
                        "  \"sig_{}\" -> \"sig_{}\" [label=\"{}\"];",
                        dot_escape(&cols[0]),
                        dot_escape(&cols[cols.len() - 1]),
                        dot_escape(&label)
                    );
                }
            }
            if !steps.is_empty() {
                out.push_str("  subgraph cluster_steps {\n    label=\"Steps\";\n");
                for (i, sp) in steps.iter().enumerate() {
                    let guards = if sp.guards.is_empty() {
                        "(no guards)".to_string()
                    } else {
                        sp.guards
                            .iter()
                            .map(|g| g.label.as_str())
                            .collect::<Vec<_>>()
                            .join("\\n")
                    };
                    let _ = writeln!(
                        out,
                        "    step_{i} [shape=note, label=\"{}\\n{}\"];",
                        dot_escape(&sp.name),
                        dot_escape(&guards)
                    );
                }
                out.push_str("  }\n");
            }
            out.push_str("}\n");
            out
        }
    }
}
