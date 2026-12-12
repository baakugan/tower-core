//! Machine-wide admission queue (ADR 0016 §5). Wire contract: `platform/queue-contract.md`.
//!
//! - [`types`]: the JSON shapes of the HTTP API (stable across kernel tags — add, never rename).
//! - [`sched`]: the scheduler core, pure logic without I/O (ledger, per-resource order, leases, hooks).
//! - [`http_client`]: callers for the daemon — `blocking` (std only) and `nonblocking` (tokio), behind features.
//!
//! The daemon only admits work; the owner of a job runs it. Device and lane names are data
//! (`resources.toml`), never code.

pub mod http_client;
pub mod sched;
pub mod types;

pub use types::*;
