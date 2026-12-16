use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Pagination metadata of a paginated response, sent beside its items.
// `#[serde(flatten)]` it next to a response's `items`/`total_*` fields.
#[messages_common::response_schema_fields]
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
pub struct PageMeta {
    /// Zero-based index of the page returned.
    #[schema(example = 0)]
    pub page: usize,

    /// Maximum number of items per page.
    #[schema(example = 100)]
    pub limit: usize,

    /// Total number of pages available for the current `limit`.
    #[schema(example = 3)]
    pub total_pages: usize,

    /// Number of items actually returned in this page (at most `limit`).
    #[schema(example = 100)]
    pub cursor_size: usize,

    /// `true` if another page follows this one.
    #[schema(example = true)]
    pub has_next_page: bool,

    /// Page number of the next page, or `null` if this is the last page.
    #[serde(default)]
    #[schema(example = 1)]
    pub next_page: Option<usize>,
}

impl PageMeta {
    pub fn new(total: usize, page: usize, limit: usize, cursor_size: usize) -> Self {
        let (total_pages, has_next_page, next_page) = pagination_meta(total, page, limit);
        Self {
            page,
            limit,
            total_pages,
            cursor_size,
            has_next_page,
            next_page,
        }
    }
}

pub fn pagination_meta(total: usize, page: usize, limit: usize) -> (usize, bool, Option<usize>) {
    let total_pages = if total == 0 || limit == 0 {
        0
    } else {
        total.div_ceil(limit)
    };
    let next = page.saturating_add(1);
    let has_next = next < total_pages;
    (total_pages, has_next, has_next.then_some(next))
}
