//! Stress tests: the model's EZCP generator, built into a fixed runner, writes random inputs for every
//! tier, and the solutions are cross-checked on them with cpprunner.

use crate::cargo::Cargo;
use crate::ladder::Ladder;
use crate::{Result, read, runner};
use cpprunner::{Check, Limits, RunResult, Runner};
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const DIR: &str = "stress";
/// The build folder of the C++ programs, under [`DIR`].
pub const BUILD: &str = "build";
/// The inputs, under [`DIR`].
const INPUTS: &str = "inputs";
const MAIN: &str = include_str!("../templates/runner/stress.rs");
/// Stress tests per tier.
const TESTS: usize = 50;
/// More measurements of a run near the time limit, as a time-out rejects a candidate.
const TIMING_RETRIES: usize = 2;

pub struct Candidate {
    pub name: String,
    pub source: PathBuf,
    /// The tiers it is meant to solve.
    pub tiers: Vec<usize>,
}

/// The runner's output.
#[derive(Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
enum Generated {
    Done,
    Panicked { message: String },
}

/// The runner around the generator.
pub struct Generator {
    dir: PathBuf,
    executable: PathBuf,
    tiers: usize,
    limits: Limits,
}

impl Generator {
    /// Builds the runner around `generator`. The inner error holds rustc's errors.
    pub fn build(cargo: &Cargo, dir: &Path, generator: &Path, ladder: &Ladder) -> Result<std::result::Result<Self, String>> {
        let main = runner::main_source(MAIN, &[("GENERATOR", generator)])?;
        Ok(runner::build(cargo, dir, DIR, &main)?.map(|executable| Self {
            dir: dir.to_owned(),
            executable,
            tiers: ladder.rungs.len(),
            limits: Limits::new().with_time_ms(ladder.time_limit_ms.into()).with_memory_mb(ladder.memory_limit_mb.into()),
        }))
    }

    /// The stress tests of every tier. The inner error is where the generator or a validator panicked.
    pub fn generate(&self) -> Result<std::result::Result<Stress, String>> {
        let dir = self.dir.join(INPUTS);
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(runner::io(&dir))?;
        }
        let args = [dir.display().to_string(), self.tiers.to_string(), TESTS.to_string()];
        if let Generated::Panicked { message } = runner::run(&self.executable, &self.dir, &args)? {
            return Ok(Err(message));
        }
        let read_tier = |tier: usize| (0..TESTS).map(|test| read(&dir.join(format!("{:02}", tier + 1)).join(format!("{:03}.in", test + 1))).map(Arc::from)).collect();
        let inputs = (0..self.tiers).map(read_tier).collect::<Result<_>>()?;
        Ok(Ok(Stress { inputs, limits: self.limits }))
    }
}

pub struct Stress {
    /// Per tier.
    inputs: Vec<Vec<Arc<str>>>,
    limits: Limits,
}

impl Stress {
    /// Runs every tier's tests, checking each candidate meant to solve it against the official
    /// solution: the first full one left. A time-out, memory overrun or crash rejects a candidate; a
    /// wrong answer is a vote against the official solution, which is rejected instead when outvoted.
    /// `rejected` holds each candidate's reason, `None` while it is left. Returns the official solution.
    pub fn check(&self, runner: &Runner, candidates: &[Candidate], rejected: &mut [Option<String>]) -> Result<usize> {
        runner.set_timing_retries(TIMING_RETRIES);
        loop {
            let left: Vec<_> = (0..candidates.len()).filter(|&i| rejected[i].is_none()).collect();
            let official = *left
                .iter()
                .find(|&&i| candidates[i].tiers.len() == self.inputs.len())
                .ok_or_else(|| crate::Error::Invalid("no full solution is left".to_owned()))?;
            let others: Vec<_> = left.into_iter().filter(|&i| i != official).collect();
            if self.vote(runner, candidates, official, &others, rejected)? {
                return Ok(official);
            }
        }
    }

