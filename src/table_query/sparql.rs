//! Columns of a [`FormSpec`] and the SPARQL SELECTs of a table page.
//!
//! Injection: user text (filter values, `TableLabels::lang`) enters a query
//! only through [`lit`]; every IRI goes through [`sparql_iri`]; sort and filter keys
//! are matched against [`table_columns`] and never interpolated.
use super::types::{
    COUNT_VAR, ColumnKind, DATE_PATTERN, Dir, FALLBACK_KEY, MAX_CHIPS, MAX_FILTER_LEN, MAX_LANG_LEN, NO_COLUMN,
    TITLE_KEY, TableColumn, TableLabels, TableQuery, TableQueryError, TableRow,
};
use crate::live::{Footprint, TypedClause};
use crate::load_query::sparql_iri;
use crate::{EnumMember, Field, FormSpec, INTERVAL_NODE_PREFIX, Term, ValueKind, rdfs, skos, time, xsd};
use dolfin_ir::IrValueType;
use dolfin_ir::access::{Access, Restriction};
/// The only way user text enters a query.
use dolfin_ir::instance_query::sparql_string_literal as lit;
use dolfin_units::vocab::iri_local;
use std::collections::{BTreeMap, BTreeSet};

/// `xsd:decimal` local name: its lexical form forbids exponents.
const DECIMAL_LOCAL: &str = "decimal";

/// Index of the title field. `display_property` is an IRI (derived specs) or a
/// property name (layout-converted specs): both are accepted.
pub fn title_field(spec: &FormSpec) -> Option<usize> {
    let dp = spec.display_property.as_deref()?;
    spec.fields.iter().position(|f| f.id == dp || f.direct_predicate() == Some(dp))
}

/// Columns of the table view, in display order.
///
/// Candidates are direct-predicate, non-nested fields, minus the title field.
/// Dedup by predicate, first field wins, BEFORE the hint and cardinality
/// filters: the class path already merges fields by id, so this matters for the
/// single-shape `derive_form` path and hand-built specs. A later single-valued
/// contributor behind a multi-valued first stays hidden, its `table_order` ignored.
/// When any candidate has `table_order`, exactly those, by (`table_order`, `order`);
/// else every `sh:maxCount 1` field in spec order. Key: local name of the field id,
/// suffixed `-2`, `-3`.. when taken ([`TITLE_KEY`] is reserved).
pub fn table_columns(spec: &FormSpec) -> Vec<TableColumn> {
    let title = title_field(spec);
    let mut preds = BTreeSet::new();
    let cands: Vec<(usize, &Field)> = spec
        .fields
        .iter()
        .enumerate()
        .filter(|&(i, f)| {
            Some(i) != title
                && !matches!(f.value_kind, ValueKind::Nested { .. })
                && f.direct_predicate().is_some_and(|p| preds.insert(p))
        })
        .collect();
    let mut picked: Vec<(usize, &Field)> = if cands.iter().any(|(_, f)| f.table_order.is_some()) {
        let mut v: Vec<_> = cands.into_iter().filter(|(_, f)| f.table_order.is_some()).collect();
        v.sort_by_key(|(_, f)| (f.table_order, f.order));
        v
    } else {
        cands.into_iter().filter(|(_, f)| f.max_count == Some(1)).collect()
    };
    let mut seen = BTreeSet::from([TITLE_KEY.to_owned()]);
    picked
        .drain(..)
        .map(|(i, f)| {
            let base = match iri_local(&f.id) {
                "" => FALLBACK_KEY,
                l => l,
            };
            let mut key = base.to_owned();
            let mut n = 2;
            while !seen.insert(key.clone()) {
                key = format!("{base}-{n}");
                n += 1;
            }
            TableColumn { key, field: i, kind: kind_of(&f.value_kind), multi: f.max_count != Some(1) }
        })
        .collect()
}

fn kind_of(k: &ValueKind) -> ColumnKind {
    if k.reference_classes().is_some() {
        return ColumnKind::Reference;
    }
    match k {
        ValueKind::Enum { .. } => ColumnKind::Enum,
        ValueKind::Literal { datatype, units } if units.is_empty() => match xsd::literal_type(datatype) {
            IrValueType::Int | IrValueType::Float => ColumnKind::Number,
            IrValueType::Date | IrValueType::Time | IrValueType::DateTime | IrValueType::Duration => {
                ColumnKind::Temporal
            }
            IrValueType::Boolean => ColumnKind::Bool,
            _ => ColumnKind::Text,
        },
        _ => ColumnKind::Text,
    }
}

/// `sh:datatype` of a literal field, `""` otherwise.
fn datatype(f: &Field) -> &str {
    match &f.value_kind {
        ValueKind::Literal { datatype, .. } => datatype,
        _ => "",
    }
}

/// `FILTER({var} = {lit(value)}^^{sparql_iri(datatype)})`: the one emitter for Number and Date filters.
fn typed_eq(var: &str, value: &str, datatype: &str) -> Result<String, TableQueryError> {
    Ok(format!("FILTER({var} = {}^^{}) ", lit(value), sparql_iri(datatype)?))
}

fn contains(expr: &str, value: &str) -> String {
    format!("FILTER(CONTAINS(LCASE(STR({expr})), LCASE({}))) ", lit(value))
}

fn coalesce(vars: &[String]) -> String {
    format!("COALESCE({})", vars.join(", "))
}

fn coalesce_min(vars: &[String]) -> String {
    format!("MIN({})", coalesce(vars))
}

/// Label tiers of `subj`: per predicate (dedup, in order), per tier
/// [lang (if `lang` is set), untagged, any], one
/// `OPTIONAL { {subj} {p} ?{out}{k} FILTER(..) }`. A display predicate beats
/// `skos:prefLabel` in any language. Returns the text and the raw variables
/// (filters COALESCE them, the projection takes [`coalesce_min`]).
/// Prefixes: `t_` title, `r{i}_` reference column, `l{i}_` chips.
fn label_tiers(
    preds: &[&str],
    subj: &str,
    out: &str,
    lang: &str,
) -> Result<(String, Vec<String>), TableQueryError> {
    if lang.chars().count() > MAX_LANG_LEN {
        return Err(TableQueryError::BadValue { column: NO_COLUMN.into(), reason: "lang too long".into() });
    }
    let lang_tier = format!("LANGMATCHES(LANG(?x), {})", lit(lang));
    let tiers: Vec<&str> =
        if lang.is_empty() { vec!["LANG(?x) = \"\"", ""] } else { vec![&lang_tier, "LANG(?x) = \"\"", ""] };
    let (mut text, mut vars, mut done) = (String::new(), Vec::new(), BTreeSet::new());
    for p in preds {
        if !done.insert(*p) {
            continue;
        }
        let p = sparql_iri(p)?;
        for t in &tiers {
            let v = format!("?{out}{}", vars.len());
            let f = if t.is_empty() { String::new() } else { format!(" FILTER({})", t.replace("?x", &v)) };
            text.push_str(&format!("OPTIONAL {{ {subj} {p} {v}{f} }} "));
            vars.push(v);
        }
    }
    Ok((text, vars))
}

/// The single title source: the `title_field(spec)` predicate if set, else `labels.title`.
fn title_predicate(spec: &FormSpec, labels: &TableLabels) -> Option<String> {
    title_field(spec)
        .and_then(|i| spec.fields[i].direct_predicate())
        .map(str::to_owned)
        .or_else(|| labels.title.clone())
}

/// Row title predicates, in tier order: [`title_predicate`], then
/// `skos:prefLabel` and `rdfs:label` unless `labels.skip_label_tiers`.
fn title_preds(spec: &FormSpec, labels: &TableLabels) -> Vec<String> {
    let tiers = if labels.skip_label_tiers { &[][..] } else { &[skos::PREF_LABEL, rdfs::LABEL][..] };
    title_predicate(spec, labels).into_iter().chain(tiers.iter().map(|p| (*p).to_owned())).collect()
}

/// Label predicates of reference column `c`: the caller's, then `skos:prefLabel`, `rdfs:label`.
fn ref_preds<'a>(labels: &'a TableLabels, c: &TableColumn) -> Vec<&'a str> {
    labels.refs.get(&c.field).map(String::as_str).into_iter().chain([skos::PREF_LABEL, rdfs::LABEL]).collect()
}

