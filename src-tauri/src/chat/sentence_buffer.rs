/// Minimum characters before flushing a Latin-script sentence terminated by `.`
/// (prevents tiny fragments like `"A."` from hitting TTS alone; `!` and `?` use a lower threshold).
const MIN_LATIN_PERIOD_CHARS: usize = 10;
const MIN_LATIN_EXCL_CHARS: usize = 4;
const MIN_CJK_CHARS: usize = 2;
/// Maximum buffer length before soft-breaking on a clause separator (`,`, `;`, `、`, `，`) for low-latency TTS.
const MAX_RUNON_CHARS: usize = 180;

const COMMON_ABBREVIATIONS: &[&str] = &[
    "mr.", "mrs.", "ms.", "dr.", "prof.", "sr.", "jr.", "st.", "vs.", "etc.", "e.g.", "i.e.",
    "fig.", "no.", "u.s.", "u.k.", "inc.", "ltd.", "approx.",
];

/// Multilingual sentence-boundary splitter that turns streamed LLM tokens into speakable
/// chunks for low-latency TTS synthesis (English, Japanese, Chinese, Vietnamese, and mixed text).
#[derive(Debug, Clone)]
pub struct SentenceBuffer {
    buffer: String,
    pending_western_end: bool,
}

impl Default for SentenceBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl SentenceBuffer {
    pub fn new() -> Self {
        Self {
            buffer: String::new(),
            pending_western_end: false,
        }
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
        self.pending_western_end = false;
    }

    /// Pushes a cleaned streamed text delta and returns zero or more complete sentences ready for TTS.
    pub fn push(&mut self, delta: &str) -> Vec<String> {
        let mut out = Vec::new();

        for ch in delta.chars() {
            if self.pending_western_end {
                // Allow closing quotes/brackets or chained punctuation (`?!`, `...`, `."`) before deciding
                if matches!(ch, '"' | '\'' | ')' | ']' | '”' | '’' | '.' | '!' | '?') {
                    self.buffer.push(ch);
                    continue;
                }

                if ch.is_whitespace() {
                    self.pending_western_end = false;
                    if self.should_flush_western() {
                        if let Some(sentence) = self.take_trimmed() {
                            out.push(sentence);
                        }
                        continue;
                    }
                    // Not a real sentence end (e.g., `Dr. ` or tiny fragment); keep the space
                    if ch != '\n' && ch != '\r' {
                        self.buffer.push(ch);
                    }
                    continue;
                }

                // Followed immediately by a non-whitespace character (e.g., `3.14`, `foo.bar`, `example.com`)
                self.pending_western_end = false;
                self.buffer.push(ch);
                continue;
            }

            if ch == '\n' {
                if let Some(sentence) = self.take_if_meaningful() {
                    out.push(sentence);
                }
                continue;
            }

            if ch == '\r' {
                continue;
            }

            self.buffer.push(ch);

            // CJK sentence-ending punctuation requires no trailing space
            if matches!(ch, '。' | '！' | '？') {
                if self.buffer.trim().chars().count() >= MIN_CJK_CHARS {
                    if let Some(sentence) = self.take_trimmed() {
                        out.push(sentence);
                    }
                }
                continue;
            }

            // Western sentence-ending punctuation: wait for next char to disambiguate `3.14` / `Mr.`
            if matches!(ch, '.' | '!' | '?') {
                self.pending_western_end = true;
                continue;
            }

            // Soft-break overly long run-on sentences at clause boundaries so TTS stays responsive
            if self.buffer.chars().count() >= MAX_RUNON_CHARS {
                if let Some(sentence) = self.try_soft_clause_split() {
                    out.push(sentence);
                }
            }
        }

        out
    }

    /// Flushes any remaining non-empty text when the LLM stream ends.
    pub fn finish(&mut self) -> Option<String> {
        self.pending_western_end = false;
        self.take_trimmed()
    }

    fn should_flush_western(&self) -> bool {
        let trimmed = self.buffer.trim();
        if trimmed.is_empty() {
            return false;
        }

        // Don't flush right after common abbreviations like "Dr." or "e.g."
        let last_word = trimmed
            .split_whitespace()
            .last()
            .unwrap_or("")
            .trim_start_matches(['(', '"', '\'', '“'])
            .to_ascii_lowercase();
        if COMMON_ABBREVIATIONS.contains(&last_word.as_str()) {
            return false;
        }

        // Single-letter initials like "J." or numbered list items like "1."
        if last_word.ends_with('.') && last_word.len() == 2 {
            if let Some(first) = last_word.chars().next() {
                if first.is_ascii_alphanumeric() {
                    return false;
                }
            }
        }

        let char_count = trimmed.chars().count();
        let ends_strong = trimmed.ends_with('!')
            || trimmed.ends_with('?')
            || trimmed.ends_with("!\"")
            || trimmed.ends_with("?\"")
            || trimmed.ends_with("!'")
            || trimmed.ends_with("?'");

        if ends_strong {
            char_count >= MIN_LATIN_EXCL_CHARS
        } else {
            char_count >= MIN_LATIN_PERIOD_CHARS
        }
    }

