//! Core sealed workspace transfer infrastructure: `OSWT` AEAD export/restore archives,
//! single-use transfer codes, signed primary handover, and streaming SSE migration jobs.

pub mod archive;
pub mod crypto;
pub mod host;
mod http;
pub mod service;

pub use host::{
    ExportAuth, NoWorkspaceHooks, NoWorkspaceStorage, WorkspaceHooks, WorkspaceIdentity,
    WorkspaceStorage, WorkspaceStorageError,
};
pub use service::{
    JoinPrimaryParams, WorkspaceTransferDeps, WorkspaceTransferError, WorkspaceTransferService,
};
