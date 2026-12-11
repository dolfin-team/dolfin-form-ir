//! The `canSee` guard (Step 10 item 1) run on Oxigraph, Agrafe's engine: its
//! safety rests on `VALUES` and variable predicates inside nested `NOT
//! EXISTS`, which string tests cannot prove.

use dolfin_form_ir::{load_query_for, Field, FormSpec, Path, ValueKind};
use dolfin_ir::access::{access, fixture, Access, AccessContract, AuthContext};
use dolfin_ir::instance_query::{instance_lookup_query, instance_page_query};
use oxigraph::io::RdfFormat;
use oxigraph::sparql::{QueryResults, SparqlEvaluator};
use oxigraph::store::Store;

const PFX: &str = "@prefix ex: <http://ex.org/> . @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .\n";
const LABEL: &str = "http://www.w3.org/2000/01/rdf-schema#label";
const TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const DATA: &str = r#"
  ex:A a ex:Par ; ex:canSee <urn:user:a> ; rdfs:label "A" ; ex:x "ax" .
  ex:B a ex:Par ; rdfs:label "B" ; ex:x "bx" .
  ex:S1 a ex:Sub ; ex:canSee <urn:user:a> .
  ex:S2 a ex:Sub .
  ex:M a ex:Par, ex:Free .
  ex:F a ex:Free .
  ex:root a ex:Free ; ex:n ex:B ; ex:r ex:B ; ex:u ex:B .
"#;
const GRANT_B: &str = "ex:B ex:canSee <urn:user:a> .";

fn store(extra: &str) -> Store {
    let st = Store::new().unwrap();
    st.load_from_reader(RdfFormat::Turtle, format!("{PFX}{DATA}{extra}").as_bytes()).unwrap();
    st
}

fn with_access<R>(f: impl FnOnce(&Access) -> R) -> R {
    let c = AccessContract::from_ir(&fixture::ir());
    let u = AuthContext::new("urn:user:a").unwrap();
    f(&access(&c, Some(&u)).unwrap())
}

fn instances(st: &Store, q: &str) -> Vec<String> {
    let QueryResults::Solutions(sol) = SparqlEvaluator::new().parse_query(q).unwrap().on_store(st).execute().unwrap() else {
        panic!("not a SELECT")
    };
    let mut out: Vec<String> = sol.map(|s| s.unwrap().get("instance").unwrap().to_string()).collect();
    out.sort();
    out
}

fn triples(st: &Store, q: &str) -> Vec<String> {
    let QueryResults::Graph(g) = SparqlEvaluator::new().parse_query(q).unwrap().on_store(st).execute().unwrap() else {
        panic!("not a CONSTRUCT")
    };
    g.map(|t| t.unwrap().to_string()).collect()
}

fn ex(n: &str) -> String {
    format!("<http://ex.org/{n}>")
}

fn page(st: &Store, classes: &[&str]) -> Vec<String> {
    let cls: Vec<String> = classes.iter().map(|c| format!("http://ex.org/{c}")).collect();
    with_access(|a| instances(st, &instance_page_query(&cls, Some(LABEL), "", 0, 50, a)))
}

fn lookup(st: &Store, i: &str) -> Vec<String> {
    let cls = vec!["http://ex.org/Par".to_owned(), "http://ex.org/Sub".to_owned()];
    with_access(|a| instances(st, &instance_lookup_query(&cls, Some(LABEL), &format!("http://ex.org/{i}"), a).unwrap()))
}

#[test]
fn access_engine_picker_filters_ungranted() {
    let st = store("");
    let got = page(&st, &["Par", "Sub"]);
    assert!(got.contains(&ex("A")) && !got.contains(&ex("B")), "{got:?}");
    assert_eq!(lookup(&st, "A"), vec![ex("A")]);
    assert!(lookup(&st, "B").is_empty());
}

