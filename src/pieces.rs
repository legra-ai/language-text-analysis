//! Analysis of a text that arrives in pieces.

use unicode_normalization::char::is_combining_mark;
use unicode_segmentation::UnicodeSegmentation;

use rust_stemmers::Stemmer;

use crate::analyzer::StopWordPolicy;
use crate::language::Language;
use crate::normalize::normalize;
use crate::term::Term;
use crate::tokenize::tokenize;

/// The longest word, in bytes without combining marks, that yields a term.
///
/// Encoded data without word boundaries counts as one word. A longer word
/// is left out and counted, in texts given whole and in pieces alike.
pub const MAX_WORD_BYTES: usize = 64 * 1024;

/// Most bytes added to the waiting text at once.
const MAX_STEP_BYTES: usize = 32 * 1024;

/// What was dropped of the segment that `waiting` starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Dropped {
    /// The segment is complete.
    #[default]
    Nothing,
    /// Symbols only. The segment is a word if a letter still joins them.
    Symbols,
    /// The start of a word that is already counted as left out.
    Word,
}

/// The analysis of one text that is given piece by piece.
///
/// The terms are the same, in the same order, wherever the text is cut:
/// a word may start in one piece and end in a later one. The memory used
/// does not grow with the text.
///
/// Start one with [`Analyzer::start`](crate::Analyzer::start), give every
/// piece to [`push`](Self::push), and end with [`finish`](Self::finish),
/// which gives the last words.
#[must_use = "the last words are given by `finish`"]
pub struct TextAnalysis {
    language: Language,
    stop_words: StopWordPolicy,
    stemmer: Option<Stemmer>,
    /// Text whose word boundaries still depend on what follows.
    // bounded: at most two segments of MAX_WORD_BYTES and two steps.
    waiting: String,
    /// Length of `waiting` from which looking for boundaries is useful.
    /// It moves up while a word grows, so a long word costs linear time.
    look_from: usize,
    /// What was already dropped before the start of `waiting`.
    dropped: Dropped,
    left_out: u64,
}

impl TextAnalysis {
    pub(crate) fn new(
        language: Language,
        stop_words: StopWordPolicy,
        stemmer: Option<Stemmer>,
    ) -> Self {
        Self {
            language,
            stop_words,
            stemmer,
            waiting: String::new(),
            look_from: 0,
            dropped: Dropped::Nothing,
            left_out: 0,
        }
    }

    /// Give the next piece of the text; `each` receives the terms that are
    /// complete now.
    pub fn push(&mut self, piece: &str, mut each: impl FnMut(Term)) {
        let mut rest = piece;
        while !rest.is_empty() {
            let (step, later) = rest.split_at(step_end(rest));
            rest = later;
            // Normalizing drops these marks too. Without them no letter can
            // carry an endless row of accents.
            self.waiting
                .extend(step.chars().filter(|c| !is_combining_mark(*c)));
            if self.waiting.len() >= self.look_from {
                self.take_complete_words(&mut each);
            }
        }
    }

    /// End the text; `each` receives the last terms.
    ///
    /// Returns how many words were left out because they are longer than
    /// [`MAX_WORD_BYTES`].
    pub fn finish(mut self, mut each: impl FnMut(Term)) -> u64 {
        let waiting = std::mem::take(&mut self.waiting);
        self.analyze_words(&waiting, &mut each);
        self.left_out
    }

    /// Analyze every segment that later text cannot change.
    ///
    /// The last segment waits. A following letter can join the one before it
    /// too, as in `can` + `'` + `t`, but only through a single symbol.
    fn take_complete_words(&mut self, each: &mut impl FnMut(Term)) {
        let mut starts = self.waiting.split_word_bound_indices().rev();
        let (last, segment) = starts.next().unwrap_or_default();
        let joins = segment.len() <= MAX_WORD_BYTES && !segment.contains(is_word_character);
        let open = match starts.next() {
            Some((before, _)) if joins => before,
            _ => last,
        };
        drop(starts);
        let first_end = if open < last {
            last - open
        } else {
            self.waiting.len() - open
        };
        if open > 0 {
            let waiting = self.waiting.split_off(open);
            let complete = std::mem::replace(&mut self.waiting, waiting);
            self.analyze_words(&complete, each);
        }
        if first_end > MAX_WORD_BYTES {
            self.leave_out_open_word(first_end);
        }
        self.look_from = self.waiting.len() + self.waiting.len().min(MAX_STEP_BYTES);
    }

    /// Drop the too long segment at the start of `waiting`, and keep only what
    /// decides where it ends: its last letter or digit and its last character.
    fn leave_out_open_word(&mut self, end: usize) {
        let segment = &self.waiting[..end];
        let letter = segment
            .char_indices()
            .rev()
            .find(|(_, c)| is_word_character(*c));
        let after = letter.map_or(0, |(at, c)| at + c.len_utf8());
        let last = segment[after..].chars().next_back();
        // bounded: at most two characters.
        let kept: String = letter.map(|(_, c)| c).into_iter().chain(last).collect();
        self.waiting.replace_range(..end, &kept);
        if letter.is_none() && self.dropped != Dropped::Word {
            self.dropped = Dropped::Symbols;
        } else if self.dropped != Dropped::Word {
            self.dropped = Dropped::Word;
            self.left_out += 1;
        }
    }

    /// Analyze `text`, which starts and ends on word boundaries.
    fn analyze_words(&mut self, text: &str, each: &mut impl FnMut(Term)) {
        for segment in text.split_word_bounds() {
            let dropped = std::mem::take(&mut self.dropped);
            if dropped == Dropped::Word || !segment.contains(is_word_character) {
                continue;
            }
            if dropped == Dropped::Symbols || segment.len() > MAX_WORD_BYTES {
                self.left_out += 1;
                continue;
            }
            for token in tokenize(&normalize(segment)) {
                if !self.stop_words.removes(self.language, token) {
                    each(self.term(token));
                }
            }
        }
    }

    fn term(&self, token: &str) -> Term {
        match &self.stemmer {
            Some(stemmer) => Term::from_normalized(stemmer.stem(token).into_owned()),
            None => Term::from_normalized(token),
        }
    }
}

/// Whether `c` makes a segment a word.
fn is_word_character(c: char) -> bool {
    c.is_alphanumeric()
}

/// Where the next step of `text` ends: at most [`MAX_STEP_BYTES`], between
/// two characters.
fn step_end(text: &str) -> usize {
    let mut end = text.len().min(MAX_STEP_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

#[cfg(test)]
mod tests;
