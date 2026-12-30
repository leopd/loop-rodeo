//! HTTP-level tests: each test starts the real `server` binary against a
//! throwaway data directory and talks to it over HTTP and websockets.
//!
//! `cargo test -p server --test api` runs everything except agent runs. Tests
//! that start an agent need the QA mock agent, which only exists in a
//! `qa-mode` build: `cargo test -p server --features qa-mode --test api`.

// Some helpers are only used by the qa-mode tests.
#[cfg_attr(not(feature = "qa-mode"), allow(dead_code))]
mod support;

mod config;
mod mcp;
mod projects;
mod streams;
mod tasks;

#[cfg(feature = "qa-mode")]
mod attempt_pr;
#[cfg(feature = "qa-mode")]
mod attempt_routes;
#[cfg(feature = "qa-mode")]
mod attempts;
#[cfg(feature = "qa-mode")]
mod files;
#[cfg(feature = "qa-mode")]
mod looptags;
#[cfg(feature = "qa-mode")]
mod mcp_workspace;
