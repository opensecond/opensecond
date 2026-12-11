//! What the helper is called, and where its bundle, entitlements and zip are made.

use std::path::{Path, PathBuf};

use crate::workspace::Workspace;

/// The name shown in System Settings' privacy lists.
pub(crate) const DISPLAY_NAME: &str = "OpenSecond Hands";
/// The bundle id: the one the Mac's grants belong to.
pub(crate) const BUNDLE_ID: &str = "ai.opensecond.hands";
/// The bundle directory's name.
pub(crate) const BUNDLE_DIR: &str = "OpenSecond Hands.app";
/// The cargo package.
pub(crate) const PACKAGE: &str = "opensecond-hands";
/// The binary in `Contents/MacOS`.
pub(crate) const EXECUTABLE: &str = "opensecond-hands";
/// The launch agent's label (and its plist's name).
pub(crate) const LABEL: &str = "ai.opensecond.hands";
/// The launch agent's label before the rename (Emberhut is now OpenSecond).
pub(crate) const LEGACY_LABEL: &str = "com.emberhut.hands";
/// The icon's file name in `Contents/Resources`, without `.icns` (`CFBundleIconFile`).
pub(crate) const ICON_NAME: &str = "AppIcon";
/// The helper's icon, a ready `.icns` (made with the brand masters, so no Mac tools are needed),
/// relative to the workspace root. System Settings' privacy lists and Finder show it.
pub(crate) const ICON_SOURCE: &str = "apps/hands/assets/AppIcon.icns";
/// The helper's version: the workspace's, which xtask shares.
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The paths `bundle-hands` writes, inside the target dir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layout {
    workspace: Workspace,
}

impl Layout {
    /// The layout in `workspace`.
    #[must_use]
    pub(crate) fn new(workspace: Workspace) -> Self {
        Self { workspace }
    }

    /// The workspace root.
    #[must_use]
    pub(crate) fn root(&self) -> &Path {
        self.workspace.root()
    }

    /// cargo's target directory.
    #[must_use]
    pub(crate) fn target(&self) -> &Path {
        self.workspace.target()
    }

    /// The helper's `.icns`, in the workspace.
    #[must_use]
    pub(crate) fn icon_source(&self) -> PathBuf {
        self.root().join(ICON_SOURCE)
    }

    /// Where the bundle, its entitlements and its zip go.
    #[must_use]
    pub(crate) fn out_dir(&self) -> PathBuf {
        self.target().join("bundle")
    }

    /// `<target>/bundle/OpenSecond Hands.app`.
    #[must_use]
    pub(crate) fn app_bundle(&self) -> PathBuf {
        self.out_dir().join(BUNDLE_DIR)
    }

    /// The entitlements file it is signed with.
    #[must_use]
    pub(crate) fn entitlements(&self) -> PathBuf {
        self.out_dir().join("opensecond-hands.entitlements")
    }

    /// `<target>/bundle/OpenSecond-Hands-<version>-macos-<arch>.zip`.
    #[must_use]
    pub(crate) fn zip(&self) -> PathBuf {
        let arch = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            other => other,
        };
        self.out_dir()
            .join(format!("OpenSecond-Hands-{VERSION}-macos-{arch}.zip"))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{BUNDLE_DIR, DISPLAY_NAME, Layout};
    use crate::workspace::Workspace;

    #[test]
    fn the_bundle_and_its_files_sit_in_the_target_dir() {
        let layout = Layout::new(Workspace::new("/w".into(), "/w/target".into()));
        assert_eq!(BUNDLE_DIR, format!("{DISPLAY_NAME}.app"));
        assert_eq!(
            layout.app_bundle(),
            Path::new("/w/target/bundle/OpenSecond Hands.app")
        );
        assert_eq!(
            layout.icon_source(),
            Path::new("/w/apps/hands/assets/AppIcon.icns")
        );
        assert_eq!(
            layout.entitlements(),
            Path::new("/w/target/bundle/opensecond-hands.entitlements")
        );
        let zip = layout.zip();
        assert!(zip.starts_with("/w/target/bundle"), "{}", zip.display());
        assert!(
            zip.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("OpenSecond-Hands-")),
            "{}",
            zip.display()
        );
    }
}
