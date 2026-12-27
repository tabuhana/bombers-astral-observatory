//! Straight from this `cup` to a friend's, without Astral in between.

mod door;
mod file;
mod key;
mod knock;

pub use door::Door;
pub use file::{send, take};
pub use knock::Way;
