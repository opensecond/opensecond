//! The account directory, as a Home asks it whether a device of its account may pair with no
//! code (`POST /api/auth/pair/sealed/account`; `docs/directory.md`). The account is the source
//! of truth for who may pair with a Home linked to one.
//!
//! The device sends its account token inside the sealed session, and the Home lists the token's
//! machines (`GET /v1/machines`). A client (a phone, or a desktop app's chats) is taken when the
//! Home itself is there as a Home: the client is never listed, and takes none of the account's
//! machine places. A computer that joins with its runner is taken only when it is there too, as
//! a Device that joined this Home. The directory checks the token; the Home keeps none of it,
//! and logs neither the token nor the account.

use std::time::Duration;

use opensecond_api::directory::{self, MachineList};
use opensecond_identity::MachineId;
use reqwest::{Client, StatusCode};
use url::Url;

use crate::http::read_body;

/// How long the directory may take to answer.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// The most of its answer read: a list of a few machines.
const ANSWER_LIMIT: usize = 256 * 1024;

/// Why a join wasn't taken.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum JoinRefusal {
    /// The directory refused the token: the computer signs in to the account again.
    #[error("the account directory refused the token")]
    SignIn,
    /// This machine isn't a Home of the token's account (another account's, or not linked).
    #[error("this machine isn't a Home of the token's account")]
    NotThisAccount,
    /// The joining device isn't linked as a Device of this Home.
    #[error("the device isn't linked as a Device of this Home")]
    NotJoined,
    /// The directory couldn't be asked, or answered something else: try again later.
    #[error("the account directory can't be asked now: {0}")]
    Unavailable(String),
}

/// The account directory a Home asks: its address, before its `/v1`.
#[derive(Clone, Debug)]
pub struct AccountDirectory {
    base: Url,
    http: Client,
}

impl AccountDirectory {
    /// The directory at `base` (`https://<relay domain>`), asked with `http`.
    #[must_use]
    pub fn new(base: Url, http: Client) -> Self {
        Self { base, http }
    }

    /// The directory at `base`, asked with the server's own HTTP client.
    ///
    /// # Errors
    ///
    /// When the client can't be set up.
    pub fn at(base: Url) -> Result<Self, crate::HttpSetupError> {
        Ok(Self::new(base, crate::http::shared_client()?))
    }

    /// The directory's address.
    #[must_use]
    pub fn base(&self) -> &Url {
        &self.base
    }

    /// Whether the account `token` is for has `home` as a Home and, when one is given, `device`
    /// as a Device that joined it. A client pairs with no `device`; a computer that joins with
    /// its runner gives its own id.
    ///
    /// # Errors
    ///
    /// A [`JoinRefusal`] saying which check failed.
    pub async fn check_join(
        &self,
        token: &str,
        home: &MachineId,
        device: Option<&MachineId>,
    ) -> Result<(), JoinRefusal> {
        let list = self.machines(token).await?;
        verdict(&list, home, device)
    }

    /// The token's machines.
    async fn machines(&self, token: &str) -> Result<MachineList, JoinRefusal> {
        let url = self
            .base
            .join(directory::MACHINES)
            .map_err(|_| JoinRefusal::Unavailable("the directory's address".to_owned()))?;
        let response = self
            .http
            .get(url)
            .bearer_auth(token)
            .header("accept", "application/json")
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
            .map_err(|error| JoinRefusal::Unavailable(error.without_url().to_string()))?;
        let status = response.status();
        let body = read_body(response, ANSWER_LIMIT)
            .await
            .map_err(|error| JoinRefusal::Unavailable(error.without_url().to_string()))?;
        match status {
            StatusCode::OK => serde_json::from_slice(&body.bytes)
                .map_err(|_| JoinRefusal::Unavailable("an answer that isn't a list".to_owned())),
            StatusCode::UNAUTHORIZED => Err(JoinRefusal::SignIn),
            other => Err(JoinRefusal::Unavailable(format!("it answered {other}"))),
        }
    }
}

