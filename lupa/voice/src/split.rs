const MAX_PHRASE: usize = 200;

fn is_boundary(c: char) -> bool {
    matches!(c, ',' | ';' | ':' | '.' | '!' | '?' | '\n')
}

pub(crate) struct Splitter {
    buf: String,
}

impl Splitter {
    pub(crate) fn new() -> Self {
        Self { buf: String::new() }
    }

    pub(crate) fn push(&mut self, chunk: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut start = 0;
        for (i, ch) in chunk.char_indices() {
            if is_boundary(ch) {
                let end = i + ch.len_utf8();
                self.buf.push_str(&chunk[start..end]);
                self.emit(&mut out);
                start = end;
            }
        }
        self.buf.push_str(&chunk[start..]);
        loop {
            let split = self
                .buf
                .char_indices()
                .find(|&(i, c)| i >= MAX_PHRASE && c.is_whitespace())
                .map(|(i, _)| i);
            let Some(idx) = split else { break };
            let head: String = self.buf[..idx].to_string();
            let tail: String = self.buf[idx..].trim_start().to_string();
            self.buf = head;
            self.emit(&mut out);
            self.buf = tail;
        }
        out
    }

    pub(crate) fn finish(&mut self) -> Option<String> {
        let mut out = Vec::new();
        self.emit(&mut out);
        out.pop()
    }

    fn emit(&mut self, out: &mut Vec<String>) {
        let phrase = self.buf.trim();
        if !phrase.is_empty() {
            out.push(phrase.to_string());
        }
        self.buf.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_at_clause_boundary_within_chunk() {
        let mut s = Splitter::new();
        assert_eq!(s.push("Hello, world"), vec!["Hello,"]);
        assert_eq!(s.finish().as_deref(), Some("world"));
    }

    #[test]
    fn waits_across_chunks_for_boundary() {
        let mut s = Splitter::new();
        assert!(s.push("Hel").is_empty());
        assert!(s.push("lo th").is_empty());
        assert_eq!(s.push("ere."), vec!["Hello there."]);
        assert!(s.finish().is_none());
    }

    #[test]
    fn punctuation_in_next_chunk_splits_cleanly() {
        let mut s = Splitter::new();
        assert!(s.push("One").is_empty());
        assert_eq!(s.push(" two? Three!"), vec!["One two?", "Three!"]);
    }

    #[test]
    fn run_on_text_flushes_at_word_boundary() {
        let mut s = Splitter::new();
        let long = "word ".repeat(100);
        let parts = s.push(&long);
        assert!(!parts.is_empty());
        assert!(parts.iter().all(|p| p.len() <= MAX_PHRASE + 8));
        let rest = s.finish().unwrap();
        assert!(rest.len() <= MAX_PHRASE + 8);
    }

    #[test]
    fn ignores_blank_text() {
        let mut s = Splitter::new();
        assert!(s.push("   \n  ").is_empty());
        assert!(s.finish().is_none());
    }
}
