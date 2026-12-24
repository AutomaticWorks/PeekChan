use crate::characters::manifest::sanitize_slug;

/// Maximum characters allowed inside a `[mood:...]` candidate buffer before treating it as literal text.
const MAX_TAG_BUFFER_LEN: usize = 56;
const MOOD_PREFIX: &str = "[mood:";

/// Events emitted incrementally by [`MoodParser`] as LLM tokens stream in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoodEvent {
    /// A resolved mood ID belonging to the active character pack (or `default_mood`).
    Mood(String),
    /// Clean display/speech text with all `[mood:...]` tags stripped.
    Text(String),
}

/// Streaming state machine that extracts `[mood:<id>]` tags across arbitrary SSE chunk
/// boundaries without ever flashing partial tags like `[mo` or `od:happy]` into the UI or TTS.
#[derive(Debug, Clone)]
pub struct MoodParser {
    valid_moods: Vec<String>,
    default_mood: String,
    tag_buffer: String,
    in_tag: bool,
    trim_next_space: bool,
    last_emitted_was_boundary: bool,
}

impl MoodParser {
    pub fn new(valid_moods: Vec<String>, default_mood: String) -> Self {
        Self {
            valid_moods,
            default_mood,
            tag_buffer: String::new(),
            in_tag: false,
            trim_next_space: false,
            last_emitted_was_boundary: true,
        }
    }

    /// Feeds the next streamed text chunk and returns ordered mood/text events.
    pub fn push(&mut self, chunk: &str) -> Vec<MoodEvent> {
        let mut events = Vec::new();
        let mut text_acc = String::new();

        for ch in chunk.chars() {
            if self.in_tag {
                if ch == '[' {
                    // Previous `[` wasn't a completed mood tag; flush it literally and start a new candidate.
                    self.flush_literal_buffer(&mut text_acc);
                    self.tag_buffer.push('[');
                    self.in_tag = true;
                    continue;
                }

                if ch == '\n' || ch == '\r' {
                    self.flush_literal_buffer(&mut text_acc);
                    self.push_text_char(&mut text_acc, ch);
                    continue;
                }

                self.tag_buffer.push(ch);

                // While still building the `[mood:` prefix, bail early if it cannot match.
                if self.tag_buffer.len() <= MOOD_PREFIX.len() {
                    let lower = self.tag_buffer.to_ascii_lowercase();
                    if !MOOD_PREFIX.starts_with(&lower) {
                        self.flush_literal_buffer(&mut text_acc);
                    }
                    continue;
                }

                // A multi-byte UTF-8 character pushed onto a partial prefix (e.g. `[mood：`,
                // `[mo🎉`) can jump `tag_buffer.len()` past `MOOD_PREFIX.len()` in one step.
                // Verify the full ASCII `[mood:` prefix before treating the buffer as a tag.
                if !self.tag_buffer.is_char_boundary(MOOD_PREFIX.len())
                    || !self.tag_buffer[..MOOD_PREFIX.len()].eq_ignore_ascii_case(MOOD_PREFIX)
                {
                    self.flush_literal_buffer(&mut text_acc);
                    continue;
                }

                if ch == ']' {
                    // Complete `[mood:...]` tag found!
                    let raw_inner = &self.tag_buffer[MOOD_PREFIX.len()..self.tag_buffer.len() - 1];
                    let trimmed = raw_inner.trim();
                    if !trimmed.is_empty() {
                        if !text_acc.is_empty() {
                            events.push(MoodEvent::Text(std::mem::take(&mut text_acc)));
                        }
                        if !self.valid_moods.is_empty() {
                            let resolved = self.resolve_mood(trimmed);
                            events.push(MoodEvent::Mood(resolved));
                        }
                        self.trim_next_space = true;
                    }
                    self.tag_buffer.clear();
                    self.in_tag = false;
                    continue;
                }

                if self.tag_buffer.chars().count() > MAX_TAG_BUFFER_LEN {
                    self.flush_literal_buffer(&mut text_acc);
                }
            } else if ch == '[' {
                self.in_tag = true;
                self.tag_buffer.clear();
                self.tag_buffer.push('[');
                self.trim_next_space = false;
            } else {
                if self.trim_next_space {
                    self.trim_next_space = false;
                    if ch == ' ' && self.last_emitted_was_boundary {
                        continue;
                    }
                }
                self.push_text_char(&mut text_acc, ch);
            }
        }

        if !text_acc.is_empty() {
            events.push(MoodEvent::Text(text_acc));
        }

        events
    }

