//! What PkgDeck's window does, without a toolkit: the controller that loads
//! sections, opens packages, reviews and runs changes on worker threads,
//! and the app metadata it shows.
pub mod controller;
pub mod metadata;
mod network;
pub mod wake;
