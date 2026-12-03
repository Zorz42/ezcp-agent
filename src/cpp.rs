//! C++ through cpprunner, which EZCP runs solutions with. Sources are compiled into a build folder
//! once, so those that do not compile are set aside early, and the build folder's later users, the
//! stress tests or the EZCP task, do not compile them again.

use crate::{Result, read};
use cpprunner::{Limits, Runner};
use std::path::Path;

pub struct Compiler(Runner);

impl Compiler {
    pub fn new(build_folder: &Path) -> Result<Self> {
        Ok(Self(Runner::new(build_folder)?))
    }

    /// The compiler's errors, or `None` if `source` compiles.
    pub fn errors(&self, source: &Path) -> Result<Option<String>> {
        // cpprunner compiles a program when its first run is queued; the run is cancelled at once.
        match self.0.spawn(read(source)?.as_str(), "", Limits::new().with_time_ms(1)) {
            Ok(_cancelled) => Ok(None),
            Err(cpprunner::Error::CompilerError { stderr, stdout }) => Ok(Some(stderr + &stdout)),
            Err(err) => Err(err.into()),
        }
    }

    /// Runs the programs compiled into the build folder.
    #[must_use]
    pub const fn runner(&self) -> &Runner {
        &self.0
    }
}
