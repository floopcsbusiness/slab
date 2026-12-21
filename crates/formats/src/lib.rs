//! Readers for the on-disk wallpaper formats. Everything here treats its input as untrusted:
//! sizes and offsets are checked before use, and no function may panic on malformed data.

pub mod json;
pub mod mdl;
pub mod pkg;
pub mod project;
pub mod reader;
pub mod source;
pub mod steam;
pub mod tex;

pub type Result<T> = std::result::Result<T, String>;
