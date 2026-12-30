//! What each connection is and may do: its id scheme, its kind, its action groups with their
//! default policies, and how a connection id maps onto `opensecond-rebac` objects and
//! `opensecond-capability` resources.
//!
//! Connection ids:
//!
//! | Id | Kind | Where it lives |
//! | --- | --- | --- |
//! | `github:<connection>` | `app` | the connector bridge (`opensecond-plugin-connectors`) |
//! | `provider:<device>:<instance>` | `ai` | provider instances (`/api/providers`) |
//! | `pool:<id>` | `ai` | failover pools (`/api/pools`) |
//! | `chrome:<profile id>` | `device` | paired Chrome profiles |
//! | `hands` | `device` | the Mac helper (Hands, and the calendar through it) |
//! | `gmail:<account>`, `imap:<account>`, `slack:<workspace>`, `google-calendar:<account>`, `google-drive:<account>`, `outlook:<account>` | `app` | the connector library (`connector_connections`), signed in through the auth broker or setup |
//! | `whatsapp:assistant`, `whatsapp:owner` | `app` | the messaging area's WhatsApp executors, under connection records the server keeps |
//! | `mcp:<server>` | `mcp` | MCP servers added through the MCP host (`connector_connections`), and the ones the sessions report |

use opensecond_api::connections::GroupPolicy;
use opensecond_capability::{EffectClass, PayloadDigest};

/// The kind of a connection, as the ledger and the view write it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An outside app.
    App,
    /// An MCP server.
    Mcp,
    /// An AI account or pool.
    Ai,
    /// One of the owner's devices.
    Device,
}

impl Kind {
    /// Its wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Mcp => "mcp",
            Self::Ai => "ai",
            Self::Device => "device",
        }
    }
}

/// Where a connection lives, read from its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The connector bridge.
    Bridge {
        /// The connector (`github`).
        connector: String,
        /// Its connection id there.
        connection: String,
    },
    /// A provider instance.
    Provider {
        /// The device it runs on (`server`, a runner's name).
        device: String,
        /// Its instance id.
        instance: String,
    },
    /// A failover pool.
    Pool(String),
    /// A paired Chrome profile.
    Chrome(i64),
    /// The Mac helper.
    Hands,
    /// A Slack workspace.
    Slack(String),
    /// A Gmail account.
    Gmail(String),
    /// An app-password IMAP/SMTP mailbox (`imap:<account>`), through the connector library.
    Imap(String),
    /// A Google Calendar account (`google-calendar:<account>`), through the connector library.
    GoogleCalendar(String),
    /// A Google Drive account (`google-drive:<account>`), through the connector library.
    GoogleDrive(String),
    /// A Microsoft 365 / Outlook account (`outlook:<account>`): mail and calendar, through the
    /// connector library.
    Outlook(String),
    /// The assistant's own WhatsApp number.
    WhatsAppAssistant,
    /// The owner's WhatsApp, through WhatsApp Web.
    WhatsAppOwner,
    /// An MCP server the sessions report.
    Mcp(String),
}

/// The connector the bridge runs today.
pub const BRIDGE_CONNECTOR: &str = "github";

impl Source {
    /// The source of the connection `id`, if it names one.
    #[must_use]
    pub fn of(id: &str) -> Option<Self> {
        if id == "hands" {
            return Some(Self::Hands);
        }
        if id == "whatsapp:assistant" {
            return Some(Self::WhatsAppAssistant);
        }
        if id == "whatsapp:owner" {
            return Some(Self::WhatsAppOwner);
        }
        let (prefix, rest) = id.split_once(':')?;
        if rest.is_empty() {
            return None;
        }
        Some(match prefix {
            BRIDGE_CONNECTOR => Self::Bridge {
                connector: BRIDGE_CONNECTOR.to_owned(),
                connection: rest.to_owned(),
            },
            "provider" => {
                let (device, instance) = rest.split_once(':')?;
                if device.is_empty() || instance.is_empty() {
                    return None;
                }
                Self::Provider {
                    device: device.to_owned(),
                    instance: instance.to_owned(),
                }
            }
            "pool" => Self::Pool(rest.to_owned()),
            "chrome" => Self::Chrome(rest.parse().ok()?),
            "slack" => Self::Slack(rest.to_owned()),
            "gmail" => Self::Gmail(rest.to_owned()),
            "imap" => Self::Imap(rest.to_owned()),
            "google-calendar" => Self::GoogleCalendar(rest.to_owned()),
            "google-drive" => Self::GoogleDrive(rest.to_owned()),
            "outlook" => Self::Outlook(rest.to_owned()),
            "mcp" => Self::Mcp(rest.to_owned()),
            _ => return None,
        })
    }

