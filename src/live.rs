//! Live refresh (plan §Step 9 item 6, decision 9.4): what a view's query reads
//! ([`Footprint`]), what a committed write touched ([`ChangeSet`]), the match
//! between them ([`touches`]) and the burst/echo state ([`Coalescer`]).
//!
//! This crate also owns the change feed's transport constants (SSE headers,
//! timings, event names): Agrafe's endpoint, the Formol relay and the browser
//! helper share one definition. No I/O, wasm-safe.
use crate::rdf;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// More identifiers than this in one list of a [`ChangeSet`] => `all`.
pub const MAX_TOUCHED: usize = 1000;
/// Agrafe's in-process broadcast buffer; a lagging subscriber gets `all`.
pub const CHANGE_FEED_CAPACITY: usize = 1024;
/// SSE `retry:` the browser waits before reconnecting a dropped stream.
pub const SSE_RETRY_MS: u64 = 5000;
pub const SSE_KEEPALIVE_SECS: u64 = 15;
/// A change stream ends after this; EventSource reconnects and re-authenticates.
pub const STREAM_MAX_SECS: u64 = 900;
/// One refetch per burst: the wait after the first matching change.
pub const LIVE_DEBOUNCE_MS: u32 = 400;
/// Backoff of a reopen after an HTTP error (EventSource gave up), doubling.
pub const RECONNECT_MIN_MS: u32 = 5000;
pub const RECONNECT_MAX_MS: u32 = 60000;
pub const EVENT_HELLO: &str = "hello";
pub const EVENT_CHANGE: &str = "change";
/// Last path segment of `GET /api/data/{id}/changes`.
pub const CHANGES_SEGMENT: &str = "changes";
/// Last path segment of `POST /api/data/{id}/versions` (per-subject versions, decision 5.6).
pub const VERSIONS_SEGMENT: &str = "versions";
/// Key of the `{iri: version}` map in the `/versions` reply and the `/delta`
/// success body. Not [`VERSIONS_SEGMENT`]: a body key and a path segment that
/// share a spelling.
pub const VERSIONS_KEY: &str = "versions";
/// `/delta` body key carrying the per-subject versions the client loaded.
pub const BASE_VERSIONS_KEY: &str = "base_versions";
/// `POST /versions` body key carrying the subject IRIs.
pub const SUBJECTS_KEY: &str = "subjects";
/// Version of a subject with no quads: sha256 of the empty input (pinned by
/// splash-web's tests; this crate has no sha2).
pub const EMPTY_SUBJECT_VERSION: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
/// Cap on the subjects of one `POST /versions` (400 above). Not
/// [`MAX_TOUCHED`]: that one turns a change list into `all`, it caps nothing.
pub const MAX_VERSION_SUBJECTS: usize = 1000;
/// `"rule"` of Agrafe's "Live view off" 403 body (splash-web `mcp::live_view_disabled`).
pub const LIVE_VIEW_DISABLED_RULE: &str = "live_view_disabled";
/// 403 text of a token that may not use a project (same for every reason: no leak).
pub const NO_PROJECT_ACCESS_MSG: &str = "token is not valid for this project";
/// 403 text of a write refused for the plan: an editor of a shared project
/// without a Pro plan. Agrafe's web/MCP gates and Formol's designer Save share it.
pub const PRO_PLAN_REFUSAL: &str = "Editing shared projects requires a Pro plan.";
/// Live view has no data version: `…/live/delta` ignores `base_version` and
/// Formol opens no change feed in Live view.
pub const LIVE_NO_VERSION: u64 = 0;
/// Tails (after `/api/projects/{id}/live/`) of the Live routes Formol calls.
/// Splash-web's `live_tails_all_have_routes` checks each has a route.
pub const LIVE_TAILS: &[&[&str]] = &[
    &["sparql"],
    &["validate"],
    &["triples"],
    &["validate", "triples"],
    &["form-specs"],
    &["client-validation"],
    &["dolfin-file"],
    &["derive", "triples"],
    &["delta"],
];
/// Query param: the data version the client last saw.
pub const SINCE_PARAM: &str = "since";
/// The SSE resume header (the browser sends the last `id:` it saw).
pub const LAST_EVENT_ID_HEADER: &str = "last-event-id";
/// Headers of every SSE response: no proxy buffering (nginx), no caching.
pub const SSE_HEADERS: [(&str, &str); 2] = [("x-accel-buffering", "no"), ("cache-control", "no-store")];

