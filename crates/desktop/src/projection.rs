const MAXIMUM_PREVIEW_BYTES: usize = 16_384;

#[derive(Default)]
pub(crate) struct Transcript {
    text: String,
}

impl Transcript {
    pub(crate) fn append(&mut self, delta: &str) {
        self.text.push_str(delta);
        if self.text.len() > MAXIMUM_PREVIEW_BYTES {
            let mut cutoff = self.text.len() - MAXIMUM_PREVIEW_BYTES;
            while !self.text.is_char_boundary(cutoff) {
                cutoff += 1;
            }
            self.text.drain(..cutoff);
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_unicode_is_bounded_without_splitting_characters() {
        let mut transcript = Transcript::default();
        for _ in 0..10_000 {
            transcript.append("你好 ");
        }
        assert!(transcript.text().len() <= MAXIMUM_PREVIEW_BYTES);
        assert!(transcript.text().ends_with("你好 "));
    }
}
