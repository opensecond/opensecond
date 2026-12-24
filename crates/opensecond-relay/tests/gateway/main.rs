//! The relay's gateway, served on loopback and driven by simulated machines and devices
//! (`docs/relay.md`).

mod device;
mod quic;
mod serve;
mod support;
mod tls;
mod uplink;
