//! Table view types: query, columns, rows, errors.
use crate::load_query::LoadQueryError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Page size when [`TableQuery::limit`] is 0.
pub const DEFAULT_PAGE_SIZE: u32 = 25;
pub const MAX_PAGE_SIZE: u32 = 100;
pub const MAX_OFFSET: u32 = 1_000_000;
/// Max chars of one filter value.
pub const MAX_FILTER_LEN: usize = 200;
/// Max rows of one chips query ([`crate::table_chips_for`]); reaching it means truncated.
pub const MAX_CHIPS: u32 = 2_000;
/// Max length of an accepted language tag (Formol `accept_lang`).
pub const MAX_LANG_LEN: usize = 16;
/// Variable bound by [`crate::table_count_for`]; callers read the count row with it.
pub const COUNT_VAR: &str = "n";
/// Reserved column key of the row title (sort and filter).
pub const TITLE_KEY: &str = "title";
/// Key for a field whose id has an empty local name.
pub const FALLBACK_KEY: &str = "col";
/// `d` = ASCII digit, any other char is literal; checked char by char, no regex.
pub const DATE_PATTERN: &str = "dddd-dd-dd";
/// `column` of a `BadValue` that is not about one column.
pub const NO_COLUMN: &str = "";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    Asc,
    Desc,
}

/// What a column holds; decides the filter it accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnKind {
    Text,
    Number,
    Temporal,
    Bool,
    Enum,
    Reference,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableColumn {
    /// Unique among the columns, never [`TITLE_KEY`].
    pub key: String,
    /// Index in `spec.fields`.
    pub field: usize,
    pub kind: ColumnKind,
    /// Not `sh:maxCount 1`: cells come from [`crate::table_chips_for`], no sort or filter.
    pub multi: bool,
}

/// What the user asks of a table. Keys select a column, values are data.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TableQuery {
    pub sort: Option<(String, Dir)>,
    /// (column key or [`TITLE_KEY`], value); an empty value is ignored.
    pub filters: Vec<(String, String)>,
    pub limit: u32,
    pub offset: u32,
}

impl TableQuery {
    /// limit 0 => [`DEFAULT_PAGE_SIZE`], else clamp(1, [`MAX_PAGE_SIZE`]); offset <= [`MAX_OFFSET`].
    pub fn clamped(self) -> Self {
        let limit = if self.limit == 0 { DEFAULT_PAGE_SIZE } else { self.limit.clamp(1, MAX_PAGE_SIZE) };
        Self { limit, offset: self.offset.min(MAX_OFFSET), ..self }
    }

    /// Direction a click on column `key` leads to: Asc, unless `key` is already
    /// sorted Asc. The one sort toggle: the table widget and its host both call it.
    pub fn next_sort_dir(&self, key: &str) -> Dir {
        match &self.sort {
            Some((k, Dir::Asc)) if k == key => Dir::Desc,
            _ => Dir::Asc,
        }
    }
}

/// Label sources, chosen by the caller (not user input; IRIs still checked).
#[derive(Debug, Clone, Default)]
pub struct TableLabels {
    /// Title predicate when the spec has no `display_property`.
    pub title: Option<String>,
    /// Preferred language tag; empty = untagged first.
    pub lang: String,
    /// Display predicate per reference column; key = index in `spec.fields` (`TableColumn::field`).
    pub refs: BTreeMap<usize, String>,
    /// Leave out the `skos:prefLabel` / `rdfs:label` title tiers (the user may
    /// not see one of them); the title is then only the title predicate's.
    pub skip_label_tiers: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TableValue {
    pub value: String,
    /// `None` for an IRI.
    pub datatype: Option<String>,
    /// Display label of a referenced IRI.
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TableRow {
    pub subject: String,
    pub title: String,
    /// One Vec per column, same order as `table_columns`.
    pub cells: Vec<Vec<TableValue>>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TablePage {
    pub rows: Vec<TableRow>,
    pub total: u64,
    pub chips_truncated: bool,
    /// Data version read before the page's queries (a later write arrives as a live event).
    #[serde(default)]
    pub version: u64,
    /// What the page's queries read ([`crate::table_footprint`], `any` set by the server).
    #[serde(default)]
    pub footprint: crate::live::Footprint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableQueryError {
    InvalidIri { iri: String, reason: String },
    UnknownColumn(String),
    NotFilterable(String),
    NotSortable(String),
    BadValue { column: String, reason: String },
}

/// Names the bad key, never the query text.
impl fmt::Display for TableQueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidIri { iri, reason } => write!(f, "invalid IRI {iri:?}: {reason}"),
            Self::UnknownColumn(k) => write!(f, "unknown column {k:?}"),
            Self::NotFilterable(k) => write!(f, "column {k:?} cannot be filtered"),
            Self::NotSortable(k) => write!(f, "column {k:?} cannot be sorted"),
            Self::BadValue { column, reason } => write!(f, "bad value for column {column:?}: {reason}"),
        }
    }
}

impl std::error::Error for TableQueryError {}

impl From<LoadQueryError> for TableQueryError {
    fn from(e: LoadQueryError) -> Self {
        match e {
            LoadQueryError::InvalidIri { iri, reason } => Self::InvalidIri { iri, reason },
            LoadQueryError::TooDeep => Self::BadValue { column: NO_COLUMN.into(), reason: e.to_string() },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_query_json_round_trip() {
        let q = TableQuery {
            sort: Some(("name".into(), Dir::Desc)),
            filters: vec![("age".into(), "3".into())],
            limit: 10,
            offset: 20,
        };
        let j = serde_json::to_string(&q).unwrap();
        assert!(j.contains("\"desc\""));
        assert_eq!(serde_json::from_str::<TableQuery>(&j).unwrap(), q);
        assert_eq!(serde_json::from_str::<TableQuery>("{}").unwrap(), TableQuery::default());
    }

    #[test]
    fn table_query_clamped() {
        let c = TableQuery { limit: 0, offset: u32::MAX, ..Default::default() }.clamped();
        assert_eq!((c.limit, c.offset), (DEFAULT_PAGE_SIZE, MAX_OFFSET));
        assert_eq!(TableQuery { limit: 9999, ..Default::default() }.clamped().limit, MAX_PAGE_SIZE);
    }
}

#[cfg(test)]
mod next_sort_dir_tests {
    use super::*;

    fn sorted(k: &str, d: Dir) -> TableQuery {
        TableQuery { sort: Some((k.into(), d)), ..Default::default() }
    }

    #[test]
    fn next_sort_dir_toggles() {
        assert_eq!(TableQuery::default().next_sort_dir("title"), Dir::Asc);
        assert_eq!(sorted("title", Dir::Asc).next_sort_dir("title"), Dir::Desc);
        assert_eq!(sorted("title", Dir::Desc).next_sort_dir("title"), Dir::Asc);
        assert_eq!(sorted("title", Dir::Asc).next_sort_dir("age"), Dir::Asc);
    }
}
