//! Reading a history in pages without walking it again for each.
//!
//! `git log --topo-order` has to sort the whole history before it can show the first commit,
//! which takes the better part of a second for a hundred thousand of them (a fraction of that
//! with a commit graph file). Asking for each page with `--skip` would pay that every time, so a
//! [`GraphWalk`] keeps one `git log` running and reads from it as pages are wanted: git waits,
//! blocked on a full pipe, until the next page is asked for.
//!
//! `git log` cannot filter by message or author at once, since a commit must match both
//! `--grep` and `--author`. A filtered walk reads every commit and keeps those that match the
//! message, the author, the id or the name of a branch or tag.

use std::io::{BufRead, BufReader, Read};
use std::process::{Child, ChildStdout};

use crate::cli::{Output, command_error, spawn_streaming};
use crate::error::GitError;
use crate::graph::{
    FILTER_FORMAT, FORMAT, GraphPage, GraphQuery, RECORD, Refs, matches_filter, parse_record,
};
use crate::repository::Repository;

/// A history being read, newest commit first.
pub struct GraphWalk {
    /// The `git log` reading, and what it prints; `None` for a history without commits.
    log: Option<(Child, BufReader<ChildStdout>)>,
    args: Vec<String>,
    refs: Refs,
    /// What commits must hold, lowercase; empty for every commit.
    filter: String,
    /// Whether any commit has been read, which tells a failure from an empty history.
    read_any: bool,
}

impl std::fmt::Debug for GraphWalk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GraphWalk")
            .field("args", &self.args)
            .finish_non_exhaustive()
    }
}

impl Repository {
    /// Starts reading the history `query` asks for. Commits come from [`GraphWalk::next_page`];
    /// drop the walk to stop git.
    ///
    /// # Errors
    /// Fails when git cannot run or cannot read the references.
    pub fn graph_walk(&self, query: &GraphQuery) -> Result<GraphWalk, GitError> {
        let filter = query.filter.trim().to_lowercase();
        let mut walk = GraphWalk {
            log: None,
            args: Vec::new(),
            refs: Refs::new(),
            filter,
            read_any: false,
        };
        if !self.has_head() {
            return Ok(walk);
        }
        walk.refs = self.graph_refs()?;
        walk.args = ["log", "--topo-order", "--no-color"]
            .map(str::to_owned)
            .into();
        walk.args.push(
            if walk.filter.is_empty() {
                FORMAT
            } else {
                FILTER_FORMAT
            }
            .to_owned(),
        );
        walk.args.extend(
            query
                .scope
                .revisions()
                .iter()
                .map(|name| (*name).to_owned()),
        );
        let mut child = spawn_streaming(self.workdir(), &walk.args)?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| GitError::Io("git printed nothing to read".to_owned()))?;
        walk.log = Some((child, BufReader::with_capacity(64 * 1024, stdout)));
        Ok(walk)
    }
}

impl GraphWalk {
    /// The next `limit` commits that match, which may be fewer at the end of the history.
    ///
    /// Blocks until git has produced them: call it from a background thread.
    ///
    /// # Errors
    /// Fails when git stopped with an error before showing any commit.
    pub fn next_page(&mut self, limit: usize) -> Result<GraphPage, GitError> {
        let mut commits = Vec::new();
        while commits.len() < limit {
            let Some((mut commit, body)) = self.next_commit()? else {
                break;
            };
            commit.refs = self.refs.get(&commit.id).cloned().unwrap_or_default();
            if self.filter.is_empty() || matches_filter(&commit, &body, &self.filter) {
                commits.push(commit);
            }
        }
        let more = commits.len() == limit && self.has_output();
        Ok(GraphPage { commits, more })
    }

    /// Whether git has more to print, apart from the line break that ends its last record.
    /// Waits for git's next byte.
    fn has_output(&mut self) -> bool {
        let Some((_, reader)) = self.log.as_mut() else {
            return false;
        };
        loop {
            let Ok(buffer) = reader.fill_buf() else {
                return false;
            };
            let blank = buffer
                .iter()
                .take_while(|byte| byte.is_ascii_whitespace())
                .count();
            if buffer.is_empty() {
                return false;
            }
            let left = blank < buffer.len();
            reader.consume(blank);
            if left {
                return true;
            }
        }
    }

    /// The next commit git prints, whether it matches or not; `None` at the end.
    fn next_commit(&mut self) -> Result<Option<(crate::GraphCommit, String)>, GitError> {
        let Some((_, reader)) = self.log.as_mut() else {
            return Ok(None);
        };
        let mut record = Vec::new();
        loop {
            record.clear();
            // A record not closed before the end is cut short, and is dropped.
            let read = reader
                .read_until(RECORD, &mut record)
                .map_err(|err| GitError::Io(err.to_string()))?;
            if read == 0 || record.pop() != Some(RECORD) {
                self.finish()?;
                return Ok(None);
            }
            self.read_any = true;
            if let Some(parsed) = parse_record(&String::from_utf8_lossy(&record)) {
                return Ok(Some(parsed));
            }
        }
    }

    /// Reaps git at the end of its output, and reports why it stopped when it did so in error.
    fn finish(&mut self) -> Result<(), GitError> {
        let Some((mut child, _)) = self.log.take() else {
            return Ok(());
        };
        let mut stderr = Vec::new();
        if let Some(mut pipe) = child.stderr.take() {
            let _ = pipe.read_to_end(&mut stderr);
        }
        let status = child.wait().map_err(|err| GitError::Io(err.to_string()))?;
        if status.success() || self.read_any {
            return Ok(());
        }
        Err(command_error(
            &self.args,
            &Output {
                stdout: Vec::new(),
                stderr,
                success: false,
                code: status.code(),
            },
        ))
    }
}

impl Drop for GraphWalk {
    fn drop(&mut self) {
        if let Some((mut child, _)) = self.log.take() {
            // Git is blocked writing to a pipe nobody reads: end it, and reap it.
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