/// What a view's query reads. Contract: no false negatives, a write that can
/// change the result must match. [`touches`] works on the unions of a
/// change's subjects / predicates / classes, so it may over-match (one extra
/// refetch), never under-match.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Footprint {
    /// Wildcard: any non-empty change matches. Set when the deployment has rules.
    // ponytail: coarse, rule deployments refetch on every write. Per-rule
    // head/body footprints would be exact; add if they refetch too often.
    #[serde(default)]
    pub any: bool,
    /// Any change whose subject is one of these (detail root, nested nodes, label lookups).
    #[serde(default)]
    pub subjects: BTreeSet<String>,
    /// Incoming edges `?s p <o>`: (predicates, objects).
    #[serde(default)]
    pub incoming: Option<(BTreeSet<String>, BTreeSet<String>)>,
    #[serde(default)]
    pub typed: Vec<TypedClause>,
}

/// Subjects of one of `classes` changing one of `predicates` (an `rdf:type`
/// change always counts). `classes` never means "any": a reference clause lists
/// the referenced class and its subconcepts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypedClause {
    pub classes: BTreeSet<String>,
    pub predicates: BTreeSet<String>,
}

/// One committed write, identifiers only (never literals). `classes` are the
/// `rdf:type` objects in the change plus the stored types of its subjects;
/// `objects` its IRI objects.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeSet {
    pub version: u64,
    /// Too big, or unknown (bulk reload, lag, missed events): matches every footprint.
    #[serde(default)]
    pub all: bool,
    #[serde(default)]
    pub subjects: Vec<String>,
    #[serde(default)]
    pub predicates: Vec<String>,
    #[serde(default)]
    pub classes: Vec<String>,
    #[serde(default)]
    pub objects: Vec<String>,
}

fn dedup(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v.dedup();
    v
}

impl ChangeSet {
    /// Each list deduplicated; more than [`MAX_TOUCHED`] in any list => [`Self::all`].
    pub fn new(version: u64, subjects: Vec<String>, predicates: Vec<String>, classes: Vec<String>, objects: Vec<String>) -> Self {
        let lists = [dedup(subjects), dedup(predicates), dedup(classes), dedup(objects)];
        if lists.iter().any(|l| l.len() > MAX_TOUCHED) {
            return Self::all(version);
        }
        let [subjects, predicates, classes, objects] = lists;
        Self { version, all: false, subjects, predicates, classes, objects }
    }

    pub fn all(version: u64) -> Self {
        Self { version, all: true, ..Default::default() }
    }

    fn is_empty(&self) -> bool {
        !self.all && self.subjects.is_empty() && self.predicates.is_empty() && self.classes.is_empty() && self.objects.is_empty()
    }
}

/// Does change `c` touch footprint `fp`? See [`Footprint`] for the contract.
pub fn touches(fp: &Footprint, c: &ChangeSet) -> bool {
    if c.all {
        return true;
    }
    if c.is_empty() {
        return false;
    }
    if fp.any {
        return true;
    }
    let any_in = |xs: &[String], set: &BTreeSet<String>| xs.iter().any(|x| set.contains(x));
    any_in(&c.subjects, &fp.subjects)
        || fp.incoming.as_ref().is_some_and(|(ps, os)| any_in(&c.predicates, ps) && any_in(&c.objects, os))
        || fp.typed.iter().any(|t| {
            any_in(&c.classes, &t.classes)
                && (any_in(&c.predicates, &t.predicates) || c.predicates.iter().any(|p| p == rdf::TYPE))
        })
}

/// Debounce and echo state of one subscription (pure, testable without wasm).
#[derive(Debug, Default)]
pub struct Coalescer {
    since: u64,
    dirty: bool,
}

impl Coalescer {
    pub fn new(since: Option<u64>) -> Self {
        Self { since: since.unwrap_or(0), dirty: false }
    }

    /// Raises `since` to `c.version`. True only for the first matching, newer
    /// (or `all`) change of a burst: the caller arms the debounce timer. A
    /// change at or below the version already loaded is an echo or a replay.
    pub fn offer(&mut self, fp: &Footprint, c: &ChangeSet) -> bool {
        let fresh = c.version > self.since || c.all;
        self.since = self.since.max(c.version);
        if !fresh || !touches(fp, c) || self.dirty {
            return false;
        }
        self.dirty = true;
        true
    }

    /// The page loaded at version `v`: raise the echo floor.
    pub fn seen(&mut self, v: u64) {
        self.since = self.since.max(v);
    }

