//! What the todo apps share: the task list and how it is saved, local calendar days, the
//! keyboard panel titles are typed on, and a mesh builder for drawing in a volume. Nothing
//! here calls the host, so it is tested on the build machine.

pub mod date;
pub mod keyboard;
pub mod list;
pub mod mesh;

pub use date::Day;
pub use list::{Bucket, List, Task};
