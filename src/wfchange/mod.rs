//! Workflow changes approved in warte: an agent submits a signed commit that
//! touches workflow files, warte computes what it changes, the owner approves
//! the exact commit, and a separate helper pushes it. See
//! `warte docs workflow-changes`.

pub mod client;
pub mod config;
pub mod delta;
pub mod git;
pub mod merge;
pub mod routes;
pub mod service;
pub mod store;
pub mod view;
pub mod webauthn;
