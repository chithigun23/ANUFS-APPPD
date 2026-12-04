//! Hardware-free logic for the ANUFS APPPD board.
//!
//! Everything that makes a decision lives here so it can be tested on the PC
//! with `cargo test`. The `apppd-fw` crate only moves numbers between the
//! peripherals and these functions.
#![no_std]
#![forbid(unsafe_code)]

pub mod cal;
pub mod can_msg;
pub mod config;
pub mod led;
pub mod monitor;
pub mod sensor;

/// Kani proofs: `cargo kani` (see README, "Formal verification").
#[cfg(kani)]
mod proofs;