    /// Its id.
    #[must_use]
    pub fn id(&self) -> String {
        match self {
            Self::Bridge {
                connector,
                connection,
            } => format!("{connector}:{connection}"),
            Self::Provider { device, instance } => format!("provider:{device}:{instance}"),
            Self::Pool(id) => format!("pool:{id}"),
            Self::Chrome(id) => format!("chrome:{id}"),
            Self::Hands => "hands".to_owned(),
            Self::Slack(workspace) => format!("slack:{workspace}"),
            Self::Gmail(account) => format!("gmail:{account}"),
            Self::Imap(account) => format!("imap:{account}"),
            Self::GoogleCalendar(account) => format!("google-calendar:{account}"),
            Self::GoogleDrive(account) => format!("google-drive:{account}"),
            Self::Outlook(account) => format!("outlook:{account}"),
            Self::WhatsAppAssistant => "whatsapp:assistant".to_owned(),
            Self::WhatsAppOwner => "whatsapp:owner".to_owned(),
            Self::Mcp(name) => format!("mcp:{name}"),
        }
    }

    /// Its kind.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        match self {
            Self::Bridge { .. }
            | Self::Slack(_)
            | Self::Gmail(_)
            | Self::Imap(_)
            | Self::GoogleCalendar(_)
            | Self::GoogleDrive(_)
            | Self::Outlook(_)
            | Self::WhatsAppAssistant
            | Self::WhatsAppOwner => Kind::App,
            Self::Provider { .. } | Self::Pool(_) => Kind::Ai,
            Self::Chrome(_) | Self::Hands => Kind::Device,
            Self::Mcp(_) => Kind::Mcp,
        }
    }

    /// The `opensecond-rebac` type its Space bindings are written under.
    #[must_use]
    pub const fn rebac_type(&self) -> &'static str {
        match self {
            Self::Chrome(_) => "chrome_profile",
            Self::Hands => "device",
            Self::Provider { .. } | Self::Pool(_) => "provider_account",
            _ => "connection",
        }
    }

    /// Its `opensecond-rebac` object, `<type>:<key>` ([`object_key`]).
    #[must_use]
    pub fn object(&self) -> String {
        format!("{}:{}", self.rebac_type(), object_key(&self.id()))
    }

    /// Its action groups, in the order the view lists them.
    #[must_use]
    pub fn groups(&self) -> &'static [GroupSpec] {
        match self {
            Self::Chrome(_) => &CHROME_GROUPS,
            Self::Hands => &HANDS_GROUPS,
            Self::Bridge { .. } => &BRIDGE_GROUPS,
            Self::Slack(_) | Self::WhatsAppOwner => &OWNER_SEND_GROUPS,
            Self::WhatsAppAssistant => &ASSISTANT_SEND_GROUPS,
            Self::Gmail(_) => &GMAIL_GROUPS,
            Self::Imap(_) => &IMAP_GROUPS,
            Self::GoogleCalendar(_) => &CALENDAR_GROUPS,
            Self::GoogleDrive(_) => &GOOGLE_DRIVE_GROUPS,
            Self::Outlook(_) => &OUTLOOK_GROUPS,
            Self::Mcp(_) => &MCP_GROUPS,
            Self::Provider { .. } | Self::Pool(_) => &[],
        }
    }

    /// The group `id`, if it has one.
    #[must_use]
    pub fn group(&self, id: &str) -> Option<&'static GroupSpec> {
        self.groups().iter().find(|g| g.id == id)
    }

    /// Its own subsystem keeps it until it moves onto the connector library.
    #[must_use]
    pub const fn legacy(&self) -> bool {
        matches!(self, Self::WhatsAppAssistant | Self::WhatsAppOwner)
    }
}

/// One action group of a connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupSpec {
    /// Its id.
    pub id: &'static str,
    /// What the owner reads.
    pub label: &'static str,
    /// Its policy until the owner picks one.
    pub default: Policy,
    /// Its calls act in the owner's name.
    pub as_owner: bool,
    /// A fixed-core effect: `allow` is refused, `never` is the only change.
    pub fixed_core: bool,
}

