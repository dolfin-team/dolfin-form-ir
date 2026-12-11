//! Qualified slots (plan §Step 8, `sh:qualifiedValueShape`, decision 1.3).
//!
//! A field whose qualified shapes are all declared disjoint
//! (`sh:qualifiedValueShapesDisjoint true` on every qualified property shape
//! of the path, and every sibling list covering the others) gets one
//! [`Slot`] per qualified shape, plus an "other" slot for the values the
//! field counts leave room for. Otherwise the construct stays validation only
//! and its report entry carries a [`CapabilityReason`].
//!
//! Qualified counts are kept apart from the field: `min_count`, `max_count`
//! and `constraints` are the merged totals and are never touched here.
//! A value matching no qualified shape is legal SHACL, never an error.

use std::collections::{BTreeMap, BTreeSet};

use oxrdf::{NamedOrBlankNodeRef, TermRef};
use shacl::{Component, vocab as sh};

use super::capability::curie;
use super::{Ctx, R, by_order, constraints, label_local, node_id, order_of, resolve_label, subject, u32_of};
use crate::conflict::{ConflictKind, MergeConflict};
use crate::{BLANK_PREFIX, CapabilityReason, Constraint, Field, LangMap, Slot, other_slot_label};

/// One `sh:qualifiedValueShape` of one contributing property shape.
pub(super) struct Qualified {
    /// Report path of the field (`capability::path_str`).
    here: Option<String>,
    /// Raw node id of the qualified shape.
    shape: String,
    disjoint: bool,
    /// SHACL siblings (`shacl::sibling_shapes`), raw node ids.
    siblings: BTreeSet<String>,
    min: Option<u32>,
    max: Option<u32>,
    order: Option<f64>,
    label: LangMap,
    constraints: Vec<Constraint>,
    sparql: bool,
}

/// The qualified shapes of property shape `p` (empty without a qualified
/// count: shacl's parser builds no constraint then either).
pub(super) fn read(ctx: &Ctx<'_>, p: NamedOrBlankNodeRef<'_>, here: Option<String>) -> R<Vec<Qualified>> {
    let g = ctx.g;
    let (min, max) = (u32_of(g, p, sh::QUALIFIED_MIN_COUNT)?, u32_of(g, p, sh::QUALIFIED_MAX_COUNT)?);
    if min.is_none() && max.is_none() {
        return Ok(Vec::new());
    }
    // The validator's own rule (lexical "true"), not the deriver's `flag`.
    let disjoint = g.object_for_subject_predicate(p, sh::QUALIFIED_VALUE_SHAPES_DISJOINT).is_some_and(shacl::is_true);
    let mut qs: Vec<NamedOrBlankNodeRef<'_>> =
        g.objects_for_subject_predicate(p, sh::QUALIFIED_VALUE_SHAPE).filter_map(subject).collect();
    qs.sort_by_key(|q| node_id(*q));
    qs.into_iter()
        .map(|q| {
            let siblings = shacl::sibling_shapes(g, p, q.into())
                .iter()
                .filter_map(|t| subject(t.as_ref()).map(node_id))
                .collect();
            // ponytail: a blank qualified shape falls back to the local name of
            // its first sh:class / sh:hasValue IRI; "" if it has neither.
            let local = match q {
                NamedOrBlankNodeRef::NamedNode(n) => label_local(n.as_str()).to_owned(),
                NamedOrBlankNodeRef::BlankNode(_) => [sh::CLASS, sh::HAS_VALUE]
                    .into_iter()
                    .find_map(|pr| match g.object_for_subject_predicate(q, pr) {
                        Some(TermRef::NamedNode(n)) => Some(label_local(n.as_str()).to_owned()),
                        _ => None,
                    })
                    .unwrap_or_default(),
            };
            Ok(Qualified {
                here: here.clone(),
                shape: node_id(q),
                disjoint,
                siblings,
                min,
                max,
                order: order_of(g, q)?,
                label: resolve_label(g, q, None, &[sh::NAME], &local),
                constraints: constraints(g, q)?,
                sparql: shacl::declared(g, q, Component::Sparql)
                    || shacl::reaches_sparql(g, q, &[], super::MAX_NODES).is_some(),
            })
        })
        .collect()
}

/// After the merge: give each field with qualified shapes its slots, or a
/// reason on its `sh:qualifiedValueShape` report entries. Returns the
/// unsatisfiable slot minimums (one conflict per field) for `node_shape`.
pub(super) fn apply<'a>(
    ctx: &mut Ctx<'_>,
    fields: impl IntoIterator<Item = &'a mut Field>,
    mut qualified: BTreeMap<String, Vec<Qualified>>,
    node_shape: &str,
) -> Vec<MergeConflict> {
    let construct = curie(sh::QUALIFIED_VALUE_SHAPE);
    let mut out = Vec::new();
    for f in fields {
        let Some(qs) = qualified.remove(&f.id) else { continue };
        let qs = dedup(qs);
        let here = qs.first().and_then(|q| q.here.clone());
        let ours = |c: &crate::Capability| c.construct == construct && c.path == here;
        match reason(&qs) {
            Some(r) => ctx.caps.iter_mut().filter(|c| ours(c)).for_each(|c| c.reason = Some(r)),
            None => {
                // The form renders the construct now.
                ctx.caps.retain(|c| !ours(c));
                out.extend(slot_field(f, qs, node_shape));
            }
        }
    }
    out
}

