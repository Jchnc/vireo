//! "Did you mean …?": the known name a mistyped one is nearest to.

/// The candidate nearest to `word` when it is near enough to be the same word
/// misspelled: a letter wrong, missing, added or two swapped, in any case.
/// The first of equally near candidates wins.
pub(crate) fn closest<'a>(
    word: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    let word: Vec<char> = word.to_lowercase().chars().collect();
    // Short words tolerate one slip, long ones up to three.
    let limit = (word.len() / 3).clamp(1, 3);
    candidates
        .into_iter()
        .map(|candidate| {
            let letters: Vec<char> = candidate.to_lowercase().chars().collect();
            (distance(&word, &letters), candidate)
        })
        .filter(|(distance, _)| *distance <= limit)
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, candidate)| candidate)
}

/// The Damerau-Levenshtein distance of two words: how many letters must be
/// added, removed, changed or swapped with a neighbour to turn one into the
/// other.
fn distance(a: &[char], b: &[char]) -> usize {
    let mut rows: Vec<Vec<usize>> = vec![(0..=b.len()).collect()];
    for (i, &left) in a.iter().enumerate() {
        let mut row = vec![i + 1];
        for (j, &right) in b.iter().enumerate() {
            let substitution = rows[i][j] + usize::from(left != right);
            let mut best = substitution.min(rows[i][j + 1] + 1).min(row[j] + 1);
            if i > 0 && j > 0 && left == b[j - 1] && a[i - 1] == right {
                best = best.min(rows[i - 1][j - 1] + 1);
            }
            row.push(best);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEYS: [&str; 4] = [
        "editor.font_size",
        "editor.tab_size",
        "files.auto_save",
        "window.zoom",
    ];

    #[test]
    fn a_slip_of_a_letter_finds_the_name() {
        assert_eq!(closest("editor.tab_sise", KEYS), Some("editor.tab_size"));
        assert_eq!(closest("editor.fontsize", KEYS), Some("editor.font_size"));
        assert_eq!(closest("files.auto_sav", KEYS), Some("files.auto_save"));
        assert_eq!(closest("Window.Zoom", KEYS), Some("window.zoom"));
    }

    #[test]
    fn two_swapped_letters_count_as_one_slip() {
        assert_eq!(closest("window.zomo", KEYS), Some("window.zoom"));
        assert_eq!(closest("wnidow.zoom", KEYS), Some("window.zoom"));
    }

    #[test]
    fn names_that_are_nothing_alike_suggest_nothing() {
        assert_eq!(closest("terminal.shell", KEYS), None);
        assert_eq!(closest("zzz", KEYS), None);
        assert_eq!(closest("x", KEYS), None);
        assert_eq!(closest("anything", []), None);
    }

    #[test]
    fn the_nearer_candidate_wins() {
        assert_eq!(
            closest("tab_sise", ["tab_size", "tab_sizes", "tabs"]),
            Some("tab_size")
        );
    }
}