/// The checks of [`AccountDirectory::check_join`] on the account's list.
fn verdict(
    list: &MachineList,
    home: &MachineId,
    device: Option<&MachineId>,
) -> Result<(), JoinRefusal> {
    let listed = |id: &MachineId| {
        list.machines
            .iter()
            .find(|machine| machine.machine.id() == id)
    };
    match listed(home) {
        Some(machine) if machine.role.is_primary() => {}
        _ => return Err(JoinRefusal::NotThisAccount),
    }
    let Some(device) = device else {
        return Ok(());
    };
    match listed(device) {
        Some(machine)
            if machine.role.is_secondary() && machine.home_machine_id.as_ref() == Some(home) =>
        {
            Ok(())
        }
        _ => Err(JoinRefusal::NotJoined),
    }
}

#[cfg(test)]
mod tests {
    use opensecond_api::connect::MachineIdentity;
    use opensecond_api::directory::{LinkedMachine, MachineRole};
    use opensecond_identity::{SecretKey, UnixMillis};

    use super::*;

    fn listed(seed: u8, role: MachineRole, home: Option<u8>) -> LinkedMachine {
        let key = SecretKey::from_bytes(&[seed; 32]);
        LinkedMachine {
            machine: MachineIdentity::of(key.public_key()),
            name: "Machine".parse().unwrap(),
            relay_url: String::new(),
            connected: false,
            last_seen: None,
            linked_at: UnixMillis::new(1).unwrap(),
            role,
            home_machine_id: home.map(id),
            gateway_url: None,
            region: None,
        }
    }

    fn id(seed: u8) -> MachineId {
        SecretKey::from_bytes(&[seed; 32]).machine_id()
    }

    #[test]
    fn a_join_needs_this_home_and_a_device_that_joined_it() {
        let list = MachineList {
            machines: vec![
                listed(1, MachineRole::Home, None),
                listed(2, MachineRole::Device, Some(1)),
                listed(3, MachineRole::Home, None),
                listed(4, MachineRole::Device, Some(3)),
                listed(5, MachineRole::Device, None),
            ],
        };
        assert_eq!(verdict(&list, &id(1), Some(&id(2))), Ok(()));
        // A Device of another Home, of none, or not a Device at all.
        for device in [4, 5, 3, 9] {
            assert_eq!(
                verdict(&list, &id(1), Some(&id(device))),
                Err(JoinRefusal::NotJoined),
                "{device}"
            );
        }
        // This machine isn't in the token's account, or isn't a Home there.
        assert_eq!(
            verdict(&list, &id(9), Some(&id(2))),
            Err(JoinRefusal::NotThisAccount)
        );
        assert_eq!(
            verdict(&list, &id(2), Some(&id(2))),
            Err(JoinRefusal::NotThisAccount)
        );
    }

    #[test]
    fn a_client_needs_only_this_home_in_the_account() {
        let list = MachineList {
            machines: vec![
                listed(1, MachineRole::Home, None),
                listed(2, MachineRole::Device, Some(1)),
            ],
        };
        assert_eq!(verdict(&list, &id(1), None), Ok(()));
        // Not in the account, or a Device rather than a Home.
        assert_eq!(
            verdict(&list, &id(9), None),
            Err(JoinRefusal::NotThisAccount)
        );
        assert_eq!(
            verdict(&list, &id(2), None),
            Err(JoinRefusal::NotThisAccount)
        );
        assert_eq!(
            verdict(&MachineList { machines: vec![] }, &id(1), None),
            Err(JoinRefusal::NotThisAccount)
        );
    }

    #[test]
    fn promoted_primary_and_demoted_runner_pass_directory_verdict() {
        let list = MachineList {
            machines: vec![
                listed(1, MachineRole::Runner, Some(3)),
                listed(2, MachineRole::Device, Some(3)),
                listed(3, MachineRole::Primary, None),
            ],
        };
        assert_eq!(verdict(&list, &id(3), None), Ok(()));
        assert_eq!(verdict(&list, &id(3), Some(&id(2))), Ok(()));
        assert_eq!(verdict(&list, &id(3), Some(&id(1))), Ok(()));
        assert_eq!(
            verdict(&list, &id(1), Some(&id(2))),
            Err(JoinRefusal::NotThisAccount)
        );
    }
}
