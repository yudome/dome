#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Delta {
    pub backspaces: usize,
    pub text: String,
}

impl Delta {
    pub fn is_empty(&self) -> bool {
        self.backspaces == 0 && self.text.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Dictation {
    typed: String,
}

impl Dictation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn current(&self) -> &str {
        &self.typed
    }

    pub fn update(&mut self, partial: &str) -> Delta {
        let keep = common_prefix_chars(&self.typed, partial);
        let backspaces = self.typed.chars().count() - keep;
        let text: String = partial.chars().skip(keep).collect();
        self.typed = partial.to_owned();
        Delta { backspaces, text }
    }

    pub fn commit(&mut self, final_text: &str) -> Delta {
        let delta = self.update(final_text);
        self.typed.clear();
        delta
    }
}

fn common_prefix_chars(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delta(backspaces: usize, text: &str) -> Delta {
        Delta {
            backspaces,
            text: text.to_owned(),
        }
    }

    #[test]
    fn first_partial_types_everything() {
        let mut dictation = Dictation::new();
        assert_eq!(dictation.update("hel"), delta(0, "hel"));
        assert_eq!(dictation.current(), "hel");
    }

    #[test]
    fn append_emits_only_suffix() {
        let mut dictation = Dictation::new();
        dictation.update("hel");
        assert_eq!(dictation.update("hello"), delta(0, "lo"));
    }

    #[test]
    fn revision_backspaces_to_divergence() {
        let mut dictation = Dictation::new();
        dictation.update("hello");
        assert_eq!(dictation.update("help"), delta(2, "p"));
        assert_eq!(dictation.update("world"), delta(4, "world"));
    }

    #[test]
    fn full_replacement() {
        let mut dictation = Dictation::new();
        dictation.update("hello");
        assert_eq!(dictation.update("world"), delta(5, "world"));
    }

    #[test]
    fn truncation_only_backspaces() {
        let mut dictation = Dictation::new();
        dictation.update("hello");
        assert_eq!(dictation.update("he"), delta(3, ""));
        assert_eq!(dictation.update(""), delta(2, ""));
    }

    #[test]
    fn identical_partial_is_noop() {
        let mut dictation = Dictation::new();
        dictation.update("same");
        assert_eq!(dictation.update("same"), delta(0, ""));
        assert!(dictation.update("same").is_empty());
    }

    #[test]
    fn empty_partial_is_noop_initially() {
        let mut dictation = Dictation::new();
        assert_eq!(dictation.update(""), delta(0, ""));
    }

    #[test]
    fn commit_revises_and_resets() {
        let mut dictation = Dictation::new();
        dictation.update("hello wor");
        assert_eq!(dictation.commit("hello world."), delta(0, "ld."));
        assert_eq!(dictation.current(), "");
        assert_eq!(dictation.update("next"), delta(0, "next"));
    }

    #[test]
    fn commit_without_partial_types_all() {
        let mut dictation = Dictation::new();
        assert_eq!(dictation.commit("done"), delta(0, "done"));
        assert_eq!(dictation.current(), "");
    }

    #[test]
    fn commit_matches_partial_is_noop_and_resets() {
        let mut dictation = Dictation::new();
        dictation.update("done");
        assert_eq!(dictation.commit("done"), delta(0, ""));
        assert_eq!(dictation.current(), "");
    }

    #[test]
    fn unicode_counts_chars_not_bytes() {
        let mut dictation = Dictation::new();
        dictation.update("h\u{e9}llo");
        assert_eq!(dictation.update("hello"), delta(4, "ello"));
        assert_eq!(dictation.update("h\u{e9}llo!"), delta(4, "\u{e9}llo!"));
    }

    #[test]
    fn minimality_never_retypes_common_prefix() {
        let mut dictation = Dictation::new();
        dictation.update("the quick brown");
        let out = dictation.update("the quick brown fox");
        assert_eq!(out.backspaces, 0);
        assert_eq!(out.text, " fox");
        let out = dictation.update("the quick red fox");
        assert_eq!(out.backspaces, 9);
        assert_eq!(out.text, "red fox");
    }
}
