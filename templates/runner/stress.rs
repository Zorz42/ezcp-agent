//! Written by ezcp-agent. Writes the stress tests of every tier with the model's generator, each
//! checked by the tier's validator, as `<dir>/<tier>/<test>.in`, counting from 1.
//!
//! Arguments: the directory, the tiers, then the tests per tier. Prints `{"result": "done"}`, or
//! `{"result": "panicked", "message": ...}` for the first test whose generator or validator panicked.

#[path = {GENERATOR}]
mod generator;

use ezcp::{Rng, ToOutput};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{env, fs, thread};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let [dir, tiers, tests] = args.as_slice() else { exit("expected: dir tiers tests") };
    let (Ok(tiers), Ok(tests)) = (tiers.parse::<usize>(), tests.parse::<usize>()) else { exit("tiers and tests are numbers") };
    let dir = Path::new(dir);
    panic::set_hook(Box::new(|_| {}));

    let next = AtomicUsize::new(0);
    // The panic of the first test that panicked.
    let first_panic = Mutex::new(None::<(usize, String)>);
    let workers = thread::available_parallelism().map_or(1, usize::from);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    if index >= tiers * tests {
                        break;
                    }
                    let (tier, test) = (index / tests, index % tests);
                    match generate(tier, test) {
                        Ok(input) => write(&dir.join(format!("{:02}", tier + 1)).join(format!("{:03}.in", test + 1)), &input),
                        Err(message) => {
                            let mut first = first_panic.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                            if first.as_ref().is_none_or(|(earlier, _)| index < *earlier) {
                                *first = Some((index, format!("tier {}, test {}: {message}", tier + 1, test + 1)));
                            }
                        }
                    }
                }
            });
        }
    });

    let result = match first_panic.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner) {
        None => serde_json::json!({ "result": "done" }),
        Some((_, message)) => serde_json::json!({ "result": "panicked", "message": message }),
    };
    println!("{result}");
}

/// The input, else the panic.
fn generate(tier: usize, test: usize) -> Result<String, String> {
    let mut rng = Rng::from_seed(((tier as u64) << 32) | test as u64);
    let input = catch(|| generator::generate(&mut rng, tier)).map_err(|message| format!("the generator panicked: {message}"))?;
    catch(|| generator::validate(&input, tier)).map_err(|message| format!("the validator rejected the input: {message}"))?;
    let mut input = input.to_output();
    if !input.ends_with('\n') {
        input.push('\n');
    }
    Ok(input)
}

fn catch<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    panic::catch_unwind(AssertUnwindSafe(f)).map_err(|payload| {
        let message = payload.downcast_ref::<String>().cloned().or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()));
        message.unwrap_or_else(|| "a panic without a message".to_owned())
    })
}

fn write(path: &Path, contents: &str) {
    let written = path.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(path, contents));
    if let Err(err) = written {
        exit(&format!("{}: {err}", path.display()));
    }
}

fn exit(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(2)
}
