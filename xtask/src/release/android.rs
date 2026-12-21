//! `cargo xtask release android`: builds, signs and verifies an Android Play `.aab` from a
//! clean checkout of a release tag, a mobile tag or a commit of `main` (`OPENSECOND_VERSION`,
//! `OPENSECOND_BUILD`).

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail, ensure};
use clap::Args;
use zip::ZipArchive;

use crate::cmd;
use crate::release::mobile::{
    MOBILE_APP_ID, PLAY_MAX_NOTES, absolutize, artifact_name, artifact_summary_lines,
    default_out_dir, handle_release_notes, mobile_dir, release_env, write_artifact_and_sha256,
};
use crate::release::mobile_release::{MobileRelease, ReleaseSource};
use crate::say;
use crate::workspace::Workspace;

/// Default Android ABIs packaged in a reproducible Google Play release bundle (omitting 32-bit
/// `x86` to keep the upload within Play's size limits).
pub(crate) const DEFAULT_ABIS: &str = "armeabi-v7a,arm64-v8a,x86_64";
/// Known React Native Android ABIs accepted by `--abis`.
pub(crate) const KNOWN_ABIS: [&str; 4] = ["arm64-v8a", "armeabi-v7a", "x86_64", "x86"];
/// Keys required inside `OPENSECOND_ANDROID_KEYSTORE_PROPERTIES`.
const REQUIRED_KEYSTORE_KEYS: [&str; 4] = ["storeFile", "storePassword", "keyAlias", "keyPassword"];
/// XML namespace URI for `android:*` attributes in Android's compiled proto manifest.
const ANDROID_XML_NS: &str = "http://schemas.android.com/apk/res/android";

/// Options of `cargo xtask release android`.
#[derive(Debug, Clone, PartialEq, Eq, Args)]
pub(crate) struct AndroidArgs {
    /// What to build: a release tag, or a commit of main with its version.
    #[command(flatten)]
    pub(crate) source: ReleaseSource,

    /// Path to the Android upload keystore `.properties` file (`storeFile`, `storePassword`,
    /// `keyAlias`, `keyPassword`).
    #[arg(
        long,
        value_name = "PATH",
        env = "OPENSECOND_ANDROID_KEYSTORE_PROPERTIES"
    )]
    pub(crate) keystore_properties: PathBuf,

    /// Optional path to Firebase `google-services.json` for FCM push notifications.
    #[arg(long, value_name = "PATH", env = "GOOGLE_SERVICES_FILE")]
    pub(crate) google_services: Option<PathBuf>,

    /// Comma-separated Android ABIs to build (`reactNativeArchitectures`).
    #[arg(long, value_name = "LIST", default_value = DEFAULT_ABIS)]
    pub(crate) abis: String,

    /// Where the `.aab` and `.sha256` files are written (defaults to `target/bundle`).
    #[arg(long, value_name = "DIR")]
    pub(crate) out_dir: Option<PathBuf>,

    /// Extract and print Google Play release notes (up to 500 chars) from
    /// `docs/releases/<name>.md`.
    #[arg(long)]
    pub(crate) notes: bool,
}

/// Checked inputs for building and verifying a signed Android release `.aab`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AndroidPlan {
    /// What it is released as.
    pub(crate) release: MobileRelease,
    /// Upload keystore `.properties` file path.
    pub(crate) keystore_properties: PathBuf,
    /// Optional Firebase `google-services.json` path.
    pub(crate) google_services: Option<PathBuf>,
    /// Ordered, deduplicated ABIs to build and verify inside the `.aab`.
    pub(crate) abis: Vec<String>,
    /// Optional output directory override.
    pub(crate) out_dir: Option<PathBuf>,
    /// Whether to require, write and print Play release notes.
    pub(crate) notes: bool,
}

impl AndroidArgs {
    /// Validates CLI arguments and turns them into an [`AndroidPlan`].
    ///
    /// # Errors
    ///
    /// Fails when paths are empty or `--abis` contains unknown, empty or duplicate ABIs.
    pub(crate) fn plan(&self, release: &MobileRelease) -> anyhow::Result<AndroidPlan> {
        ensure!(
            !self.keystore_properties.as_os_str().is_empty(),
            "OPENSECOND_ANDROID_KEYSTORE_PROPERTIES (--keystore-properties) cannot be empty"
        );
        let google_services = self
            .google_services
            .as_ref()
            .filter(|path| !path.as_os_str().is_empty())
            .cloned();
        let abis = parse_abis(&self.abis)?;
        Ok(AndroidPlan {
            release: *release,
            keystore_properties: self.keystore_properties.clone(),
            google_services,
            abis,
            out_dir: self.out_dir.clone(),
            notes: self.notes,
        })
    }
}

