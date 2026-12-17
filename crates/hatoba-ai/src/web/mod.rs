mod fetch;
mod native;
mod search;
mod text;

pub use fetch::{
    FetchResult, MAX_FETCH_CHARS, PagePart, clear_fetch_cache, fetch_url, format_fetch_result,
};
pub use native::{NativeResults, NativeSearch, format_native_results, native_search, turned_away};
pub use search::{SearchConfig, SearchKind, SearchResult, format_search_results, web_search};
