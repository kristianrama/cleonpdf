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
//!
//! Horizontal lines break at spaces, and also between two characters inside a run without
//! spaces when either is Chinese, Japanese or a full-width form ([`wide`]), as these scripts set
//! no spaces between words ([`split_wide`]); the same rules then say where.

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

/// A character set in a square cell in Chinese and Japanese, between which a line may break
/// without a space: Han ideographs, kana, bopomofo, CJK symbols and punctuation, and the
/// full-width forms. Hangul is left out: Korean sets spaces between words and breaks there.
pub fn wide(c: char) -> bool {
    matches!(c,
        '\u{2E80}'..='\u{2FDF}'   // CJK radicals, Kangxi radicals
        | '\u{3000}'..='\u{303F}' // CJK symbols and punctuation
        | '\u{3040}'..='\u{30FF}' // hiragana, katakana
        | '\u{3100}'..='\u{312F}' // bopomofo
        | '\u{31A0}'..='\u{31FF}' // bopomofo extended, CJK strokes, katakana extensions
        | '\u{3200}'..='\u{33FF}' // enclosed CJK, compatibility
        | '\u{3400}'..='\u{4DBF}' // extension A
        | '\u{4E00}'..='\u{9FFF}' // unified ideographs
        | '\u{F900}'..='\u{FAFF}' // compatibility ideographs
        | '\u{FE30}'..='\u{FE4F}' // CJK compatibility forms
        | '\u{FF00}'..='\u{FFEF}' // half- and full-width forms
        | '\u{20000}'..='\u{3FFFF}' // supplementary ideographic planes
    )
}

/// The pieces of `word` (a run without spaces) that a horizontal line may break between: it
/// breaks between two characters when either is [`wide`] and [`may_break`] allows it, so a full
/// stop stays with the character before it and an opening bracket with the one after. A word
/// with no wide characters is one piece, and so is an empty one. The pieces, joined, are `word`.
pub fn split_wide(word: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut start = 0usize;
    let mut before: Option<char> = None;
    for (at, c) in word.char_indices() {
        if let Some(b) = before
            && (wide(b) || wide(c))
            && may_break(b, c)
        {
            pieces.push(word.get(start..at).unwrap_or_default());
            start = at;
        }
        before = Some(c);
    }
    pieces.push(word.get(start..).unwrap_or_default());
    pieces
}

/// Whether two lines of one paragraph join without a space: the first ends and the second starts
/// with a [`wide`] character, as a line of Chinese or Japanese broken without a space does.
pub fn joins_without_space(first: &str, second: &str) -> bool {
    first.chars().next_back().is_some_and(wide) && second.chars().next().is_some_and(wide)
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
    fn wide_runs_split_where_the_rules_allow() {
        assert_eq!(split_wide("日本語の文章。"), ["日", "本", "語", "の", "文", "章。"]);
        assert_eq!(split_wide("「日本」です"), ["「日", "本」", "で", "す"]);
        assert_eq!(split_wide("ちょっと"), ["ちょっ", "と"], "small kana stay with the kana before");
        assert_eq!(split_wide("PDF文書"), ["PDF", "文", "書"]);
        assert_eq!(split_wide("Hello"), ["Hello"]);
        assert_eq!(split_wide(""), [""]);
        assert_eq!(split_wide("が\u{3099}"), ["が\u{3099}"], "a combining mark stays on its letter");
        assert_eq!(split_wide("한국어"), ["한국어"], "Korean breaks at spaces");
        for w in ["日本語の文章。", "「日本」です", "PDF文書", ""] {
            assert_eq!(split_wide(w).concat(), w);
        }
        assert!(joins_without_space("日本", "語") && !joins_without_space("日本", "PDF") && !joins_without_space("", "語"));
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