/// Parses and validates a comma-separated list of Android ABIs.
///
/// # Errors
///
/// Fails when the list is empty, has blank segments, names an unknown ABI, or repeats an ABI.
pub(crate) fn parse_abis(raw: &str) -> anyhow::Result<Vec<String>> {
    let mut abis = Vec::new();
    for segment in raw.split(',') {
        let abi = segment.trim();
        ensure!(
            !abi.is_empty(),
            "--abis contains an empty entry (expected a comma-separated list from: {})",
            KNOWN_ABIS.join(", ")
        );
        ensure!(
            KNOWN_ABIS.contains(&abi),
            "unknown Android ABI `{abi}` (expected one of: {})",
            KNOWN_ABIS.join(", ")
        );
        ensure!(
            !abis.iter().any(|existing| existing == abi),
            "duplicate Android ABI `{abi}` in --abis"
        );
        abis.push(abi.to_owned());
    }
    ensure!(
        !abis.is_empty(),
        "--abis cannot be empty (expected at least one of: {})",
        KNOWN_ABIS.join(", ")
    );
    Ok(abis)
}

/// Validates that `content` from `path` defines all four upload keystore properties with
/// non-empty values. Never includes property values in errors.
///
/// # Errors
///
/// Fails when any required key is missing or blank.
pub(crate) fn validate_keystore_properties_content(
    content: &str,
    path: &Path,
) -> anyhow::Result<()> {
    let mut found: HashMap<&str, bool> = HashMap::new();
    for raw_line in content.lines() {
        let line = raw_line.trim_start();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let Some((key, value)) = split_property_line(line) else {
            continue;
        };
        if let Some(&required) = REQUIRED_KEYSTORE_KEYS.iter().find(|&&name| name == key) {
            found.insert(required, !value.trim().is_empty());
        }
    }
    for key in REQUIRED_KEYSTORE_KEYS {
        match found.get(key) {
            Some(true) => {}
            Some(false) => {
                bail!("{} has an empty `{key}` property", path.display());
            }
            None => {
                bail!("{} is missing `{key}`", path.display());
            }
        }
    }
    Ok(())
}

/// Splits one `.properties` line into trimmed `key` and raw `value` at `=` or `:`.
fn split_property_line(line: &str) -> Option<(&str, &str)> {
    let sep = line.find(['=', ':'])?;
    Some((line[..sep].trim(), &line[sep + 1..]))
}

/// Builds the `expo prebuild --platform android --clean` command.
#[must_use]
pub(crate) fn prebuild_command(mobile_dir: &Path, plan: &AndroidPlan) -> Command {
    let mut command = Command::new(pnpm_program());
    command.current_dir(mobile_dir).args([
        "exec",
        "expo",
        "prebuild",
        "--platform",
        "android",
        "--clean",
    ]);
    apply_release_env(&mut command, plan);
    command
}

/// Builds the Gradle `bundleRelease` command in `android_dir`.
#[must_use]
pub(crate) fn gradle_bundle_command(android_dir: &Path, plan: &AndroidPlan) -> Command {
    let mut command = Command::new(gradle_wrapper());
    command
        .current_dir(android_dir)
        .arg("bundleRelease")
        .arg(format!(
            "-PreactNativeArchitectures={}",
            plan.abis.join(",")
        ));
    apply_release_env(&mut command, plan);
    command
}

/// Builds the `jarsigner -verify -verbose -certs` command for `aab`.
#[must_use]
pub(crate) fn jarsigner_verify_command(aab: &Path) -> Command {
    let mut command = Command::new(jarsigner_program());
    command.args(["-verify", "-verbose", "-certs"]).arg(aab);
    command
}

fn pnpm_program() -> &'static str {
    if cfg!(windows) { "pnpm.cmd" } else { "pnpm" }
}

fn gradle_wrapper() -> &'static str {
    if cfg!(windows) {
        "gradlew.bat"
    } else {
        "./gradlew"
    }
}