    fn take_if_meaningful(&mut self) -> Option<String> {
        let trimmed = self.buffer.trim();
        let has_word_chars = trimmed.chars().any(|c| c.is_alphanumeric());
        if has_word_chars && trimmed.chars().count() >= MIN_CJK_CHARS {
            self.take_trimmed()
        } else {
            if !self.buffer.is_empty() && !self.buffer.ends_with(' ') {
                self.buffer.push(' ');
            }
            None
        }
    }

    fn try_soft_clause_split(&mut self) -> Option<String> {
        let split_byte = self
            .buffer
            .rfind([',', ';', '、', '，', '；'])?;
        let ch = self.buffer[split_byte..].chars().next()?;
        let cut = split_byte + ch.len_utf8();

        // Only split if the left half is substantial
        if self.buffer[..cut].trim().chars().count() < 40 {
            return None;
        }

        let head = self.buffer[..cut].trim().to_string();
        let tail = self.buffer[cut..].trim_start().to_string();
        self.buffer = tail;
        if head.is_empty() {
            None
        } else {
            Some(head)
        }
    }

    fn take_trimmed(&mut self) -> Option<String> {
        let trimmed = self.buffer.trim().to_string();
        self.buffer.clear();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_chunks(chunks: &[&str]) -> Vec<String> {
        let mut buf = SentenceBuffer::new();
        let mut sentences = Vec::new();
        for c in chunks {
            sentences.extend(buf.push(c));
        }
        if let Some(last) = buf.finish() {
            sentences.push(last);
        }
        sentences
    }

    #[test]
    fn splits_english_sentences_across_stream_chunks() {
        let res = run_chunks(&[
            "Hello there! ",
            "I'm PeekChan, your desktop ",
            "companion. How can I help ",
            "today?",
        ]);
        assert_eq!(
            res,
            vec![
                "Hello there!",
                "I'm PeekChan, your desktop companion.",
                "How can I help today?",
            ]
        );
    }

    #[test]
    fn preserves_decimals_urls_and_abbreviations() {
        let res = run_chunks(&[
            "Dr. Smith measured 3.14 meters on peekchan.dev today. ",
            "Isn't that neat?",
        ]);
        assert_eq!(
            res,
            vec![
                "Dr. Smith measured 3.14 meters on peekchan.dev today.",
                "Isn't that neat?",
            ]
        );
    }

    #[test]
    fn splits_japanese_and_chinese_without_spaces() {
        let res = run_chunks(&[
            "こんにちは！",
            "今日はいい天気ですね。",
            "一起加油吧！",
            "准备好了吗？",
        ]);
        assert_eq!(
            res,
            vec![
                "こんにちは！",
                "今日はいい天気ですね。",
                "一起加油吧！",
                "准备好了吗？",
            ]
        );
    }

    #[test]
    fn handles_vietnamese_and_newlines() {
        let res = run_chunks(&[
            "Chào bạn! Mình là PeekChan.\n",
            "Bạn cần mình giúp gì hôm nay?",
        ]);
        assert_eq!(
            res,
            vec![
                "Chào bạn!",
                "Mình là PeekChan.",
                "Bạn cần mình giúp gì hôm nay?",
            ]
        );
    }

    #[test]
    fn soft_splits_very_long_runon_sentence() {
        let long = "This is a super long run-on sentence without any period yet, so we want the sentence buffer to break smoothly at a comma boundary once it grows long enough to keep text-to-speech latency nice and low for the user while streaming continuously";
        let mut buf = SentenceBuffer::new();
        let mid = buf.push(long);
        assert_eq!(mid.len(), 1);
        assert!(mid[0].ends_with(','));
        let tail = buf.finish().unwrap();
        assert!(!tail.is_empty());
    }

    #[test]
    fn handles_ellipses_chained_punctuation_and_quotes() {
        let res = run_chunks(&[
            "Wait... ",
            "Really?! ",
            "She said \"Let's go!\" ",
            "Then we cheered!!",
        ]);
        assert_eq!(
            res,
            vec![
                "Wait... Really?!",
                "She said \"Let's go!\"",
                "Then we cheered!!",
            ]
        );
    }

    #[test]
    fn preserves_numbered_lists_and_single_letter_initials() {
        let res = run_chunks(&[
            "1. Open the browser window now. ",
            "J. K. Rowling wrote fantasy novels. ",
            "All done!",
        ]);
        assert_eq!(
            res,
            vec![
                "1. Open the browser window now.",
                "J. K. Rowling wrote fantasy novels.",
                "All done!",
            ]
        );
    }

    #[test]
    fn soft_splits_multibyte_cjk_runon_and_clears_state() {
        let long_ja = format!(
            "{}、{}",
            "あ".repeat(95),
            "い".repeat(100)
        );
        let mut buf = SentenceBuffer::new();
        let chunks = buf.push(&long_ja);
        assert_eq!(chunks.len(), 1);
        assert!(chunks[0].ends_with('、'));

        // Verify clear() drops remaining buffered text and pending punctuation state
        buf.push("Pending.");
        buf.clear();
        assert!(buf.finish().is_none());
    }
}
