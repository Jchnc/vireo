//! Getting a connection back that was lost: how often to try, how long to wait between the tries,
//! and which failures are not worth trying again.
//!
//! A host that rebooted or a network that came back is reached again within moments, and one that
//! is gone for good is not worth hammering. The tries are few, and each waits longer than the one
//! before it.

use std::time::Duration;

use crate::error::RemoteError;

/// How many times a lost connection is tried again before the person is left to decide.
pub const RETRIES: u32 = 5;

/// How long to wait before try number `retry`, counting from zero: two seconds, then twice as
/// long each time, never more than half a minute.
pub fn delay(retry: u32) -> Duration {
    const FIRST: u64 = 2;
    const LONGEST: u64 = 30;
    Duration::from_secs((FIRST << retry.min(8)).min(LONGEST))
}

/// Whether a failed try may be followed by another. What needs the person (a password, a host key
/// to trust, a key that changed) or will not change by itself (a refused login) does not.
pub fn worth_retrying(error: &RemoteError) -> bool {
    matches!(
        error,
        RemoteError::Connect(_) | RemoteError::Timeout | RemoteError::Ssh(_) | RemoteError::Sftp(_)
    )
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    #[test]
    fn the_wait_doubles_and_stops_growing() {
        let waits: Vec<u64> = (0..7).map(|retry| delay(retry).as_secs()).collect();
        assert_eq!(waits, [2, 4, 8, 16, 30, 30, 30]);
        // However many times it was tried, the wait is a number of seconds.
        assert_eq!(delay(u32::MAX).as_secs(), 30);
        let total: u64 = (0..RETRIES).map(|retry| delay(retry).as_secs()).sum();
        assert_eq!(total, 60, "the tries span about a minute");
    }

    #[test]
    fn only_what_may_pass_by_itself_is_tried_again() {
        let down = RemoteError::Connect(io::Error::from(io::ErrorKind::ConnectionRefused));
        assert!(worth_retrying(&down));
        assert!(worth_retrying(&RemoteError::Timeout));
        assert!(worth_retrying(&RemoteError::Ssh("reset".to_owned())));
        for error in [
            RemoteError::Cancelled,
            RemoteError::HostKeyRejected,
            RemoteError::HostKeyChanged {
                fingerprint: "x".to_owned(),
            },
            RemoteError::AuthFailed {
                methods_tried: vec!["password".to_owned()],
            },
        ] {
            assert!(!worth_retrying(&error), "{error}");
        }
    }
}