fn jarsigner_program() -> PathBuf {
    let exe = if cfg!(windows) {
        "jarsigner.exe"
    } else {
        "jarsigner"
    };
    if let Some(java_home) = std::env::var_os("JAVA_HOME") {
        let candidate = PathBuf::from(java_home).join("bin").join(exe);
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from(exe)
}

fn apply_release_env(command: &mut Command, plan: &AndroidPlan) {
    for (key, value) in release_env(&plan.release) {
        command.env(key, value);
    }
    command.env(
        "OPENSECOND_ANDROID_KEYSTORE_PROPERTIES",
        &plan.keystore_properties,
    );
    if let Some(google_services) = &plan.google_services {
        command.env("GOOGLE_SERVICES_FILE", google_services);
    }
}

/// Verifies that the generated `android/app/build.gradle` contains the expected `versionCode`
/// and `versionName` for `release`.
///
/// # Errors
///
/// Fails when either field is missing or disagrees with `release`.
pub(crate) fn verify_generated_gradle(
    gradle_contents: &str,
    release: &MobileRelease,
) -> anyhow::Result<()> {
    let expected_code = release.build().to_string();
    let expected_name_double = format!("\"{}\"", release.base());
    let expected_name_single = format!("'{}'", release.base());

    let has_version_code = gradle_contents.lines().any(|line| {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        tokens.as_slice() == ["versionCode", expected_code.as_str()]
    });
    ensure!(
        has_version_code,
        "generated android/app/build.gradle does not contain `versionCode {expected_code}`"
    );

    let has_version_name = gradle_contents.lines().any(|line| {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        tokens.as_slice() == ["versionName", expected_name_double.as_str()]
            || tokens.as_slice() == ["versionName", expected_name_single.as_str()]
    });
    ensure!(
        has_version_name,
        "generated android/app/build.gradle does not contain `versionName \"{}\"`",
        release.base()
    );
    Ok(())
}

/// Verifies `jarsigner -verify -verbose -certs` output: must succeed, report `jar verified.`,
/// and not be signed with the Android debug certificate.
///
/// # Errors
///
/// Fails when signing verification failed or a debug certificate was used.
pub(crate) fn verify_jarsigner_output(output: &str, status_ok: bool) -> anyhow::Result<()> {
    ensure!(
        status_ok,
        "jarsigner verification failed:\n{}",
        output.trim_end()
    );
    ensure!(
        !output.contains("jar is unsigned"),
        "the AAB is unsigned according to jarsigner"
    );
    ensure!(
        output.contains("jar verified."),
        "jarsigner did not report `jar verified.`:\n{}",
        output.trim_end()
    );
    ensure!(
        !output.contains("CN=Android Debug"),
        "refusing debug-signed AAB (CN=Android Debug); provide a release upload keystore"
    );
    Ok(())
}

/// Parsed metadata from `base/manifest/AndroidManifest.xml` (proto format) inside an `.aab`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AndroidManifestInfo {
    /// Application package (`manifest@package`).
    pub(crate) package: String,
    /// Integer `android:versionCode`.
    pub(crate) version_code: u64,
    /// String `android:versionName`.
    pub(crate) version_name: String,
}

/// Decodes `base/manifest/AndroidManifest.xml` encoded in Android's `aapt.pb.XmlNode` proto
/// format and returns the root `<manifest>` attributes.
///
/// # Errors
///
/// Fails when the protobuf wire bytes are malformed, the root is not `<manifest>`, or any
/// required attribute is missing or inconsistent.
pub(crate) fn parse_proto_manifest(bytes: &[u8]) -> anyhow::Result<AndroidManifestInfo> {
    let mut element_bytes: Option<&[u8]> = None;
    let mut cursor = bytes;
    while !cursor.is_empty() {
        let (field, wire, rest) = read_tag(cursor)?;
        cursor = rest;
        if field == 1 {
            ensure!(wire == 2, "XmlNode.element must be length-delimited");
            let (slice, next) = read_bytes(cursor)?;
            element_bytes = Some(slice);
            cursor = next;
        } else {
            cursor = skip_field(wire, cursor)?;
        }
    }
    let element = element_bytes.context("proto AndroidManifest.xml has no root XmlElement")?;

    let mut elem_name: Option<String> = None;
    let mut package: Option<String> = None;
    let mut version_name: Option<String> = None;
    let mut version_code: Option<u64> = None;

    let mut elem_cursor = element;
    while !elem_cursor.is_empty() {
        let (field, wire, rest) = read_tag(elem_cursor)?;
        elem_cursor = rest;
        match field {
            3 => {
                ensure!(wire == 2, "XmlElement.name must be length-delimited");
                let (slice, next) = read_bytes(elem_cursor)?;
                elem_name = Some(
                    std::str::from_utf8(slice)
                        .context("XmlElement.name is not valid UTF-8")?
                        .to_owned(),
                );
                elem_cursor = next;
            }
            4 => {
                ensure!(wire == 2, "XmlElement.attribute must be length-delimited");
                let (slice, next) = read_bytes(elem_cursor)?;
                let attr = parse_xml_attribute(slice)?;
                match (attr.namespace_uri.as_deref(), attr.name.as_deref()) {
                    (None | Some(""), Some("package")) => {
                        package = attr.value;
                    }
                    (Some(ANDROID_XML_NS), Some("versionName")) => {
                        version_name = attr.value;
                    }
                    (Some(ANDROID_XML_NS), Some("versionCode")) => {
                        version_code = Some(resolve_version_code(&attr)?);
                    }
                    _ => {}
                }
                elem_cursor = next;
            }
            _ => {
                elem_cursor = skip_field(wire, elem_cursor)?;
            }
        }
    }

    ensure!(
        elem_name.as_deref() == Some("manifest"),
        "root XML element is {elem_name:?}, expected \"manifest\""
    );
    Ok(AndroidManifestInfo {
        package: package.context("manifest@package is missing from AndroidManifest.xml")?,
        version_code: version_code
            .context("android:versionCode is missing from AndroidManifest.xml")?,
        version_name: version_name
            .context("android:versionName is missing from AndroidManifest.xml")?,
    })
}

struct XmlAttr {
    namespace_uri: Option<String>,
    name: Option<String>,
    value: Option<String>,
    compiled_int: Option<u64>,
}

