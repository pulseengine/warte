//! warte — the PulseEngine control tower.
//!
//! A CI dashboard with an ask feature, agent orchestration, access control,
//! and mobile access.
//!
//! German: "watchtower" — and "bitte warte auf mich", "please wait for me".

pub mod access;
pub mod admission;
pub mod agent;
pub mod alerts;
pub mod alerttriage;
pub mod architecture;
pub mod attention;
pub mod auth;
pub mod briefing;
pub mod ca;
pub mod canary;
pub mod ciagent;
pub mod cihealth;
pub mod cli;
pub mod config;
pub mod contract;
pub mod costs;
pub mod critpath;
pub mod dashboard;
pub mod daynote;
pub mod db;
pub mod decisions;
pub mod discovery;
pub mod display;
pub mod docs;
pub mod expiry;
pub mod findings;
pub mod fleet;
pub mod forecast;
pub mod ghsource;
pub mod ghtoken;
pub mod glance;
pub mod history;
pub mod hub;
pub mod incidents;
pub mod jobs;
pub mod jsonl;
pub mod lanes;
pub mod login;
pub mod memory;
pub mod migrate;
pub mod names;
pub mod nav;
pub mod news;
pub mod northstar;
pub mod operator;
pub mod outside;
pub mod owneractions;
pub mod platform;
pub mod probe;
pub mod realtime;
pub mod reports;
pub mod requeue;
pub mod rerun;
pub mod reviews;
pub mod rivetext;
pub mod routing;
pub mod server;
pub mod sessions;
pub mod skills;
pub mod status;
pub mod temper;
pub mod timefmt;
pub mod tls;
pub mod triage;
pub mod watch;
pub mod way;
pub mod wfchange;

pub use config::Config;
