//! Push alerts to the phones: re-exports the core APNs/FCM senders and registration service from
//! [`opensecond_server_infra::push`] alongside the server-bound [`live_activity`] module.

pub use opensecond_server_infra::push::*;

pub mod live_activity;
