//! Layer 1 infrastructure subsystems for `opensecond-server`.
//!
//! Depends only on [`opensecond_server_foundation`] and platform/runtime crates:
//! - [`backup`]: streaming `.tar.gz` database and data-folder backups;
//! - [`coding_app`]: MCP client for external coding-thread apps;
//! - [`push`]: APNs and FCM push delivery senders and registration service;
//! - [`uploads`]: resumable file uploads, thumbnail cache, and attachment validation;
//! - [`workspace_transfer`]: `OSWT` AEAD workspace export/restore archives and migration service.

pub mod backup;
pub mod coding_app;
pub mod push;
pub mod uploads;
pub mod workspace_transfer;
