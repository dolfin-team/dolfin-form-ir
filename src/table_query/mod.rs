//! Table view (plan §Step 9 item 1, decision 9.1): columns from a [`FormSpec`](crate::FormSpec),
//! sort / filter / paging compiled to SPARQL SELECTs. No I/O, wasm-safe.
mod rows;
mod sparql;
mod types;
pub use rows::{add_chips, add_interval_labels, table_rows};
pub use sparql::{
    enum_member_matches, table_chips_for, table_columns, table_count_for, table_footprint, table_intervals,
    table_select_for, title_field,
};
#[cfg(all(test, feature = "derive"))]
pub(crate) use sparql::table_select;
pub use types::{
    COUNT_VAR, ColumnKind, DATE_PATTERN, DEFAULT_PAGE_SIZE, Dir, FALLBACK_KEY, MAX_CHIPS, MAX_FILTER_LEN,
    MAX_LANG_LEN, MAX_OFFSET, MAX_PAGE_SIZE, NO_COLUMN, TITLE_KEY, TableColumn, TableLabels,
    TablePage, TableQuery, TableQueryError, TableRow, TableValue,
};