    /// Whether the official solution held.
    fn vote(&self, runner: &Runner, candidates: &[Candidate], official: usize, others: &[usize], rejected: &mut [Option<String>]) -> Result<bool> {
        let answers = match self.answers(runner, &read(&candidates[official].source)?)? {
            Ok(answers) => answers,
            Err(failure) => {
                rejected[official] = Some(format!("{failure} as the official solution"));
                return Ok(false);
            }
        };
        let sources = others.iter().map(|&i| read(&candidates[i].source)).collect::<Result<Vec<_>>>()?;
        let mut wrong = Vec::new();
        let mut agree = 0;
        for (&i, failure) in others.iter().zip(self.first_failures(runner, candidates, others, &sources, &answers)?) {
            let Some((tier, verdict)) = failure else {
                agree += 1;
                continue;
            };
            let reason = format!("{verdict} on tier {}", tier + 1);
            if verdict == "WA" {
                wrong.push((i, reason));
            } else {
                rejected[i] = Some(reason);
            }
        }
        // The official solution is on the side of those that agree, and wins ties.
        if wrong.len() > agree + 1 {
            rejected[official] = Some("outvoted".to_owned());
            return Ok(false);
        }
        for (i, reason) in wrong {
            rejected[i] = Some(reason);
        }
        Ok(true)
    }

    /// The official solution's output on every input, else how it failed.
    fn answers(&self, runner: &Runner, source: &str) -> Result<std::result::Result<Vec<Vec<Arc<str>>>, String>> {
        let spawn_tier = |inputs: &Vec<Arc<str>>| inputs.iter().map(|input| runner.spawn(source, input.clone(), self.limits)).collect::<cpprunner::Result<Vec<_>>>();
        let runs = self.inputs.iter().map(spawn_tier).collect::<cpprunner::Result<Vec<_>>>()?;
        let mut answers = Vec::new();
        for (tier, runs) in runs.into_iter().enumerate() {
            let mut outputs = Vec::new();
            // Returning early cancels the runs left.
            for run in runs {
                match run.wait()? {
                    RunResult::Ok { output, .. } => outputs.push(Arc::from(output)),
                    failure => return Ok(Err(format!("{} on tier {}", verdict(&failure), tier + 1))),
                }
            }
            answers.push(outputs);
        }
        Ok(Ok(answers))
    }

    /// Each of `others`' first failed tier and verdict, `None` if it passed every tier it is meant to
    /// solve. A candidate's runs stop at its first failure.
    fn first_failures(&self, runner: &Runner, candidates: &[Candidate], others: &[usize], sources: &[String], answers: &[Vec<Arc<str>>]) -> Result<Vec<Option<(usize, &'static str)>>> {
        let mut runs = Vec::new();
        for (tier, (inputs, answers)) in self.inputs.iter().zip(answers).enumerate() {
            for (k, source) in sources.iter().enumerate().filter(|(k, _)| candidates[others[*k]].tiers.contains(&tier)) {
                for (input, answer) in inputs.iter().zip(answers) {
                    let run = runner.spawn_checked(source.as_str(), input.clone(), answer.clone(), &Check::Tokens, self.limits)?;
                    runs.push((k, tier, Some(run)));
                }
            }
        }
        let mut failures = vec![None; others.len()];
        for j in 0..runs.len() {
            let (k, tier) = (runs[j].0, runs[j].1);
            let Some(run) = runs[j].2.take() else { continue };
            let result = run.wait()?;
            if !matches!(result, RunResult::Ok { output: true, .. }) {
                failures[k] = Some((tier, verdict(&result)));
                // Dropping a run cancels it.
                runs[j + 1..].iter_mut().filter(|(other, _, _)| *other == k).for_each(|(_, _, run)| *run = None);
            }
        }
        Ok(failures)
    }
}

/// `WA` for a run that ended normally.
const fn verdict<T>(result: &RunResult<T>) -> &'static str {
    match result {
        RunResult::Ok { .. } => "WA",
        RunResult::TimedOut => "TLE",
        RunResult::MemoryLimitExceeded => "MLE",
        RunResult::ExitCode(_) | RunResult::Signal(_) | RunResult::OutputLimitExceeded => "RTE",
    }
}
