const MIN_CHUNK_CHARS: usize = 24;
const UNCLOSED_DELIMITER_LIMIT: usize = 180;

const ALWAYS_ABBR: &[&str] = &[
    "г", "ул", "д", "кв", "стр", "т.д", "т.п", "т.е", "н.э", "в", "вв", "др", "пр", "обл", "р-н",
    "им", "проф", "акад", "рис", "табл", "гл", "ст", "п", "пп",
];

const UNIT_ABBR: &[&str] = &[
    "руб", "коп", "тыс", "млн", "млрд", "см", "мм", "м", "км", "кг", "мин", "сек", "ч",
];

#[derive(Debug, Default)]
pub struct SmartSentenceChunker {
    buf: String,
    first_emitted: bool,
}

impl SmartSentenceChunker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, delta: &str) -> Vec<String> {
        self.buf.push_str(delta);
        let mut out = Vec::new();
        while let Some(pos) = self.find_split_point() {
            let candidate = self.buf[..pos].trim().to_string();
            self.buf.drain(..pos);
            if !candidate.is_empty() {
                self.first_emitted = true;
                out.push(candidate);
            }
        }
        out
    }

    pub fn flush(&mut self) -> Option<String> {
        let rest = self.buf.trim().to_string();
        self.buf.clear();
        if rest.is_empty() {
            None
        } else {
            self.first_emitted = true;
            Some(rest)
        }
    }

    fn find_split_point(&self) -> Option<usize> {
        let mut paren_depth = 0usize;
        let mut angle_depth = 0usize;
        let mut straight_quote = false;
        let mut opened_at_char: Option<usize> = None;

        let chars: Vec<(usize, char)> = self.buf.char_indices().collect();
        for (ci, &(byte_idx, ch)) in chars.iter().enumerate() {
            match ch {
                '(' => {
                    if paren_depth == 0 && angle_depth == 0 && !straight_quote {
                        opened_at_char = Some(ci);
                    }
                    paren_depth += 1;
                }
                ')' => {
                    paren_depth = paren_depth.saturating_sub(1);
                    if paren_depth == 0 && angle_depth == 0 && !straight_quote {
                        opened_at_char = None;
                    }
                }
                '«' => {
                    if paren_depth == 0 && angle_depth == 0 && !straight_quote {
                        opened_at_char = Some(ci);
                    }
                    angle_depth += 1;
                }
                '»' => {
                    angle_depth = angle_depth.saturating_sub(1);
                    if paren_depth == 0 && angle_depth == 0 && !straight_quote {
                        opened_at_char = None;
                    }
                }
                '"' => {
                    straight_quote = !straight_quote;
                    if straight_quote && paren_depth == 0 && angle_depth == 0 {
                        opened_at_char = Some(ci);
                    } else if !straight_quote && paren_depth == 0 && angle_depth == 0 {
                        opened_at_char = None;
                    }
                }
                _ => {}
            }

            let inside = paren_depth > 0 || angle_depth > 0 || straight_quote;
            let safety_expired = opened_at_char
                .is_some_and(|start| ci.saturating_sub(start) >= UNCLOSED_DELIMITER_LIMIT);
            let next = chars.get(ci + 1).map(|&(_, c)| c);
            let after_closing = chars.get(ci + 2).map(|&(_, c)| c);

            let closes_single_delimiter = match next {
                Some('»') => angle_depth == 1 && paren_depth == 0 && !straight_quote,
                Some(')') => paren_depth == 1 && angle_depth == 0 && !straight_quote,
                Some('"') => straight_quote && paren_depth == 0 && angle_depth == 0,
                _ => false,
            };

            let delimiter_locked = inside && !safety_expired;

            if ch == '\n' && !delimiter_locked {
                if !self.buf[..byte_idx].trim().is_empty() {
                    return Some(byte_idx + ch.len_utf8());
                }
                continue;
            }

            if matches!(ch, '.' | '!' | '?')
                && (!delimiter_locked
                    || (closes_single_delimiter && after_closing.is_some_and(char::is_whitespace)))
            {
                if ch == '.' && next == Some('.') {
                    continue;
                }
                let (split_end, next_non_ws) = if next.is_some_and(char::is_whitespace) {
                    let nw = chars[ci + 1..]
                        .iter()
                        .map(|&(_, c)| c)
                        .find(|c| !c.is_whitespace());
                    (byte_idx + ch.len_utf8(), nw)
                } else if closes_single_delimiter && after_closing.is_some_and(char::is_whitespace)
                {
                    let next_byte = chars[ci + 1].0 + next.unwrap().len_utf8();
                    let nw = chars[ci + 2..]
                        .iter()
                        .map(|&(_, c)| c)
                        .find(|c| !c.is_whitespace());
                    (next_byte, nw)
                } else {
                    continue;
                };

                if ch == '.' && self.is_non_breaking_dot(byte_idx, next_non_ws) {
                    continue;
                }
                if self.buf[..split_end].trim().chars().count() >= MIN_CHUNK_CHARS {
                    return Some(split_end);
                }
            }

            if !delimiter_locked && !self.first_emitted && matches!(ch, ',' | ';' | ':' | '—') {
                if next.is_some_and(char::is_whitespace) {
                    let next_non_ws = chars[ci + 1..]
                        .iter()
                        .map(|&(_, c)| c)
                        .find(|c| !c.is_whitespace());
                    if matches!(next_non_ws, Some('«' | '"' | '(')) {
                        continue;
                    }
                    let prefix = self.buf[..byte_idx].trim();
                    if prefix.chars().count() >= MIN_CHUNK_CHARS
                        && prefix.split_whitespace().count() >= 4
                    {
                        return Some(byte_idx + ch.len_utf8());
                    }
                }
            }
        }
        None
    }

    fn is_non_breaking_dot(&self, dot_byte_idx: usize, next_non_ws: Option<char>) -> bool {
        let before = &self.buf[..dot_byte_idx];
        let token = before
            .rsplit(|c: char| c.is_whitespace() || matches!(c, '(' | '«' | '"' | ',' | ';' | ':'))
            .next()
            .unwrap_or("");
        if token.is_empty() {
            return false;
        }
        let mut tchars = token.chars();
        if let (Some(first), None) = (tchars.next(), tchars.next()) {
            if first.is_uppercase() {
                return true;
            }
        }
        if (1..=2).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_digit()) {
            return true;
        }
        let low = token.to_lowercase();
        let last_seg = low.rsplit('.').next().unwrap_or(&low);
        if ALWAYS_ABBR.contains(&low.as_str()) || ALWAYS_ABBR.contains(&last_seg) {
            return true;
        }
        if UNIT_ABBR.contains(&low.as_str()) || UNIT_ABBR.contains(&last_seg) {
            // Units like "кг." / "руб." stay joined to lowercase/digits, but break before a new capitalized sentence.
            return !next_non_ws.is_some_and(char::is_uppercase);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_decimals_ordinals_abbreviations_and_initials() {
        let mut c = SmartSentenceChunker::new();
        let input = "1. Встреча у д. 5 на ул. Ленина в 2026 г. и т.д. с А. С. Пушкиным про 23.5 кг. Итог готов! ";
        let out = c.push(input);
        assert_eq!(
            out,
            vec!["1. Встреча у д. 5 на ул. Ленина в 2026 г. и т.д. с А. С. Пушкиным про 23.5 кг."]
        );
        assert_eq!(c.flush().as_deref(), Some("Итог готов!"));
    }

    #[test]
    fn preserves_balanced_quotes_and_merges_short_fragments() {
        let mut c = SmartSentenceChunker::new();
        assert!(c.push("Привет! ").is_empty());
        assert!(c.push("Как дела?").is_empty());
        assert_eq!(c.flush().as_deref(), Some("Привет! Как дела?"));

        let mut c2 = SmartSentenceChunker::new();
        let out = c2.push("Он сказал: «Привет! Как дела?» А потом спокойно ушёл");
        assert_eq!(out, vec!["Он сказал: «Привет! Как дела?»"]);
        assert_eq!(c2.flush().as_deref(), Some("А потом спокойно ушёл"));
    }

    #[test]
    fn releases_unclosed_delimiter_safety_valve_past_180_chars() {
        let mut c = SmartSentenceChunker::new();
        let long_inner = "слово ".repeat(35);
        let text = format!("Начало «{long_inner}первое предложение. Второе предложение ");
        let out = c.push(&text);
        assert_eq!(out.len(), 1);
        assert!(out[0].ends_with("первое предложение."));
        assert_eq!(c.flush().as_deref(), Some("Второе предложение"));
    }

    #[test]
    fn matches_existing_sentence_buffer_behavior() {
        let mut c = SmartSentenceChunker::new();
        assert!(c.push("Температура 23.5").is_empty());
        let first = c.push(" градусов. Погода ");
        assert_eq!(first, vec!["Температура 23.5 градусов."]);
        let second = c.push("отличная!\nСкоро вечер");
        assert_eq!(second, vec!["Погода отличная!"]);
        assert_eq!(c.flush().as_deref(), Some("Скоро вечер"));
        assert!(c.flush().is_none());
    }
}