    /// Flushes any remaining buffered literal characters when the LLM stream completes.
    pub fn finish(&mut self) -> Vec<MoodEvent> {
        let mut events = Vec::new();
        if self.in_tag && !self.tag_buffer.is_empty() {
            let leftover = std::mem::take(&mut self.tag_buffer);
            self.in_tag = false;
            if let Some(last) = leftover.chars().last() {
                self.last_emitted_was_boundary = last.is_whitespace();
            }
            events.push(MoodEvent::Text(leftover));
        }
        events
    }

    /// Resolves a raw mood token to the closest valid mood ID in the active character pack,
    /// falling back to `default_mood` when unrecognized.
    pub fn resolve_mood(&self, raw: &str) -> String {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();

        // 1. Exact case-insensitive match
        if let Some(found) = self
            .valid_moods
            .iter()
            .find(|m| m.eq_ignore_ascii_case(&lower))
        {
            return found.clone();
        }

        // 2. Sanitized slug match
        let slug = sanitize_slug(trimmed);
        if !slug.is_empty() {
            if let Some(found) = self
                .valid_moods
                .iter()
                .find(|m| sanitize_slug(m) == slug)
            {
                return found.clone();
            }
        }

        // 3. Semantic alias mapping for common LLM emotion words
        if let Some(candidates) = emotion_aliases(&slug) {
            for candidate in candidates {
                if let Some(found) = self
                    .valid_moods
                    .iter()
                    .find(|m| m.eq_ignore_ascii_case(candidate))
                {
                    return found.clone();
                }
            }
        }

        // 4. Prefix / substring fuzzy match
        if slug.len() >= 3 {
            if let Some(found) = self.valid_moods.iter().find(|m| {
                let ml = m.to_ascii_lowercase();
                ml.starts_with(&slug) || slug.starts_with(&ml) || ml.contains(&slug)
            }) {
                return found.clone();
            }
        }

        // 5. Graceful fallback to default mood
        self.default_mood.clone()
    }

    fn flush_literal_buffer(&mut self, text_acc: &mut String) {
        let literal = std::mem::take(&mut self.tag_buffer);
        self.in_tag = false;
        for c in literal.chars() {
            self.push_text_char(text_acc, c);
        }
    }

    fn push_text_char(&mut self, text_acc: &mut String, ch: char) {
        self.last_emitted_was_boundary = ch.is_whitespace();
        text_acc.push(ch);
    }
}

