//! Japanese line-breaking rules (kinsoku shori) for text set in columns or lines of fixed cells.
//!
//! The character classes follow the W3C's *Requirements for Japanese Text Layout* (JLReq, §3.1.7
//! and Appendix A): a line or column may not start with a closing bracket, a hyphen, dividing
//! punctuation, a middle dot, a full stop, a comma, an iteration mark, the prolonged sound mark or
//! a small kana (classes cl-02 to cl-07 and cl-09 to cl-11), may not end with an opening bracket
//! (cl-01), and two inseparable characters (cl-08, `…` and `‥`, and the doubled dash) stay
//! together. When a line is full, the break moves back to the nearest place these rules allow
//! (push-out, *oidashi*); the line is left short rather than spaced out, and punctuation is never
//! hung past its end (*burasage*) or squeezed in (*oikomi*).

use unicode_bidi::{BidiClass, bidi_class};

/// A character that may not start a line (JLReq cl-02 to cl-07, cl-09 to cl-11), in full and
/// half width.
pub fn no_line_start(c: char) -> bool {
    // cl-02 closing brackets; cl-03 hyphens; cl-04 dividing punctuation; cl-05 middle dots;
    // cl-06 full stops; cl-07 commas; cl-09 iteration marks; cl-10 the prolonged sound mark.
    const CLASSES: &str =
        concat!(")]}’”〉》」』】〕〗〙〟）］｝｣»｠〛", "‐゠–〜～", "?!‼⁇⁈⁉？！", "・:;：；･", "。.．｡", "、,，､", "ヽヾゝゞ々〻", "ーｰ",);
    // cl-11 small kana.
    const SMALL_KANA: &str = "ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶ";
    CLASSES.contains(c) || SMALL_KANA.contains(c) || matches!(c, 'ㇰ'..='ㇿ' | 'ｧ'..='ｯ')
}

/// A character that may not end a line (JLReq cl-01 opening brackets), in full and half width.
pub fn no_line_end(c: char) -> bool {
    "([{‘“〈《「『【〔〖〘〝（［｛｢«｟〚".contains(c)
}

/// Two of these in a row stay on one line (JLReq cl-08, and the doubled dash used as a long one).
fn inseparable(c: char) -> bool {
    matches!(c, '…' | '‥' | '—' | '―' | '〳' | '〴' | '〵')
}

/// A character that belongs to the one before it: a combining mark (Unicode bidi class NSM,
/// which also takes the combining kana voicing marks and variation selectors) or a joiner.
fn joins_previous(c: char) -> bool {
    matches!(bidi_class(c), BidiClass::NSM) || matches!(c, '\u{200C}' | '\u{200D}')
}

/// Whether a line may break between `before` and `after`.
pub fn may_break(before: char, after: char) -> bool {
    !(no_line_start(after) || no_line_end(before) || joins_previous(after) || (before == after && inseparable(after)))
}

/// Where to break a line of units `start..` that overflows when unit `at` is added: the last
/// index in `start + 1 ..= at` before which `may_break_before` allows a break, or `at` itself when
/// no such index exists (a line that the rules can't break anywhere is broken where it is full).
/// The result is always greater than `start` when `at` is, so a caller breaking there always
/// makes progress.
pub fn break_before(start: usize, at: usize, may_break_before: impl Fn(usize) -> bool) -> usize {
    (start.saturating_add(1)..=at).rev().find(|k| may_break_before(*k)).unwrap_or(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_of_each_class() {
        // Closing brackets, full stops, commas, small kana and the prolonged sound mark don't
        // start a line; opening brackets don't end one.
        for c in ['」', '）', '。', '、', 'ょ', 'ッ', 'ー', '々', '・', '！', '．', 'ｯ'] {
            assert!(!may_break('あ', c), "{c} starts a line");
        }
        for c in ['「', '（', '『', '【', '“'] {
            assert!(!may_break(c, 'あ'), "{c} ends a line");
        }
        // Ordinary kana and ideographs break anywhere, an opening bracket may start a line and a
        // closing one end it.
        for (a, b) in [('日', '本'), ('あ', 'い'), ('ア', 'カ'), ('。', '「'), ('」', '日'), ('A', '日')] {
            assert!(may_break(a, b), "{a}{b}");
        }
        // An ellipsis of two stays together, a single one doesn't bind.
        assert!(!may_break('…', '…') && !may_break('―', '―'));
        assert!(may_break('…', 'あ'));
        // A combining voicing mark or a variation selector stays on its letter.
        assert!(!may_break('か', '\u{3099}') && !may_break('葛', '\u{FE00}') && !may_break('a', '\u{301}'));
    }

    #[test]
    fn breaking_moves_back_to_an_allowed_place() {
        // "日本語。": full at 。 (index 3); 。 can't start a line, so 語 goes with it.
        let text: Vec<char> = "日本語。".chars().collect();
        let allowed = |k: usize| match (k.checked_sub(1).and_then(|p| text.get(p)), text.get(k)) {
            (Some(a), Some(b)) => may_break(*a, *b),
            _ => true,
        };
        assert_eq!(break_before(0, 3, allowed), 2);
        // Nowhere allowed: broken where it is full, never at the start.
        assert_eq!(break_before(0, 3, |_| false), 3);
        assert_eq!(break_before(5, 6, |_| false), 6);
        assert_eq!(break_before(usize::MAX, usize::MAX, |_| true), usize::MAX);
    }
}
