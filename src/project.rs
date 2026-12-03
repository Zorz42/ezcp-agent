//! The EZCP project: the generator, the test plan, the task and its solutions. It is run through a
//! runner, and the subtasks each partial solution is declared to pass are corrected from the outcome.

use crate::cargo::Cargo;
use crate::ladder::Subtask;
use crate::report::{Mismatch, Report};
use crate::{Error, Result, runner};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

pub const DIR: &str = "ezcp";
pub const CHECK_DIR: &str = "check";
const MANIFEST: &str = include_str!("../templates/project/Cargo.toml");
const MAIN: &str = include_str!("../templates/project/main.rs");
const GITIGNORE: &str = include_str!("../templates/project/gitignore");
const CHECK_MAIN: &str = include_str!("../templates/runner/check.rs");
const OFFICIAL: &str = "official.cpp";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A confirmed rung: correct on its subtasks, too slow or wrong on the others.
    Subtask,
    /// The intended algorithm written plainly: must pass everything.
    Unoptimized,
    /// A slower algorithm micro-optimized: must fail the full subtask.
    Micro,
    /// Must fail the subtask it is aimed at.
    Wrong { subtask: usize },
}

#[derive(Debug, Clone)]
pub struct Partial {
    pub kind: Kind,
    pub name: String,
    /// Under `solutions/`.
    pub file: String,
    /// Subtasks, counted from 0.
    pub passes: Vec<usize>,
}

pub struct Project {
    pub dir: PathBuf,
    pub title: String,
    pub time_limit_ms: u32,
    pub memory_limit_mb: u32,
    pub subtasks: Vec<Subtask>,
    pub partials: Vec<Partial>,
    pub seeds: bool,
}

pub enum Outcome {
    Passed(Report),
    /// A generator or validator panicked: the test plan has to change.
    Panicked(String),
}

pub struct Check {
    dir: PathBuf,
    executable: PathBuf,
}

/// A Cargo package name from the task directory's name.
fn package_name(dir: &Path) -> String {
    let name = dir.file_name().map(|name| name.to_string_lossy().to_lowercase()).unwrap_or_default();
    let name: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let name = name.trim_matches('-');
    if name.starts_with(|c: char| c.is_ascii_alphabetic()) { name.to_owned() } else { format!("task-{name}") }
}

/// What a mismatch makes of a partial solution.
enum Correction {
    Quiet,
    Note(String),
    Drop(String),
}

impl Project {
    #[must_use]
    pub fn generator(&self) -> PathBuf {
        self.dir.join("src").join("generator.rs")
    }

    #[must_use]
    pub fn tests(&self) -> PathBuf {
        self.dir.join("src").join("tests.rs")
    }

    fn task(&self) -> PathBuf {
        self.dir.join("src").join("task.rs")
    }

    fn solutions(&self) -> PathBuf {
        self.dir.join("solutions")
    }

    #[must_use]
    pub fn solution(&self, partial: &Partial) -> PathBuf {
        self.solutions().join(&partial.file)
    }