fn bad(column: &str, reason: &str) -> TableQueryError {
    TableQueryError::BadValue { column: column.into(), reason: reason.into() }
}

/// Shared WHERE body of [`table_select_for`] and [`table_count_for`].
struct Built {
    cols: Vec<TableColumn>,
    text: String,
    title_vars: Vec<String>,
    /// Column index → label tier variables (reference columns only).
    ref_vars: BTreeMap<usize, Vec<String>>,
}

/// Single producer of the shared block; built once, used by [`table_select_for`]
/// and [`table_count_for`] so their filters cannot diverge. Validates before building.
/// `guard`: the `canSee` row guard on `?s`, and on each reference column value
/// (a hidden referenced instance leaves the cell empty, the row stays).
///
/// CAVEAT: `FILTER` runs before `GROUP BY ?s`. A subject with several values in a
/// "single" column matches if ANY value matches, while the cell shows `MIN`.
/// Label filters use the row-level `COALESCE` and may match a different tier
/// than the displayed one.
// ponytail: row multiplication (tiers × multi-valued "single" predicates) before GROUP BY; sub-select per column if slow
fn where_block(
    spec: &FormSpec,
    labels: &TableLabels,
    q: &TableQuery,
    guard: Option<&Restriction<'_>>,
) -> Result<Built, TableQueryError> {
    let cols = table_columns(spec);
    if q.filters.len() > cols.len() + 1 {
        return Err(bad(NO_COLUMN, "too many filters"));
    }
    // Blank-node instances never reach rows, count or chips (same as instance_where).
    let mut text = format!("?s a {} FILTER(isIRI(?s)) . ", sparql_iri(&spec.target_class)?);
    if let Some(r) = guard {
        text.push_str(&format!("{} ", r.node_guard("?s")));
    }
    let tp = title_preds(spec, labels);
    let preds: Vec<&str> = tp.iter().map(String::as_str).collect();
    let (t, title_vars) = label_tiers(&preds, "?s", "t_", &labels.lang)?;
    text.push_str(&t);
    let mut ref_vars = BTreeMap::new();
    for (i, c) in cols.iter().enumerate().filter(|(_, c)| !c.multi) {
        let p = sparql_iri(spec.fields[c.field].direct_predicate().unwrap_or_default())?;
        // Tiers nest inside the column OPTIONAL: outside it, an unbound ?vN would join anything.
        // The value guard comes first, so a hidden node's labels are never bound.
        let tiers = if c.kind == ColumnKind::Reference {
            let v = format!("?v{i}");
            let (t, vars) = label_tiers(&ref_preds(labels, c), &v, &format!("r{i}_"), &labels.lang)?;
            ref_vars.insert(i, vars);
            format!("{}{t}", value_guard(guard, &v))
        } else {
            String::new()
        };
        text.push_str(&format!("OPTIONAL {{ ?s {p} ?v{i} {tiers}}} "));
    }
    let mut seen = BTreeSet::new();
    for (key, value) in &q.filters {
        let col = if key == TITLE_KEY {
            None
        } else {
            let i = cols.iter().position(|c| &c.key == key).ok_or_else(|| TableQueryError::UnknownColumn(key.clone()))?;
            if cols[i].multi {
                return Err(TableQueryError::NotFilterable(key.clone()));
            }
            Some(i)
        };
        if !seen.insert(key.as_str()) {
            return Err(bad(key, "repeated filter"));
        }
        if value.is_empty() {
            continue;
        }
        if value.chars().count() > MAX_FILTER_LEN {
            return Err(bad(key, "too long"));
        }
        let f = match col {
            None => contains(&coalesce(&title_vars), value),
            Some(i) => column_filter(spec, &cols[i], i, value, ref_vars.get(&i))?,
        };
        text.push_str(&f);
    }
    Ok(Built { cols, text, title_vars, ref_vars })
}

/// True when `value` is this member's IRI or its literal/IRI term value.
pub fn enum_member_matches(m: &EnumMember, value: &str) -> bool {
    (!m.iri.is_empty() && m.iri == value)
        || matches!(&m.term, Some(Term::Literal { value: x, .. } | Term::Iri { value: x }) if x == value)
}

/// FILTER for one value on column `c` (index `i`); validates the value by kind.
fn column_filter(
    spec: &FormSpec,
    c: &TableColumn,
    i: usize,
    value: &str,
    ref_vars: Option<&Vec<String>>,
) -> Result<String, TableQueryError> {
    let v = format!("?v{i}");
    let f = &spec.fields[c.field];
    let dt = datatype(f);
    match c.kind {
        ColumnKind::Text => Ok(contains(&v, value)),
        ColumnKind::Reference => Ok(contains(&coalesce(ref_vars.map_or(&[][..], Vec::as_slice)), value)),
        ColumnKind::Number => {
            let ok = if matches!(xsd::literal_type(dt), IrValueType::Int) {
                value.parse::<i64>().is_ok()
            } else {
                value.parse::<f64>().is_ok_and(f64::is_finite)
                    && !(iri_local(dt) == DECIMAL_LOCAL && value.contains(['e', 'E']))
            };
            if !ok {
                return Err(bad(&c.key, "not a number of this datatype"));
            }
            typed_eq(&v, value, dt)
        }
        ColumnKind::Temporal => {
            if !matches!(xsd::literal_type(dt), IrValueType::Date) {
                // ponytail: prefix match, add ranges when asked
                return Ok(format!("FILTER(STRSTARTS(STR({v}), {})) ", lit(value)));
            }
            let ok = value.chars().count() == DATE_PATTERN.chars().count()
                && value.chars().zip(DATE_PATTERN.chars()).all(|(c, p)| if p == 'd' { c.is_ascii_digit() } else { c == p });
            if !ok {
                return Err(bad(&c.key, "not a date"));
            }
            typed_eq(&v, value, dt)
        }
        ColumnKind::Bool => match value {
            "true" | "false" => Ok(format!("FILTER({v} = {value}) ")),
            _ => Err(bad(&c.key, "not a boolean")),
        },
        ColumnKind::Enum => {
            let ValueKind::Enum { members } = &f.value_kind else { return Err(bad(&c.key, "not an enum")) };
            let member = members.iter().any(|m| enum_member_matches(m, value));
            if !member {
                return Err(bad(&c.key, "not a member"));
            }
            Ok(format!("FILTER(STR({v}) = {}) ", lit(value)))
        }
    }
}

/// What [`table_select_for`], [`table_count_for`] and [`table_chips_for`] read (plan §Step 9
/// item 6). `any` stays false: the caller sets it. `subclosure` maps a class to
/// itself plus its subconcepts; it applies to the target class and to each
/// reference column's classes. Main clause: the target's subjects changing a
/// title predicate or any column's predicate (chip columns included). One clause
/// per reference column: its classes' subjects changing a label predicate. Sort
/// and filter keys are existing columns, so the footprint ignores [`TableQuery`].
/// With an interval column (or on a `time:Interval` table), one more clause:
/// `time:Interval` subjects changing a half ([`table_intervals`]).
// ponytail: an untyped referenced node is in no clause; its label edit is missed
// until the next refetch. Add its IRI to `subjects` per page if that matters.
pub fn table_footprint(spec: &FormSpec, labels: &TableLabels, subclosure: &dyn Fn(&str) -> BTreeSet<String>) -> Footprint {
    let cols = table_columns(spec);
    let mut predicates: BTreeSet<String> = title_preds(spec, labels).into_iter().collect();
    predicates.extend(cols.iter().filter_map(|c| spec.fields[c.field].direct_predicate()).map(str::to_owned));
    let mut typed = vec![TypedClause { classes: subclosure(&spec.target_class), predicates }];
    for c in cols.iter().filter(|c| c.kind == ColumnKind::Reference) {
        let classes = spec.fields[c.field].value_kind.reference_classes().unwrap_or_default();
        typed.push(TypedClause {
            classes: classes.into_iter().flat_map(subclosure).collect(),
            predicates: ref_preds(labels, c).into_iter().map(str::to_owned).collect(),
        });
    }
    if !interval_columns(spec).is_empty() || spec.target_class == time::INTERVAL {
        typed.push(TypedClause {
            classes: subclosure(time::INTERVAL),
            predicates: [time::HAS_BEGINNING, time::HAS_END].map(str::to_owned).into(),
        });
    }
    Footprint { typed, ..Default::default() }
}

