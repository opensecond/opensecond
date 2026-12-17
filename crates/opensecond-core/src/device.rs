//! What a device says about itself when it signs in.

/// The longest name kept, in characters.
const NAME_LIMIT: usize = 60;
/// The longest model kept, in characters.
const MODEL_LIMIT: usize = 40;
/// The longest install id kept, in characters.
const INSTALL_LIMIT: usize = 64;
/// The longest platform tag kept, in characters.
const PLATFORM_LIMIT: usize = 24;
/// The name of a device that gave none.
const UNNAMED: &str = "A device";

/// A device's name, model and install id, trimmed and cut to the lengths the server keeps.
///
/// Sign-in is lenient here on purpose: a device that sends a long or empty name still signs
/// in, with its name cut or [a default](DeviceDetails::name) put in its place.
///
/// ```
/// use opensecond_core::DeviceDetails;
///
/// let device = DeviceDetails::new(Some("  Work laptop "), None, Some("install-1"));
/// assert_eq!(device.name(), "Work laptop");
/// assert_eq!(device.model(), "");
/// assert_eq!(device.install(), Some("install-1"));
/// assert_eq!(DeviceDetails::new(None, None, None).name(), "A device");
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceDetails {
    name: String,
    model: String,
    install: Option<String>,
    platform: Option<String>,
}

impl DeviceDetails {
    /// The details from what the device sent; any of them may be missing.
    #[must_use]
    pub fn new(name: Option<&str>, model: Option<&str>, install: Option<&str>) -> Self {
        Self {
            name: clipped(name, NAME_LIMIT).unwrap_or_else(|| UNNAMED.to_owned()),
            model: clipped(model, MODEL_LIMIT).unwrap_or_default(),
            install: clipped(install, INSTALL_LIMIT),
            platform: None,
        }
    }

    /// Attaches a normalized client platform tag (`ios`, `android`, `macos`, `windows`, `linux`, `web`).
    #[must_use]
    pub fn with_platform(mut self, platform: Option<&str>) -> Self {
        self.platform = normalize_platform(platform);
        self
    }

    /// The device's name; "A device" when it gave none.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The device's model; empty when it gave none.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.model
    }

    /// The app's id for this install, which keeps one row per install across sign-ins.
    #[must_use]
    pub fn install(&self) -> Option<&str> {
        self.install.as_deref()
    }

    /// The normalized client platform tag, if reported.
    #[must_use]
    pub fn platform(&self) -> Option<&str> {
        self.platform.as_deref()
    }
}

/// Normalizes a client platform tag (`ios`, `android`, `macos`, `windows`, `linux`, `web`).
#[must_use]
pub fn normalize_platform(platform: Option<&str>) -> Option<String> {
    let trimmed = clipped(platform, PLATFORM_LIMIT)?;
    let lower = trimmed.to_ascii_lowercase();
    Some(match lower.as_str() {
        "ios" | "iphone" | "ipad" => "ios".to_owned(),
        "android" => "android".to_owned(),
        "macos" | "darwin" => "macos".to_owned(),
        "windows" | "win32" => "windows".to_owned(),
        "linux" => "linux".to_owned(),
        "web" => "web".to_owned(),
        _ => lower,
    })
}

/// Whether `platform` denotes a mobile client (`ios` or `android`).
#[must_use]
pub fn is_mobile_platform(platform: Option<&str>) -> bool {
    matches!(
        normalize_platform(platform).as_deref(),
        Some("ios" | "android")
    )
}

/// `text` trimmed and cut to `limit` characters; `None` when nothing is left.
fn clipped(text: Option<&str>, limit: usize) -> Option<String> {
    let text = text?.trim();
    (!text.is_empty()).then(|| text.chars().take(limit).collect())
}

/// An install id as the server keeps it (see [`DeviceDetails::install`]).
pub(crate) fn install_id(install: Option<&str>) -> Option<String> {
    clipped(install, INSTALL_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_fields_are_cut_by_characters() {
        let long = "é".repeat(100);
        let device = DeviceDetails::new(Some(&long), Some(&long), Some(&long));
        assert_eq!(device.name().chars().count(), NAME_LIMIT);
        assert_eq!(device.model().chars().count(), MODEL_LIMIT);
        assert_eq!(
            device.install().map(|i| i.chars().count()),
            Some(INSTALL_LIMIT)
        );
    }

    #[test]
    fn blank_fields_count_as_missing() {
        let device = DeviceDetails::new(Some("   "), Some(""), Some(" "));
        assert_eq!(device, DeviceDetails::new(None, None, None));
        assert_eq!(device.name(), UNNAMED);
        assert_eq!(device.install(), None);
        assert_eq!(device.platform(), None);
    }

    #[test]
    fn platform_normalizes_and_detects_mobile() {
        assert_eq!(
            DeviceDetails::new(None, None, None)
                .with_platform(Some(" iPhone "))
                .platform(),
            Some("ios")
        );
        assert_eq!(
            DeviceDetails::new(None, None, None)
                .with_platform(Some("Android"))
                .platform(),
            Some("android")
        );
        assert_eq!(
            DeviceDetails::new(None, None, None)
                .with_platform(Some("darwin"))
                .platform(),
            Some("macos")
        );
        assert!(is_mobile_platform(Some("ios")));
        assert!(is_mobile_platform(Some("Android")));
        assert!(!is_mobile_platform(Some("macos")));
        assert!(!is_mobile_platform(None));
    }
}
