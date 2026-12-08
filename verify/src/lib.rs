//! Generators and builders for the Tier 2 ephyra suite over idx-core.
//!
//! Every generator here is valid by construction (no predicate): the
//! properties in `tests/` interpret each generated value into idx-core's
//! inputs (names, fundamentals, broker summaries, price histories, mutated
//! recorded pages, KSEI releases), so shrinking and mutation never leave the
//! domain. `ephyra check` verifies each generator's hooks; `ephyra test`
//! runs the properties. See docs/ARCHITECTURE.md.

// Metrics functions are only called by the `__ephyra_check_*` tests that
// `#[ephyra::generator]` adds, which exist in test builds only.
#![cfg_attr(not(test), allow(dead_code))]

pub mod analysis;
pub mod names;
pub mod ownership_db;
pub mod parsers;
