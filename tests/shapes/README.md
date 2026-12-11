# Golden Form IR samples

SHACL shape sets (`<name>.ttl`) with a hand-written expected Form IR
(`<name>.ir.json`), plus instance values for some (`<name>.values.json`).
`tests/golden_shapes.rs` checks that every golden deserializes into the
`dolfin-form-ir` types and is canonical. It does not parse the Turtle and does
not derive anything: `tests/derive_goldens.rs` compares the deriver with
them (see Snapshots). The conventions below are what that deriver must
produce, or change on purpose.

The goldens are written by hand. Never regenerate them by serializing Rust values.

The hand goldens exclude the capability report (`FormSpec.capabilities`,
`server_validated_only`); it is covered by the `capab_*` tests in
`src/derive.rs` and by the derived snapshots in `tests/golden/` (sorted by
path, construct, shape).

## Samples

| Sample | Source | Shows |
|---|---|---|
| `literals` | hand | one field per datatype (string, langString, integer, decimal, double, boolean, date, dateTime, time, duration, anyURI), facets, `sh:severity`, `dash:readOnly` |
| `enum-in` | hand | `sh:in` of IRIs with member labels, `sh:in` of string and integer literals (`EnumMember.term`) |
| `reference-class` | hand | `sh:class` reference, `A or B` class union, mixed class/datatype union |
| `nested-node` | hand | owned nested subform via blank `sh:node` and via named `sh:node` |
| `same-path-two-shapes` | hand | two node shapes, same class, same path: one merged field; inheritance via node-level `sh:node` |
| `group-order` | hand | groups and fields with non-contiguous `sh:order`, an unordered group, an ungrouped and an unordered field |
| `multilang-labels` | hand | `sh:name`, `sh:description`, group and node labels in several languages |
| `crm-person-org-address` | hand | Person / Organization / Address: reference, nested (blank and named), enums, groups, default value, computed field. With values. |
| `formol-person-org` | irukame | `First.dlf` of Agrafe's `form_layout_resolves_annotations_and_auto_layout` test: `#@form` title, glossary definition, multi-valued `optional` field. Field order differs from Formol on purpose: `first_name`/`email` set `#@form row`, so Raft's `sh:order` puts them after the unannotated `last_name` |
| `formol-quantity` | irukame | `model.dlf` of Agrafe's `quantity_fields_carry_units` test: quantity/dimension, `list of`, `float`. With values. |
| `formol-union-closed` | irukame | transcription of a Formol union-owner test plus an Agrafe `Color` closed concept: `A or B`, closed concept, reference, multi-valued, boolean. With values. |
| `formol-inherited` | irukame | transcription of Formol's `build_triples_emits_inherited_property` test: `sub` (node-level `sh:node`), own fields first |
| `formol-form-hints` | irukame | trimmed `MAIN` of `irukame/tests/shacl_form_hints.rs`: groups, help, multi-language glossary, textarea, email, date, int, closed-concept radio, reference. Also the Dolfin round-trip fixture of Agrafe's form-spec round-trip test |
| `formol-defaults` | irukame | `DEFAULTS` of `irukame/tests/shacl_form_hints.rs`: `#@form default` on every value kind (int, string, closed-concept radio, reference, quantity, multi-valued) → `Field.default_value` |
| `subclass-expansion` | hand | `rdfs:subClassOf` alone (no node-level `sh:node`): Employee gets Person's fields after its own |
| `inverse-path` | hand | Organization's `[ sh:inversePath ex:worksFor ]` reference field (`^…worksFor`, decision 7.4) beside Person's forward `worksFor`; a sequence path `( ex:ceo ex:name )` that is view only: a read-only field with a `ReadOnlyField` entry (decision 7.4) |
| `conflict-min-over-max` | hand | two property shapes on one path, `sh:minCount 2` and `sh:maxCount 1`: one `unsatisfiable` field and a build error |
| `union-or-xone` | hand | `sh:or` of a datatype and a class (member label from the class's `rdfs:label`), `sh:xone` (exclusive) of a datatype and an `sh:in` enum with `sh:name` labels, a nested `sh:or` flattened |
| `node-xone-variants` | hand | node-level `sh:xone` of two blank member shapes (`FormSpec.variants`, labels from `sh:name`), a common field, a path (`holder`) shared by both variants and kept once per variant |
| `qualified-disjoint` | hand | two `sh:qualifiedValueShape` property shapes on `ex:address`, both `sh:qualifiedValueShapesDisjoint true`: `Field.slots` Primary address (1..1), Billing (0..1), then "other" |
| `qualified-not-disjoint` | hand | the same without the disjoint flag: no slots (validation only, report entry with `reason: not_disjoint`) |
| `qualified-min-over-max` | hand | slot minimums 1 + 1 over the field `sh:maxCount 1`: both slots, no "other", `unsatisfiable`, a `QualifiedMinOverMax` build error |
| `qualified-remainder` | hand | "other" takes the remainder of the field counts (`ex:address` max 3, one 1..1 slot → other 0..2); `ex:flag` with two `sh:hasValue` slots filling `sh:maxCount 2`: no "other" |
| `has-value` | hand | `sh:hasValue` (plan Step 8): fixed IRI, fixed literal, fixed language-tagged literal, repeatable fixed field, two values (value set, not fixed), `sh:not [ sh:hasValue ]` (not fixed) |

The `formol-*` `.ttl` files are irukame output, unmodified except for the `#`
header lines that name the source and the exact `radeau build --emit shacl`
command. Their Dolfin inputs are in `formol-src/<name>/` (the test reads only
top-level files, so that directory is ignored). Source file names are kept
from the origin test, because irukame takes the namespace from the file name
(`First.dlf` gives `http://example.com/FormTest/first#`, `model.dlf` gives
`http://ex.org/P/model#`). The `entry.rs` fixtures are Rust-built `IrConcept`
values with no file name, so they use `model.dlf`. `formol-union-closed` adds
`Green` to `Color` on purpose (the origin has only `Red`), so the enum has two
members.

## Snapshots

`tests/derive_goldens.rs` derives every sample (`derive_for_class_in`, one
spec per class of the `.ir.json`) and compares:

- the full output, capabilities and `Field.shapes` included, with
  `tests/golden/<name>.json`, and the merge conflicts with
  `tests/golden/<name>.conflicts.txt`. These are generated:
  `UPDATE_SNAPSHOTS=1 cargo test -p dolfin-form-ir --features derive --test derive_goldens`,
  then read the diff. Random blank labels are renamed `_:b0`, `_:b1`….
- the same output, minus what the goldens exclude, with the hand-written
  `.ir.json`, key by key. Every known difference is listed in `SPEC_DIFFS`
  with its reason; the test fails on an unlisted one and on a listed one that
  is gone.

To regenerate a `formol-*.ttl`, run the command in its header, then put the
header back.

## Conventions

### 1. File shapes

- `<name>.ir.json` is a JSON array of `FormSpec` (`Vec<FormSpec>`). The crate
  has no top-level list type.
- There is one `FormSpec` per node shape that has `sh:targetClass` and at least one
  `sh:property`. Two such shapes on the same class merge into one `FormSpec`
  (`same-path-two-shapes`). Node shapes with only `sh:in` (closed concepts) or
  with no properties (irukame's `LengthShape`, `AShape`) produce no `FormSpec`.
- Specs are listed in `.ttl` declaration order.
- `<name>.values.json` is a JSON object `{ "<target class IRI>": FieldValues }`.

### 2. Canonical JSON

The types are lenient: every struct is `#[serde(default)]` and there is no
`deny_unknown_fields`. So the test compares the golden's `serde_json::Value`
with the re-serialized value. A golden must therefore:

- omit every value that serde skips at its default: `min_count: 0`, an unbounded
  `max_count`, `inverse: false`, `origin: "asserted"`, empty maps and arrays,
  `value_kind` `unspecified`, `editable: "editable"`, `severity: "violation"`.
- always write `target_class`, `title`, `id`, `path`, `order` (on fields and
  groups, even `0`), `Group.id`, and `EnumMember.iri`.
- contain no unknown keys.

### 3. Ids and IRIs

- `Field.id` is `Path::key()`: the full predicate IRI of `sh:path`, or `^iri`
  for a single `[ sh:inversePath iri ]` (`"inverse": true` on the path). Never
  use a blank-node label. A sequence path key joins its steps with a space
  (an IRI holds none; `/` is in every HTTP IRI). The deriver makes no field of
  a sequence (no sample needs one).
- `target_class`, `shapes[]`, `Group.id`, `class`/`node` constraints, `widget`
  and enum IRIs are full IRIs, never CURIEs.
- `shapes[]` lists the IRIs of the contributing node shapes: own shapes first
  (in `.ttl` order), then the shapes reached through node-level `sh:node`.
  Blank shapes are not listed. This covers `FormSpec.shapes` only:
  `Field.shapes` lists blank property shapes as `_:{path}[k]`.

### 4. Order

- **Fields, own first.** The fields of the spec's own node shapes come first,
  then the fields of each node-level `sh:node` parent, in `shapes[]` order.
  Within each block, fields sort by numeric `sh:order`, ties by path IRI.
  Fields with no `sh:order` come after them, sorted by path IRI. This is a
  primary key, not a tie-break: an own field at `sh:order 5` still comes before a
  parent field at `0`. This matches Formol ("own first").
- **Merge.** Property shapes with the same path in one block (or in own and
  parent shapes) become one field, at the position of the first one. Their
  labels, cardinalities and constraints are merged: max of `sh:minCount`, min
  of the present `sh:maxCount`s, constraints unioned; kind, labels (per
  language, with fallback), group and hints from the first by `sh:order`;
  severity the strictest.
- `Field.order` is the 0-based index in `fields`, and `fields` is written in
  that order. The test checks this.
- **Groups.** Groups that have `sh:order` come first, ranked by it. Groups
  without one follow, ranked by first use (the position of the first field
  that references them). This mirrors `form_spec_from_layout`. `Group.order` is
  the 0-based index, and the test checks it.
- **Class sections** (multi-typed node, `derive_form_for_types`): one group
  per input class with `class_section: true` comes first, in input order, then
  the `sh:PropertyGroup`s. When `Group.class_section` is true, the section
  comes from `Field.group` and `sh:group` comes from `Field.property_group`.

### 5. Labels

- Field `label` (plan decision 3.5), first non-empty source wins:
  `skos:prefLabel` (on the property shape, merged over the one on the
  `sh:path` IRI; the shape wins per language), then `sh:name`, then the local
  name of the path IRI as `{"": local}`. Every field has a label.
- `sh:description` → `description`. The key is the language tag, and
  untagged text uses `""`. Every language is kept; the renderer picks one with
  `pick_label` (user language, `en`, `fr`, untagged, first).
- `placeholder` and `help` never appear, because SHACL has no source for them.
- A group's `rdfs:label` → `Group.label`.
- `FormSpec.label` holds the title in every language: `skos:prefLabel` (on
  the node shape, merged over the one on its `sh:targetClass`), then
  `sh:name`, then `rdfs:label`, then the local name of the target class (or
  of the shape IRI). `title` is `pick_label(label, "")`: untagged first, then
  `en`, `fr`, any tag. A golden omits `label` when it is just `{"": title}`.
- Raft's SHACL has no `skos:prefLabel` triples (only the prefix). Labels on
  property IRIs need the ontology graph merged into the shapes graph by the
  caller.

### 6. Value kind and constraints

Value kind and constraints are mapped independently: each typed facet becomes
its typed constraint whatever the value kind is.

**a. Value kind.** The first rule that matches wins.

1. **Named `sh:node <Shape>`** on the field → `nested`, with the spec of that
   shape (`shapes: [<Shape>]`, its title and fields).
2. **`rdf:List` element node.** A blank `sh:node` whose only property has the
   path `( [sh:zeroOrMorePath rdf:rest] rdf:first )` (irukame's `list of T`):
   the field keeps its predicate path and takes the value kind of the inner
   property body, using these same rules. List-ness is lost (gap 6).
3. **Owned blank `sh:node`** that has `sh:property` entries → `nested`. The
   nested spec's `target_class` is the field's `sh:class`, its title is that
   class's local name, and it has no `shapes`.
4. **Blank `sh:node` with only `sh:sparql`** (irukame's quantity/dimension
   check) → no value kind (`unspecified`). See `sh:sparql` below for its constraint.
5. **Closed concept.** `sh:class C`, where the file has a node shape that
   targets C and carries `sh:in (m1 m2 …)` → `enum` with one member per list
   item, in list order. Member IRIs are copied from that `sh:in` list (irukame's
   `enum_member_iri`, for example `Color_Red`), never re-cased.
6. `sh:in` → `enum`, one member per list item: an IRI item fills `iri`, any
   other item (literal) is kept in `term` with `iri: ""`.
7. `sh:datatype D` → `literal{D}`.
8. `sh:class C` → `reference{C}`.
9. `sh:or` / `sh:xone` → `union` of the members' kinds in list order
   (`sh:datatype` → literal, `sh:class` → reference, `sh:in` → enum),
   `"exclusive": true` for `sh:xone`. When a shape has both operators, `sh:or`
   wins. A member that is itself a non-exclusive union inside an `sh:or` is
   flattened into the list (a `sh:name` on that wrapper is dropped); a nested
   union inside `sh:xone`, or a union with the other operator, is not
   flattened (xone is not associative) and the field degrades. `labels` is
   parallel to `kinds`: the member's `sh:name`, else the `rdfs:label` of its
   `sh:class` (no local-name fallback); omitted when every entry is empty. One
   remaining member collapses to its kind. irukame's `float` (`xsd:double` or
   `xsd:float`) stays a union of two literals. A check-only member
   (`sh:node [sh:sparql …]`) is dropped only when every other member is an xsd
   duration-family literal (irukame's `duration`). Anywhere else (`string or
   Length`), for any other member (an owned `sh:node` with properties, a member
   with no kind) or an empty list, the field degrades (decision 2.3):
   `unspecified`, `editable: "read_only"`, and a `ReadOnlyField` entry on
   `sh:or` / `sh:xone`.

`EnumMember.label` is filled only when the `.ttl` gives `rdfs:label` for the
member (gap 11).

**b. Typed constraints.** These never become `other`. Bounds keep the lexical
form as written in Turtle: `0`, `0.0`, and `"2000-01-01"^^xsd:date` →
`"2000-01-01"`.

| SHACL | Constraint |
|---|---|
| `sh:datatype` | `datatype` |
| `sh:pattern` | `pattern` |
| `sh:minLength` / `sh:maxLength` | `min_length` / `max_length` |
| `sh:minInclusive` / `sh:maxInclusive` / `sh:minExclusive` / `sh:maxExclusive` | `min_inclusive` / … (string) |
| `sh:in` (also the closed-concept list from rule a5) | `in` (terms) |
| `sh:hasValue` | `has_value` |
| `sh:class` | `class` |
| named `sh:node` | `node` |

A blank `sh:node` gives no `node` constraint. `sh:or` gives no constraint
(there is no variant for it).

**c. `other` constraints** are for constraint predicates with no typed variant.
`kind` is the snake_case local name, and `json` is raw JSON text:

- `sh:flags "i"` → `{"other":{"kind":"flags","json":"\"i\""}}`
- `sh:languageIn ("en" "fr")` → kind `language_in`, json `["en","fr"]`
- `sh:uniqueLang true` → kind `unique_lang`, json `true`
- `sh:sparql` → kind `sparql`, json `{"message":"…"}`. Only the `sh:message` is
  kept, not the select text; without a message, json is `{}`. For a field this
  includes the `sh:sparql` inside a blank quantity node, or inside a list
  element node.
- `sh:qualified*` and any other constraint predicate.

**d. Field flags.**

- `sh:minCount` / `sh:maxCount` → `min_count` / `max_count`.
- `sh:severity` → `severity`.
- `dash:readOnly true` → `editable: "read_only"`.
- Exactly one distinct `sh:hasValue` on a path → `editable: "read_only"`
  (`FormSpec::fixed_value`); two different values stay editable.
- `ex:computed true` → `editable: "computed"`. This is an example-namespace
  flag used only by the hand-written `crm` sample, not SHACL (gap 14).

**e. Read and dropped.** These are never written as `other`:

- `sh:path`, `sh:name`, `sh:description`, `sh:group`, `sh:order`, `rdfs:label`
  and `dash:editor` (→ `widget`) are consumed by the rules above.
- `dash:viewer` → `viewer` and `dash:singleLine` → `single_line`, raw.
- `sh:defaultValue` → `Field.default_value` (every object, sorted; blank nodes dropped).
- `sh:qualifiedValueShape` with every sibling `sh:qualifiedValueShapesDisjoint
  true` → `Field.slots`: one slot per qualified shape (`shape`, `label` from
  its `skos:prefLabel` / `sh:name` / local name, `min_count` / `max_count`
  from `sh:qualifiedMinCount` / `sh:qualifiedMaxCount`, its own
  `constraints`, `siblings`), ordered by the qualified shape's `sh:order`,
  then an "other" slot (no `shape`, label `{"en":"Other","fr":"Autre"}`)
  holding the remainder of the field counts when there is room. The field's
  `min_count` / `max_count` / `constraints` are unchanged. Else nothing
  (report only).

**f. Constraint array order** follows the declaration order of the
`Constraint` enum in `rust/dolfin-form-ir/src/lib.rs`, then `other` entries in
`.ttl` order. Serde keeps array order, so the test cannot check this: review it
by hand.

**g. Node level.** A node-level `sh:node <Parent>` is only flattened into
`fields` and `shapes[]` (convention 4); it is never written as a constraint.
A node-level `sh:sparql` → `other` `sparql` in `FormSpec.constraints`.
A node-level `sh:rule` is dropped (gap 12).

### 7. Widget

`widget` is the `dash:editor` IRI exactly as given. Without one, `widget` is
omitted; it is never inferred.

### 8. Formol rows

The Formol → Form IR mapping is the table in the doc header of
`rust/dolfin-form-ir/src/lib.rs`. These files show each row:

| Formol | Shown in |
|---|---|
| `FieldValue::Text` | `formol-union-closed.values.json` `tags`, `crm…values.json` `givenName` |
| `FieldValue::Bool` | `formol-union-closed.values.json` `active` |
| `FieldValue::Quantity` | `formol-quantity.values.json` `d` |
| `FieldValue::List` | `formol-quantity.values.json` `ds`, `formol-union-closed.values.json` `tags` |
| `RefChoice::Unset` | `crm…values.json` `role: []` |
| `RefChoice::Existing` / `Manual` | `formol-union-closed.values.json` `friend`, `color` |
| `RefChoice::New` | `formol-union-closed.values.json` `owner` (draft of `B`), `crm…values.json` `worksFor` |
| closed concept (`IrVariant`) | `formol-union-closed.ir.json` `color` (rule 6a5) |
| `A or B` (`class_union_picker.rs`) | `formol-union-closed.ir.json` `owner` |
| nested subform (`nested_block.rs`) | `nested-node`, `crm` `homeAddress`/`hasAddress` (hand-written only, gap 10) |
| inferred / default values | `crm…values.json` `fullName` (inferred), `status` (default) |

### 9. Unset

`"<field id>": []` in a values file is `RefChoice::Unset`. `Existing` and
`Manual` are the same IRI `term`, with no flag to tell them apart.

## Differences between irukame output and the plan's expectations

These were found when the `formol-*` files were generated. The `.ttl` is the
authority.

- The namespace is `<package IRI>/<file stem>#`, not `<package IRI>#`.
- `#@form widget email` is emitted as `dash:TextFieldEditor` (DASH has no
  email editor, and irukame does not emit `ui_gap`), so the golden widget
  is `TextFieldEditor`. The placeholder, row and col are not emitted (gap 9).
- `has ds: list of Length` gets `sh:maxCount 1`, because the field holds a
  single `rdf:List` node.
- `has d: Length` (no cardinality keyword) gets `sh:minCount 1` and no
  `sh:maxCount`. `has name: string` in `Organization` gets the same.
- `optional` gives no `sh:minCount` and no `sh:maxCount` (`0..*`).
- irukame emits a `sh:PropertyGroup` only for `#@form group`; only
  `formol-form-hints` has one.

## Gaps

These are things the types cannot express. They are recorded here, not fixed in the crate.

1. `sh:order` is a decimal, but `Field.order` / `Group.order` is a `u32` rank.
2. ~~`FormSpec.title` is one `String`, so a multilingual `rdfs:label` is lost~~
   Closed: `FormSpec.label` keeps every language (`multilang-labels`).
3. ~~No per-field list of contributing property shapes.~~ Closed:
   `Field.shapes` lists them (named IRI, or `_:{path}[k]` for blank ones).
   The goldens omit it.
4. ~~`EnumMember` holds only an IRI.~~ Closed: `EnumMember.term` holds a
   literal member (`enum-in`).
5. There is no quantity or dimension `ValueKind`. A quantity field is
   `unspecified` + `other` `sparql`, and the unit travels as the value's datatype.
6. The `rdf:List` path (`zeroOrMorePath`) has no `Path` variant, so list-ness
   is lost.
7. ~~`dash:viewer` and `dash:singleLine` are not modelled.~~ Closed:
   `Field.viewer` / `Field.single_line`.
8. ~~`sh:defaultValue` has no place in `FormSpec`.~~ Closed:
   `Field.default_value`.
9. irukame's SHACL has no placeholder, row/col layout or display property, so
   the formol goldens have none.
10. irukame never emits an owned nested `sh:node` for a concept-typed field.
    Formol's nested subform is a reference with inline create, which is a
    `draft` value.
11. Enum member labels are not in the shapes graph unless the `.ttl` gives
    `rdfs:label` for the member.
12. A node-level `sh:rule` has no IR slot.
13. irukame groups have no `sh:order`. Group rank by first use is a deriver
    choice, not a SHACL fact.
14. `Computed` editability has no SHACL source. The hand-written `fullName`
    uses `ex:computed`, and a deriver needs its own rule.
15. A `sh:or` member that is a `sh:node [sh:sparql]` (irukame `duration`)
    has no `ValueKind`; it is dropped from `union.kinds` only in the duration
    case (rule 6a9); elsewhere the field degrades.
16. `sh:not` is not turned into a typed constraint; it is reported
    `ValidatedOnly`. A `sh:hasValue` inside it is never read.
