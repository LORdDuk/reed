use serde::Deserialize;
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Source {
    pub book_source_name: String,
    pub book_source_url: String,
    pub search_url: String,
    pub rule_search: Search,
    pub rule_book_info: Info,
    pub rule_toc: Toc,
    pub rule_content: Content,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Search {
    pub book_list: String,
    pub name: String,
    pub author: String,
    pub book_url: String,
    pub cover_url: String,
    pub next_search_url: String,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Info {
    pub toc_url: String,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Toc {
    pub chapter_list: String,
    pub chapter_name: String,
    pub chapter_url: String,
    pub next_toc_url: String,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Content {
    pub content: String,
    pub next_content_url: String,
}