impl GroupSpec {
    const fn new(id: &'static str, label: &'static str, default: Policy) -> Self {
        Self {
            id,
            label,
            default,
            as_owner: false,
            fixed_core: false,
        }
    }

    const fn as_owner(mut self) -> Self {
        self.as_owner = true;
        self.fixed_core = true;
        self
    }

    const fn fixed(mut self) -> Self {
        self.fixed_core = true;
        self
    }

    /// The `opensecond-capability` class of its calls.
    #[must_use]
    pub fn effect(&self) -> EffectClass {
        match self.id {
            "read" => EffectClass::Read,
            "send" => EffectClass::ExternalSend,
            "pay" => EffectClass::Payment,
            _ => EffectClass::ExternalCreate,
        }
    }
}

/// A group's policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    /// Runs without asking.
    Allow,
    /// Asks the owner each time.
    Ask,
    /// Never runs.
    Never,
}

impl Policy {
    /// Its wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Ask => "ask",
            Self::Never => "never",
        }
    }

    /// The policy `word` names.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "allow" => Some(Self::Allow),
            "ask" => Some(Self::Ask),
            "never" => Some(Self::Never),
            _ => None,
        }
    }

    /// As the contract has it.
    #[must_use]
    pub fn to_api(self) -> GroupPolicy {
        match self {
            Self::Allow => GroupPolicy::Allow,
            Self::Ask => GroupPolicy::Ask,
            Self::Never => GroupPolicy::Never,
        }
    }

    /// From the contract, if it is a policy this server knows.
    #[must_use]
    pub fn from_api(policy: &GroupPolicy) -> Option<Self> {
        Self::parse(policy.as_str())
    }
}

/// A browser profile of the owner's: reading pages, acting on them, and payments. Acting stays
/// allowed by default, as before this gate existed; the browser's own final-step OK still asks.
const CHROME_GROUPS: [GroupSpec; 3] = [
    GroupSpec::new("read", "Read pages", Policy::Allow),
    GroupSpec::new("change", "Click, type and open pages", Policy::Allow),
    GroupSpec::new("pay", "Pay", Policy::Ask).fixed(),
];

/// The Mac: looking at apps, the screen and the calendar, and acting in them.
const HANDS_GROUPS: [GroupSpec; 2] = [
    GroupSpec::new(
        "read",
        "See apps, the screen and the calendar",
        Policy::Allow,
    ),
    GroupSpec::new("change", "Use apps and add to the calendar", Policy::Allow),
];

/// A connector app: reading it, and changing what is there.
const BRIDGE_GROUPS: [GroupSpec; 2] = [
    GroupSpec::new("read", "Search and read", Policy::Allow),
    GroupSpec::new("change", "Change things", Policy::Ask),
];

/// Messages in the owner's name: every send asks.
const OWNER_SEND_GROUPS: [GroupSpec; 2] = [
    GroupSpec::new("read", "Read messages", Policy::Allow),
    GroupSpec::new("send", "Send as you", Policy::Ask).as_owner(),
];

/// The assistant's own number: it answers where it was asked, within its own rules.
const ASSISTANT_SEND_GROUPS: [GroupSpec; 2] = [
    GroupSpec::new("read", "Read messages", Policy::Allow),
    GroupSpec::new("send", "Answer as the assistant", Policy::Allow),
];

/// Gmail: reading, and (with the send scope) sending as the owner, which always asks.
const GMAIL_GROUPS: [GroupSpec; 2] = [
    GroupSpec::new("read", "Search and read mail", Policy::Allow),
    GroupSpec::new("send", "Send mail as you", Policy::Ask).as_owner(),
];

/// IMAP/SMTP email: searching/reading, saving drafts, and sending as the owner (always asks).
const IMAP_GROUPS: [GroupSpec; 3] = [
    GroupSpec::new("read", "Search and read mail", Policy::Allow),
    GroupSpec::new("change", "Save drafts", Policy::Ask),
    GroupSpec::new("send", "Send mail as you", Policy::Ask).as_owner(),
];

/// A cloud calendar: reading it, and adding or changing events.
const CALENDAR_GROUPS: [GroupSpec; 2] = [
    GroupSpec::new("read", "See your calendar", Policy::Allow),
    GroupSpec::new("change", "Add and change events", Policy::Ask),
];

