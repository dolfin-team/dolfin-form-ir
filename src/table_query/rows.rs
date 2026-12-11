//! SELECT bindings back to [`TableRow`]s.
use super::sparql::{interval_columns, table_columns};
use super::types::{MAX_CHIPS, TableRow, TableValue};
use crate::json_rdf::interval_from_halves;
use crate::{FormSpec, Term, time};
use dolfin_units::vocab::iri_local_or_self;
use std::collections::{BTreeMap, HashMap};

/// Rows of a [`crate::table_select_for`] result, in result order. Multi-valued
/// cells stay empty until [`add_chips`].
pub fn table_rows(spec: &FormSpec, bindings: &[BTreeMap<String, Term>]) -> Vec<TableRow> {
    let cols = table_columns(spec);
    bindings
        .iter()
        .filter_map(|b| {
            // isIRI(?s) upstream; skip anything else defensively.
            let Some(Term::Iri { value: subject }) = b.get("s") else { return None };
            let title =
                b.get("title").map_or_else(|| iri_local_or_self(subject).to_owned(), |t| term_value(t).0);
            let cells = cols
                .iter()
                .enumerate()
                .map(|(i, c)| match b.get(&format!("c{i}")) {
                    Some(t) if !c.multi => {
                        let (value, datatype) = term_value(t);
                        let label = b.get(&format!("c{i}l")).map(|l| term_value(l).0);
                        vec![TableValue { value, datatype, label }]
                    }
                    _ => vec![],
                })
                .collect();
            Some(TableRow { subject: subject.clone(), title, cells })
        })
        .collect()
}

/// Lexical value and datatype (`None` for an IRI or blank node).
fn term_value(t: &Term) -> (String, Option<String>) {
    match t {
        Term::Iri { value } => (value.clone(), None),
        Term::BlankNode { id } => (id.clone(), None),
        Term::Literal { value, datatype, .. } => (value.clone(), Some(datatype.clone())),
    }
}

/// Fills multi-valued cells from a [`crate::table_chips_for`] result. Returns true
/// when truncated (`bindings.len() >= MAX_CHIPS`).
pub fn add_chips(spec: &FormSpec, rows: &mut [TableRow], bindings: &[BTreeMap<String, Term>]) -> bool {
    let cols = table_columns(spec);
    let at: HashMap<String, usize> = rows.iter().enumerate().map(|(i, r)| (r.subject.clone(), i)).collect();
    for b in bindings {
        let (Some(Term::Iri { value: s }), Some(k), Some(v)) = (b.get("s"), b.get("k"), b.get("v")) else {
            continue;
        };
        let k = term_value(k).0;
        let (Some(&r), Some(ci)) = (at.get(s), cols.iter().position(|c| c.multi && c.key == k)) else {
            continue;
        };
        let (value, datatype) = term_value(v);
        let label = b.get("l").map(|l| term_value(l).0);
        if let Some(cell) = rows[r].cells.get_mut(ci) {
            cell.push(TableValue { value, datatype, label });
        }
    }
    bindings.len() >= MAX_CHIPS as usize
}

/// Labels interval cells (and, on a `time:Interval` table, row titles) from a
/// [`crate::table_intervals`] result: `text(start, end)` of
/// [`interval_from_halves`]. `text` is injected (formol-web passes
/// `dolfin_form_widgets::interval_text`): form-widgets depends on this crate.
/// A node without usable halves keeps its IRI. An IRI half counts as blank.
pub fn add_interval_labels(
    spec: &FormSpec,
    rows: &mut [TableRow],
    bindings: &[BTreeMap<String, Term>],
    text: impl Fn(&str, &str) -> String,
) {
    let mut halves: HashMap<&str, Vec<(&str, (String, String))>> = HashMap::new();
    for b in bindings {
        if let (Some(Term::Iri { value: n }), Some(Term::Iri { value: p }), Some(Term::Literal { value, datatype, .. })) =
            (b.get("n"), b.get("p"), b.get("o"))
        {
            halves.entry(n).or_default().push((p, (value.clone(), datatype.clone())));
        }
    }
    let labels: HashMap<&str, String> = halves
        .iter()
        .filter_map(|(n, hs)| {
            let (s, e) = interval_from_halves(|p| hs.iter().filter(|(q, _)| *q == p).map(|(_, h)| h.clone()).collect())?;
            Some((*n, text(&s, &e))).filter(|(_, l)| !l.is_empty())
        })
        .collect();
    let cols = interval_columns(spec);
    let concept = spec.target_class == time::INTERVAL;
    for r in rows {
        for v in r.cells.iter_mut().enumerate().filter(|(ci, _)| cols.contains(ci)).flat_map(|(_, c)| c) {
            if let Some(l) = labels.get(v.value.as_str()) {
                v.label = Some(l.clone());
            }
        }
        if let Some(l) = labels.get(r.subject.as_str()).filter(|_| concept) {
            r.title = l.clone();
        }
    }
}
