//! Media primitives shared by the Lumisound bridge and app core.

pub mod aac;
pub mod alac;
pub mod analysis;
pub mod artwork;
pub mod chapters;
pub mod decode;
pub mod eqmodel;
pub mod export;
pub mod fdfile;
pub mod gallery;
pub mod gapless;
pub mod lms3;
pub mod lms3_export;
pub mod lock;
pub mod opus;
pub mod tags;

/// Audio file extensions the apps and server accept.
pub const AUDIO_EXTS: &[&str] = &["mp3", "m4a", "aac", "wav", "aif", "aiff", "flac", "opus", "ogg", "caf", "mp4", "m4v", "webm", "mov", "mka", "mp2", "mp1"];
