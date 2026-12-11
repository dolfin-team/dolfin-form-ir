//! Turtle text of a [`Term`]: the one renderer used by Raft's
//! `sh:defaultValue`, the merge-conflict messages and the tests.

use dolfin_ir::escape::turtle_string;

use crate::{Term, rdf, xsd};

/// `<iri>`, `_:id`, `"v"@lang`, `xsd:string` / `rdf:langString` as `"v"`,
/// another `xsd:` type as `"v"^^xsd:local`, else `"v"^^<dt>`. Values are
/// escaped ([`turtle_string`]).
pub fn term_turtle(t: &Term) -> String {
    match t {
        Term::Iri { value } => format!("<{value}>"),
        Term::BlankNode { id } => format!("_:{id}"),
        Term::Literal { value, lang: Some(l), .. } => format!("\"{}\"@{l}", turtle_string(value)),
        Term::Literal { value, datatype, .. } => {
            let v = turtle_string(value);
            match datatype.strip_prefix(xsd::NS) {
                Some("string") => format!("\"{v}\""),
                Some(local) => format!("\"{v}\"^^xsd:{local}"),
                None if datatype == rdf::LANG_STRING => format!("\"{v}\""),
                None => format!("\"{v}\"^^<{datatype}>"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_each_kind() {
        let x = |l: &str| format!("{}{l}", xsd::NS);
        assert_eq!(term_turtle(&Term::iri("http://e/i")), "<http://e/i>");
        assert_eq!(term_turtle(&Term::literal("A \"q\"", x("string"))), r#""A \"q\"""#);
        assert_eq!(term_turtle(&Term::literal("5", x("integer"))), r#""5"^^xsd:integer"#);
        assert_eq!(
            term_turtle(&Term::literal("2", "http://qudt.org/vocab/unit/M")),
            r#""2"^^<http://qudt.org/vocab/unit/M>"#
        );
        assert_eq!(term_turtle(&Term::lang_literal("v", "fr")), r#""v"@fr"#);
    }
}
