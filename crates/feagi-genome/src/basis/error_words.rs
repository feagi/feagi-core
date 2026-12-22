//! The words an error carries, where it can't carry only numbers and IDs

use core::fmt::{Display, Write};

/// A fixed size, so that the error holding it has one
pub type ErrorWords = heapless::String<2048>;

/// Writes `words` as [`ErrorWords`]. What doesn't fit is cut at a whole character, and the cut words end with "…"
pub fn error_words(words: impl Display) -> ErrorWords {
    let mut cut = Cut {
        words: ErrorWords::new(),
        full: false,
    };
    // Writing into `Cut` can't fail, and what a `Display` that fails wrote until then is kept
    let _ = write!(cut, "{words}");
    if cut.full {
        const MARK: char = '…';
        while cut.words.len() + MARK.len_utf8() > cut.words.capacity() {
            cut.words.pop();
        }
        let _ = cut.words.push(MARK);
    }
    cut.words
}

/// Takes characters until one doesn't fit, and none after it
struct Cut {
    words: ErrorWords,
    full: bool,
}

impl Write for Cut {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        for character in text.chars() {
            if self.full || self.words.push(character).is_err() {
                self.full = true;
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_that_fit_are_as_written_and_others_are_cut_at_a_whole_character() {
        let size = ErrorWords::new().capacity();
        let mark = "…".len();
        assert_eq!(error_words("area A").as_str(), "area A");
        let full = "a".repeat(size);
        assert_eq!(error_words(&full).as_str(), full);
        assert_eq!(error_words(format_args!("{full}b")).as_str(), format!("{}…", "a".repeat(size - mark)));
        // Two bytes each, after one byte: the last one that would fit is in the middle of a character
        let wide = format!("a{}", "é".repeat(size));
        assert_eq!(error_words(&wide).as_str(), format!("a{}…", "é".repeat((size - mark - 1) / 2)));
        // Nothing gets in after what didn't fit
        let gap = format!("{}é", "a".repeat(size - 1));
        assert_eq!(error_words(format_args!("{gap}b")).as_str(), format!("{}…", "a".repeat(size - mark)));
    }
}
