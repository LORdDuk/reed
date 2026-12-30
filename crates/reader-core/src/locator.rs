//! Reading continuity across changes to a book's section order.
use crate::ReadingPosition;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct ParagraphLocator {
    pub section_id: Option<String>,
    pub exact: String,
    pub prefix: String,
    pub suffix: String,
    pub offset_ratio: f64,
    pub book_ratio: f64,
}

pub(crate) fn valid_id(id: &str) -> Option<String> {
    (!id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)).then(|| id.to_owned())
}

fn ratio(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0., 1.)
    } else {
        0.
    }
}

impl ParagraphLocator {
    pub(crate) fn sanitize(mut self) -> Option<Self> {
        self.section_id = self.section_id.as_deref().and_then(valid_id);
        self.exact = compact(&self.exact).chars().take(160).collect();
        self.prefix = compact(&self.prefix).chars().take(64).collect();
        self.suffix = compact(&self.suffix).chars().take(64).collect();
        self.offset_ratio = ratio(self.offset_ratio);
        self.book_ratio = ratio(self.book_ratio);
        (!self.exact.is_empty() || self.section_id.is_some()).then_some(self)
    }
}

fn compact(text: &str) -> String {
    let mut compact = String::new();
    for word in text.split_whitespace() {
        if !compact.is_empty() {
            compact.push(' ');
        }
        compact.push_str(word);
    }
    compact
}

pub(crate) fn section_id(seed: &str) -> String {
    crate::annotations::sha256_hex(seed.as_bytes())[..32].to_string()
}

/// Only a unique match can move the reader to a different chapter.
pub(crate) fn find_content<'a>(
    locator: &ParagraphLocator,
    sections: impl Iterator<Item = (usize, &'a str)>,
) -> Option<usize> {
    if locator.exact.is_empty() {
        return None;
    }
    let mut best = None;
    let mut tied = false;
    let mut score = 0;
    for (idx, text) in sections {
        let text = compact(text);
        for (start, _) in text.match_indices(&locator.exact) {
            let before = text[..start].trim_end();
            let after = text[start + locator.exact.len()..].trim_start();
            let rank = usize::from(!locator.prefix.is_empty() && before.ends_with(&locator.prefix))
                + usize::from(!locator.suffix.is_empty() && after.starts_with(&locator.suffix));
            if best.is_none() || rank > score {
                score = rank;
                best = Some(idx);
                tied = false;
            } else if rank == score && best != Some(idx) {
                tied = true;
            }
        }
    }
    best.filter(|_| !tied)
}

pub(crate) fn restore_section(
    ids: &[String],
    requested: Option<usize>,
    position: Option<&ReadingPosition>,
    lookup: impl FnOnce(&ParagraphLocator) -> Option<usize>,
) -> usize {
    let last = ids.len().saturating_sub(1);
    let Some(locator) = position.and_then(|p| p.locator.as_deref()) else {
        return requested.unwrap_or(0).min(last);
    };
    if let Some(id) = &locator.section_id {
        let mut matches = ids.iter().enumerate().filter(|(_, key)| *key == id);
        if let Some((idx, _)) = matches.next() {
            if matches.next().is_none() {
                return idx;
            }
        }
    }
    if let Some(idx) = lookup(locator).filter(|idx| *idx < ids.len()) {
        return idx;
    }
    requested.filter(|idx| *idx < ids.len()).unwrap_or_else(|| {
        ((ratio(locator.book_ratio) * ids.len() as f64).floor() as usize).min(last)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::sanitize_reading_position;

    #[test]
    fn legacy_position_round_trips_and_new_quotes_are_bounded() {
        let old = serde_json::json!({"scrollTop":12.0,"scrollRatio":0.5,"activeHeadingId":null,"updatedAt":1});
        let mut pos: ReadingPosition = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&pos).unwrap(), old);
        pos.locator = Some(Box::new(ParagraphLocator {
            exact: "长".repeat(500),
            prefix: "前".repeat(90),
            suffix: "后".repeat(90),
            book_ratio: f64::INFINITY,
            offset_ratio: 2.0,
            section_id: Some("bad\nkey".into()),
        }));
        let saved = sanitize_reading_position(pos);
        let decoded: ReadingPosition =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(decoded, saved);
        let loc = decoded.locator.unwrap();
        assert_eq!(loc.exact.chars().count(), 160);
        assert_eq!(loc.prefix.chars().count(), 64);
        assert_eq!(loc.suffix.chars().count(), 64);
        assert_eq!(
            (loc.book_ratio, loc.offset_ratio, loc.section_id),
            (0., 1., None)
        );
    }

    #[test]
    fn repeated_sections_need_unique_context_then_fall_back_to_index_or_book_ratio() {
        let ids = vec!["repeat".into(), "unique".into(), "repeat".into()];
        let pos: ReadingPosition = serde_json::from_value(serde_json::json!({
            "scrollTop": 0, "scrollRatio": 0.9, "updatedAt": 1,
            "locator": {"sectionId": "repeat", "exact": "目标", "prefix":"前段", "suffix":"后段", "bookRatio":0.5}
        })).unwrap();
        let lookup = |loc: &ParagraphLocator| {
            find_content(loc, [(0, "前段 目标"), (2, "前段\n目标\n后段")].into_iter())
        };
        assert_eq!(restore_section(&ids, Some(0), Some(&pos), lookup), 2);
        let tied =
            |loc: &ParagraphLocator| find_content(loc, [(0, "目标"), (2, "目标")].into_iter());
        assert_eq!(restore_section(&ids, Some(0), Some(&pos), tied), 0);
        assert_eq!(restore_section(&ids, Some(9), Some(&pos), tied), 1);
        assert_eq!(restore_section(&ids, None, Some(&pos), tied), 1);
    }
}