fn parse_xml_attribute(mut cursor: &[u8]) -> anyhow::Result<XmlAttr> {
    let mut namespace_uri = None;
    let mut name = None;
    let mut value = None;
    let mut compiled_int = None;

    while !cursor.is_empty() {
        let (field, wire, rest) = read_tag(cursor)?;
        cursor = rest;
        match field {
            1 => {
                ensure!(wire == 2, "XmlAttribute.namespace_uri must be string");
                let (slice, next) = read_bytes(cursor)?;
                namespace_uri = Some(
                    std::str::from_utf8(slice)
                        .context("XmlAttribute.namespace_uri is not valid UTF-8")?
                        .to_owned(),
                );
                cursor = next;
            }
            2 => {
                ensure!(wire == 2, "XmlAttribute.name must be string");
                let (slice, next) = read_bytes(cursor)?;
                name = Some(
                    std::str::from_utf8(slice)
                        .context("XmlAttribute.name is not valid UTF-8")?
                        .to_owned(),
                );
                cursor = next;
            }
            3 => {
                ensure!(wire == 2, "XmlAttribute.value must be string");
                let (slice, next) = read_bytes(cursor)?;
                value = Some(
                    std::str::from_utf8(slice)
                        .context("XmlAttribute.value is not valid UTF-8")?
                        .to_owned(),
                );
                cursor = next;
            }
            6 => {
                ensure!(wire == 2, "XmlAttribute.compiled_item must be message");
                let (slice, next) = read_bytes(cursor)?;
                compiled_int = parse_compiled_item_int(slice)?;
                cursor = next;
            }
            _ => {
                cursor = skip_field(wire, cursor)?;
            }
        }
    }

    Ok(XmlAttr {
        namespace_uri,
        name,
        value,
        compiled_int,
    })
}

fn parse_compiled_item_int(mut cursor: &[u8]) -> anyhow::Result<Option<u64>> {
    while !cursor.is_empty() {
        let (field, wire, rest) = read_tag(cursor)?;
        cursor = rest;
        if field == 7 {
            ensure!(wire == 2, "Item.prim must be length-delimited");
            let (slice, _) = read_bytes(cursor)?;
            return parse_primitive_int(slice);
        }
        cursor = skip_field(wire, cursor)?;
    }
    Ok(None)
}

fn parse_primitive_int(mut cursor: &[u8]) -> anyhow::Result<Option<u64>> {
    while !cursor.is_empty() {
        let (field, wire, rest) = read_tag(cursor)?;
        cursor = rest;
        if field == 6 || field == 7 {
            ensure!(wire == 0, "Primitive integer value must be a varint");
            let (value, _) = read_varint(cursor)?;
            return Ok(Some(value));
        }
        cursor = skip_field(wire, cursor)?;
    }
    Ok(None)
}

fn resolve_version_code(attr: &XmlAttr) -> anyhow::Result<u64> {
    match (attr.compiled_int, attr.value.as_deref()) {
        (Some(compiled), Some(text)) if !text.is_empty() => {
            let parsed = text.parse::<u64>().with_context(|| {
                format!("android:versionCode string `{text}` is not an integer")
            })?;
            ensure!(
                parsed == compiled,
                "android:versionCode string ({parsed}) disagrees with compiled value ({compiled})"
            );
            Ok(compiled)
        }
        (Some(compiled), _) => Ok(compiled),
        (None, Some(text)) => text
            .parse::<u64>()
            .with_context(|| format!("android:versionCode string `{text}` is not an integer")),
        (None, None) => bail!("android:versionCode has neither a compiled value nor a string"),
    }
}

fn read_varint(bytes: &[u8]) -> anyhow::Result<(u64, &[u8])> {
    let mut value = 0u64;
    for (idx, &byte) in bytes.iter().take(10).enumerate() {
        value |= u64::from(byte & 0x7f) << (7 * idx);
        if byte & 0x80 == 0 {
            return Ok((value, &bytes[idx + 1..]));
        }
    }
    bail!("truncated or oversized protobuf varint")
}

fn read_tag(bytes: &[u8]) -> anyhow::Result<(u64, u64, &[u8])> {
    let (raw, rest) = read_varint(bytes)?;
    ensure!(raw != 0, "invalid zero protobuf tag");
    Ok((raw >> 3, raw & 0x07, rest))
}

fn read_bytes(bytes: &[u8]) -> anyhow::Result<(&[u8], &[u8])> {
    let (len_u64, rest) = read_varint(bytes)?;
    let len = usize::try_from(len_u64).context("protobuf length exceeds usize")?;
    ensure!(
        rest.len() >= len,
        "truncated protobuf length-delimited field"
    );
    Ok(rest.split_at(len))
}

