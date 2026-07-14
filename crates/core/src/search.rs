//! Builds weighted full-text documents from manifest search hints.

use lapidary_plugin_api::manifest::{Kind, SearchWeight};
use lapidary_plugin_api::SearchDoc;
use serde_json::Value;

/// Assembles the weighted search document for an entity's fields from the
/// kind's search-weight hints. Text fields contribute their value; text lists
/// contribute their joined elements; other types are not searchable.
pub fn doc_for(kind: &Kind, fields: &Value) -> SearchDoc {
    let mut doc = SearchDoc::default();
    for field in &kind.fields {
        let bucket = match field.search {
            SearchWeight::None => continue,
            SearchWeight::High => &mut doc.high,
            SearchWeight::Medium => &mut doc.medium,
            SearchWeight::Low => &mut doc.low,
        };
        let text = match &fields[&field.id] {
            Value::String(s) => s.clone(),
            Value::Array(items) => items
                .iter()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            _ => continue,
        };
        if text.is_empty() {
            continue;
        }
        if !bucket.is_empty() {
            bucket.push(' ');
        }
        bucket.push_str(&text);
    }
    doc
}

/// True when no bucket has content.
pub fn is_empty(doc: &SearchDoc) -> bool {
    doc.high.is_empty() && doc.medium.is_empty() && doc.low.is_empty()
}
