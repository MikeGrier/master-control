// Copyright (c) Michael Grier.

//! Foreground TLC command, and the launch path that command calls.

pub mod command;
pub mod containment;
pub mod download;
pub mod install;
pub mod launch;
pub mod outcome;
pub mod tlc;
pub mod toolchain;

#[cfg(test)]
mod tests;
