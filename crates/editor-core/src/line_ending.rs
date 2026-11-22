use std::borrow::Cow;

/// Line ending style of a file on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEnding {
    /// `\n`, used by Unix and macOS.
    #[default]
    Lf,
    /// `\r\n`, used by Windows.
    CrLf,
}

impl LineEnding {
    /// The platform's conventional line ending, used for new files.
    pub fn native() -> Self {
        if cfg!(windows) { Self::CrLf } else { Self::Lf }
    }

    /// Line ending used by the majority of lines in `text`.
    ///
    /// Text without line breaks reports [`LineEnding::native`].
    pub fn detect(text: &str) -> Self {
        let crlf = text.matches("\r\n").count();
        let lf = text.matches('\n').count() - crlf;
        match (crlf, lf) {
            (0, 0) => Self::native(),
            (crlf, lf) if crlf > lf => Self::CrLf,
            _ => Self::Lf,
        }
    }

    /// The characters that terminate a line.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
        }
    }

    /// Converts every `\r\n` and lone `\r` in `text` to `\n`.
    pub fn normalize(text: &str) -> Cow<'_, str> {
        if !text.contains('\r') {
            return Cow::Borrowed(text);
        }
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_majority_style() {
        assert_eq!(LineEnding::detect("a\r\nb\r\nc\n"), LineEnding::CrLf);
        assert_eq!(LineEnding::detect("a\nb\nc\r\n"), LineEnding::Lf);
        assert_eq!(LineEnding::detect("abc"), LineEnding::native());
    }

    #[test]
    fn normalizes_all_styles_to_lf() {
        assert_eq!(LineEnding::normalize("a\r\nb\rc\n"), "a\nb\nc\n");
        assert!(matches!(LineEnding::normalize("a\nb"), Cow::Borrowed(_)));
    }
}
