//! The apps the server signs in through OAuth and runs on the connector library (ADR 0046
//! Section 5): Gmail, Google Calendar and Outlook (Microsoft 365). Each is a connector of
//! `opensecond/connectors`; this is only which provider it signs in with, which scopes it asks
//! for, and where its endpoints are.
//!
//! Slack runs on the library too (`slack:<workspace>`), but signs in with the owner's own user
//! token, given on a one-time secret page as before: Slack's OAuth answer carries a user token
//! where the library's exchange doesn't read one.

use opensecond_connector_oauth::OAuthProviderConfig;

/// Where the providers are: the real ones by default, local fakes in tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoints {
    /// Google's consent page.
    pub google_authorize: String,
    /// Google's token endpoint.
    pub google_token: String,
    /// Google's revocation endpoint.
    pub google_revoke: String,
    /// Gmail's API.
    pub gmail_api: String,
    /// Google Calendar's API.
    pub calendar_api: String,
    /// Google Drive's metadata API.
    pub drive_api: String,
    /// Google Drive's media upload API.
    pub drive_upload_api: String,
    /// Microsoft's sign-in authority, without the tenant (`https://login.microsoftonline.com`).
    pub microsoft_login: String,
    /// Microsoft Graph.
    pub graph_api: String,
    /// Slack's revocation endpoint.
    pub slack_revoke: String,
    /// Slack's Web API.
    pub slack_api: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            google_authorize: "https://accounts.google.com/o/oauth2/v2/auth".to_owned(),
            google_token: "https://oauth2.googleapis.com/token".to_owned(),
            google_revoke: "https://oauth2.googleapis.com/revoke".to_owned(),
            gmail_api: opensecond_connector_gmail::DEFAULT_API_BASE_URL.to_owned(),
            calendar_api: opensecond_connector_google_calendar::DEFAULT_API_BASE_URL.to_owned(),
            drive_api: opensecond_connector_google_drive::DEFAULT_API_BASE_URL.to_owned(),
            drive_upload_api: opensecond_connector_google_drive::DEFAULT_UPLOAD_BASE_URL.to_owned(),
            microsoft_login: "https://login.microsoftonline.com".to_owned(),
            graph_api: opensecond_connector_outlook::DEFAULT_GRAPH_BASE_URL.to_owned(),
            slack_revoke: "https://slack.com/api/auth.revoke".to_owned(),
            slack_api: opensecond_connector_slack::DEFAULT_API_BASE_URL.to_owned(),
        }
    }
}

/// Which provider an app signs in with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    /// Google (Gmail, Google Calendar).
    Google,
    /// Microsoft (Outlook, Microsoft 365).
    Microsoft,
}

impl Provider {
    /// The secrets-directory names of the server's own OAuth client for this provider: its id
    /// and its secret. Google's are the names Gmail always used.
    #[must_use]
    pub const fn client_secrets(self) -> (&'static str, &'static str) {
        match self {
            Self::Google => (
                opensecond_core::messaging::mail::CLIENT_ID_SECRET,
                opensecond_core::messaging::mail::CLIENT_SECRET_SECRET,
            ),
            Self::Microsoft => ("microsoft-client-id", "microsoft-client-secret"),
        }
    }
}

/// One app the server signs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppSpec {
    /// Its connector id (`gmail`), the first half of its connections' ids.
    pub connector: &'static str,
    /// Its name for people.
    pub title: &'static str,
    /// Who it signs in with.
    pub provider: Provider,
    /// What it always asks for: reading.
    pub read_scopes: &'static [&'static str],
    /// What it asks for too when the owner wants sending (every send still asks them).
    pub send_scopes: &'static [&'static str],
}

/// Gmail: `gmail.readonly` as before; `gmail.send` only when the owner asks for sending.
pub const GMAIL: AppSpec = AppSpec {
    connector: "gmail",
    title: "Gmail",
    provider: Provider::Google,
    read_scopes: &["openid", "email", opensecond_core::messaging::mail::SCOPE],
    send_scopes: &["https://www.googleapis.com/auth/gmail.send"],
};

/// Google Calendar: reading and changing events.
pub const GOOGLE_CALENDAR: AppSpec = AppSpec {
    connector: "google-calendar",
    title: "Google Calendar",
    provider: Provider::Google,
    read_scopes: &[
        "openid",
        "email",
        "https://www.googleapis.com/auth/calendar.events",
    ],
    send_scopes: &[],
};

/// Google Drive: `drive.readonly` by default; `drive` only when write access is asked for.
pub const GOOGLE_DRIVE: AppSpec = AppSpec {
    connector: "google-drive",
    title: "Google Drive",
    provider: Provider::Google,
    read_scopes: &[
        "openid",
        "email",
        opensecond_connector_google_drive::DRIVE_READONLY_SCOPE,
    ],
    send_scopes: &[opensecond_connector_google_drive::DRIVE_FULL_SCOPE],
};