fn skip_field(wire: u64, bytes: &[u8]) -> anyhow::Result<&[u8]> {
    match wire {
        0 => Ok(read_varint(bytes)?.1),
        1 => {
            ensure!(bytes.len() >= 8, "truncated 64-bit protobuf field");
            Ok(&bytes[8..])
        }
        2 => Ok(read_bytes(bytes)?.1),
        5 => {
            ensure!(bytes.len() >= 4, "truncated 32-bit protobuf field");
            Ok(&bytes[4..])
        }
        _ => bail!("unsupported protobuf wire type {wire}"),
    }
}

/// Verifies that the built `.aab` at `aab_path` has `base/manifest/AndroidManifest.xml` matching
/// `release` and `ai.opensecond.mobile`, and native libraries matching `expected_abis` with no extras.
///
/// # Errors
///
/// Fails when the archive cannot be read, the manifest mismatches, or native ABIs diverge.
pub(crate) fn verify_aab(
    aab_path: &Path,
    release: &MobileRelease,
    expected_abis: &[String],
) -> anyhow::Result<()> {
    let file =
        fs::File::open(aab_path).with_context(|| format!("opening {}", aab_path.display()))?;
    let mut archive =
        ZipArchive::new(file).with_context(|| format!("reading {} as ZIP", aab_path.display()))?;

    let manifest_bytes = {
        let mut entry = archive
            .by_name("base/manifest/AndroidManifest.xml")
            .context("base/manifest/AndroidManifest.xml is missing from the AAB")?;
        let mut buf = Vec::new();
        entry
            .read_to_end(&mut buf)
            .context("reading base/manifest/AndroidManifest.xml from AAB")?;
        buf
    };
    let manifest = parse_proto_manifest(&manifest_bytes)?;
    ensure!(
        manifest.package == MOBILE_APP_ID,
        "AAB package is `{}`, expected `{MOBILE_APP_ID}`",
        manifest.package
    );
    ensure!(
        manifest.version_code == release.build(),
        "AAB android:versionCode is {}, expected {} for {}",
        manifest.version_code,
        release.build(),
        release.name()
    );
    ensure!(
        manifest.version_name == release.base(),
        "AAB android:versionName is `{}`, expected `{}` for {}",
        manifest.version_name,
        release.base(),
        release.name()
    );

    let mut found_abis = BTreeSet::new();
    for idx in 0..archive.len() {
        let entry = archive
            .by_index(idx)
            .with_context(|| format!("reading ZIP entry {idx} in {}", aab_path.display()))?;
        let name = entry
            .name()
            .with_context(|| format!("reading ZIP entry name {idx} in {}", aab_path.display()))?;
        if let Some(rest) = name.strip_prefix("base/lib/")
            && let Some((abi, _)) = rest.split_once('/')
            && !abi.is_empty()
        {
            found_abis.insert(abi.to_owned());
        }
    }
    let expected_set: BTreeSet<String> = expected_abis.iter().cloned().collect();
    ensure!(
        found_abis == expected_set,
        "AAB native ABIs are {found_abis:?}, expected {expected_set:?}"
    );
    Ok(())
}

/// Runs `cargo xtask release android`.
///
/// # Errors
///
/// Fails when checkout verification, prebuild, Gradle build, signing check, or AAB verification
/// fails.
pub(crate) fn run(args: &AndroidArgs) -> anyhow::Result<()> {
    let release = args.source.release()?;
    let plan = args.plan(&release)?;
    let workspace = Workspace::discover()?;
    release.check_checkout(workspace.root())?;
    execute(&plan, &workspace)
}

