//! Workflow changes approved in warte: an agent submits a signed commit that
//! touches workflow files, warte computes what it changes, the owner approves
//! the exact commit, and a separate helper pushes it. See
//! `warte docs workflow-changes`.

pub mod delta;
pub mod merge;
pub mod webauthn;
