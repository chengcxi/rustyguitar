//! Serenade Tutor — core library.
//!
//! This crate contains the platform-independent parts of the tutor:
//!   * the song/note data model (`model`),
//!   * the embedded example piece (`data`),
//!   * a parser that reads classical-guitar tablature out of a PDF (`extract`),
//!   * a monophonic pitch detector used for the "did you play it?" check (`pitch`).

pub mod model;
pub mod data;
pub mod extract;
pub mod pitch;
pub mod notes;
pub mod notation;
pub mod chords;

pub use model::{Song, Measure, Event, Note};
