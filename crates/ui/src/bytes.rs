//! Sizes of files as people read them.

/// A count of bytes in words, to one decimal from a kilobyte up: `830 B`, `1.2 KB`, `4.0 MB`,
/// `1.0 GB`. A kilobyte is 1024 bytes, as file managers count it.
#[expect(clippy::cast_precision_loss, reason = "a size shown to one decimal")]
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_given_in_the_largest_unit_they_reach() {
        assert_eq!(size_text(0), "0 B");
        assert_eq!(size_text(1023), "1023 B");
        assert_eq!(size_text(1024), "1.0 KB");
        assert_eq!(size_text(256 << 10), "256.0 KB");
        assert_eq!(size_text(5 << 20), "5.0 MB");
        assert_eq!(size_text(1 << 30), "1.0 GB");
        assert_eq!(size_text(3 << 40), "3072.0 GB");
    }
}
