//! Per-instance change history (plan decision 9.5): the wire constants of
//! Agrafe's `GET /api/data/{id}/history` and the per-predicate change summary
//! Formol's view-mode History panel renders.
//!
//! Name note: unrelated to splash-web `dolfin_files/history.rs` (project file
//! versions) and to Formol `pages/history.rs` (the recent-submissions History
//! page).

use std::collections::BTreeMap;

use crate::RdfObject;

/// Author of a delta sent without `agent`: `{TOKEN_AGENT_PREFIX}{token id}` (Agrafe's token URN).
pub const TOKEN_AGENT_PREFIX: &str = "urn:token:";
/// Default page size of `GET …/history`.
pub const HISTORY_PAGE: usize = 20;
/// Largest `limit` `GET …/history` accepts (larger values are clamped).
pub const HISTORY_MAX: usize = 100;
/// Length of `YYYY-MM-DDTHH:MM`, the displayed prefix of an `xsd:dateTime`.
pub const RFC3339_MINUTES_LEN: usize = 16;
/// Response header of `GET …/history` carrying the paging cursor (send it back
/// as `before`). Lowercase: `HeaderName::from_static` rejects uppercase.
pub const NEXT_BEFORE_HEADER: &str = "x-next-before";

/// What one commit did to one predicate of the instance.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Set { p: String, to: Vec<RdfObject> },
    Cleared { p: String, was: Vec<RdfObject> },
    Changed { p: String, from: Vec<RdfObject>, to: Vec<RdfObject> },
}

/// Groups `(predicate, object)` pairs per predicate, sorted by predicate IRI:
/// added only -> `Set`; removed only -> `Cleared`; both -> `Changed`.
// ponytail: per-predicate fallback; owlcompare does not exist in the tree.
// Single swap point: replace `changes` with its layer output when it lands;
// `summary_lines` stays. "Reference" wording also covers enum-variant IRIs
// (Size -> "added reference to Small"); acceptable for the fallback.
pub fn changes<'a>(
    added: impl IntoIterator<Item = (&'a str, &'a RdfObject)>,
    removed: impl IntoIterator<Item = (&'a str, &'a RdfObject)>,
) -> Vec<Change> {
    let mut by_p: BTreeMap<&str, (Vec<RdfObject>, Vec<RdfObject>)> = BTreeMap::new();
    for (p, o) in added {
        by_p.entry(p).or_default().0.push(o.clone());
    }
    for (p, o) in removed {
        by_p.entry(p).or_default().1.push(o.clone());
    }
    by_p.into_iter()
        .map(|(p, (to, from))| {
            let p = p.to_owned();
            match (to.is_empty(), from.is_empty()) {
                (false, true) => Change::Set { p, to },
                (true, _) => Change::Cleared { p, was: from },
                (false, false) => Change::Changed { p, from, to },
            }
        })
        .collect()
}

/// One display line per change. `pred` renders a predicate, `obj` a value of
/// it (it takes the predicate: object formatting needs the property). Several
/// values join with ", "; a value list is "a reference" when every value is
/// an IRI.
pub fn summary_lines(
    cs: &[Change],
    pred: impl Fn(&str) -> String,
    obj: impl Fn(&str, &RdfObject) -> String,
) -> Vec<String> {
    let join = |p: &str, vs: &[RdfObject]| vs.iter().map(|o| obj(p, o)).collect::<Vec<_>>().join(", ");
    let refs = |vs: &[RdfObject]| vs.iter().all(|o| matches!(o, RdfObject::Iri(_)));
    cs.iter()
        .map(|c| match c {
            Change::Changed { p, from, to } => format!("{} changed: {} → {}", pred(p), join(p, from), join(p, to)),
            Change::Set { p, to } if refs(to) => format!("{}: added reference to {}", pred(p), join(p, to)),
            Change::Set { p, to } => format!("{} set to {}", pred(p), join(p, to)),
            Change::Cleared { p, was } if refs(was) => format!("{}: removed reference to {}", pred(p), join(p, was)),
            Change::Cleared { p, was } => format!("{} cleared (was {})", pred(p), join(p, was)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(s: &str) -> RdfObject {
        RdfObject::StringLiteral(s.into())
    }

    #[test]
    fn history_summary_groups_per_predicate() {
        let (a, b, old, x) = (lit("A"), lit("B"), lit("old"), RdfObject::Iri("x".into()));
        let cs = changes([("name", &b), ("knows", &x)], [("name", &a), ("note", &old)]);
        let lines = summary_lines(&cs, |p| p.to_string(), |_, o| match o {
            RdfObject::Iri(i) => i.clone(),
            RdfObject::StringLiteral(s) => s.clone(),
            _ => unreachable!(),
        });
        assert_eq!(lines, ["knows: added reference to x", "name changed: A → B", "note cleared (was old)"]);
    }

    #[test]
    fn history_summary_multi_valued() {
        let (a, b, c) = (lit("A"), lit("B"), lit("C"));
        let id = |_: &str, o: &RdfObject| match o {
            RdfObject::StringLiteral(s) => s.clone(),
            RdfObject::Iri(i) => i.clone(),
            _ => unreachable!(),
        };
        // one add-set + one remove-set on the same predicate => ONE Changed
        let cs = changes([("tag", &a), ("tag", &b)], [("tag", &c)]);
        assert_eq!(cs, vec![Change::Changed { p: "tag".into(), from: vec![c.clone()], to: vec![a.clone(), b.clone()] }]);
        assert_eq!(summary_lines(&cs, |p| p.to_string(), id), ["tag changed: C → A, B"]);

        // two added IRIs on one predicate => a single line
        let (x, y) = (RdfObject::Iri("x".into()), RdfObject::Iri("y".into()));
        let cs = changes([("knows", &x), ("knows", &y)], []);
        assert_eq!(summary_lines(&cs, |p| p.to_string(), id), ["knows: added reference to x, y"]);
    }
}