    /// The timer fired: true if a refetch is due. Resets the burst.
    pub fn take(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    pub fn since(&self) -> u64 {
        self.since
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skos;

    fn cs(v: u64, s: &[&str], p: &[&str], c: &[&str], o: &[&str]) -> ChangeSet {
        let f = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        ChangeSet::new(v, f(s), f(p), f(c), f(o))
    }
    fn set(x: &[&str]) -> BTreeSet<String> {
        x.iter().map(|s| s.to_string()).collect()
    }
    fn list_fp() -> Footprint {
        Footprint {
            typed: vec![
                TypedClause { classes: set(&["ex:Book"]), predicates: set(&["ex:title"]) },
                TypedClause { classes: set(&["ex:Person", "ex:Student"]), predicates: set(&[skos::PREF_LABEL]) },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn footprint_touches_subject_change() {
        let fp = Footprint { subjects: set(&["ex:a"]), ..Default::default() };
        assert!(touches(&fp, &cs(2, &["ex:a"], &["ex:p"], &[], &[])));
    }

    #[test]
    fn footprint_ignores_unrelated_change() {
        let fp = list_fp();
        assert!(!touches(&fp, &cs(2, &["ex:x"], &["ex:title"], &["ex:Movie"], &[])));
        assert!(!touches(&fp, &cs(2, &["ex:x"], &["ex:year"], &["ex:Book"], &[])));
        let d = Footprint { subjects: set(&["ex:a"]), ..Default::default() };
        assert!(!touches(&d, &cs(2, &["ex:b"], &["ex:p"], &[], &[])));
    }

    #[test]
    fn footprint_incoming_needs_predicate_and_object() {
        let fp = Footprint { incoming: Some((set(&["ex:author"]), set(&["ex:a"]))), ..Default::default() };
        assert!(touches(&fp, &cs(2, &["ex:b"], &["ex:author"], &[], &["ex:a"])));
        assert!(!touches(&fp, &cs(2, &["ex:b"], &["ex:author"], &[], &["ex:z"])));
        assert!(!touches(&fp, &cs(2, &["ex:b"], &["ex:other"], &[], &["ex:a"])));
    }

    #[test]
    fn footprint_typed_matches_type_add_and_column_edit() {
        let fp = list_fp();
        assert!(touches(&fp, &cs(2, &["ex:b1"], &["ex:title"], &["ex:Book"], &[])));
        assert!(touches(&fp, &cs(2, &["ex:b1"], &[rdf::TYPE], &["ex:Book"], &["ex:Book"])));
    }

    #[test]
    fn footprint_ref_clause_is_class_scoped() {
        let fp = list_fp();
        assert!(touches(&fp, &cs(2, &["ex:s1"], &[skos::PREF_LABEL], &["ex:Student"], &[])));
        assert!(!touches(&fp, &cs(2, &["ex:m1"], &[skos::PREF_LABEL], &["ex:Movie"], &[])));
    }

    #[test]
    fn footprint_any_matches_nonempty_change_only() {
        let fp = Footprint { any: true, ..Default::default() };
        assert!(touches(&fp, &cs(2, &["ex:x"], &[], &[], &[])));
        assert!(!touches(&fp, &cs(2, &[], &[], &[], &[])));
    }

    #[test]
    fn footprint_all_matches_everything() {
        assert!(touches(&Footprint::default(), &ChangeSet::all(3)));
    }

    #[test]
    fn footprint_changeset_caps_to_all() {
        let many: Vec<String> = (0..MAX_TOUCHED + 1).map(|i| format!("ex:s{i}")).collect();
        let c = ChangeSet::new(5, many, vec![], vec![], vec![]);
        assert!(c.all && c.subjects.is_empty());
        let dup = cs(1, &["ex:a", "ex:a"], &[], &[], &[]);
        assert_eq!(dup.subjects, vec!["ex:a".to_string()]);
    }

    #[test]
    fn footprint_coalescer_one_refetch_per_burst() {
        let fp = list_fp();
        let mut co = Coalescer::new(Some(1));
        assert!(co.offer(&fp, &cs(2, &["ex:b"], &["ex:title"], &["ex:Book"], &[])));
        assert!(!co.offer(&fp, &cs(3, &["ex:b"], &["ex:title"], &["ex:Book"], &[])));
        assert!(co.take());
        assert!(!co.take());
        assert_eq!(co.since(), 3);
        // Unrelated changes still raise `since`, arm nothing.
        assert!(!co.offer(&fp, &cs(4, &["ex:m"], &["ex:title"], &["ex:Movie"], &[])));
        assert_eq!(co.since(), 4);
    }

    #[test]
    fn footprint_coalescer_skips_own_echo() {
        let fp = list_fp();
        let mut co = Coalescer::new(None);
        co.seen(7);
        assert!(!co.offer(&fp, &cs(7, &["ex:b"], &["ex:title"], &["ex:Book"], &[])));
        assert!(co.offer(&fp, &cs(8, &["ex:b"], &["ex:title"], &["ex:Book"], &[])));
        // `all` (reconnect after missed writes) is never an echo.
        co.take();
        assert!(co.offer(&fp, &ChangeSet::all(8)));
    }
}