/// `node_guard(v) ` under a guard, empty when open.
fn value_guard(guard: Option<&Restriction<'_>>, v: &str) -> String {
    guard.map(|r| format!("{} ", r.node_guard(v))).unwrap_or_default()
}

/// One page: `?s`, `?title`, `?c{i}` per single-valued column `i` (index in
/// [`table_columns`]) and `?c{i}l` for a reference label. Rows (and reference
/// values) the user of `access` may not see are left out.
pub fn table_select_for(
    spec: &FormSpec,
    labels: &TableLabels,
    q: &TableQuery,
    access: &Access<'_>,
) -> Result<String, TableQueryError> {
    select(spec, labels, q, access.restriction())
}

/// Matching subjects the user of `access` may see, as `?{COUNT_VAR}`.
pub fn table_count_for(
    spec: &FormSpec,
    labels: &TableLabels,
    q: &TableQuery,
    access: &Access<'_>,
) -> Result<String, TableQueryError> {
    count(spec, labels, q, access.restriction())
}

/// Chips of `subjects`, guarded. Defence in depth: the subjects come from the
/// guarded select, but do not drop the select guard on the assumption that
/// chips covers it. Hidden referenced instances give no chip.
pub fn table_chips_for(
    spec: &FormSpec,
    labels: &TableLabels,
    subjects: &[String],
    access: &Access<'_>,
) -> Result<Option<String>, TableQueryError> {
    chips(spec, labels, subjects, access.restriction())
}

#[cfg(test)]
pub(crate) fn table_select(spec: &FormSpec, labels: &TableLabels, q: &TableQuery) -> Result<String, TableQueryError> {
    select(spec, labels, q, None)
}

#[cfg(test)]
pub(crate) fn table_count(spec: &FormSpec, labels: &TableLabels, q: &TableQuery) -> Result<String, TableQueryError> {
    count(spec, labels, q, None)
}

#[cfg(test)]
pub(crate) fn table_chips(
    spec: &FormSpec,
    labels: &TableLabels,
    subjects: &[String],
) -> Result<Option<String>, TableQueryError> {
    chips(spec, labels, subjects, None)
}

fn select(
    spec: &FormSpec,
    labels: &TableLabels,
    q: &TableQuery,
    guard: Option<&Restriction<'_>>,
) -> Result<String, TableQueryError> {
    let b = where_block(spec, labels, q, guard)?;
    let c = q.clone().clamped();
    let mut proj = format!("?s ({} AS ?title)", coalesce_min(&b.title_vars));
    for (i, _) in b.cols.iter().enumerate().filter(|(_, c)| !c.multi) {
        proj.push_str(&format!(" (MIN(?v{i}) AS ?c{i})"));
        if let Some(vars) = b.ref_vars.get(&i) {
            proj.push_str(&format!(" ({} AS ?c{i}l)", coalesce_min(vars)));
        }
    }
    // An unbound ?cN sorts FIRST in ASC (SPARQL 15.1), last in DESC; ?s is the
    // tiebreak (same direction, so DESC is the exact reverse of ASC) and keeps pages stable.
    let order = match &q.sort {
        None => "ORDER BY ?s".to_owned(),
        Some((k, d)) => {
            let var = if k == TITLE_KEY {
                "?title".to_owned()
            } else {
                let i = b.cols.iter().position(|c| &c.key == k).ok_or_else(|| TableQueryError::UnknownColumn(k.clone()))?;
                match &b.cols[i] {
                    c if c.multi => return Err(TableQueryError::NotSortable(k.clone())),
                    c if c.kind == ColumnKind::Reference => format!("?c{i}l"),
                    _ => format!("?c{i}"),
                }
            };
            let d = match d {
                Dir::Asc => "ASC",
                Dir::Desc => "DESC",
            };
            format!("ORDER BY {d}({var}) {d}(?s)")
        }
    };
    Ok(format!("SELECT {proj} WHERE {{ {} }} GROUP BY ?s {order} LIMIT {} OFFSET {}", b.text, c.limit, c.offset))
}

/// Matching subjects as `?{COUNT_VAR}`. Ignores sort / limit / offset; takes `labels`
/// because label filters depend on `lang`.
fn count(
    spec: &FormSpec,
    labels: &TableLabels,
    q: &TableQuery,
    guard: Option<&Restriction<'_>>,
) -> Result<String, TableQueryError> {
    Ok(format!("SELECT (COUNT(DISTINCT ?s) AS ?{COUNT_VAR}) WHERE {{ {} }}", where_block(spec, labels, q, guard)?.text))
}

/// Values of every multi-valued column for `subjects` (a page), in one query:
/// `?s ?k ?v` (`?k` = column key) and `?l` when a reference column has labels.
/// `Ok(None)` when there is no multi column or no subject.
fn chips(
    spec: &FormSpec,
    labels: &TableLabels,
    subjects: &[String],
    guard: Option<&Restriction<'_>>,
) -> Result<Option<String>, TableQueryError> {
    let cols = table_columns(spec);
    if subjects.is_empty() || !cols.iter().any(|c| c.multi) {
        return Ok(None);
    }
    let values = subjects.iter().map(|s| sparql_iri(s)).collect::<Result<Vec<_>, _>>()?.join(" ");
    let (mut branches, mut lvars) = (Vec::new(), Vec::new());
    for (i, c) in cols.iter().enumerate().filter(|(_, c)| c.multi) {
        let p = sparql_iri(spec.fields[c.field].direct_predicate().unwrap_or_default())?;
        let tiers = if c.kind == ColumnKind::Reference {
            let (t, vars) = label_tiers(&ref_preds(labels, c), "?v", &format!("l{i}_"), &labels.lang)?;
            lvars.extend(vars);
            format!("{}{t}", value_guard(guard, "?v"))
        } else {
            String::new()
        };
        branches.push(format!("{{ ?s {p} ?v BIND({} AS ?k) {tiers}}}", lit(&c.key)));
    }
    let l = if lvars.is_empty() { String::new() } else { format!(" ({} AS ?l)", coalesce_min(&lvars)) };
    Ok(Some(format!(
        "SELECT ?s ?k ?v{l} WHERE {{ VALUES ?s {{ {values} }} {}{} }} GROUP BY ?s ?k ?v ORDER BY ?s ?k ?v LIMIT {MAX_CHIPS}",
        value_guard(guard, "?s"),
        branches.join(" UNION ")
    )))
}

/// Positions in [`table_columns`] of the interval-widget columns ([`Field::is_interval`]).
pub(super) fn interval_columns(spec: &FormSpec) -> Vec<usize> {
    table_columns(spec).iter().enumerate().filter(|(_, c)| spec.fields[c.field].is_interval()).map(|(i, _)| i).collect()
}

/// Interval nodes of a page: minted node IRIs in interval cells (single and
/// chips; old plain-string values are skipped), plus every row subject on a
/// `time:Interval` table.
fn interval_nodes(spec: &FormSpec, rows: &[TableRow]) -> BTreeSet<String> {
    let cols = interval_columns(spec);
    let mut out: BTreeSet<String> = rows
        .iter()
        .flat_map(|r| cols.iter().filter_map(|&ci| r.cells.get(ci)).flatten())
        .filter(|v| v.datatype.is_none() && v.value.starts_with(INTERVAL_NODE_PREFIX))
        .map(|v| v.value.clone())
        .collect();
    if spec.target_class == time::INTERVAL {
        out.extend(rows.iter().map(|r| r.subject.clone()));
    }
    out
}

