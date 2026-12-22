//! Crate defining a state interface for offchain account resolution. If a
//! program writes the proper state information into one of their accounts, any
//! offchain and onchain client can fetch any additional required accounts for
//! an instruction.

#![cfg_attr(not(test), no_std)]
#![allow(clippy::arithmetic_side_effects)]
#![deny(missing_docs)]
#![cfg_attr(not(test), forbid(unsafe_code))]

extern crate alloc;

pub mod account;
pub mod error;
pub mod pubkey_data;
pub mod seeds;
pub mod state;

// Export current sdk types for downstream users building with a different sdk
// version
pub use {solana_account_info, solana_instruction, solana_program_error, solana_pubkey};
