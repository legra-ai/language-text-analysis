//! The words of a text do not depend on where it is cut.

use super::{MAX_STEP_BYTES, MAX_WORD_BYTES};
use crate::normalize::normalize;
use crate::tokenize::tokenize;
use crate::{Analyzer, StopWordPolicy, TextAnalysis};

fn every_word() -> Analyzer {
    Analyzer::builder().stop_words(StopWordPolicy::None).build()
}

/// The terms and the number of words left out.
fn in_pieces<'a>(pieces: impl IntoIterator<Item = &'a str>) -> (Vec<String>, u64) {
    let mut terms = Vec::new();
    let mut analysis = every_word().start(None);
    for piece in pieces {
        analysis.push(piece, |term| terms.push(term.into_inner()));
        assert!(analysis.waiting.len() <= 2 * (MAX_WORD_BYTES + MAX_STEP_BYTES));
    }
    let left_out = analysis.finish(|term| terms.push(term.into_inner()));
    (terms, left_out)
}

/// The words of a text that is normalized and split as a whole.
fn at_once(text: &str) -> Vec<String> {
    tokenize(&normalize(text)).map(str::to_owned).collect()
}

const TEXTS: [&str; 8] = [
    "The can't-do attitude of 3.14 and 1,000.5 e-mails, foo_bar.baz!",
    "Zu\u{308}rich ÉCOLE Łódź İstanbul straße ΑΣ. ΟΔΥΣΣΕΥΣ",
    "日本語のテキスト。カタカナ_ひらがな漢字",
    "العربية المغرب \u{5e2}\u{5d1}\u{5e8}\u{5d9}\u{5ea} ג\"ץ \u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947}",
    "🇳🇱🇧🇪🇩 👩\u{200d}💻👍🏽 a\u{200d}b soft\u{ad}hyphen",
    "  \r\n\tspaces \u{a0}\u{3000} and\r\nlines  ",
    "__init__ a:b a.b.c 1.a a'1 ' '' x''y",
    "",
];

#[test]
fn every_cut_gives_the_same_words() {
    for text in TEXTS {
        let whole = at_once(text);
        assert_eq!(in_pieces([text]).0, whole, "{text}");
        let each: Vec<String> = text.chars().map(String::from).collect();
        assert_eq!(
            in_pieces(each.iter().map(String::as_str)).0,
            whole,
            "{text}"
        );
        for (cut, _) in text.char_indices() {
            let (start, end) = text.split_at(cut);
            assert_eq!(in_pieces([start, end]).0, whole, "{text} at {cut}");
        }
    }
}

/// Splitting before normalizing gives the words of normalizing first, for
/// every character next to a letter, a digit, a space and itself.
#[test]
fn every_character_gives_the_words_of_the_whole_text() {
    let mut different = Vec::new();
    // Unicode joins the two halfwidth sound marks to a space before them. The
    // whole text then gave a word that starts with a space.
    let characters = ('\0'..=char::MAX).filter(|c| !matches!(c, '\u{ff9e}' | '\u{ff9f}'));
    for c in characters {
        let text = format!("a{c}b 1{c}2 {c} x{c}{c}y {c}z k{c}");
        if in_pieces([text.as_str()]).0 != at_once(&text) {
            different.push(c);
        }
    }
    assert!(different.is_empty(), "{} {different:?}", different.len());
}

#[test]
fn a_long_text_without_spaces_gives_all_words() {
    let text = "漢字。".repeat(100_000);
    let (terms, left_out) = in_pieces([text.as_str()]);
    assert_eq!((terms.len(), left_out), (200_000, 0));
}

#[test]
fn only_a_word_over_the_limit_is_left_out() {
    let longest = "a".repeat(MAX_WORD_BYTES);
    let texts = [
        (
            format!("one {longest} two"),
            vec!["one", &longest, "two"],
            0,
        ),
        (format!("one {longest}a two"), vec!["one", "two"], 1),
        (
            format!("one {longest}{longest}{longest}.b two"),
            vec!["one", "two"],
            1,
        ),
        (format!("{longest}a {longest}a"), vec![], 2),
        (
            format!("{}b c", "_".repeat(MAX_WORD_BYTES * 2)),
            vec!["c"],
            1,
        ),
        (
            format!("{} c", "_".repeat(MAX_WORD_BYTES * 2)),
            vec!["c"],
            0,
        ),
        (
            format!("a{} c", "\u{301}".repeat(MAX_WORD_BYTES)),
            vec!["a", "c"],
            0,
        ),
        (
            format!("a.{}b c", "\u{ad}".repeat(MAX_WORD_BYTES)),
            vec!["a", "b", "c"],
            0,
        ),
    ];
    for (text, words, left_out) in texts {
        for step in [7, 1_000, 65_535, 65_537, text.len()] {
            let mut rest = text.as_str();
            let mut pieces = Vec::new();
            while !rest.is_empty() {
                let mut end = step.min(rest.len());
                while !rest.is_char_boundary(end) {
                    end += 1;
                }
                let (piece, later) = rest.split_at(end);
                pieces.push(piece);
                rest = later;
            }
            let (terms, out) = in_pieces(pieces);
            assert!(
                terms == words && out == left_out,
                "{} {out} at {step}",
                terms.len()
            );
        }
    }
}

#[test]
fn stemming_and_stop_words_work_in_pieces() {
    let analyzer = Analyzer::builder().stemming(true).build();
    let mut terms = Vec::new();
    let mut analysis = analyzer.start(Some("de"));
    for piece in ["un", "d der Stun", "den"] {
        analysis.push(piece, |term| terms.push(term));
    }
    assert_eq!(analysis.finish(|term| terms.push(term)), 0);
    assert_eq!(terms, analyzer.analyze("und der Stunden", Some("de")));
}

#[test]
fn an_analysis_can_move_between_threads() {
    fn movable<T: Send>() {}
    movable::<TextAnalysis>();
}
