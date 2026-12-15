//! What an approval is for.

use opensecond_capability::EffectClass;

use crate::wire::wire_enum;

wire_enum! {
    /// The kind of action an approval is for. The first six are configurable per agent; the
    /// last six are the fixed core ([`ActionKind::is_fixed_core`]), always the owner's.
    pub enum ActionKind {
        /// Publishing: a social post, a comment, a public page.
        Post = "post",
        /// A message to people outside the agent's own conversations.
        Send = "send",
        /// A merge.
        Merge = "merge",
        /// A deploy.
        Deploy = "deploy",
        /// An account, a record or a resource made in another system.
        Create = "create",
        /// Anything else outward.
        Other = "other",
        /// Money moves or is committed: a payment, a purchase, a subscription, a top-up.
        Payment = "payment",
        /// A password, a code, a one-time code, a key.
        Credential = "credential",
        /// Reading or handing over a secret.
        Secret = "secret",
        /// Sign-in, recovery, two-factor, closing an account, permissions.
        AccountSecurity = "account_security",
        /// Anything said or sent in the owner's name.
        AsOwner = "as_owner",
        /// Installing or updating a third-party agent binary or package on a runner.
        InstallAgent = "install_agent",
    }
}

impl ActionKind {
    /// Whether this kind is the fixed core's: the owner's, whatever a policy says.
    #[must_use]
    pub const fn is_fixed_core(self) -> bool {
        matches!(
            self,
            Self::Payment
                | Self::Credential
                | Self::Secret
                | Self::AccountSecurity
                | Self::AsOwner
                | Self::InstallAgent
        )
    }

    /// Maps this wire-level [`ActionKind`] into its [`opensecond_capability::EffectClass`].
    #[must_use]
    pub fn to_effect_class(self) -> EffectClass {
        match self {
            Self::Post => EffectClass::PublicPublish,
            Self::Send => EffectClass::ExternalSend,
            Self::Merge => EffectClass::CodeMerge,
            Self::Deploy => EffectClass::Deploy,
            Self::Create => EffectClass::ExternalCreate,
            Self::Other => EffectClass::Custom("other".to_owned()),
            Self::Payment => EffectClass::Payment,
            Self::Credential => EffectClass::Credential,
            Self::Secret => EffectClass::SecretAccess,
            Self::AccountSecurity => EffectClass::AccountSecurity,
            Self::AsOwner => EffectClass::Custom("as_owner".to_owned()),
            Self::InstallAgent => EffectClass::Custom("install_agent".to_owned()),
        }
    }

    /// Maps a [`opensecond_capability::EffectClass`] back to an [`ActionKind`], or `None` for local or
    /// unrecognized custom effect classes.
    #[must_use]
    pub fn from_effect_class(class: &EffectClass) -> Option<Self> {
        match class {
            EffectClass::PublicPublish => Some(Self::Post),
            EffectClass::ExternalSend => Some(Self::Send),
            EffectClass::CodeMerge | EffectClass::CodePush => Some(Self::Merge),
            EffectClass::Deploy => Some(Self::Deploy),
            EffectClass::ExternalCreate => Some(Self::Create),
            EffectClass::Payment => Some(Self::Payment),
            EffectClass::Credential => Some(Self::Credential),
            EffectClass::SecretAccess => Some(Self::Secret),
            EffectClass::AccountSecurity => Some(Self::AccountSecurity),
            EffectClass::Custom(name) => match name.as_str() {
                "other" => Some(Self::Other),
                "as_owner" => Some(Self::AsOwner),
                "install_agent" => Some(Self::InstallAgent),
                _ => None,
            },
            EffectClass::Read | EffectClass::LocalCompute | EffectClass::WorkspaceWrite => None,
        }
    }
}

impl From<ActionKind> for EffectClass {
    fn from(kind: ActionKind) -> Self {
        kind.to_effect_class()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_words_are_stable() {
        assert_eq!(
            ActionKind::WORDS,
            [
                "post",
                "send",
                "merge",
                "deploy",
                "create",
                "other",
                "payment",
                "credential",
                "secret",
                "account_security",
                "as_owner",
                "install_agent"
            ]
        );
        for kind in ActionKind::ALL {
            assert_eq!(ActionKind::parse(kind.as_str()), Some(*kind));
        }
    }

    #[test]
    fn the_fixed_core() {
        let fixed: Vec<_> = ActionKind::ALL
            .iter()
            .filter(|k| k.is_fixed_core())
            .map(|k| k.as_str())
            .collect();
        assert_eq!(
            fixed,
            [
                "payment",
                "credential",
                "secret",
                "account_security",
                "as_owner",
                "install_agent"
            ]
        );
    }

    #[test]
    fn round_trips_with_bayt_effect_class() {
        for kind in ActionKind::ALL {
            let class = kind.to_effect_class();
            assert_eq!(ActionKind::from_effect_class(&class), Some(*kind));
            assert_eq!(EffectClass::from(*kind), class);
        }
        assert_eq!(
            ActionKind::from_effect_class(&EffectClass::CodePush),
            Some(ActionKind::Merge)
        );
        assert_eq!(
            ActionKind::from_effect_class(&EffectClass::LocalCompute),
            None
        );
        for core in [
            ActionKind::Payment,
            ActionKind::Credential,
            ActionKind::Secret,
            ActionKind::AccountSecurity,
        ] {
            assert!(opensecond_capability::is_fixed_core(
                &core.to_effect_class()
            ));
        }
    }
}