/// Google Drive: reading, creating/updating docs, sharing, and trashing (off by default).
const GOOGLE_DRIVE_GROUPS: [GroupSpec; 4] = [
    GroupSpec::new("read", "Search and read files", Policy::Allow),
    GroupSpec::new("change", "Create and edit documents", Policy::Ask),
    GroupSpec::new("share", "Share files with others", Policy::Ask),
    GroupSpec::new("delete", "Move files to trash", Policy::Never),
];

/// Microsoft 365: mail and calendar, reading, changing events, and sending as the owner.
const OUTLOOK_GROUPS: [GroupSpec; 3] = [
    GroupSpec::new("read", "Read mail and calendar", Policy::Allow),
    GroupSpec::new("change", "Add and change events", Policy::Ask),
    GroupSpec::new("send", "Send mail as you", Policy::Ask).as_owner(),
];

/// An MCP server's tools, as `opensecond-connector-mcp` classifies them: reading is allowed,
/// changing and deleting ask.
const MCP_GROUPS: [GroupSpec; 3] = [
    GroupSpec::new("read", "Look up and read", Policy::Allow),
    GroupSpec::new("change", "Make changes", Policy::Ask),
    GroupSpec::new("delete", "Delete", Policy::Ask),
];

/// The longest key kept as it is; longer or unusual ones are hashed.
const KEY_MAX: usize = 100;

/// A connection id as an `opensecond-rebac` object id: `:` becomes `/`, which an id never
/// holds; an id with any other character the grammar refuses is a SHA-256 key instead.
#[must_use]
pub fn object_key(id: &str) -> String {
    let plain = !id.is_empty()
        && id.len() <= KEY_MAX
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'));
    if plain {
        id.replace(':', "/")
    } else {
        hashed(id)
    }
}

/// A connection id as an `opensecond-capability` resource id: as it is when the grammar takes
/// it, else a SHA-256 key.
#[must_use]
pub fn resource_key(id: &str) -> String {
    let plain = !id.is_empty()
        && id.len() <= KEY_MAX
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/'));
    if plain { id.to_owned() } else { hashed(id) }
}

fn hashed(id: &str) -> String {
    let hex = PayloadDigest::sha256_raw(id.as_bytes()).to_hex();
    format!("sha256-{}", &hex[..40])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_through_their_source() {
        for id in [
            "github:work",
            "provider:server:claude",
            "pool:main",
            "chrome:3",
            "hands",
            "slack:Acme Inc",
            "gmail:jordan@northwind.example.com",
            "whatsapp:assistant",
            "whatsapp:owner",
            "mcp:linear",
            "imap:fastmail",
            "google-calendar:work",
            "google-drive:work",
            "outlook:home",
        ] {
            let source = Source::of(id).unwrap_or_else(|| panic!("{id}"));
            assert_eq!(source.id(), id);
        }
        for bad in [
            "",
            "chrome:x",
            "provider:server",
            "nope:1",
            "github:",
            "hands:1",
        ] {
            assert_eq!(Source::of(bad), None, "{bad}");
        }
    }

    #[test]
    fn keys_fit_the_libraries_grammars_and_never_collide() {
        assert_eq!(object_key("chrome:3"), "chrome/3");
        assert_eq!(resource_key("chrome:3"), "chrome:3");
        let odd = object_key("gmail:jordan@northwind.example.com");
        assert!(odd.starts_with("sha256-"), "{odd}");
        assert_ne!(object_key("slack:a b"), object_key("slack:a_b"));
        for id in ["slack:Acme Inc", "gmail:a@b.example.com", "chrome:3"] {
            assert!(opensecond_rebac::ObjectRef::from_parts("connection", object_key(id)).is_ok());
            assert!(opensecond_capability::ResourceId::new(resource_key(id)).is_ok());
        }
    }

    #[test]
    fn sending_as_the_owner_and_paying_are_fixed_core() {
        let slack = Source::of("slack:acme").unwrap();
        let send = slack.group("send").unwrap();
        assert!(send.as_owner && send.fixed_core);
        assert_eq!(send.default, Policy::Ask);
        let pay = Source::Chrome(1).group("pay").unwrap();
        assert!(pay.fixed_core);
        assert_eq!(pay.effect(), EffectClass::Payment);
        assert!(
            Source::Chrome(1)
                .group("change")
                .is_some_and(|g| !g.fixed_core)
        );
    }
}
