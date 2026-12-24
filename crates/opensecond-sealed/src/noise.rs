//! Noise on snow: the protocol name, and a resolver whose X25519 refuses a key agreement that
//! gives 32 zero bytes (`docs/sealed.md`, "Key agreement"). A peer that sends a low-order point
//! would otherwise force a known shared secret; snow's 25519 doesn't check it.

use snow::params::{CipherChoice, DHChoice, HashChoice};
use snow::resolvers::{CryptoResolver, DefaultResolver};
use snow::types::{Cipher, Dh, Hash, Random};
use snow::{Builder, HandshakeState};
use subtle::ConstantTimeEq;

/// The Noise protocol name of version 1.
pub const PROTOCOL: &str = "Noise_XX_25519_ChaChaPoly_SHA256";
/// The Noise protocol name of version 2 (0-RTT resumption with a pinned server static key).
pub const PROTOCOL_IK: &str = "Noise_IK_25519_ChaChaPoly_SHA256";

/// snow's default resolver, with a 25519 that fails on an all-zero result.
#[derive(Debug, Default)]
pub(crate) struct Resolver;

impl CryptoResolver for Resolver {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        DefaultResolver.resolve_rng()
    }

    fn resolve_dh(&self, choice: &DHChoice) -> Option<Box<dyn Dh>> {
        let inner = DefaultResolver.resolve_dh(choice)?;
        Some(Box::new(NonZeroDh(inner)))
    }

    fn resolve_hash(&self, choice: &HashChoice) -> Option<Box<dyn Hash>> {
        DefaultResolver.resolve_hash(choice)
    }

    fn resolve_cipher(&self, choice: &CipherChoice) -> Option<Box<dyn Cipher>> {
        DefaultResolver.resolve_cipher(choice)
    }
}

/// A key agreement that fails when its result is all zeros.
struct NonZeroDh(Box<dyn Dh>);

impl Dh for NonZeroDh {
    fn name(&self) -> &'static str {
        self.0.name()
    }

    fn pub_len(&self) -> usize {
        self.0.pub_len()
    }

    fn priv_len(&self) -> usize {
        self.0.priv_len()
    }

    fn set(&mut self, privkey: &[u8]) {
        self.0.set(privkey);
    }

    fn generate(&mut self, rng: &mut dyn Random) -> Result<(), snow::Error> {
        self.0.generate(rng)
    }

    fn pubkey(&self) -> &[u8] {
        self.0.pubkey()
    }

    fn privkey(&self) -> &[u8] {
        self.0.privkey()
    }

    fn dh(&self, pubkey: &[u8], out: &mut [u8]) -> Result<(), snow::Error> {
        self.0.dh(pubkey, out)?;
        let result = &out[..self.0.dh_len()];
        let zeros = [0_u8; 64];
        if bool::from(result.ct_eq(&zeros[..result.len()])) {
            return Err(snow::Error::Dh);
        }
        Ok(())
    }

    fn dh_len(&self) -> usize {
        self.0.dh_len()
    }
}

/// Which side a handshake state is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Initiator,
    Responder,
}

/// A handshake state for `side`, with `prologue` and the static secret `secret`, and, for
/// the vectors only, a fixed ephemeral key.
pub(crate) fn handshake(
    side: Side,
    prologue: &[u8],
    secret: &[u8; 32],
    fixed_ephemeral: Option<&[u8; 32]>,
) -> Result<HandshakeState, snow::Error> {
    let params = PROTOCOL.parse()?;
    let mut builder = Builder::with_resolver(params, Box::new(Resolver))
        .prologue(prologue)?
        .local_private_key(secret)?;
    if let Some(ephemeral) = fixed_ephemeral {
        builder = builder.fixed_ephemeral_key_for_testing_only(ephemeral);
    }
    match side {
        Side::Initiator => builder.build_initiator(),
        Side::Responder => builder.build_responder(),
    }
}

/// A `Noise_IK` initiator state with `prologue`, local static secret `secret`, pinned responder
/// X25519 static public key `remote_static`, and an optional fixed ephemeral key for vectors.
pub(crate) fn handshake_ik_initiator(
    prologue: &[u8],
    secret: &[u8; 32],
    remote_static: &[u8; 32],
    fixed_ephemeral: Option<&[u8; 32]>,
) -> Result<HandshakeState, snow::Error> {
    let params = PROTOCOL_IK.parse()?;
    let mut builder = Builder::with_resolver(params, Box::new(Resolver))
        .prologue(prologue)?
        .local_private_key(secret)?
        .remote_public_key(remote_static)?;
    if let Some(ephemeral) = fixed_ephemeral {
        builder = builder.fixed_ephemeral_key_for_testing_only(ephemeral);
    }
    builder.build_initiator()
}

/// A `Noise_IK` responder state with `prologue`, local static secret `secret`, and an optional
/// fixed ephemeral key for vectors.
pub(crate) fn handshake_ik_responder(
    prologue: &[u8],
    secret: &[u8; 32],
    fixed_ephemeral: Option<&[u8; 32]>,
) -> Result<HandshakeState, snow::Error> {
    let params = PROTOCOL_IK.parse()?;
    let mut builder = Builder::with_resolver(params, Box::new(Resolver))
        .prologue(prologue)?
        .local_private_key(secret)?;
    if let Some(ephemeral) = fixed_ephemeral {
        builder = builder.fixed_ephemeral_key_for_testing_only(ephemeral);
    }
    builder.build_responder()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_low_order_ephemeral_fails_the_key_agreement() {
        let mut initiator = handshake(Side::Initiator, b"", &[1; 32], None).unwrap();
        let mut responder = handshake(Side::Responder, b"", &[2; 32], None).unwrap();
        let mut message = [0_u8; 256];
        let length = initiator.write_message(&[], &mut message).unwrap();
        // A point of order 1 (the all-zero u-coordinate) in place of e.
        message[..32].copy_from_slice(&[0; 32]);
        let mut payload = [0_u8; 256];
        responder
            .read_message(&message[..length], &mut payload)
            .unwrap();
        assert_eq!(
            responder.write_message(&[], &mut message).unwrap_err(),
            snow::Error::Dh,
            "ee with a low-order e gives zeros, and is refused"
        );
    }
}