#[test]
fn access_engine_subclass_guarded_by_parent() {
    let got = page(&store(""), &["Par", "Sub"]);
    assert!(got.contains(&ex("S1")) && !got.contains(&ex("S2")), "{got:?}");
}

#[test]
fn access_engine_two_types_fail_closed() {
    assert!(!page(&store(""), &["Free"]).contains(&ex("M")));
    assert!(page(&store("ex:M ex:canSee <urn:user:a> ."), &["Free"]).contains(&ex("M")));
}

#[test]
fn access_engine_unguarded_concept_returned() {
    assert_eq!(page(&store(""), &["Free"]), vec![ex("F"), ex("root")]);
}

fn f(id: &str, kind: ValueKind) -> Field {
    Field { id: id.into(), path: Path::Predicate { iri: format!("http://ex.org/{id}"), inverse: false }, value_kind: kind, ..Default::default() }
}

fn spec() -> FormSpec {
    let nested = || ValueKind::Nested {
        spec: Box::new(FormSpec {
            fields: vec![f("x", ValueKind::Literal { datatype: dolfin_form_ir::xsd::STRING.into(), units: Vec::new() })],
            ..Default::default()
        }),
    };
    let reference = || ValueKind::Reference { class: "http://ex.org/Par".into() };
    FormSpec {
        fields: vec![
            f("n", nested()),
            f("r", reference()),
            f("u", ValueKind::Union { kinds: vec![reference(), nested()], exclusive: false, labels: Vec::new() }),
        ],
        ..Default::default()
    }
}

fn load(st: &Store, focus: &str) -> Vec<String> {
    with_access(|a| triples(st, &load_query_for(&spec(), &format!("http://ex.org/{focus}"), &|_| None, a).unwrap()))
}

fn has(g: &[String], s: &str, p: &str, o: &str) -> bool {
    g.contains(&format!("{s} {p} {o}"))
}

#[test]
fn access_engine_load_hidden_focus_empty() {
    assert!(load(&store(""), "B").is_empty());
    assert!(!load(&store(""), "A").is_empty());
}

#[test]
fn access_engine_load_hidden_nested_dropped() {
    let g = load(&store(""), "root");
    assert!(has(&g, &ex("root"), &format!("<{TYPE}>"), &ex("Free")), "{g:?}");
    assert!(!has(&g, &ex("root"), &ex("n"), &ex("B")), "{g:?}");
    assert!(!g.iter().any(|t| t.contains(&ex("x"))), "{g:?}");
}

#[test]
fn access_engine_load_hidden_reference_keeps_link() {
    let g = load(&store(""), "root");
    assert!(has(&g, &ex("root"), &ex("r"), &ex("B")), "{g:?}");
    assert!(!g.iter().any(|t| t.starts_with(&ex("B"))), "type and label of B hidden: {g:?}");
}

#[test]
fn access_engine_load_union_nested_hidden_keeps_reference_arm() {
    let g = load(&store(""), "root");
    assert!(has(&g, &ex("root"), &ex("u"), &ex("B")), "{g:?}");
}

#[test]
fn access_engine_control_with_grant_full_result() {
    let st = store(GRANT_B);
    assert!(page(&st, &["Par"]).contains(&ex("B")));
    assert_eq!(lookup(&st, "B"), vec![ex("B")]);
    let g = load(&st, "root");
    for (s, p, o) in [
        (ex("root"), ex("n"), ex("B")),
        (ex("root"), ex("r"), ex("B")),
        (ex("root"), ex("u"), ex("B")),
        (ex("B"), ex("x"), "\"bx\"".to_owned()),
        (ex("B"), format!("<{TYPE}>"), ex("Par")),
        (ex("B"), format!("<{LABEL}>"), "\"B\"".to_owned()),
    ] {
        assert!(has(&g, &s, &p, &o), "missing {s} {p} {o}: {g:?}");
    }
    assert!(!load(&st, "B").is_empty());
}
