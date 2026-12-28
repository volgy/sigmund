pub mod analysis;
pub mod delay;
pub mod df;
pub mod dsp;
pub mod recording;
pub mod storage;

/// Shared by the desktop, browser and analysis service.
pub const VERSION: &str = env!("SIGMUND_VERSION");
pub const COMMIT: &str = env!("SIGMUND_COMMIT");
pub const BUILD: &str = concat!(
    env!("SIGMUND_VERSION"),
    "\nTarget   ",
    env!("SIGMUND_TARGET"),
    "\nRef      ",
    env!("SIGMUND_REF"),
    "\nCommit   ",
    env!("SIGMUND_COMMIT"),
);
