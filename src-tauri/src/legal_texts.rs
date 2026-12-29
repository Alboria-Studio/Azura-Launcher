//! Alboria's terms and privacy notice: whether the ones the service names are newer than the last this
//! computer showed, so that the interface announces the change (`noticeScreen.js`).
//!
//! What was shown is kept in `launcher.toml`, for the computer and not for an account. It is apart from
//! the notice of what is sent of the account's progress (`settings.rs`, `progress_told`): one never
//! counts as the other.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Document {
    Terms,
    Privacy,
}

impl Document {
    pub const ALL: [Self; 2] = [Self::Terms, Self::Privacy];

    /// Its name in the service's answer, and its page on the website.
    pub fn name(self) -> &'static str {
        match self {
            Self::Terms => "terms",
            Self::Privacy => "privacy",
        }
    }
}

/// A text of the service: its version, which is the date it was published, and the date it starts to
/// apply, the same or later. Both are `YYYY-MM-DD`, so they compare as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Text {
    pub document: Document,
    pub version: String,
    pub applies_from: String,
}

/// Whether `text` is a date as the service writes them.
pub fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    let number = |range: std::ops::Range<usize>| text.get(range).and_then(|part| part.parse::<u32>().ok());
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, byte)| if i == 4 || i == 7 { *byte == b'-' } else { byte.is_ascii_digit() })
        && number(5..7).is_some_and(|month| (1..=12).contains(&month))
        && number(8..10).is_some_and(|day| (1..=31).contains(&day))
}

/// The texts in the service's `answer` about itself (`/v1/status`). This is the only place that knows
/// where they are. One that is missing or not understood is left out, and nothing is shown for it.
pub fn texts_in(answer: &Value) -> Vec<Text> {
    let date = |document: Document, key: &str| {
        let date = answer.get("texts")?.get(document.name())?.get(key)?.as_str()?;
        is_date(date).then(|| date.to_owned())
    };
    Document::ALL
        .into_iter()
        .filter_map(|document| Some(Text { document, version: date(document, "version")?, applies_from: date(document, "applies_from")? }))
        .collect()
}

/// Those of `texts` that are newer than the last one shown, which `shown` gives.
pub fn not_shown(texts: Vec<Text>, shown: impl Fn(Document) -> Option<String>) -> Vec<Text> {
    texts.into_iter().filter(|text| shown(text.document).is_none_or(|last| last < text.version)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A made-up answer of the service.
    fn answer(terms: &str, privacy: &str) -> Value {
        json!({ "status": "ok", "texts": {
            "terms": { "version": terms, "applies_from": "2027-02-01" },
            "privacy": { "version": privacy, "applies_from": privacy },
        } })
    }

    #[test]
    fn reads_the_texts_and_leaves_out_what_it_does_not_understand() {
        let texts = texts_in(&answer("2027-01-02", "2026-12-23"));
        assert_eq!(texts.len(), 2);
        assert_eq!((texts[0].document, texts[0].applies_from.as_str()), (Document::Terms, "2027-02-01"));
        for bad in ["", "soon", "2027-1-2", "2027-13-01", "2027-01-00", "2027/01/02", "2027-01-02T00:00:00Z", "20é7-01-0"] {
            let texts = texts_in(&answer(bad, "2026-12-23"));
            assert_eq!(texts.iter().map(|text| text.document).collect::<Vec<_>>(), [Document::Privacy], "{bad}");
        }
        for answer in [Value::Null, json!({}), json!({ "texts": null }), json!({ "texts": [] }), json!({ "texts": { "terms": "2027-01-02" } })] {
            assert_eq!(texts_in(&answer), [], "{answer}");
        }
    }

    #[test]
    fn only_a_version_newer_than_the_last_one_shown_is_announced() {
        let new = |terms: Option<&str>, privacy: Option<&str>| {
            let shown = |document| if document == Document::Terms { terms } else { privacy }.map(str::to_owned);
            not_shown(texts_in(&answer("2027-01-02", "2026-12-23")), shown).iter().map(|text| text.document).collect::<Vec<_>>()
        };
        assert_eq!(new(None, None), Document::ALL);
        assert_eq!(new(Some("2027-01-02"), Some("2026-12-23")), []);
        // Each text on its own; and an older one than was shown is no news.
        assert_eq!(new(Some("2026-12-30"), Some("2026-12-23")), [Document::Terms]);
        assert_eq!(new(Some("2027-06-01"), Some("2025-01-01")), [Document::Privacy]);
        // The two are of different days, either one the later.
        for (terms, privacy) in [("2026-12-27", "2026-12-28"), ("2026-12-28", "2026-12-27")] {
            let texts = texts_in(&answer(terms, privacy));
            assert_eq!(texts.iter().map(|text| text.version.as_str()).collect::<Vec<_>>(), [terms, privacy]);
            let shown = |document| Some(if document == Document::Terms { terms } else { "2026-12-23" }.to_owned());
            assert_eq!(not_shown(texts, shown).iter().map(|text| text.document).collect::<Vec<_>>(), [Document::Privacy]);
        }
    }
}