    /// Replaces `solutions/` with the official solution and the partial ones' `sources`.
    pub fn write_solutions(&self, official: &str, sources: &[String]) -> Result<()> {
        let dir = self.solutions();
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(runner::io(&dir))?;
        }
        runner::write(&dir.join(OFFICIAL), official)?;
        for (partial, source) in self.partials.iter().zip(sources) {
            runner::write(&dir.join(&partial.file), source)?;
        }
        Ok(())
    }

    /// Everything but the sources written separately.
    pub fn write(&self, task_dir: &Path) -> Result<()> {
        let manifest = MANIFEST.replace("{NAME}", &package_name(task_dir)).replace("{EZCP}", &runner::ezcp_dependency());
        let run = if self.seeds { "cargo run --release -- --seeds" } else { "cargo run --release" };
        runner::write(&self.dir.join("Cargo.toml"), &manifest)?;
        runner::write(&self.dir.join(".gitignore"), GITIGNORE)?;
        runner::write(&self.dir.join("src").join("main.rs"), &MAIN.replace("{RUN}", run))?;
        runner::write(&self.task(), &self.task_source())
    }

    fn task_source(&self) -> String {
        let mut source = String::from(
            "//! Written by ezcp-agent: the verified solutions, each declared with the subtasks it passes.\n\n\
             use crate::generator::{self, Input};\nuse ezcp::{Subtask, Task};\nuse std::path::Path;\n\n\
             pub fn task(path: &Path) -> Task<Input> {\n",
        );
        let _ = writeln!(source, "    Task::new({:?}, path)", self.title);
        let _ = writeln!(source, "        .with_solution_source(include_str!(\"../solutions/{OFFICIAL}\"))");
        let _ = writeln!(source, "        .with_time_limit({})", self.time_limit_ms);
        let _ = writeln!(source, "        .with_memory_limit({})", self.memory_limit_mb);
        // Solutions meant to fail stop at their first failure in the final run; the tests stay the same.
        let _ = writeln!(source, "        .with_fail_fast(true)");
        for subtask in &self.subtasks {
            let _ = writeln!(source, "        .with_subtask(subtask({}, {:?}, {}))", subtask.points, subtask.constraints.join(", "), subtask.tier);
        }
        for partial in &self.partials {
            let _ = writeln!(
                source,
                "        .with_partial_solution({:?}, include_str!(\"../solutions/{}\"), &{:?})",
                partial.name, partial.file, partial.passes
            );
            // Elsewhere it fails with the solution it was made from, so one test shows it.
            if let Kind::Wrong { subtask: aim } = partial.kind {
                for subtask in (0..self.subtasks.len()).filter(|s| *s != aim && !partial.passes.contains(s)) {
                    let _ = writeln!(source, "        .with_partial_min_failures({subtask}, 1)");
                }
            }
        }
        source.push_str(
            "}\n\nfn subtask(points: i32, name: &str, tier: usize) -> Subtask<Input> {\n    \
             crate::tests::tests(Subtask::new(points, name), tier).with_validator(move |input: &Input| generator::validate(input, tier))\n}\n",
        );
        source
    }

    /// Builds the check runner. The inner error holds rustc's errors.
    pub fn build_check(&self, cargo: &Cargo, dir: &Path) -> Result<std::result::Result<Check, String>> {
        let main = runner::main_source(CHECK_MAIN, &[("GENERATOR", &self.generator()), ("TASK", &self.task()), ("TESTS", &self.tests())])?;
        Ok(runner::build(cargo, dir, CHECK_DIR, &main)?.map(|executable| Check { dir: dir.to_owned(), executable }))
    }

    /// Runs the task until it passes, correcting the declarations after each run that does not, and
    /// rebuilding with them. `note` gets each correction worth telling.
    pub fn verify(&mut self, task_dir: &Path, cargo: &Cargo, mut check: Check, note: &mut impl FnMut(&str)) -> Result<Outcome> {
        let mode = if self.seeds { "seeds" } else { "files" };
        let args = [fs::canonicalize(&self.dir).map_err(runner::io(&self.dir))?.display().to_string(), mode.to_owned()];
        // A run reports every mismatch; only the subtasks a correction moves can mismatch again.
        for _ in 0..=2 * self.subtasks.len() {
            let report: Report = runner::run(&check.executable, &self.dir, &args)?;
            match &report.error {
                None => return Ok(Outcome::Passed(report)),
                Some(error) if error.is_panic() => return Ok(Outcome::Panicked(error.message.clone())),
                Some(error) if !error.is_mismatch() => {
                    let failure = error.official_verdict().map_or_else(|| format!("the EZCP run failed: {}", error.message), |verdict| format!("the official solution fails a test: {verdict}"));
                    return Err(Error::Invalid(failure));
                }
                Some(_) => self.correct_all(&report.mismatches, note)?,
            }
            self.write(task_dir)?;
            check = self.build_check(cargo, &check.dir)?.map_err(|errors| Error::Invalid(format!("task.rs does not compile: {errors}")))?;
        }
        Err(Error::Invalid("the declared subtasks keep changing".to_owned()))
    }

    /// A partial solution's slowest time in `report`, if it passed everything.
    #[must_use]
    pub fn slowest_ms(&self, report: &Report, name: &str) -> Option<u64> {
        let index = self.partials.iter().position(|partial| partial.name == name)?;
        let results = &report.partials.get(index)?.results;
        results.iter().all(|result| result.passed).then(|| results.iter().map(|result| result.time_ms).max().unwrap_or(0))
    }

    /// Applies every mismatch of a run, dropping the solutions that turn out useless.
    fn correct_all(&mut self, mismatches: &[Mismatch], note: &mut impl FnMut(&str)) -> Result<()> {
        let mut dropped = BTreeMap::new();
        for mismatch in mismatches {
            let (solution, subtask, verdict) = match mismatch {
                Mismatch::Fails { solution, subtask, verdict } => (*solution, *subtask, Some(verdict.as_str())),
                Mismatch::Passes { solution, subtask } => (*solution, *subtask, None),
            };
            if solution >= self.partials.len() || subtask >= self.subtasks.len() {
                return Err(Error::Invalid(format!("the EZCP run reported solution {solution}, subtask {subtask}")));
            }
            if dropped.contains_key(&solution) {
                continue;
            }
            match self.correct(solution, subtask, verdict) {
                Correction::Quiet => {}
                Correction::Note(message) => note(&message),
                Correction::Drop(reason) => {
                    dropped.insert(solution, reason);
                }
            }
        }
        for (&solution, reason) in &dropped {
            note(&format!("dropped {}: {reason}", self.partials[solution].name));
        }
        for &solution in dropped.keys().rev() {
            let partial = self.partials.remove(solution);
            let path = self.solution(&partial);
            fs::remove_file(&path).map_err(runner::io(&path))?;
        }
        Ok(())
    }

    /// `verdict` is `None` if the solution passed `subtask` instead of failing it.
    fn correct(&mut self, solution: usize, subtask: usize, verdict: Option<&str>) -> Correction {
        let full = subtask + 1 == self.subtasks.len();
        let partial = &mut self.partials[solution];
        let shown = subtask + 1;
        match (verdict, partial.kind) {
            (Some(_), Kind::Wrong { .. } | Kind::Micro) => {
                partial.passes.retain(|&s| s != subtask);
                if partial.kind == Kind::Micro { Correction::Note(format!("{} fails subtask {shown} too", partial.name)) } else { Correction::Quiet }
            }
            (Some(verdict), Kind::Unoptimized) => Correction::Drop(format!("{verdict} on subtask {shown}: the limits may be too tight")),
            (Some(verdict), Kind::Subtask) => Correction::Drop(format!("{verdict} on subtask {shown}")),
            (None, Kind::Wrong { subtask: aim }) if aim == subtask => Correction::Drop(format!("not caught on subtask {shown}")),
            (None, Kind::Micro) if full => Correction::Drop("passes the full subtask: the time limit may be too loose".to_owned()),
            (None, Kind::Subtask) if full => Correction::Drop("passes the full subtask".to_owned()),
            (None, kind) => {
                partial.passes.push(subtask);
                partial.passes.sort_unstable();
                if matches!(kind, Kind::Wrong { .. }) { Correction::Quiet } else { Correction::Note(format!("{} passes subtask {shown} too", partial.name)) }
            }
        }
    }
}
