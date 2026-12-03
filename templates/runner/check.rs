//! Written by ezcp-agent. Runs the EZCP project's task as its own binary would, but past every
//! mismatched declaration and reusing earlier outcomes, and prints EZCP's JSON report.
//!
//! Arguments: the project's directory, then `files` or `seeds`.

#[path = {GENERATOR}]
mod generator;
#[path = {TASK}]
mod task;
#[path = {TESTS}]
mod tests;

use ezcp::Mode;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir, mode] = args.as_slice() else {
        eprintln!("expected: dir files|seeds");
        std::process::exit(2);
    };
    let mode = if mode == "seeds" { Mode::Seeds } else { Mode::Files };
    let report = task::task(Path::new(dir)).with_keep_going(true).run_report(mode);
    println!("{}", report.to_json());
}