/// The halves of a page's interval nodes ([`interval_nodes`]): `?n ?p ?o`
/// with `?p` `time:hasBeginning` / `time:hasEnd`, for
/// [`crate::add_interval_labels`]. `None` when the page has no interval node.
/// Reads interval nodes `?n` that come from rows the guarded select already
/// returned. Not a leak, so unguarded on purpose.
pub fn table_intervals(spec: &FormSpec, rows: &[TableRow]) -> Result<Option<String>, TableQueryError> {
    let nodes = interval_nodes(spec, rows);
    if nodes.is_empty() {
        return Ok(None);
    }
    let values = nodes.iter().map(|n| sparql_iri(n)).collect::<Result<Vec<_>, _>>()?.join(" ");
    let (b, e) = (sparql_iri(time::HAS_BEGINNING)?, sparql_iri(time::HAS_END)?);
    Ok(Some(format!("SELECT ?n ?p ?o WHERE {{ VALUES ?n {{ {values} }} VALUES ?p {{ {b} {e} }} ?n ?p ?o }}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table_query::{MAX_LANG_LEN, TablePage, TableValue, add_chips, add_interval_labels, table_rows};
    use crate::{EnumMember, Path};
    use oxigraph::io::RdfFormat;
    use oxigraph::sparql::{QueryResults, SparqlEvaluator};
    use oxigraph::store::Store;

    const PFX: &str = "@prefix ex: <http://ex/> . @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> . \
        @prefix skos: <http://www.w3.org/2004/02/skos/core#> . @prefix xsd: <http://www.w3.org/2001/XMLSchema#> . ";

    fn fld(name: &str, kind: ValueKind, max: Option<u32>) -> Field {
        let iri = format!("http://ex/{name}");
        Field {
            id: iri.clone(),
            path: Path::Predicate { iri, inverse: false },
            value_kind: kind,
            max_count: max,
            ..Default::default()
        }
    }
    fn lit_kind(dt: &str) -> ValueKind {
        ValueKind::Literal { datatype: format!("{}{dt}", xsd::NS), units: vec![] }
    }
    fn person() -> ValueKind {
        ValueKind::Reference { class: "http://ex/Person".into() }
    }
    fn spec_people() -> FormSpec {
        let mut age2 = fld("age", lit_kind("int"), None);
        age2.table_order = Some(9);
        let mut inv = fld("boss", person(), Some(1));
        inv.path = Path::Predicate { iri: "http://ex/boss".into(), inverse: true };
        inv.id = "^http://ex/boss".into();
        let seq = Field {
            id: "http://ex/seq".into(),
            path: Path::Sequence { steps: vec![] },
            max_count: Some(1),
            ..Default::default()
        };
        let member = |iri: &str| EnumMember { iri: iri.into(), ..Default::default() };
        FormSpec {
            target_class: "http://ex/Person".into(),
            fields: vec![
                fld("name", lit_kind("string"), Some(1)),
                fld("nick", lit_kind("string"), Some(1)),
                fld("age", lit_kind("int"), Some(1)),
                fld("born", lit_kind("date"), Some(1)),
                fld("active", lit_kind("boolean"), Some(1)),
                fld(
                    "status",
                    ValueKind::Enum { members: vec![member("http://ex/Active"), member("http://ex/Gone")] },
                    Some(1),
                ),
                fld("boss", person(), Some(1)),
                fld("tags", lit_kind("string"), None),
                fld("friends", person(), None),
                fld("addr", ValueKind::Nested { spec: Box::default() }, Some(1)),
                age2,
                seq,
                inv,
                fld("title", lit_kind("string"), Some(1)), // key "title" reserved => "title-2"
            ],
            ..Default::default()
        }
    }
    fn idx(s: &FormSpec, local: &str) -> usize {
        s.fields.iter().position(|f| f.id == format!("http://ex/{local}")).unwrap()
    }
    fn with_hint(mut s: FormSpec, hints: &[(&str, u32)]) -> FormSpec {
        for (n, o) in hints {
            let i = idx(&s, n);
            s.fields[i].table_order = Some(*o);
        }
        s
    }
    fn labels() -> TableLabels {
        TableLabels::default()
    }

    #[test]
    fn footprint_table_has_class_columns_and_ref_labels() {
        let s = with_hint(spec_people(), &[("name", 1), ("tags", 2), ("friends", 3), ("boss", 4)]);
        let closure = |c: &str| -> BTreeSet<String> {
            let mut out = BTreeSet::from([c.to_owned()]);
            if c == "http://ex/Person" {
                out.insert("http://ex/Student".into());
            }
            out
        };
        let fp = table_footprint(&s, &labels(), &closure);
        assert!(!fp.any);
        let main = &fp.typed[0];
        assert!(main.classes.contains("http://ex/Student"));
        for p in ["http://ex/name", "http://ex/tags", "http://ex/friends", skos::PREF_LABEL] {
            assert!(main.predicates.contains(p), "{p}");
        }
        let refs: Vec<_> = fp.typed[1..].iter().collect();
        assert_eq!(refs.len(), 2); // boss (single) + friends (chips)
        for r in refs {
            assert!(r.classes.contains("http://ex/Person") && r.classes.contains("http://ex/Student"));
            assert!(r.predicates.contains(rdfs::LABEL) && !r.predicates.contains("http://ex/name"));
        }
    }

    #[test]
    fn enum_member_matches_iri_or_term() {
        let m = EnumMember { iri: "http://ex/A".into(), term: Some(Term::literal("a", xsd::STRING)), ..Default::default() };
        assert!(enum_member_matches(&m, "http://ex/A"));
        assert!(enum_member_matches(&m, "a"));
        assert!(!enum_member_matches(&m, "b"));
        let e = EnumMember { iri: String::new(), term: None, ..Default::default() };
        assert!(!enum_member_matches(&e, ""));
    }

    #[test]
    fn table_count_binds_count_var() {
        let q = table_count(&spec_people(), &labels(), &q()).unwrap();
        assert!(q.contains(&format!("AS ?{COUNT_VAR})")));
    }
    fn q() -> TableQuery {
        TableQuery::default()
    }
    fn parses(s: &str) -> &str {
        spargebra::SparqlParser::new().parse_query(s).unwrap_or_else(|e| panic!("{e}\n{s}"));
        s
    }
    fn store(ttl: &str) -> Store {
        let st = Store::new().unwrap();
        st.load_from_reader(RdfFormat::Turtle, format!("{PFX}{ttl}").as_bytes()).unwrap();
        st
    }
    fn run_terms(st: &Store, query: &str) -> Vec<BTreeMap<String, Term>> {
        let QueryResults::Solutions(sol) =
            SparqlEvaluator::new().parse_query(parses(query)).unwrap().on_store(st).execute().unwrap()
        else {
            panic!("not a SELECT")
        };
        sol.map(|s| {
            s.unwrap()
                .iter()
                .map(|(v, t)| {
                    let t = match t {
                        oxigraph::model::Term::NamedNode(n) => Term::iri(n.as_str()),
                        oxigraph::model::Term::Literal(l) => Term::Literal {
                            value: l.value().into(),
                            datatype: l.datatype().as_str().into(),
                            lang: l.language().map(Into::into),
                        },
                        other => panic!("unexpected {other}"),
                    };
                    (v.as_str().to_owned(), t)
                })
                .collect()
        })
        .collect()
    }
    fn tv(t: &Term) -> String {
        match t {
            Term::Iri { value } | Term::Literal { value, .. } => value.clone(),
            Term::BlankNode { id } => id.clone(),
        }
    }
    fn run(st: &Store, query: &str) -> Vec<BTreeMap<String, String>> {
        run_terms(st, query).into_iter().map(|m| m.into_iter().map(|(k, v)| (k, tv(&v))).collect()).collect()
    }
    fn subjects(st: &Store, query: &str) -> Vec<String> {
        run(st, query).into_iter().map(|m| m["s"].clone()).collect()
    }
    fn count(st: &Store, query: &str) -> usize {
        run(st, query)[0]["n"].parse().unwrap()
    }
    fn col(s: &FormSpec, key: &str) -> usize {
        table_columns(s).iter().position(|c| c.key == key).unwrap()
    }

    const PEOPLE: &str = r#"
      ex:a a ex:Person ; ex:name "alice" ; ex:age "30"^^xsd:int ; ex:born "2020-01-02"^^xsd:date ;
           ex:active true ; ex:status ex:Active ; ex:boss ex:c ; ex:tags "x","y" ; ex:friends ex:b .
      ex:b a ex:Person ; ex:name "bob" ; ex:age "25"^^xsd:int ; rdfs:label "Bee" .
      ex:c a ex:Person ; ex:name "carol" ; rdfs:label "Carol" ."#;

    #[test]
    fn table_default_columns_single_valued_only() {
        let s = spec_people();
        let keys: Vec<_> = table_columns(&s).into_iter().map(|c| c.key).collect();
        assert_eq!(keys, ["name", "nick", "age", "born", "active", "status", "boss", "title-2"]);
        let age = table_columns(&s).into_iter().find(|c| c.key == "age").unwrap();
        assert_eq!(age.field, idx(&s, "age")); // first field wins the dedup
        assert!(!age.multi);
        assert_eq!(age.kind, ColumnKind::Number);
        let kinds: Vec<_> = table_columns(&s).into_iter().map(|c| c.kind).collect();
        use ColumnKind::*;
        assert_eq!(kinds, [Text, Text, Number, Temporal, Bool, Enum, Reference, Text]);
    }

    #[test]
    fn table_view_hint_overrides_columns() {
        // hint on the duplicate age (later field) ignored by dedup; the first age has none
        let s = with_hint(spec_people(), &[("born", 1), ("name", 2)]);
        let cols = table_columns(&s);
        assert_eq!(cols.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), ["born", "name"]);
    }

    #[test]
    fn table_title_predicate_single_source() {
        let mut s = spec_people();
        let l = TableLabels { title: Some("http://ex/name".into()), ..labels() };
        s.display_property = Some("http://ex/nick".into());
        assert_eq!(title_field(&s), Some(idx(&s, "nick")));
        assert!(table_columns(&s).iter().all(|c| c.key != "nick"));
        let sel = table_select(&s, &l, &q()).unwrap();
        parses(&sel);
        assert!(sel.contains("<http://ex/nick> ?t_") && !sel.contains("<http://ex/name> ?t_"));
        s.display_property = None;
        assert!(table_select(&s, &l, &q()).unwrap().contains("<http://ex/name> ?t_"));
    }

    #[test]
    fn table_sort_asc_desc() {
        let s = spec_people();
        let l = TableLabels { title: Some("http://ex/name".into()), ..labels() };
        let st = store(PEOPLE);
        let by = |k: &str, d: Dir| {
            subjects(&st, &table_select(&s, &l, &TableQuery { sort: Some((k.into(), d)), ..q() }).unwrap())
        };
        assert_eq!(by("name", Dir::Asc), ["http://ex/a", "http://ex/b", "http://ex/c"]);
        assert_eq!(by("name", Dir::Desc), ["http://ex/c", "http://ex/b", "http://ex/a"]);
        assert_eq!(by("title", Dir::Desc), ["http://ex/c", "http://ex/b", "http://ex/a"]);
        // boss ASC: unbound first (b, c by ?s tiebreak), then a (boss label Carol);
        // DESC is the exact reverse.
        assert_eq!(by("boss", Dir::Asc), ["http://ex/b", "http://ex/c", "http://ex/a"]);
        assert_eq!(by("boss", Dir::Desc), ["http://ex/a", "http://ex/c", "http://ex/b"]);
    }

    #[test]
    fn table_sort_unknown_or_multi_rejected() {
        let s = spec_people();
        let sort = |k: &str| TableQuery { sort: Some((k.into(), Dir::Asc)), ..q() };
        assert_eq!(table_select(&s, &labels(), &sort("nope")).unwrap_err(), TableQueryError::UnknownColumn("nope".into()));
        // multi columns exist only under a hint
        let s2 = with_hint(spec_people(), &[("tags", 1)]);
        assert_eq!(table_select(&s2, &labels(), &sort("tags")).unwrap_err(), TableQueryError::NotSortable("tags".into()));
        let f = TableQuery { filters: vec![("tags".into(), "x".into())], ..q() };
        assert_eq!(table_select(&s2, &labels(), &f).unwrap_err(), TableQueryError::NotFilterable("tags".into()));
    }

    fn filt(k: &str, v: &str) -> TableQuery {
        TableQuery { filters: vec![(k.into(), v.into())], ..q() }
    }
    fn hits(s: &FormSpec, qq: &TableQuery) -> Vec<String> {
        subjects(&store(PEOPLE), &table_select(s, &labels(), qq).unwrap())
    }
    fn is_bad(r: Result<String, TableQueryError>) -> bool {
        matches!(r, Err(TableQueryError::BadValue { .. }))
    }

    #[test]
    fn table_filter_text_contains_case_insensitive() {
        let s = spec_people();
        assert_eq!(hits(&s, &filt("name", "ALI")), ["http://ex/a"]);
        assert!(hits(&s, &filt("name", "zzz")).is_empty());
        assert_eq!(hits(&s, &filt("name", "")).len(), 3); // empty value ignored
    }

    #[test]
    fn table_filter_number_typed() {
        let s = spec_people();
        assert_eq!(hits(&s, &filt("age", "30")), ["http://ex/a"]);
        assert!(hits(&s, &filt("age", "31")).is_empty());
        for bad in ["abc", "1e999"] {
            assert!(is_bad(table_select(&s, &labels(), &filt("age", bad))), "{bad}");
        }
        let mut d = spec_people();
        let a = idx(&d, "age");
        d.fields[a].value_kind = lit_kind("decimal");
        assert!(is_bad(table_select(&d, &labels(), &filt("age", "1e3"))));
        assert!(table_select(&d, &labels(), &filt("age", "1.5")).is_ok());
    }

    #[test]
    fn table_filter_date_eq() {
        let s = spec_people();
        assert_eq!(hits(&s, &filt("born", "2020-01-02")), ["http://ex/a"]);
        assert!(is_bad(table_select(&s, &labels(), &filt("born", "2020-1-1"))));
        assert!(table_select(&s, &labels(), &filt("born", "2020-01-02")).unwrap().contains(&format!("{}date", xsd::NS)));
    }

    #[test]
    fn table_filter_bool() {
        let s = spec_people();
        assert_eq!(hits(&s, &filt("active", "true")), ["http://ex/a"]);
        assert!(is_bad(table_select(&s, &labels(), &filt("active", "yes"))));
    }

    #[test]
    fn table_filter_enum_member_only() {
        let s = spec_people();
        assert_eq!(hits(&s, &filt("status", "http://ex/Active")), ["http://ex/a"]);
        assert!(is_bad(table_select(&s, &labels(), &filt("status", "http://ex/Nope"))));
    }

    #[test]
    fn table_filter_reference_by_label() {
        let s = spec_people();
        assert_eq!(hits(&s, &filt("boss", "car")), ["http://ex/a"]); // boss c has rdfs:label "Carol"
        let l = TableLabels { title: Some("http://ex/name".into()), ..labels() };
        let t = table_select(&s, &l, &filt(TITLE_KEY, "BO")).unwrap();
        assert_eq!(subjects(&store(PEOPLE), &t), ["http://ex/b"]);
    }

    #[test]
    fn table_filter_duplicate_key() {
        let s = spec_people();
        let dup = TableQuery { filters: vec![("name".into(), "a".into()), ("name".into(), "b".into())], ..q() };
        assert!(is_bad(table_select(&s, &labels(), &dup)));
        let n = table_columns(&s).len() + 2;
        let many = TableQuery { filters: (0..n).map(|i| (format!("k{i}"), "x".into())).collect(), ..q() };
        // too-many check fires before key lookup (else it would be UnknownColumn)
        assert!(is_bad(table_select(&s, &labels(), &many)));
        assert_eq!(
            table_select(&s, &labels(), &filt("nope", "x")).unwrap_err(),
            TableQueryError::UnknownColumn("nope".into())
        );
    }

    #[test]
    fn table_count_shares_filter_block() {
        let s = spec_people();
        let qq = filt("name", "m");
        let b = where_block(&s, &labels(), &qq, None).unwrap().text;
        let sel = table_select(&s, &labels(), &qq).unwrap();
        let cnt = table_count(&s, &labels(), &qq).unwrap();
        assert!(sel.contains(&b) && cnt.contains(&b));
        for kw in ["ORDER BY", "LIMIT", "OFFSET"] {
            assert!(!cnt.contains(kw), "{kw}");
        }
        let ttl: String = (0..10)
            .map(|i| format!("ex:p{i} a ex:Person ; ex:name \"{}{i}\" .\n", if i < 7 { "m" } else { "z" }))
            .collect();
        let st = store(&ttl);
        let page = |o: u32| {
            subjects(&st, &table_select(&s, &labels(), &TableQuery { limit: 3, offset: o, ..qq.clone() }).unwrap()).len()
        };
        assert_eq!(page(0) + page(3) + page(6), 7);
        assert_eq!(count(&st, &cnt), 7);
    }

    #[test]
    fn table_paging_clamp() {
        let s = spec_people();
        let sel = |qq: TableQuery| table_select(&s, &labels(), &qq).unwrap();
        assert!(sel(q()).contains("LIMIT 25") && sel(q()).contains("OFFSET 0"));
        assert!(sel(q()).contains("ORDER BY ?s LIMIT"));
        assert!(sel(TableQuery { limit: 9999, ..q() }).contains("LIMIT 100"));
        assert!(sel(TableQuery { offset: u32::MAX, ..q() }).contains("OFFSET 1000000"));
        parses(&sel(q()));
    }

    /// N-Triples escaper for the fixture only.
    fn nt_escape(s: &str) -> String {
        s.chars()
            .map(|c| match c {
                '\\' => "\\\\".into(),
                '"' => "\\\"".into(),
                '\n' => "\\n".into(),
                '\r' => "\\r".into(),
                '\t' => "\\t".into(),
                c if (c as u32) < 0x20 => format!("\\u{:04X}", c as u32),
                c => c.to_string(),
            })
            .collect()
    }

    #[test]
    fn table_hostile_values_escaped() {
        let s = spec_people();
        let hostile = [
            "} UNION { ?s ?p ?o } #",
            "\u{1}",
            "\\u0022} UNION { ?s ?p ?o } #",
            "\\U00000022} UNION { ?s ?p ?o } #",
            "it's \"q\"\n\r\t",
        ];
        for h in hostile {
            // one row whose name is exactly the hostile text, one decoy
            let st = Store::new().unwrap();
            let ty = "<http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <http://ex/Person>";
            let nt = format!(
                "<http://ex/h> {ty} .\n<http://ex/h> <http://ex/name> \"{}\" .\n\
                 <http://ex/d> {ty} .\n<http://ex/d> <http://ex/name> \"decoy\" .\n",
                nt_escape(h)
            );
            st.load_from_reader(RdfFormat::NTriples, nt.as_bytes()).unwrap();
            let qs = table_select(&s, &labels(), &filt("name", h)).unwrap();
            assert_eq!(subjects(&st, &qs), ["http://ex/h"], "value {h:?}");
            assert_eq!(count(&st, &table_count(&s, &labels(), &filt("name", h)).unwrap()), 1, "value {h:?}");
        }
        // lang stays data
        let l = TableLabels { lang: "en\") } #".chars().take(MAX_LANG_LEN).collect(), ..labels() };
        assert_eq!(run(&store(PEOPLE), &table_select(&s, &l, &q()).unwrap()).len(), 3);
        let long = TableLabels { lang: "x".repeat(MAX_LANG_LEN + 1), ..labels() };
        assert!(is_bad(table_select(&s, &long, &q())));
    }

    const TIME: &str = "http://www.w3.org/2006/time#";
    fn interval_spec() -> FormSpec {
        let mut s = spec_people();
        let mut period = fld("period", ValueKind::Unspecified, Some(1));
        period.widget = Some(crate::ui_gap::INTERVAL_EDITOR.into());
        let mut spans = fld("spans", ValueKind::Unspecified, None);
        spans.widget = Some(crate::ui_gap::INTERVAL_EDITOR.into());
        s.fields.extend([period, spans]);
        with_hint(s, &[("name", 1), ("period", 2), ("spans", 3)])
    }
    // Real formatter is dolfin_form_widgets::interval_text; not reachable from
    // form-ir (dependency direction), so mirrored here.
    fn fmt(s: &str, e: &str) -> String {
        format!("{s} – {e}")
    }

    #[test]
    fn table_interval_labels() {
        let s = interval_spec();
        let t = |n: &str| format!("<{TIME}{n}>");
        let ttl = format!(
            r#"<http://ex/p1> a ex:Person ; ex:name "Ann" ; ex:period <urn:dolfin:interval:a> ;
                 ex:spans <urn:dolfin:interval:b>, <urn:dolfin:interval:c> .
               <http://ex/p2> a ex:Person ; ex:name "Bob" ; ex:period <urn:dolfin:interval:d> .
               <urn:dolfin:interval:a> {b} "2026-03-10"^^xsd:date ; {e} "2026-03-20"^^xsd:date .
               <urn:dolfin:interval:b> {b} "2026-03-10"^^xsd:date .
               <urn:dolfin:interval:c> a {i} .
               <urn:dolfin:interval:d> {b} "2026-03-10T09:00:00"^^xsd:dateTime ; {e} "2026-03-11T09:00:00"^^xsd:dateTime ."#,
            b = t("hasBeginning"),
            e = t("hasEnd"),
            i = t("Interval")
        );
        let st = store(&ttl);
        let l = labels();
        let bind = run_terms(&st, parses(&table_select(&s, &l, &q()).unwrap()));
        let mut rows = table_rows(&s, &bind);
        let subj: Vec<String> = rows.iter().map(|r| r.subject.clone()).collect();
        let chips = run_terms(&st, &table_chips(&s, &l, &subj).unwrap().unwrap());
        add_chips(&s, &mut rows, &chips);
        let iq = table_intervals(&s, &rows).unwrap().unwrap();
        assert!(iq.contains("hasBeginning") && iq.contains("hasEnd"));
        add_interval_labels(&s, &mut rows, &run_terms(&st, &iq), fmt);
        let pc = table_columns(&s).iter().position(|c| c.key == "period").unwrap();
        let sc = table_columns(&s).iter().position(|c| c.key == "spans").unwrap();
        // no title predicate in labels(): rows are found by subject
        let row = |subj: &str| rows.iter().find(|r| r.subject == subj).unwrap();
        let ann = row("http://ex/p1");
        assert_eq!(ann.cells[pc][0].label.as_deref(), Some("2026-03-10 – 2026-03-20"));
        let lab = |v: &str| ann.cells[sc].iter().find(|x| x.value.ends_with(v)).unwrap().label.clone();
        assert_eq!(lab(":b").as_deref(), Some("2026-03-10 – "));
        assert_eq!(lab(":c"), None); // no halves: keeps IRI
        assert_eq!(
            row("http://ex/p2").cells[pc][0].label.as_deref(),
            Some("2026-03-10T09:00:00 – 2026-03-11T09:00:00")
        );
        // no interval columns -> no query
        assert_eq!(table_intervals(&spec_people(), &rows), Ok(None));
    }

    #[test]
    fn table_interval_concept_title() {
        let mut s = spec_people();
        s.target_class = crate::time::INTERVAL.into();
        let mut rows = vec![TableRow { subject: "urn:dolfin:interval:a".into(), title: "a".into(), cells: vec![] }];
        let q = table_intervals(&s, &rows).unwrap().unwrap();
        let st = store(&format!(
            r#"<urn:dolfin:interval:a> <{TIME}hasBeginning> "2026-03-10"^^xsd:date ; <{TIME}hasEnd> "2026-03-20"^^xsd:date ."#
        ));
        add_interval_labels(&s, &mut rows, &run_terms(&st, &q), fmt);
        assert_eq!(rows[0].title, "2026-03-10 – 2026-03-20");
    }

    #[test]
    fn footprint_reads_interval_halves() {
        let one = |c: &str| BTreeSet::from([c.to_owned()]);
        let fp = table_footprint(&interval_spec(), &labels(), &one);
        assert!(fp.typed.iter().any(|t| t.classes.contains(crate::time::INTERVAL)
            && t.predicates.contains(crate::time::HAS_BEGINNING)
            && t.predicates.contains(crate::time::HAS_END)));
        let plain = table_footprint(&spec_people(), &labels(), &one);
        assert!(!plain.typed.iter().any(|t| t.predicates.contains(crate::time::HAS_BEGINNING)));
    }

    #[test]
    fn table_hostile_interval_iri() {
        let s = interval_spec();
        let pc = table_columns(&s).iter().position(|c| c.key == "period").unwrap();
        let mut cells = vec![vec![]; table_columns(&s).len()];
        cells[pc] = vec![TableValue { value: "urn:dolfin:interval:a b".into(), ..Default::default() }];
        let rows = vec![TableRow { subject: "http://ex/p1".into(), title: "x".into(), cells }];
        assert!(matches!(table_intervals(&s, &rows), Err(TableQueryError::InvalidIri { .. })));
    }

    #[test]
    fn table_hostile_iri_rejected() {
        let inv = |e: Result<_, TableQueryError>| assert!(matches!(e, Err(TableQueryError::InvalidIri { .. })), "{e:?}");
        let bad = "http://ex/a b";
        let mut s = spec_people();
        s.target_class = bad.into();
        inv(table_select(&s, &labels(), &q()));
        let mut s = spec_people();
        let n = idx(&s, "name");
        s.fields[n].path = Path::Predicate { iri: bad.into(), inverse: false };
        inv(table_select(&s, &labels(), &q()));
        let s = spec_people();
        inv(table_select(&s, &TableLabels { title: Some(bad.into()), ..labels() }, &q()));
        let mut l = labels();
        l.refs.insert(idx(&s, "boss"), bad.into());
        inv(table_select(&s, &l, &q()));
        inv(table_chips(&with_hint(spec_people(), &[("tags", 1)]), &labels(), &[bad.into()]).map(|_| String::new()));
    }

    #[test]
    fn table_blank_node_instance_excluded() {
        let s = spec_people();
        let st = store(&format!("{PEOPLE} [] a ex:Person ; ex:name \"anon\" ."));
        let r = run_terms(&st, &table_select(&s, &labels(), &q()).unwrap());
        assert_eq!(r.len(), 3);
        assert_eq!(count(&st, &table_count(&s, &labels(), &q()).unwrap()), 3);
        let rows = table_rows(&s, &r);
        let subj: Vec<String> = rows.iter().map(|r| r.subject.clone()).collect();
        let s2 = with_hint(spec_people(), &[("tags", 1)]);
        let cq = table_chips(&s2, &labels(), &subj).unwrap().unwrap();
        assert!(run(&st, &cq).iter().all(|b| b["s"].starts_with("http://ex/")));
    }

    #[test]
    fn table_chips_one_query_values() {
        let s = with_hint(spec_people(), &[("name", 1), ("tags", 2), ("friends", 3)]);
        let st = store(PEOPLE);
        let mut page = TablePage {
            rows: table_rows(&s, &run_terms(&st, &table_select(&s, &labels(), &q()).unwrap())),
            ..Default::default()
        };
        let subj: Vec<String> = page.rows.iter().map(|r| r.subject.clone()).collect();
        let cq = table_chips(&s, &labels(), &subj).unwrap().unwrap();
        let b = run_terms(&st, &cq);
        assert!(!add_chips(&s, &mut page.rows, &b));
        let a = page.rows.iter().find(|r| r.subject == "http://ex/a").unwrap();
        assert_eq!(a.cells[col(&s, "name")][0].value, "alice");
        let mut tags: Vec<_> = a.cells[col(&s, "tags")].iter().map(|v| v.value.clone()).collect();
        tags.sort();
        assert_eq!(tags, ["x", "y"]);
        assert_eq!(a.cells[col(&s, "friends")][0].label.as_deref(), Some("Bee"));
        // truncation
        let full = vec![b[0].clone(); MAX_CHIPS as usize];
        assert!(add_chips(&s, &mut page.rows, &full));
        // None cases
        assert_eq!(table_chips(&s, &labels(), &[]).unwrap(), None);
        assert_eq!(table_chips(&spec_people(), &labels(), &subj).unwrap(), None);
    }

    #[test]
    fn table_lang_labels_no_row_multiplication() {
        let s = spec_people();
        let st = store(r#"ex:a a ex:Person ; ex:boss ex:c . ex:c rdfs:label "a"@en, "b"@fr-CA, "c" ."#);
        let cell = |lang: &str| {
            let l = TableLabels { lang: lang.into(), ..labels() };
            let r = run_terms(&st, &table_select(&s, &l, &q()).unwrap());
            let rows: Vec<_> = table_rows(&s, &r).into_iter().filter(|x| x.subject == "http://ex/a").collect();
            assert_eq!(rows.len(), 1);
            rows[0].cells[col(&s, "boss")][0].label.clone()
        };
        assert_eq!(cell("fr").as_deref(), Some("b"));
        assert_eq!(cell("FR").as_deref(), Some("b"));
        assert_eq!(cell("").as_deref(), Some("c"));
    }

    #[test]
    fn table_title_chain() {
        let s = spec_people();
        let st = store(
            r#"ex:a a ex:Person ; ex:name "N" . ex:b a ex:Person ; skos:prefLabel "P" .
               ex:c a ex:Person ; rdfs:label "R" . ex:d a ex:Person ."#,
        );
        let l = TableLabels { title: Some("http://ex/name".into()), ..labels() };
        let titles: Vec<_> = table_rows(&s, &run_terms(&st, &table_select(&s, &l, &q()).unwrap()))
            .into_iter()
            .map(|r| r.title)
            .collect();
        assert_eq!(titles, ["N", "P", "R", "d"]);
    }

    /// `skip_label_tiers` (a Hidden `rdfs:label` / `skos:prefLabel` field):
    /// neither predicate is read for the title, sorted, filtered or subscribed;
    /// with no title predicate at all the query still runs (title = subject).
    #[test]
    fn table_skip_label_tiers() {
        let s = spec_people();
        let st = store(
            r#"ex:a a ex:Person ; ex:name "N" . ex:b a ex:Person ; skos:prefLabel "P" .
               ex:c a ex:Person ; rdfs:label "R" ."#,
        );
        let sorted = TableQuery { sort: Some((TITLE_KEY.into(), Dir::Asc)), ..q() };
        let filt = TableQuery { filters: vec![(TITLE_KEY.into(), "R".into())], ..q() };
        for title in [Some("http://ex/name".to_owned()), None] {
            let l = TableLabels { title: title.clone(), skip_label_tiers: true, ..labels() };
            for text in [table_select(&s, &l, &q()), table_select(&s, &l, &sorted), table_count(&s, &l, &filt)] {
                let text = text.unwrap();
                for p in [rdfs::LABEL, skos::PREF_LABEL] {
                    assert!(!text.contains(&format!("<{p}> ?t_")), "{text}");
                }
            }
            let titles: Vec<_> =
                table_rows(&s, &run_terms(&st, &table_select(&s, &l, &q()).unwrap())).into_iter().map(|r| r.title).collect();
            let first = if title.is_some() { "N" } else { "a" };
            assert_eq!(titles, [first, "b", "c"]);
            assert_eq!(count(&st, &table_count(&s, &l, &filt).unwrap()), 0);
            let fp = table_footprint(&s, &l, &|c| BTreeSet::from([c.to_owned()]));
            assert!(!fp.typed[0].predicates.contains(rdfs::LABEL) && !fp.typed[0].predicates.contains(skos::PREF_LABEL));
        }
        // Control: the flag off reads both tiers. (Reference-column label tiers are
        // another class's labels: not covered by the flag.)
        let sel = table_select(&s, &labels(), &q()).unwrap();
        assert!(sel.contains(&format!("<{}> ?t_", rdfs::LABEL)) && sel.contains(&format!("<{}> ?t_", skos::PREF_LABEL)));
    }

    #[test]
    fn table_formol_style_labels() {
        let s = spec_people();
        let st = store(
            r#"<http://ex/i/u1> a ex:Person ; rdfs:label "Ann"@en ; ex:boss <http://ex/i/u2> .
               <http://ex/i/u2> a ex:Person ; skos:prefLabel "Boss"@fr ."#,
        );
        let mut l = TableLabels { lang: "fr".into(), ..labels() };
        l.refs.insert(idx(&s, "boss"), "http://ex/nope".into());
        let rows = table_rows(&s, &run_terms(&st, &table_select(&s, &l, &q()).unwrap()));
        let u1 = rows.iter().find(|r| r.subject.ends_with("u1")).unwrap();
        assert_eq!(u1.title, "Ann"); // any-lang tier
        assert_eq!(u1.cells[col(&s, "boss")][0].label.as_deref(), Some("Boss"));
        let u2 = rows.iter().find(|r| r.subject.ends_with("u2")).unwrap();
        assert_eq!(u2.title, "Boss");
    }

    #[test]
    fn table_10k_instances_page_sort_filter() {
        let s = spec_people();
        let ttl: String = (0..10_000).map(|i| format!("ex:p{i:05} a ex:Person ; ex:name \"p{i:05}\" .\n")).collect();
        let st = store(&ttl);
        let mut seen = Vec::new();
        for off in (0..10_000).step_by(100) {
            let qq = TableQuery { sort: Some(("name".into(), Dir::Asc)), limit: 100, offset: off, ..q() };
            let sq = table_select(&s, &labels(), &qq).unwrap();
            assert!(sq.contains("LIMIT"));
            seen.extend(subjects(&st, &sq));
        }
        let mut uniq = seen.clone();
        uniq.sort();
        uniq.dedup();
        assert_eq!(uniq.len(), 10_000);
        assert_eq!(seen, uniq); // names sorted == subjects sorted here
        assert_eq!(count(&st, &table_count(&s, &labels(), &q()).unwrap()), 10_000);
        let f = filt("name", "p0001");
        assert_eq!(count(&st, &table_count(&s, &labels(), &f).unwrap()), 10);
        assert_eq!(subjects(&st, &table_select(&s, &labels(), &f).unwrap()).len(), 10);
    }

    mod guard {
        use super::*;
        use dolfin_ir::access::{AccessContract, AuthContext, access, fixture, read_access};

        const PAR: &str = "http://ex.org/Par";

        fn guarded_spec() -> FormSpec {
            let par = || ValueKind::Reference { class: PAR.into() };
            let s = FormSpec {
                target_class: PAR.into(),
                fields: vec![
                    fld("name", lit_kind("string"), Some(1)),
                    fld("boss", par(), Some(1)),
                    fld("friends", par(), None),
                ],
                ..Default::default()
            };
            with_hint(s, &[("name", 1), ("boss", 2), ("friends", 3)])
        }
        fn contract() -> AccessContract {
            AccessContract::from_ir(&fixture::ir())
        }
        fn user() -> AuthContext {
            AuthContext::new("urn:user:u1").unwrap()
        }
        fn subs() -> Vec<String> {
            vec!["http://ex.org/i/gus".into()]
        }

        #[test]
        fn table_guard_injected_when_contract_guards() {
            let (c, u) = (contract(), user());
            let a = access(&c, Some(&u)).unwrap();
            let g = a.restriction().unwrap().node_guard("?s");
            let s = guarded_spec();
            let q = TableQuery::default();
            for text in [
                table_select_for(&s, &labels(), &q, &a).unwrap(),
                table_count_for(&s, &labels(), &q, &a).unwrap(),
                table_chips_for(&s, &labels(), &subs(), &a).unwrap().unwrap(),
            ] {
                assert!(text.contains(&g), "{text}");
                parses(&text);
            }
        }

        #[test]
        fn table_no_guard_when_open() {
            let c = AccessContract::from_ir(&dolfin_ir::DolfinIR::default());
            let a = read_access(&c, None).unwrap();
            let s = guarded_spec();
            let q = TableQuery::default();
            let pairs = [
                (table_select_for(&s, &labels(), &q, &a).unwrap(), table_select(&s, &labels(), &q).unwrap()),
                (table_count_for(&s, &labels(), &q, &a).unwrap(), table_count(&s, &labels(), &q).unwrap()),
                (
                    table_chips_for(&s, &labels(), &subs(), &a).unwrap().unwrap(),
                    table_chips(&s, &labels(), &subs()).unwrap().unwrap(),
                ),
            ];
            for (open, plain) in pairs {
                assert!(!open.contains("?_user"), "{open}");
                assert_eq!(open, plain);
            }
        }

        #[test]
        fn table_guard_on_reference_value() {
            let (c, u) = (contract(), user());
            let a = access(&c, Some(&u)).unwrap();
            let r = a.restriction().unwrap();
            let s = guarded_spec();
            let i = col(&s, "boss");
            let sel = table_select_for(&s, &labels(), &TableQuery::default(), &a).unwrap();
            let opt = format!("OPTIONAL {{ ?s <http://ex/boss> ?v{i} ");
            let start = sel.find(&opt).unwrap_or_else(|| panic!("{sel}"));
            let body = &sel[start + opt.len()..];
            let vg = r.node_guard(&format!("?v{i}"));
            assert!(body.starts_with(&vg), "guard must open the OPTIONAL, before the label tiers: {body}");
            let chips = table_chips_for(&s, &labels(), &subs(), &a).unwrap().unwrap();
            assert!(chips.contains(&r.node_guard("?v")), "{chips}");
            let o = AccessContract::from_ir(&dolfin_ir::DolfinIR::default());
            let open = read_access(&o, None).unwrap();
            assert!(!table_select_for(&s, &labels(), &TableQuery::default(), &open).unwrap().contains("?_gt"));
        }

        const DATA: &str = r#"
          <http://ex.org/i/gus> a <http://ex.org/Par>, <http://ex.org/Sub> ; ex:name "Gus" ;
            <http://ex.org/canSee> <urn:user:u1> ; ex:boss <http://ex.org/i/ivy> ;
            ex:friends <http://ex.org/i/ivy>, <http://ex.org/i/tom> .
          <http://ex.org/i/ivy> a <http://ex.org/Par>, <http://ex.org/Sub> ; ex:name "Ivy" ; rdfs:label "Ivy" .
          <http://ex.org/i/tom> a <http://ex.org/Par> ; ex:name "Tom" ; rdfs:label "Tom" ;
            <http://ex.org/canSee> <urn:user:u1> ; ex:boss <http://ex.org/i/tom> .
        "#;

        #[test]
        fn table_guard_rows_and_count() {
            let st = store(DATA);
            let (c, u) = (contract(), user());
            let a = access(&c, Some(&u)).unwrap();
            let s = guarded_spec();
            let q = TableQuery::default();
            let rows = subjects(&st, &table_select_for(&s, &labels(), &q, &a).unwrap());
            assert_eq!(rows, ["http://ex.org/i/gus", "http://ex.org/i/tom"]);
            assert_eq!(count(&st, &table_count_for(&s, &labels(), &q, &a).unwrap()), 2);
            // Control: unguarded, ivy is a row too.
            assert_eq!(count(&st, &table_count(&s, &labels(), &q).unwrap()), 3);
        }

        #[test]
        fn table_guard_hidden_reference_keeps_row_empty_cell() {
            let st = store(DATA);
            let (c, u) = (contract(), user());
            let a = access(&c, Some(&u)).unwrap();
            let s = guarded_spec();
            let i = col(&s, "boss");
            let rows = run(&st, &table_select_for(&s, &labels(), &TableQuery::default(), &a).unwrap());
            let gus = rows.iter().find(|r| r["s"] == "http://ex.org/i/gus").expect("gus row stays");
            assert!(!gus.contains_key(&format!("c{i}")) && !gus.contains_key(&format!("c{i}l")), "{gus:?}");
            assert!(rows.iter().all(|r| r.values().all(|v| v != "Ivy" && v != "http://ex.org/i/ivy")), "{rows:?}");
            let tom = rows.iter().find(|r| r["s"] == "http://ex.org/i/tom").unwrap();
            assert_eq!(tom[&format!("c{i}l")], "Tom", "visible reference keeps its label");
            let chips = run(&st, &table_chips_for(&s, &labels(), &subs(), &a).unwrap().unwrap());
            let vs: Vec<_> = chips.iter().map(|r| r["v"].as_str()).collect();
            assert_eq!(vs, ["http://ex.org/i/tom"], "{chips:?}");
        }
    }
}