/// Outlook resolves the mailbox via /me. Additional permissions are explicit per account.
pub const OUTLOOK: AppSpec = AppSpec {
    connector: "outlook",
    title: "Outlook",
    provider: Provider::Microsoft,
    read_scopes: &["User.Read", "Mail.ReadBasic"],
    send_scopes: &["Mail.Send"],
};

/// Every app, in the order the catalog lists them.
pub const APPS: [AppSpec; 4] = [GMAIL, GOOGLE_CALENDAR, GOOGLE_DRIVE, OUTLOOK];

/// The app `connector`, if the server signs it in.
#[must_use]
pub fn app(connector: &str) -> Option<AppSpec> {
    APPS.into_iter().find(|a| a.connector == connector)
}

impl AppSpec {
    /// The scopes a sign-in asks for.
    #[must_use]
    pub fn scopes(&self, send: bool) -> Vec<String> {
        let mut scopes: Vec<String> = self.read_scopes.iter().map(|s| (*s).to_owned()).collect();
        if send {
            scopes.extend(self.send_scopes.iter().map(|s| (*s).to_owned()));
        }
        scopes
    }

    /// The OAuth provider for the connection `id`, signing in with `client_id` and
    /// `client_secret`, coming back to `redirect`.
    #[must_use]
    pub fn provider_config(
        &self,
        endpoints: &Endpoints,
        id: &str,
        client_id: &str,
        client_secret: Option<&str>,
        redirect: &str,
        scopes: &[String],
    ) -> OAuthProviderConfig {
        let mut config = match self.provider {
            Provider::Google => OAuthProviderConfig::new(
                id,
                &endpoints.google_authorize,
                &endpoints.google_token,
                client_id,
                redirect,
            )
            .with_revoke_url(&endpoints.google_revoke)
            .with_extra_auth_param("access_type", "offline")
            .with_extra_auth_param("include_granted_scopes", "true")
            .with_extra_auth_param("prompt", "consent"),
            Provider::Microsoft => {
                let base = endpoints.microsoft_login.trim_end_matches('/');
                OAuthProviderConfig::new(
                    id,
                    format!("{base}/common/oauth2/v2.0/authorize"),
                    format!("{base}/common/oauth2/v2.0/token"),
                    client_id,
                    redirect,
                )
                .with_extra_auth_param("response_mode", "query")
            }
        };
        if let Some(secret) = client_secret.filter(|s| !s.is_empty()) {
            config = config.with_client_secret(secret);
        }
        config.default_scopes = scopes.to_vec();
        config
    }
}

/// A connection's short name from what the owner typed: lowercase letters, digits and
/// dashes, at most 40; none when nothing is left.
#[must_use]
pub fn short_name(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut dash = true;
    for c in raw.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outlook_reads_only_basic_mail_by_default() {
        assert_eq!(OUTLOOK.scopes(false), ["User.Read", "Mail.ReadBasic"]);
        assert_eq!(
            OUTLOOK.scopes(true),
            ["User.Read", "Mail.ReadBasic", "Mail.Send"]
        );
    }

    #[test]
    fn gmail_reads_only_unless_sending_is_asked_for() {
        let read = GMAIL.scopes(false);
        assert!(read.iter().any(|s| s.ends_with("gmail.readonly")));
        assert!(!read.iter().any(|s| s.ends_with("gmail.send")));
        assert!(GMAIL.scopes(true).iter().any(|s| s.ends_with("gmail.send")));
    }

    #[test]
    fn google_drive_reads_only_unless_write_is_asked_for() {
        let read = GOOGLE_DRIVE.scopes(false);
        assert!(read.iter().any(|s| s.ends_with("drive.readonly")));
        assert!(!read.iter().any(|s| s.ends_with("/auth/drive")));
        let write = GOOGLE_DRIVE.scopes(true);
        assert!(write.iter().any(|s| s.ends_with("drive.readonly")));
        assert!(write.iter().any(|s| s.ends_with("/auth/drive")));
    }

    #[test]
    fn short_names_are_kebab_case() {
        assert_eq!(short_name(" Work Mail ").as_deref(), Some("work-mail"));
        assert_eq!(
            short_name("jordan@northwind.example.com").as_deref(),
            Some("jordan-northwind-example-com")
        );
        assert_eq!(short_name("--"), None);
        assert!(short_name(&"x".repeat(80)).is_some_and(|n| n.len() == 40));
    }

    #[test]
    fn every_app_has_its_catalog_groups() {
        for app in APPS {
            let source = super::super::catalog::Source::of(&format!("{}:x", app.connector))
                .unwrap_or_else(|| panic!("{}", app.connector));
            assert!(source.group("read").is_some(), "{}", app.connector);
        }
    }
}
