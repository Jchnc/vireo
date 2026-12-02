//! How far the reading of a large file has got, which the reader reports and the windows that
//! show the file read, so that a wait of seconds is a bar and not a mystery.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// How much of a file has been read, and whether reading the rest failed. Shared between the
/// thread that reads and everything that shows the buffer the file is read into; see
/// [`crate::Buffer::open_start`].
///
/// The reader adds to it once for each chunk it takes in, so reading it costs the reader an
/// atomic store and the windows an atomic load.
#[derive(Debug)]
pub struct ReadProgress {
    total: u64,
    read: AtomicU64,
    failure: Mutex<Option<String>>,
}

impl ReadProgress {
    /// Progress of reading a file of `total` bytes, none of it read yet.
    pub fn new(total: u64) -> Self {
        Self {
            total,
            read: AtomicU64::new(0),
            failure: Mutex::new(None),
        }
    }

    /// The size of the file when reading it began.
    pub fn total(&self) -> u64 {
        self.total
    }

    /// How many bytes of the file have been read.
    pub fn read(&self) -> u64 {
        self.read.load(Ordering::Relaxed)
    }

    /// The share of the file that has been read, from 0 to 1. A file that grew while it was read
    /// does not go past 1, and a file that is empty or whose size is not known stays at 0.
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "a share shown to a whole percent, of sizes far under what a float keeps exactly"
    )]
    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (self.read() as f64 / self.total as f64).min(1.0) as f32
    }

    /// Notes that the reader took in `bytes` more.
    pub fn advance(&self, bytes: usize) {
        self.read
            .fetch_add(u64::try_from(bytes).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    /// Why the rest of the file could not be read, once it could not.
    pub fn failure(&self) -> Option<String> {
        self.failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Notes that the rest of the file could not be read, for `reason`.
    pub fn fail(&self, reason: impl Into<String>) {
        *self
            .failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(reason.into());
    }

    /// Starts again, for another try at reading the file: nothing is read, nothing failed.
    pub fn restart(&self) {
        self.read.store(0, Ordering::Relaxed);
        *self
            .failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_share_read_goes_from_nothing_to_all_and_no_further() {
        let progress = ReadProgress::new(200);
        assert!(progress.fraction().abs() < f32::EPSILON);
        progress.advance(50);
        assert!((progress.fraction() - 0.25).abs() < 1e-6);
        progress.advance(400);
        assert!((progress.fraction() - 1.0).abs() < f32::EPSILON);
        assert_eq!(progress.read(), 450);
    }

    #[test]
    fn a_file_of_no_known_size_reads_as_not_started() {
        let progress = ReadProgress::new(0);
        progress.advance(10);
        assert!(progress.fraction().abs() < f32::EPSILON);
    }

    #[test]
    fn a_failure_is_kept_until_another_try_starts() {
        let progress = ReadProgress::new(10);
        assert_eq!(progress.failure(), None);
        progress.advance(4);
        progress.fail("the disk went away");
        assert_eq!(progress.failure().as_deref(), Some("the disk went away"));
        progress.restart();
        assert_eq!(progress.failure(), None);
        assert_eq!(progress.read(), 0);
    }
}
