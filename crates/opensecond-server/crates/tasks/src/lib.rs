//! Layer 2 product tasks, plans, report-mode deduplication, and worker-view traits for
//! `opensecond-server`.
//!
//! Depends only on [`opensecond_server_foundation`], [`opensecond_server_infra`],
//! [`opensecond_server_chat`], and platform crates (`opensecond-api`, `opensecond-core`,
//! `opensecond-db`, `opensecond-plugin-sdk`) with zero plugin dependencies:
//! - [`plan`]: goals, watch list (Focus items), open loops, concern, and background job state;
//! - [`report`]: report-mode hourly peer deduplication behind [`report::ReportTrackerPort`];
//! - [`tasks`]: tasks, projects, areas, asks, plans, artifacts, runs, views, and lifecycle ports;
//! - [`workers_view`]: worker-session and background-task trait interfaces for runner pages.

pub mod plan;
pub mod report;
pub mod tasks;
pub mod workers_view;
