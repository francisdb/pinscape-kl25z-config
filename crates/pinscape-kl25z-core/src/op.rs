//! One operation on a device in the log: a start line and an end line
//! with the same trace ID, the duration and what came of it.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::time::Instant;

pub struct Operation {
    trace: String,
    what: String,
    began: Instant,
    ended: bool,
}

impl Operation {
    pub fn start(what: impl Into<String>) -> Self {
        let what = what.into();
        // Random enough to tell operations apart, without a dependency.
        let half = || RandomState::new().hash_one(std::process::id());
        let trace = format!("{:016x}{:016x}", half(), half());
        log::info!("{what}: started, trace {trace}");
        Self {
            trace,
            what,
            began: Instant::now(),
            ended: false,
        }
    }

    pub fn completed(mut self, outcome: &str) {
        self.ended = true;
        let (what, ms, trace) = (&self.what, self.began.elapsed().as_millis(), &self.trace);
        log::info!("{what}: completed in {ms} ms: {outcome}, trace {trace}");
    }

    pub fn failed(mut self, why: &str) {
        self.ended = true;
        let (what, ms, trace) = (&self.what, self.began.elapsed().as_millis(), &self.trace);
        log::error!("{what}: failed after {ms} ms: {why}, trace {trace}");
    }

    /// Ends with the result's own outcome.
    pub fn end<T, E: std::fmt::Display>(self, result: &Result<T, E>, outcome: &str) {
        match result {
            Ok(_) => self.completed(outcome),
            Err(e) => self.failed(&e.to_string()),
        }
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        if !self.ended {
            let (what, ms, trace) = (&self.what, self.began.elapsed().as_millis(), &self.trace);
            log::warn!("{what}: abandoned after {ms} ms, trace {trace}");
        }
    }
}
