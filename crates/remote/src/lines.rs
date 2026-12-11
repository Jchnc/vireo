//! Cutting the output of a program run on the host into lines.
//!
//! The host decides what it prints, so a line is never held beyond a limit: a line
//! longer than that is left out whole, however it is split into chunks.

/// Cuts a byte stream into lines, whatever the chunks look like.
pub(crate) struct LineSplitter {
    pending: Vec<u8>,
    /// The longest line that is kept.
    limit: usize,
    /// Whether the line being read passed the limit, so the rest of it is dropped as it comes.
    skipping: bool,
}

impl LineSplitter {
    /// A splitter that keeps no line longer than `limit` bytes.
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            pending: Vec::new(),
            limit,
            skipping: false,
        }
    }

    /// The lines `data` completes, without their newlines.
    pub(crate) fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        let mut lines = Vec::new();
        let mut rest = data;
        while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
            let (head, tail) = rest.split_at(end);
            rest = &tail[1..];
            if std::mem::take(&mut self.skipping) {
                continue;
            }
            if self.pending.len() + head.len() > self.limit {
                self.pending.clear();
                continue;
            }
            self.pending.extend_from_slice(head);
            lines.push(std::mem::take(&mut self.pending));
        }
        if !self.skipping {
            if self.pending.len() + rest.len() > self.limit {
                self.pending.clear();
                self.skipping = true;
            } else {
                self.pending.extend_from_slice(rest);
            }
        }
        lines
    }

    /// The last line, when the output did not end with a newline.
    pub(crate) fn finish(&mut self) -> Option<Vec<u8>> {
        (!self.pending.is_empty()).then(|| std::mem::take(&mut self.pending))
    }
}

#[cfg(test)]
#[allow(clippy::assert_is_empty)]
mod tests {
    use super::*;

    #[test]
    fn output_is_cut_into_lines_across_chunks() {
        let mut splitter = LineSplitter::new(100);
        assert_eq!(splitter.push(b"one\ntw").len(), 1);
        assert_eq!(splitter.push(b"o\n\nthr"), [b"two".to_vec(), Vec::new()]);
        assert_eq!(splitter.push(b"ee"), Vec::<Vec<u8>>::new());
        assert_eq!(splitter.finish(), Some(b"three".to_vec()));
        assert_eq!(splitter.finish(), None);
    }

    #[test]
    fn a_line_over_the_limit_is_dropped_whole_and_the_next_one_is_read() {
        let mut splitter = LineSplitter::new(8);
        // Over the limit in one chunk, then in several.
        assert_eq!(splitter.push(b"too long a line\nok\n"), [b"ok".to_vec()]);
        assert!(splitter.push(b"1234").is_empty());
        assert!(splitter.push(b"56789").is_empty());
        assert!(splitter.push(b"more and more").is_empty());
        assert_eq!(splitter.push(b"still\nfine\n"), [b"fine".to_vec()]);
        assert_eq!(splitter.finish(), None);
        // Exactly the limit is kept.
        assert_eq!(splitter.push(b"12345678\n"), [b"12345678".to_vec()]);
    }

    #[test]
    fn a_line_that_never_ends_is_not_held() {
        let mut splitter = LineSplitter::new(64);
        for _ in 0..1000 {
            assert!(splitter.push(&[b'x'; 4096]).is_empty());
        }
        assert!(splitter.pending.len() <= 64);
        assert_eq!(splitter.push(b"\nnext\n"), [b"next".to_vec()]);
    }
}