/// One entry per qualified shape: strictest counts, flags AND-ed (a shape
/// listed twice is disjoint only if both lists say so).
fn dedup(mut qs: Vec<Qualified>) -> Vec<Qualified> {
    qs.sort_by(|a, b| a.shape.cmp(&b.shape));
    let mut out: Vec<Qualified> = Vec::with_capacity(qs.len());
    for q in qs {
        match out.last_mut().filter(|o| o.shape == q.shape) {
            Some(o) => {
                o.min = o.min.max(q.min);
                o.max = match (o.max, q.max) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                o.disjoint &= q.disjoint;
                o.sparql |= q.sparql;
                o.siblings.extend(q.siblings);
            }
            None => out.push(q),
        }
    }
    out
}

/// Why no slots, or `None` when every shape is provably disjoint from the others.
fn reason(qs: &[Qualified]) -> Option<CapabilityReason> {
    if qs.iter().any(|q| q.sparql) {
        return Some(CapabilityReason::Sparql);
    }
    if qs.iter().any(|q| !q.disjoint) {
        return Some(CapabilityReason::NotDisjoint);
    }
    // SHACL siblings are per parent node shape: shapes merged across node
    // shapes do not list each other.
    let covered = qs.iter().all(|q| qs.iter().all(|o| o.shape == q.shape || q.siblings.contains(&o.shape)));
    (!covered).then_some(CapabilityReason::NotProvablyDisjoint)
}

/// Build `f.slots`; the conflict when the slot minimums admit no value.
fn slot_field(f: &mut Field, mut qs: Vec<Qualified>, node_shape: &str) -> Option<MergeConflict> {
    qs.sort_by(|a, b| by_order(a.order, b.order).then_with(|| a.shape.cmp(&b.shape)));
    // ponytail: blank shapes are ranked by raw label on equal sh:order, so
    // their `[q{k}]` may swap between parses; name the shapes if that bites.
    let mut k = 0;
    let ids: Vec<String> = qs
        .iter()
        .map(|q| {
            if q.shape.starts_with(BLANK_PREFIX) {
                k += 1;
                format!("{BLANK_PREFIX}{}[q{}]", f.id, k - 1)
            } else {
                q.shape.clone()
            }
        })
        .collect();
    let mut slots: Vec<Slot> = qs
        .into_iter()
        .zip(&ids)
        .map(|(q, id)| Slot {
            shape: Some(id.clone()),
            label: q.label,
            min_count: q.min.unwrap_or(0),
            max_count: q.max,
            constraints: q.constraints,
            siblings: ids.iter().filter(|x| *x != id).cloned().collect(),
        })
        .collect();

    let min_part = |s: &Slot| (s.shape.clone().unwrap_or_default(), format!("{} {}", curie(sh::QUALIFIED_MIN_COUNT), s.min_count));
    let mut parts = Vec::new();
    for s in slots.iter().filter(|s| s.max_count.is_some_and(|m| s.min_count > m)) {
        let max = format!("{} {}", curie(sh::QUALIFIED_MAX_COUNT), s.max_count.unwrap_or_default());
        parts.extend([min_part(s), (s.shape.clone().unwrap_or_default(), max)]);
    }
    let sum_min: u64 = slots.iter().map(|s| u64::from(s.min_count)).sum();
    let over = f.max_count.filter(|&m| sum_min > u64::from(m));
    if let Some(m) = over {
        parts.extend(slots.iter().filter(|s| s.min_count > 0).map(min_part));
        // ponytail: the first contributor is named for maxCount; the merged
        // field does not record which one gave it.
        parts.push((f.shapes.first().cloned().unwrap_or_default(), format!("{} {m}", curie(sh::MAX_COUNT))));
    } else {
        let other_max = f.max_count.map(|m| (u64::from(m) - sum_min) as u32);
        if other_max != Some(0) {
            // ponytail: bounds derived from the totals only (lower bound when
            // every slot has a max); the validators stay the authority.
            let maxes: Option<u64> = slots.iter().map(|s| s.max_count.map(u64::from)).sum();
            let min = maxes.map_or(0, |mx| u64::from(f.min_count).saturating_sub(mx)) as u32;
            slots.push(Slot {
                shape: None,
                label: other_slot_label(),
                min_count: other_max.map_or(min, |m| min.min(m)),
                max_count: other_max,
                ..Default::default()
            });
        }
    }
    f.slots = slots;
    if parts.is_empty() {
        return None;
    }
    f.unsatisfiable = true;
    Some(MergeConflict {
        kind: ConflictKind::QualifiedMinOverMax,
        node_shape: node_shape.to_owned(),
        path: f.id.clone(),
        parts,
    })
}
