//! EZCP's JSON report, as far as the check runner reads it. Everything counts from zero.

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Report {
    pub error: Option<ReportError>,
    pub partials: Vec<Partial>,
    pub mismatches: Vec<Mismatch>,
}

#[derive(Debug, Deserialize)]
pub struct ReportError {
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Deserialize)]
pub struct Partial {
    /// One per subtask, once the tests are finished.
    pub results: Vec<SubtaskResult>,
}

#[derive(Debug, Deserialize)]
pub struct SubtaskResult {
    pub passed: bool,
    pub time_ms: u64,
}

/// A partial solution doing other than declared.
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Mismatch {
    /// `WA`, `TLE`, `MLE` or `RTE` on a subtask it is declared to pass.
    Fails { solution: usize, subtask: usize, verdict: String },
    /// Nothing breaks it on a subtask it is declared to fail.
    Passes { solution: usize, subtask: usize },
}

impl ReportError {
    /// The official solution's verdict, if failing is what ended the run.
    #[must_use]
    pub fn official_verdict(&self) -> Option<&'static str> {
        match self.kind.as_str() {
            "SolutionTimedOut" => Some("TLE"),
            "SolutionOutOfMemory" => Some("MLE"),
            "SolutionCrash" => Some("RTE"),
            "SolutionFailed" => Some("WA"),
            _ => None,
        }
    }

    /// Only the mismatches stopped the run, which keeps going past them.
    #[must_use]
    pub fn is_mismatch(&self) -> bool {
        self.kind == "DeclarationsMismatch"
    }

    /// A generator panicked or is not reproducible, or a validator rejected a test.
    #[must_use]
    pub fn is_panic(&self) -> bool {
        matches!(self.kind.as_str(), "GeneratorPanicked" | "GeneratorNotReproducible" | "ValidatorRejected")
    }
}