/// Builds, signs, verifies and writes the Android AAB for an already-checked `plan`.
///
/// # Errors
///
/// Fails when prerequisites, prebuild, Gradle, signing verification, or manifest verification
/// fail.
pub(crate) fn execute(plan: &AndroidPlan, workspace: &Workspace) -> anyhow::Result<()> {
    let mut plan = plan.clone();
    ensure!(
        plan.keystore_properties.is_file(),
        "Android keystore properties file {} is missing",
        plan.keystore_properties.display()
    );
    plan.keystore_properties = absolutize(&plan.keystore_properties)?;
    let properties_text = fs::read_to_string(&plan.keystore_properties)
        .with_context(|| format!("reading {}", plan.keystore_properties.display()))?;
    validate_keystore_properties_content(&properties_text, &plan.keystore_properties)?;

    if let Some(google_services) = &plan.google_services {
        ensure!(
            google_services.is_file(),
            "GOOGLE_SERVICES_FILE {} is missing",
            google_services.display()
        );
        plan.google_services = Some(absolutize(google_services)?);
    } else {
        say("GOOGLE_SERVICES_FILE is unset: building Android AAB without FCM push");
    }

    let mobile = mobile_dir(workspace.root());
    super::account::warn_mobile(&mobile);
    ensure!(
        mobile.is_dir(),
        "mobile app directory {} is missing",
        mobile.display()
    );

    say(&format!(
        "Building Android AAB for {} (build {}, ABIs: {})",
        plan.release.version(),
        plan.release.build(),
        plan.abis.join(",")
    ));
    cmd::run(&mut prebuild_command(&mobile, &plan))?;

    let android_dir = mobile.join("android");
    let gradle_file = android_dir.join("app").join("build.gradle");
    let gradle_contents = fs::read_to_string(&gradle_file)
        .with_context(|| format!("reading {}", gradle_file.display()))?;
    verify_generated_gradle(&gradle_contents, &plan.release)?;

    cmd::run(&mut gradle_bundle_command(&android_dir, &plan))?;

    let built_aab = android_dir
        .join("app")
        .join("build")
        .join("outputs")
        .join("bundle")
        .join("release")
        .join("app-release.aab");
    ensure!(
        built_aab.is_file(),
        "expected signed AAB at {} after bundleRelease",
        built_aab.display()
    );

    let verified = cmd::capture(&mut jarsigner_verify_command(&built_aab))?;
    verify_jarsigner_output(&verified.combined(), verified.status.success())?;
    verify_aab(&built_aab, &plan.release, &plan.abis)?;

    let out_dir = match &plan.out_dir {
        Some(dir) => absolutize(dir)?,
        None => default_out_dir(workspace),
    };
    let name = artifact_name(&plan.release, "android", "aab");
    let written = write_artifact_and_sha256(&built_aab, &out_dir, &name)?;
    super::emit(&artifact_summary_lines(&written, &plan.release));
    handle_release_notes(
        workspace.root(),
        &plan.release,
        &out_dir,
        "android",
        PLAY_MAX_NOTES,
        plan.notes,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::path::Path;

    use clap::{CommandFactory as _, FromArgMatches as _};
    use zip::write::SimpleFileOptions;

    use super::{
        ANDROID_XML_NS, AndroidArgs, DEFAULT_ABIS, gradle_bundle_command, parse_abis,
        parse_proto_manifest, prebuild_command, validate_keystore_properties_content, verify_aab,
        verify_generated_gradle, verify_jarsigner_output,
    };
    use crate::cli::{Cli, Task};
    use crate::cmd::describe;
    use crate::release::mobile::MOBILE_APP_ID;
    use crate::release::mobile_release::{MobileRelease, shared};
    use crate::release::{ReleaseArgs, Step};

    fn tag(name: &str) -> MobileRelease {
        shared(name)
    }

    fn parse(args: &[&str]) -> Result<AndroidArgs, clap::Error> {
        let command = Cli::command().mut_subcommand("release", |release| {
            release.mut_subcommand("android", |android| {
                ["keystore_properties", "google_services"]
                    .into_iter()
                    .fold(android, |android, id| {
                        android.mut_arg(id, |arg| arg.env(None::<&str>))
                    })
            })
        });
        let matches = command
            .try_get_matches_from(["cargo xtask", "release", "android"].iter().chain(args))?;
        match Cli::from_arg_matches(&matches)?.task {
            Task::Release(ReleaseArgs {
                step: Step::Android(android),
            }) => Ok(android),
            _ => panic!("release android"),
        }
    }

    fn push_varint(buf: &mut Vec<u8>, mut value: u64) {
        loop {
            let mut byte = u8::try_from(value & 0x7f).unwrap();
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            buf.push(byte);
            if value == 0 {
                break;
            }
        }
    }

    fn push_bytes_field(buf: &mut Vec<u8>, field: u64, payload: &[u8]) {
        push_varint(buf, (field << 3) | 2);
        push_varint(buf, payload.len() as u64);
        buf.extend_from_slice(payload);
    }

    fn push_varint_field(buf: &mut Vec<u8>, field: u64, value: u64) {
        push_varint(buf, field << 3);
        push_varint(buf, value);
    }

    fn encode_attr(
        namespace: Option<&str>,
        name: &str,
        value: Option<&str>,
        compiled_int: Option<u64>,
    ) -> Vec<u8> {
        let mut attr = Vec::new();
        if let Some(ns) = namespace {
            push_bytes_field(&mut attr, 1, ns.as_bytes());
        }
        push_bytes_field(&mut attr, 2, name.as_bytes());
        if let Some(val) = value {
            push_bytes_field(&mut attr, 3, val.as_bytes());
        }
        if let Some(num) = compiled_int {
            let mut prim = Vec::new();
            push_varint_field(&mut prim, 6, num);
            let mut item = Vec::new();
            push_bytes_field(&mut item, 7, &prim);
            push_bytes_field(&mut attr, 6, &item);
        }
        attr
    }

    fn encode_manifest(
        root_name: &str,
        package: Option<&str>,
        version_code: Option<(Option<&str>, Option<u64>)>,
        version_name: Option<&str>,
    ) -> Vec<u8> {
        let mut element = Vec::new();
        push_bytes_field(&mut element, 3, root_name.as_bytes());
        if let Some(pkg) = package {
            push_bytes_field(
                &mut element,
                4,
                &encode_attr(None, "package", Some(pkg), None),
            );
        }
        if let Some((str_val, int_val)) = version_code {
            push_bytes_field(
                &mut element,
                4,
                &encode_attr(Some(ANDROID_XML_NS), "versionCode", str_val, int_val),
            );
        }
        if let Some(ver) = version_name {
            push_bytes_field(
                &mut element,
                4,
                &encode_attr(Some(ANDROID_XML_NS), "versionName", Some(ver), None),
            );
        }
        let mut node = Vec::new();
        push_bytes_field(&mut node, 1, &element);
        node
    }

    fn write_synthetic_aab(path: &Path, manifest: Option<&[u8]>, abis: &[&str]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        if let Some(bytes) = manifest {
            zip.start_file("base/manifest/AndroidManifest.xml", options)
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        for abi in abis {
            zip.start_file(format!("base/lib/{abi}/libapp.so"), options)
                .unwrap();
            zip.write_all(b"ELF").unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn android_cli_parses_defaults_and_custom_args() {
        let args = parse(&[
            "--tag",
            "v0.1.0-alpha.6",
            "--keystore-properties",
            "/keys/upload.properties",
        ])
        .unwrap();
        let plan = args.plan(&tag("v0.1.0-alpha.6")).unwrap();
        assert_eq!(plan.abis, vec!["armeabi-v7a", "arm64-v8a", "x86_64"]);
        assert_eq!(args.abis, DEFAULT_ABIS);
        assert!(!plan.notes);

        let err = parse(&["--tag", "v0.1.0-alpha.6"]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);

        let custom = parse(&[
            "--tag",
            "v0.1.0-alpha.6",
            "--keystore-properties",
            "/keys/upload.properties",
            "--google-services",
            "/keys/google-services.json",
            "--abis",
            "arm64-v8a,x86_64",
            "--out-dir",
            "/tmp/out",
            "--notes",
        ])
        .unwrap();
        let plan = custom.plan(&tag("v0.1.0-alpha.6")).unwrap();
        assert_eq!(plan.abis, vec!["arm64-v8a", "x86_64"]);
        assert!(plan.google_services.is_some());
        assert!(plan.notes);
    }

    #[test]
    fn abis_validation_rejects_empty_unknown_and_duplicate_values() {
        assert_eq!(
            parse_abis("arm64-v8a, armeabi-v7a").unwrap(),
            vec!["arm64-v8a", "armeabi-v7a"]
        );
        for bad in ["", " , ", "arm64-v8a,", "mips", "arm64-v8a,arm64-v8a"] {
            assert!(parse_abis(bad).is_err(), "{bad:?} should fail");
        }
    }

    #[test]
    fn keystore_properties_validation_checks_keys_without_leaking_secrets() {
        let path = Path::new("/keys/upload.properties");
        let valid = "\n# upload key\nstoreFile=upload.jks\nstorePassword=top-secret-pw\n\
                     keyAlias: upload\nkeyPassword = another-secret\n";
        assert!(validate_keystore_properties_content(valid, path).is_ok());

        let empty =
            "storeFile=upload.jks\nstorePassword=   \nkeyAlias=upload\nkeyPassword=secret\n";
        let err = validate_keystore_properties_content(empty, path)
            .unwrap_err()
            .to_string();
        assert!(err.contains("storePassword"), "{err}");
        assert!(!err.contains("secret"), "{err}");

        let missing = "storeFile=upload.jks\nstorePassword=secret-pw\nkeyAlias=upload\n";
        let err = validate_keystore_properties_content(missing, path)
            .unwrap_err()
            .to_string();
        assert!(err.contains("keyPassword"), "{err}");
        assert!(!err.contains("secret-pw"), "{err}");
    }

    #[test]
    fn android_commands_propagate_tag_env_and_abis() {
        let rc = tag("v0.1.0-alpha.6");
        let plan = parse(&[
            "--tag",
            "v0.1.0-alpha.6",
            "--keystore-properties",
            "/keys/upload.properties",
            "--google-services",
            "/keys/google-services.json",
            "--abis",
            "arm64-v8a,x86_64",
        ])
        .unwrap()
        .plan(&rc)
        .unwrap();

        let prebuild = prebuild_command(Path::new("/repo/apps/mobile"), &plan);
        assert!(describe(&prebuild).contains("exec expo prebuild --platform android --clean"));
        let envs: Vec<_> = prebuild
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_str()?, v?.to_str()?)))
            .collect();
        assert!(envs.contains(&("OPENSECOND_VERSION", "0.1.0-alpha.6")));
        assert!(envs.contains(&("OPENSECOND_BUILD", "10006")));
        assert!(envs.contains(&(
            "OPENSECOND_ANDROID_KEYSTORE_PROPERTIES",
            "/keys/upload.properties"
        )));
        assert!(envs.contains(&("GOOGLE_SERVICES_FILE", "/keys/google-services.json")));

        let gradle = gradle_bundle_command(Path::new("/repo/apps/mobile/android"), &plan);
        assert!(
            describe(&gradle).contains("bundleRelease -PreactNativeArchitectures=arm64-v8a,x86_64")
        );
    }

    #[test]
    fn generated_gradle_and_jarsigner_checks_catch_mismatches_and_debug_keys() {
        let rc = tag("v0.1.0-alpha.6");
        let good_gradle = "android {\n    defaultConfig {\n        versionCode 10006\n        \
                           versionName \"0.1.0\"\n    }\n}\n";
        assert!(verify_generated_gradle(good_gradle, &rc).is_ok());
        assert!(verify_generated_gradle(&good_gradle.replace("10006", "5"), &rc).is_err());
        assert!(verify_generated_gradle(&good_gradle.replace("0.1.0", "0.2.0"), &rc).is_err());

        let good_jar = "smk    1234 Tue Dec 01 00:00:00 UTC 2026 base/manifest/AndroidManifest.xml\n\
                        X.509, CN=OpenSecond Upload\n\njar verified.\n";
        assert!(verify_jarsigner_output(good_jar, true).is_ok());
        assert!(verify_jarsigner_output(good_jar, false).is_err());
        assert!(verify_jarsigner_output("jar is unsigned.\n", true).is_err());
        assert!(
            verify_jarsigner_output(
                "X.509, CN=Android Debug, O=Android, C=US\njar verified.\n",
                true
            )
            .is_err()
        );
    }

    #[test]
    fn aab_verification_checks_proto_manifest_and_abis() {
        let dir = tempfile::tempdir().unwrap();
        let rc = tag("v0.1.0-alpha.6");
        let expected_abis = vec![
            "armeabi-v7a".to_owned(),
            "arm64-v8a".to_owned(),
            "x86_64".to_owned(),
        ];

        let good_manifest = encode_manifest(
            "manifest",
            Some(MOBILE_APP_ID),
            Some((Some("10006"), Some(10006))),
            Some("0.1.0"),
        );
        let parsed = parse_proto_manifest(&good_manifest).unwrap();
        assert_eq!(parsed.package, MOBILE_APP_ID);
        assert_eq!(parsed.version_code, 10006);
        assert_eq!(parsed.version_name, "0.1.0");

        let good_aab = dir.path().join("good.aab");
        write_synthetic_aab(
            &good_aab,
            Some(&good_manifest),
            &["armeabi-v7a", "arm64-v8a", "x86_64"],
        );
        assert!(verify_aab(&good_aab, &rc, &expected_abis).is_ok());

        // String-only versionCode without compiled primitive also parses.
        let string_only = encode_manifest(
            "manifest",
            Some(MOBILE_APP_ID),
            Some((Some("10006"), None)),
            Some("0.1.0"),
        );
        assert_eq!(
            parse_proto_manifest(&string_only).unwrap().version_code,
            10006
        );

        // Wrong versionCode fails.
        let wrong_code = dir.path().join("wrong-code.aab");
        write_synthetic_aab(
            &wrong_code,
            Some(&encode_manifest(
                "manifest",
                Some(MOBILE_APP_ID),
                Some((Some("5"), Some(5))),
                Some("0.1.0"),
            )),
            &["armeabi-v7a", "arm64-v8a", "x86_64"],
        );
        assert!(verify_aab(&wrong_code, &rc, &expected_abis).is_err());

        // Wrong versionName fails.
        let wrong_name = dir.path().join("wrong-name.aab");
        write_synthetic_aab(
            &wrong_name,
            Some(&encode_manifest(
                "manifest",
                Some(MOBILE_APP_ID),
                Some((Some("10006"), Some(10006))),
                Some("0.2.0"),
            )),
            &["armeabi-v7a", "arm64-v8a", "x86_64"],
        );
        assert!(verify_aab(&wrong_name, &rc, &expected_abis).is_err());

        // Wrong package fails.
        let wrong_pkg = dir.path().join("wrong-pkg.aab");
        write_synthetic_aab(
            &wrong_pkg,
            Some(&encode_manifest(
                "manifest",
                Some("com.example.other"),
                Some((Some("10006"), Some(10006))),
                Some("0.1.0"),
            )),
            &["armeabi-v7a", "arm64-v8a", "x86_64"],
        );
        assert!(verify_aab(&wrong_pkg, &rc, &expected_abis).is_err());

        // Extra unexpected ABI (`x86`) or missing ABI fails.
        let extra_abi = dir.path().join("extra-abi.aab");
        write_synthetic_aab(
            &extra_abi,
            Some(&good_manifest),
            &["armeabi-v7a", "arm64-v8a", "x86_64", "x86"],
        );
        assert!(verify_aab(&extra_abi, &rc, &expected_abis).is_err());

        let missing_abi = dir.path().join("missing-abi.aab");
        write_synthetic_aab(
            &missing_abi,
            Some(&good_manifest),
            &["armeabi-v7a", "arm64-v8a"],
        );
        assert!(verify_aab(&missing_abi, &rc, &expected_abis).is_err());

        // Missing AndroidManifest.xml fails.
        let missing_manifest = dir.path().join("no-manifest.aab");
        write_synthetic_aab(&missing_manifest, None, &["arm64-v8a"]);
        assert!(verify_aab(&missing_manifest, &rc, &expected_abis).is_err());
    }
}