fn emotion_aliases(slug: &str) -> Option<&'static [&'static str]> {
    match slug {
        "joy" | "joyful" | "excited" | "cheerful" | "smile" | "smiling" | "grin" | "laugh"
        | "laughing" | "delighted" | "glad" | "ecstatic" | "celebrating" => {
            Some(&["happy", "proud", "love"])
        }
        "sad" | "cry" | "tears" | "sobbing" | "sorrow" | "depressed" | "upset" | "sorry"
        | "apologetic" => Some(&["crying", "pleading", "shy"]),
        "mad" | "furious" | "rage" | "stern" | "glare" => Some(&["angry", "annoyed"]),
        "pout" | "pouting" | "sulky" | "irritated" | "grumpy" | "frustrated" | "huff" => {
            Some(&["annoyed", "angry"])
        }
        "blush" | "blushing" | "embarrassed" | "flustered" | "bashful" | "timid" => {
            Some(&["shy", "pleading"])
        }
        "think" | "ponder" | "pondering" | "curious" | "hmm" | "confused" | "wondering"
        | "analyzing" => Some(&["thinking", "idle"]),
        "shock" | "shocked" | "amazed" | "startled" | "gasp" | "astonished" | "wow" => {
            Some(&["surprised", "panicked"])
        }
        "panic" | "scared" | "afraid" | "nervous" | "worried" | "anxious" | "alarmed" => {
            Some(&["panicked", "surprised", "shy"])
        }
        "heart" | "affectionate" | "grateful" | "adore" | "bliss" | "warm" => {
            Some(&["love", "happy", "shy"])
        }
        "cheeky" | "teasing" | "playful" | "wink" | "cocky" => Some(&["smug", "scheming", "happy"]),
        "scheme" | "mischievous" | "plotting" | "sly" | "devious" => Some(&["scheming", "smug"]),
        "confident" | "victorious" | "accomplished" | "boastful" => {
            Some(&["proud", "determined", "happy"])
        }
        "focused" | "ready" | "serious" | "motivated" | "fierce" => {
            Some(&["determined", "proud", "thinking"])
        }
        "tired" | "yawn" | "yawning" | "drowsy" | "exhausted" | "sleep" => {
            Some(&["sleepy", "idle"])
        }
        "plead" | "cute" | "puppy" | "beg" | "begging" | "sparkle" => {
            Some(&["pleading", "shy", "love"])
        }
        "neutral" | "normal" | "calm" | "relaxed" | "default" | "listening" => Some(&["idle"]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_parser() -> MoodParser {
        MoodParser::new(
            vec![
                "idle".into(),
                "happy".into(),
                "thinking".into(),
                "surprised".into(),
                "shy".into(),
                "annoyed".into(),
                "crying".into(),
                "proud".into(),
            ],
            "idle".into(),
        )
    }

    fn collect_stream(parser: &mut MoodParser, chunks: &[&str]) -> (Vec<String>, String) {
        let mut moods = Vec::new();
        let mut text = String::new();
        for c in chunks {
            for ev in parser.push(c) {
                match ev {
                    MoodEvent::Mood(m) => moods.push(m),
                    MoodEvent::Text(t) => text.push_str(&t),
                }
            }
        }
        for ev in parser.finish() {
            match ev {
                MoodEvent::Mood(m) => moods.push(m),
                MoodEvent::Text(t) => text.push_str(&t),
            }
        }
        (moods, text)
    }

    #[test]
    fn parses_chunk_split_mood_tags_cleanly() {
        let mut p = default_parser();
        let (moods, text) = collect_stream(
            &mut p,
            &["[mo", "od:ha", "ppy] Yay! ", "Let's go! [mood:sh", "y] Wait..."],
        );
        assert_eq!(moods, vec!["happy", "shy"]);
        assert_eq!(text, "Yay! Let's go! Wait...");
    }

    #[test]
    fn handles_single_character_streaming() {
        let mut p = default_parser();
        let input = "[mood:thinking] Hmm... [mood:surprised] Oh, I see!";
        let single_chars: Vec<String> = input.chars().map(|c| c.to_string()).collect();
        let refs: Vec<&str> = single_chars.iter().map(|s| s.as_str()).collect();
        let (moods, text) = collect_stream(&mut p, &refs);
        assert_eq!(moods, vec!["thinking", "surprised"]);
        assert_eq!(text, "Hmm... Oh, I see!");
    }

    #[test]
    fn preserves_non_mood_brackets_and_recovers_from_broken_tag() {
        let mut p = default_parser();
        let (moods, text) = collect_stream(
            &mut p,
            &[
                "[1] Check [this] out! ",
                "Wait [oops [mood:happy] awesome! ",
                "Trailing [",
            ],
        );
        assert_eq!(moods, vec!["happy"]);
        assert_eq!(text, "[1] Check [this] out! Wait [oops awesome! Trailing [");
    }

    #[test]
    fn keeps_word_space_when_tag_splits_mid_sentence() {
        let mut p = default_parser();
        let (moods, text) = collect_stream(&mut p, &["Hello[mood:happy] world!"]);
        assert_eq!(moods, vec!["happy"]);
        assert_eq!(text, "Hello world!");
    }

    #[test]
    fn fuzzy_matches_aliases_and_falls_back_to_default() {
        let mut p = default_parser();
        let (moods, text) = collect_stream(
            &mut p,
            &[
                "[MOOD:Excited] Hi! ",
                "[mood: blush] Hehe... ",
                "[mood:completely_made_up_emotion] Okay!",
            ],
        );
        assert_eq!(moods, vec!["happy", "shy", "idle"]);
        assert_eq!(text, "Hi! Hehe... Okay!");
    }

    #[test]
    fn handles_single_image_pack_by_stripping_any_stray_tags() {
        let mut p = MoodParser::new(vec!["idle".into()], "idle".into());
        let (moods, text) = collect_stream(&mut p, &["[mood:happy] Hello there!"]);
        assert_eq!(moods, vec!["idle"]);
        assert_eq!(text, "Hello there!");
    }

    #[test]
    fn handles_unicode_cjk_and_emoji_around_split_tags() {
        let mut p = default_parser();
        let (moods, text) = collect_stream(
            &mut p,
            &["[mo", "od:happy] やった！🎉 ", "[mood:sh", "y] ありがとう〜"],
        );
        assert_eq!(moods, vec!["happy", "shy"]);
        assert_eq!(text, "やった！🎉 ありがとう〜");
    }

    #[test]
    fn handles_adjacent_tags_empty_tag_and_slug_matching() {
        let mut p = MoodParser::new(
            vec!["idle".into(), "super_happy".into(), "thinking".into()],
            "idle".into(),
        );
        let (moods, text) = collect_stream(
            &mut p,
            &["[mood:][mood:thinking][mood:Super-Happy] Ready!"],
        );
        assert_eq!(moods, vec!["thinking", "super_happy"]);
        assert_eq!(text, "Ready!");
    }

    #[test]
    fn recovers_on_unclosed_newline_and_buffer_overflow() {
        let mut p = default_parser();
        let long_broken = format!("[mood:{} still going", "a".repeat(70));
        let (moods, text) = collect_stream(
            &mut p,
            &[
                "[mood:happy\nNext line ",
                &long_broken,
                " [mood:surprised] Done!",
            ],
        );
        assert_eq!(moods, vec!["surprised"]);
        assert!(text.starts_with("[mood:happy\nNext line "));
        assert!(text.contains(&long_broken));
        assert!(text.ends_with(" Done!"));
    }

    #[test]
    fn handles_multibyte_utf8_chars_inside_partial_mood_prefix_without_panicking() {
        // Multi-byte UTF-8 chars right after `[mo`, `[moo`, or `[mood` push the
        // buffer's byte length past `MOOD_PREFIX.len()` (6) without matching `[mood:`.
        let cases = [
            "[mood：happy] こんにちは！",
            "[mo🎉] Party!",
            "[moo日] Test",
            "[moodé] Café",
            "[mood—note] [mood:happy] Yay!",
            "[mood：note][mood:happy] Yay!",
        ];

        for input in cases {
            // Test both single-chunk and per-character streaming
            let single_chars: Vec<String> = input.chars().map(|c| c.to_string()).collect();
            let char_refs: Vec<&str> = single_chars.iter().map(|s| s.as_str()).collect();

            for chunks in [vec![input], char_refs] {
                let mut p = default_parser();
                let (moods, text) = collect_stream(&mut p, &chunks);

                if input == "[mood—note] [mood:happy] Yay!" {
                    assert_eq!(moods, vec!["happy"]);
                    assert_eq!(text, "[mood—note] Yay!");
                } else if input == "[mood：note][mood:happy] Yay!" {
                    assert_eq!(moods, vec!["happy"]);
                    assert_eq!(text, "[mood：note] Yay!");
                } else {
                    assert!(moods.is_empty(), "Unexpected moods for {input:?}: {moods:?}");
                    assert_eq!(text, input);
                }
            }
        }

        // Valid `[mood:...]` with multibyte Unicode inside the mood value still falls back cleanly
        let mut p = default_parser();
        let (moods, text) = collect_stream(&mut p, &["[mood:😊] Hello!"]);
        assert_eq!(moods, vec!["idle"]);
        assert_eq!(text, "Hello!");
    }
}
