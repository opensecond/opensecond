//! Architecture boundary checks enforcing microkernel and plugin workspace isolation.
//!
//! Verifies via `cargo metadata` and the on-disk `plugins/` directory that:
//! - every crate under `plugins/` is an `opensecond-plugin-<short-name>` crate matching its
//!   directory name, with no stray files or un-membered directories under `plugins/`;
//! - `opensecond-plugin-sdk` remains at `crates/opensecond-plugin-sdk` and no other
//!   `opensecond-plugin-*` crate lives outside `plugins/`;
//! - no plugin crate (nor `opensecond-plugin-sdk`) depends directly or transitively on
//!   `opensecond-server`, `opensecond-db`, or a sibling plugin crate.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

const PLUGIN_PREFIX: &str = "opensecond-plugin-";
const SDK_PACKAGE: &str = "opensecond-plugin-sdk";
const RUNNER_PACKAGE: &str = "opensecond-runner";
const SERVER_PACKAGE: &str = "opensecond-server";
const INTERNAL_SERVER_PREFIX: &str = "opensecond-server-";
const FORBIDDEN_CORE_CRATES: &[&str] = &["opensecond-server", "opensecond-db"];
const INTERNAL_SERVER_DAG: &[(&str, &[&str])] = &[
    ("foundation", &[]),
    ("security", &["opensecond-server-foundation"]),
    ("infra", &["opensecond-server-foundation"]),
    (
        "chat",
        &[
            "opensecond-server-foundation",
            "opensecond-server-infra",
            "opensecond-server-security",
        ],
    ),
    (
        "agents",
        &[
            "opensecond-server-foundation",
            "opensecond-server-infra",
            "opensecond-server-security",
            "opensecond-server-chat",
        ],
    ),
];
const ALLOWED_PLUGIN_AS_FILES: &[&str] = &[
    "crates/opensecond-server/src/app/plugins.rs",
    "crates/opensecond-server/src/app/build.rs",
    "crates/opensecond-server/src/plugins/mod.rs",
];
const ALLOWED_TASKS_PLUGIN_IMPORT_FILES: &[&str] = &[
    "crates/opensecond-server/src/plugins/mod.rs",
    "crates/opensecond-server/src/app/plugins.rs",
];
const FORBIDDEN_CORE_DB_TASKS_SYMBOLS: &[&str] = &[
    "thread_work",
    "thread_work_seq",
    "work_item_assignments",
    "work_item_evidence",
    "work_item_checks",
    "work_item_relations",
    "work_item_events",
    "plan_steps",
    "task_views",
    "message_proposals",
    "goal_links",
    "chrome_tasks",
    "TaskStore",
    "WorkItemStore",
    "ProjectStore",
    "AreaStore",
    "GoalLinkStore",
    "TaskViewStore",
    "MessageProposalStore",
    "WorkerStore",
];
const FORBIDDEN_CORE_SERVER_TASKS_SYMBOLS: &[&str] = &[
    "TaskStore",
    "WorkItemStore",
    "ProjectStore",
    "TaskService",
    "WorkItemService",
    "PlanService",
    "IssueService",
    "ProposalService",
    "TaskThreadService",
    "KernelTasksHost",
    "is_tasks_domain_path",
    "opensecond_server_tasks",
    "thread_work",
    "work_item_",
    "plugin_tasks_",
];
const EXTENSIONS_GIT_PREFIX: &str = "git+https://github.com/opensecond/extensions";
const EXTRACTED_SERVER_PLUGINS: &[&str] = &[
    "opensecond-plugin-agents",
    "opensecond-plugin-beliefs",
    "opensecond-plugin-calendar",
    "opensecond-plugin-calls",
    "opensecond-plugin-compact",
    "opensecond-plugin-connections",
    "opensecond-plugin-connectors",
    "opensecond-plugin-family",
    "opensecond-plugin-hands",
    "opensecond-plugin-health",
    "opensecond-plugin-lab",
    "opensecond-plugin-memory",
    "opensecond-plugin-messaging",
    "opensecond-plugin-notes",
    "opensecond-plugin-onboarding",
    "opensecond-plugin-ops",
    "opensecond-plugin-proactive",
    "opensecond-plugin-provisioning",
    "opensecond-plugin-screen",
    "opensecond-plugin-tasks",
    "opensecond-plugin-theme",
    "opensecond-plugin-voice",
];

#[derive(Debug, Deserialize)]
struct Metadata {
    workspace_root: String,
    workspace_members: Vec<String>,
    packages: Vec<Package>,
    resolve: Option<Resolve>,
}

#[derive(Debug, Deserialize)]
struct Package {
    id: String,
    name: String,
    manifest_path: String,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    dependencies: Vec<DeclaredDep>,
}

#[derive(Debug, Deserialize)]
struct DeclaredDep {
    name: String,
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Resolve {
    nodes: Vec<ResolveNode>,
}

#[derive(Debug, Deserialize)]
struct ResolveNode {
    id: String,
    #[serde(default)]
    dependencies: Vec<String>,
    #[serde(default)]
    deps: Vec<NodeDep>,
}

#[derive(Debug, Deserialize)]
struct NodeDep {
    pkg: String,
}

#[derive(Debug)]
struct LayoutClassification<'a> {
    plugin_crates: Vec<&'a Package>,
    plugin_dirs: BTreeSet<String>,
    sdk_crate: Option<&'a Package>,
}

fn relative_components(workspace_root: &Path, manifest_path: &Path) -> Option<Vec<String>> {
    let relative = manifest_path.strip_prefix(workspace_root).ok()?;
    let mut parts = Vec::new();
    for component in relative.components() {
        let Component::Normal(segment) = component else {
            return None;
        };
        parts.push(segment.to_str()?.to_owned());
    }
    Some(parts)
}

fn is_plugin_impl_name(name: &str) -> bool {
    name.starts_with(PLUGIN_PREFIX) && name != SDK_PACKAGE
}

fn is_forbidden_target(source_name: &str, target_name: &str) -> bool {
    FORBIDDEN_CORE_CRATES.contains(&target_name)
        || (is_plugin_impl_name(target_name) && target_name != source_name)
}

fn classify_members<'a>(
    workspace_root: &Path,
    metadata: &'a Metadata,
    violations: &mut Vec<String>,
) -> LayoutClassification<'a> {
    let packages_by_id: BTreeMap<&str, &'a Package> = metadata
        .packages
        .iter()
        .map(|pkg| (pkg.id.as_str(), pkg))
        .collect();

    let mut plugin_crates = Vec::new();
    let mut plugin_dirs = BTreeSet::new();
    let mut sdk_crate = None;

    for member_id in &metadata.workspace_members {
        let Some(pkg) = packages_by_id.get(member_id.as_str()).copied() else {
            violations.push(format!(
                "workspace member `{member_id}` missing from metadata packages"
            ));
            continue;
        };
        let Some(parts) = relative_components(workspace_root, Path::new(&pkg.manifest_path)) else {
            violations.push(format!(
                "package `{}` manifest `{}` is not inside workspace root `{}`",
                pkg.name,
                pkg.manifest_path,
                workspace_root.display()
            ));
            continue;
        };

        let part_refs: Vec<&str> = parts.iter().map(String::as_str).collect();
        if part_refs.first() == Some(&"plugins") {
            match part_refs.as_slice() {
                ["plugins", short_name, "Cargo.toml"] => {
                    plugin_dirs.insert((*short_name).to_owned());
                    let expected_name = format!("{PLUGIN_PREFIX}{short_name}");
                    if pkg.name == SDK_PACKAGE {
                        violations.push(format!(
                            "`{SDK_PACKAGE}` must stay at `crates/{SDK_PACKAGE}`, not `plugins/{short_name}`"
                        ));
                    } else if !pkg.name.starts_with(PLUGIN_PREFIX) {
                        violations.push(format!(
                            "crate `{}` under `plugins/{short_name}` must be named `{PLUGIN_PREFIX}*`",
                            pkg.name
                        ));
                    } else if pkg.name != expected_name {
                        violations.push(format!(
                            "crate `{}` under `plugins/{short_name}` must match directory name (`{expected_name}`)",
                            pkg.name
                        ));
                    }
                    plugin_crates.push(pkg);
                }
                _ => {
                    violations.push(format!(
                        "crate `{}` under `plugins/` must live at `plugins/<short-name>/Cargo.toml`, found `{}`",
                        pkg.name,
                        part_refs.join("/")
                    ));
                }
            }
            continue;
        }

        if pkg.name == SDK_PACKAGE {
            if part_refs.as_slice() != ["crates", SDK_PACKAGE, "Cargo.toml"] {
                violations.push(format!(
                    "`{SDK_PACKAGE}` must live at `crates/{SDK_PACKAGE}/Cargo.toml`, found `{}`",
                    part_refs.join("/")
                ));
            }
            sdk_crate = Some(pkg);
        } else if is_plugin_impl_name(&pkg.name) {
            violations.push(format!(
                "plugin crate `{}` must live under `plugins/`, found `{}`",
                pkg.name,
                part_refs.join("/")
            ));
        }
    }

    if sdk_crate.is_none() {
        violations.push(format!(
            "missing `{SDK_PACKAGE}` workspace member at `crates/{SDK_PACKAGE}/Cargo.toml`"
        ));
    }

    LayoutClassification {
        plugin_crates,
        plugin_dirs,
        sdk_crate,
    }
}

fn build_adjacency(resolve: &Resolve) -> BTreeMap<&str, BTreeSet<&str>> {
    let mut adjacency: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for node in &resolve.nodes {
        let edges = adjacency.entry(node.id.as_str()).or_default();
        for dep_id in &node.dependencies {
            edges.insert(dep_id.as_str());
        }
        for dep in &node.deps {
            edges.insert(dep.pkg.as_str());
        }
    }
    adjacency
}

fn dependency_chain<'a>(
    target: &'a str,
    parents: &BTreeMap<&'a str, &'a str>,
    packages_by_id: &BTreeMap<&str, &Package>,
) -> String {
    let mut chain = vec![target];
    let mut cursor = target;
    while let Some(prev) = parents.get(cursor).copied() {
        chain.push(prev);
        cursor = prev;
    }
    chain.reverse();
    chain
        .into_iter()
        .map(|id| packages_by_id.get(id).map_or(id, |pkg| pkg.name.as_str()))
        .collect::<Vec<_>>()
        .join(" -> ")
}

fn check_source_crate_dependencies(
    source: &Package,
    packages_by_id: &BTreeMap<&str, &Package>,
    adjacency: &BTreeMap<&str, BTreeSet<&str>>,
    violations: &mut Vec<String>,
) {
    for dep in &source.dependencies {
        if is_forbidden_target(&source.name, &dep.name) {
            let kind = dep.kind.as_deref().unwrap_or("normal");
            violations.push(format!(
                "`{}` declares forbidden {kind} dependency `{}`",
                source.name, dep.name
            ));
        }
    }

    if !adjacency.contains_key(source.id.as_str()) {
        violations.push(format!(
            "`{}` missing from `cargo metadata` resolve graph",
            source.name
        ));
        return;
    }

    let mut queue = VecDeque::new();
    let mut visited = BTreeSet::new();
    let mut parents: BTreeMap<&str, &str> = BTreeMap::new();
    visited.insert(source.id.as_str());
    queue.push_back(source.id.as_str());

    while let Some(current) = queue.pop_front() {
        let Some(neighbors) = adjacency.get(current) else {
            continue;
        };
        for &next in neighbors {
            if !visited.insert(next) {
                continue;
            }
            parents.insert(next, current);
            if let Some(pkg) = packages_by_id.get(next)
                && is_forbidden_target(&source.name, &pkg.name)
            {
                let chain = dependency_chain(next, &parents, packages_by_id);
                violations.push(format!(
                    "`{}` reaches forbidden crate `{}`: {chain}",
                    source.name, pkg.name
                ));
            }
            queue.push_back(next);
        }
    }
}

fn parse_git_commit_rev(source: &str) -> Option<&str> {
    let (_, rev) = source.rsplit_once('#')?;
    let is_hex_sha = rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit());
    is_hex_sha.then_some(rev)
}

fn check_external_extension_plugins(
    metadata: &Metadata,
    in_tree_plugin_names: &BTreeSet<&str>,
    packages_by_id: &BTreeMap<&str, &Package>,
    adjacency: &BTreeMap<&str, BTreeSet<&str>>,
    violations: &mut Vec<String>,
) -> usize {
    let member_ids: BTreeSet<&str> = metadata
        .workspace_members
        .iter()
        .map(String::as_str)
        .collect();
    let mut external_plugins: Vec<&Package> = metadata
        .packages
        .iter()
        .filter(|pkg| {
            !member_ids.contains(pkg.id.as_str())
                && is_plugin_impl_name(&pkg.name)
                && pkg
                    .source
                    .as_deref()
                    .is_some_and(|src| src.starts_with(EXTENSIONS_GIT_PREFIX))
        })
        .collect();
    external_plugins.sort_by(|a, b| a.name.cmp(&b.name));

    let found_names: BTreeSet<&str> = external_plugins
        .iter()
        .map(|pkg| pkg.name.as_str())
        .collect();
    for &expected in EXTRACTED_SERVER_PLUGINS {
        if !found_names.contains(expected) {
            violations.push(format!(
                "expected extracted plugin `{expected}` from `{EXTENSIONS_GIT_PREFIX}`"
            ));
        }
        if in_tree_plugin_names.contains(expected) {
            violations.push(format!(
                "extracted plugin `{expected}` must not remain in-tree under `plugins/`"
            ));
        }
    }

    let mut seen_revs = BTreeSet::new();
    for pkg in &external_plugins {
        let source = pkg.source.as_deref().unwrap_or("");
        match parse_git_commit_rev(source) {
            Some(rev) => {
                seen_revs.insert(rev);
            }
            None => {
                violations.push(format!(
                    "external plugin `{}` must pin an immutable 40-hex commit SHA (got `{source}`)",
                    pkg.name
                ));
            }
        }
        check_source_crate_dependencies(pkg, packages_by_id, adjacency, violations);
    }

    if seen_revs.len() > 1 {
        let revs = seen_revs.into_iter().collect::<Vec<_>>().join(", ");
        violations.push(format!(
            "external plugins from `{EXTENSIONS_GIT_PREFIX}` must share one commit SHA, found: {revs}"
        ));
    }

    external_plugins.len()
}

fn check_workspace_boundaries(metadata: &Metadata) -> Vec<String> {
    let mut violations = Vec::new();
    let workspace_root = Path::new(&metadata.workspace_root);
    let layout = classify_members(workspace_root, metadata, &mut violations);

    let Some(resolve) = metadata.resolve.as_ref() else {
        violations.push("`cargo metadata` output missing `resolve` graph".to_owned());
        return violations;
    };

    let packages_by_id: BTreeMap<&str, &Package> = metadata
        .packages
        .iter()
        .map(|pkg| (pkg.id.as_str(), pkg))
        .collect();
    let adjacency = build_adjacency(resolve);

    let in_tree_plugin_names: BTreeSet<&str> = layout
        .plugin_crates
        .iter()
        .map(|pkg| pkg.name.as_str())
        .collect();

    let mut guarded_crates = layout.plugin_crates;
    if let Some(sdk) = layout.sdk_crate {
        guarded_crates.push(sdk);
    }
    guarded_crates.sort_by(|a, b| a.name.cmp(&b.name));

    for pkg in guarded_crates {
        check_source_crate_dependencies(pkg, &packages_by_id, &adjacency, &mut violations);
    }

    check_external_extension_plugins(
        metadata,
        &in_tree_plugin_names,
        &packages_by_id,
        &adjacency,
        &mut violations,
    );

    violations
}

fn check_plugins_directory_layout(workspace_root: &Path, metadata: &Metadata) -> Vec<String> {
    let mut violations = Vec::new();
    let plugins_dir = workspace_root.join("plugins");
    let mut disk_dirs = BTreeSet::new();
    match fs::read_dir(&plugins_dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(err) => {
                        violations.push(format!(
                            "failed to read entry under `{}`: {err}",
                            plugins_dir.display()
                        ));
                        continue;
                    }
                };
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if !path.is_dir() {
                    violations.push(format!(
                        "non-directory entry `plugins/{name}` is not allowed under `plugins/`"
                    ));
                    continue;
                }
                if !path.join("Cargo.toml").is_file() {
                    violations.push(format!(
                        "directory `plugins/{name}` is missing `Cargo.toml`"
                    ));
                    continue;
                }
                disk_dirs.insert(name);
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            violations.push(format!("failed to read `{}`: {err}", plugins_dir.display()));
            return violations;
        }
    }

    let mut layout_violations = Vec::new();
    let layout = classify_members(workspace_root, metadata, &mut layout_violations);
    for dir in disk_dirs.difference(&layout.plugin_dirs) {
        violations.push(format!(
            "directory `plugins/{dir}` is not a workspace member"
        ));
    }
    for dir in layout.plugin_dirs.difference(&disk_dirs) {
        violations.push(format!(
            "workspace member directory `plugins/{dir}` does not exist on disk"
        ));
    }

    violations
}

fn workspace_root_dir() -> Option<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

fn load_workspace_metadata(workspace_root: &Path) -> Result<Metadata, String> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--manifest-path",
        ])
        .arg(workspace_root.join("Cargo.toml"))
        .output()
        .map_err(|err| format!("failed to run `cargo metadata`: {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "`cargo metadata` exited with {}: {stderr}",
            output.status
        ));
    }

    serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("failed to parse `cargo metadata` JSON: {err}"))
}

#[test]
fn workspace_plugin_boundaries_hold() {
    let root = workspace_root_dir().expect("SDK crate must live under crates/<pkg>");
    let metadata = load_workspace_metadata(&root).expect("load workspace metadata");

    let mut violations = check_workspace_boundaries(&metadata);
    violations.extend(check_plugins_directory_layout(&root, &metadata));
    assert!(
        violations.is_empty(),
        "workspace plugin boundary violations:\n- {}",
        violations.join("\n- ")
    );

    let mut layout_violations = Vec::new();
    let layout = classify_members(&root, &metadata, &mut layout_violations);
    assert!(
        layout_violations.is_empty(),
        "unexpected layout violations: {layout_violations:?}"
    );

    assert!(
        layout.plugin_dirs.is_empty(),
        "all {} server plugins live in opensecond/extensions; expected zero in-tree `plugins/*` directories, found {:?}",
        EXTRACTED_SERVER_PLUGINS.len(),
        layout.plugin_dirs
    );
    println!(
        "verified 0 in-tree plugin crates under plugins/, {} external server plugins, and opensecond-plugin-sdk under crates/: zero forbidden dependencies",
        EXTRACTED_SERVER_PLUGINS.len()
    );
}

#[test]
fn core_spawns_zero_proactive_background_loops() {
    let root = workspace_root_dir().expect("workspace root");

    let deleted_core_files = [
        "crates/opensecond-core/src/briefs.rs",
        "crates/opensecond-core/src/dark.rs",
        "crates/opensecond-core/src/schedule.rs",
        "crates/opensecond-core/src/wake.rs",
        "crates/opensecond-server/src/services/wake.rs",
        "crates/opensecond-server/src/services/scheduled.rs",
        "crates/opensecond-server/src/services/schedule_sources.rs",
        "crates/opensecond-server/src/services/focus_extraction.rs",
        "crates/opensecond-server/src/services/meeting_prep.rs",
        "crates/opensecond-server/src/services/nightly.rs",
        "crates/opensecond-server/src/mcp/tools/wake.rs",
    ];
    for rel in deleted_core_files {
        let full = root.join(rel);
        assert!(
            !full.exists(),
            "proactive Core file `{rel}` must remain deleted; proactive logic lives in opensecond/proactive"
        );
    }

    let forbidden_tokens = [
        "RoutinePeriodicTick",
        "WakeService",
        "keep_following",
        "meeting_prep",
        "nightly",
        "services::wake",
    ];
    for rel in [
        "crates/opensecond-server/src/lib.rs",
        "crates/opensecond-server/src/app/build.rs",
    ] {
        let body = fs::read_to_string(root.join(rel))
            .unwrap_or_else(|err| panic!("failed reading {rel}: {err}"));
        for token in forbidden_tokens {
            assert!(
                !body.contains(token),
                "`{rel}` must not reference `{token}`; Core spawns zero proactive background loops"
            );
        }
    }

    let server_manifest = fs::read_to_string(root.join("crates/opensecond-server/Cargo.toml"))
        .expect("failed reading crates/opensecond-server/Cargo.toml");
    for legacy_crate in [
        "opensecond-plugin-wake",
        "opensecond-plugin-focus",
        "opensecond-plugin-perceive",
        "opensecond-plugin-routines",
        "opensecond-plugin-briefings",
        "opensecond-plugin-dark",
    ] {
        assert!(
            !server_manifest.contains(legacy_crate),
            "crates/opensecond-server/Cargo.toml must not depend on legacy proactive crate `{legacy_crate}`"
        );
    }
}

fn check_runner_dependencies(metadata: &Metadata) -> Vec<String> {
    let mut violations = Vec::new();
    let member_ids: BTreeSet<&str> = metadata
        .workspace_members
        .iter()
        .map(String::as_str)
        .collect();
    let Some(runner) = metadata
        .packages
        .iter()
        .find(|pkg| member_ids.contains(pkg.id.as_str()) && pkg.name == RUNNER_PACKAGE)
    else {
        violations.push(format!(
            "missing `{RUNNER_PACKAGE}` workspace member in `cargo metadata`"
        ));
        return violations;
    };

    for dep in &runner.dependencies {
        if FORBIDDEN_CORE_CRATES.contains(&dep.name.as_str()) {
            let kind = dep.kind.as_deref().unwrap_or("normal");
            violations.push(format!(
                "`{RUNNER_PACKAGE}` declares forbidden {kind} dependency `{}`",
                dep.name
            ));
        }
    }

    violations
}

fn collect_rs_files_skipping(
    dir: &Path,
    skip_dirs: &[&Path],
    out: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let entries =
        fs::read_dir(dir).map_err(|err| format!("failed to read `{}`: {err}", dir.display()))?;
    for entry in entries {
        let entry =
            entry.map_err(|err| format!("failed to read entry in `{}`: {err}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            if skip_dirs.contains(&path.as_path()) {
                continue;
            }
            collect_rs_files_skipping(&path, skip_dirs, out)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    collect_rs_files_skipping(dir, &[], out)
}

fn scan_rs_files_for_forbidden_symbols(
    workspace_root: &Path,
    files: &[PathBuf],
    forbidden: &[&str],
    allowed_tasks_plugin_imports: &[&str],
    violations: &mut Vec<String>,
) {
    for path in files {
        let Some(parts) = relative_components(workspace_root, path) else {
            violations.push(format!(
                "source file `{}` is not inside workspace root `{}`",
                path.display(),
                workspace_root.display()
            ));
            continue;
        };
        let rel = parts.join("/");
        let source = match fs::read_to_string(path) {
            Ok(source) => source,
            Err(err) => {
                violations.push(format!("failed to read `{rel}`: {err}"));
                continue;
            }
        };
        let allow_tasks_plugin_import = allowed_tasks_plugin_imports.contains(&rel.as_str());
        for (idx, line) in source.lines().enumerate() {
            let line_no = idx + 1;
            let trimmed = line.trim();
            for &symbol in forbidden {
                if line.contains(symbol) {
                    violations.push(format!("{rel}:{line_no}: forbidden `{symbol}`: {trimmed}"));
                }
            }
            if !allow_tasks_plugin_import && line.contains("opensecond_plugin_tasks") {
                violations.push(format!(
                    "{rel}:{line_no}: `opensecond_plugin_tasks` import is restricted to the plugin composition root: {trimmed}"
                ));
            }
        }
    }
}

fn check_core_empty_of_tasks_domain_artifacts(workspace_root: &Path) -> Vec<String> {
    let mut violations = Vec::new();

    let tasks_crate_dir = workspace_root.join("crates/opensecond-server/crates/tasks");
    if tasks_crate_dir.exists() {
        violations.push(
            "removed internal crate directory `crates/opensecond-server/crates/tasks` must not exist"
                .to_owned(),
        );
    }

    for rel in ["Cargo.toml", "crates/opensecond-server/Cargo.toml"] {
        let manifest_path = workspace_root.join(rel);
        match fs::read_to_string(&manifest_path) {
            Ok(source) => {
                for (idx, line) in source.lines().enumerate() {
                    if line.contains("opensecond-server-tasks") {
                        violations.push(format!(
                            "{rel}:{}: forbidden reference to `opensecond-server-tasks`: {}",
                            idx + 1,
                            line.trim()
                        ));
                    }
                }
            }
            Err(err) => violations.push(format!("failed to read `{rel}`: {err}")),
        }
    }

    let db_src = workspace_root.join("crates/opensecond-db/src");
    let db_migration_dir = db_src.join("migration");
    let mut db_files = Vec::new();
    match collect_rs_files_skipping(&db_src, &[db_migration_dir.as_path()], &mut db_files) {
        Ok(()) => {
            db_files.sort();
            scan_rs_files_for_forbidden_symbols(
                workspace_root,
                &db_files,
                FORBIDDEN_CORE_DB_TASKS_SYMBOLS,
                &[],
                &mut violations,
            );
        }
        Err(err) => violations.push(err),
    }

    let mut server_files = Vec::new();
    for dir_rel in [
        "crates/opensecond-server/src",
        "crates/opensecond-server/crates",
    ] {
        let dir = workspace_root.join(dir_rel);
        if let Err(err) = collect_rs_files(&dir, &mut server_files) {
            violations.push(err);
        }
    }
    server_files.sort();
    scan_rs_files_for_forbidden_symbols(
        workspace_root,
        &server_files,
        FORBIDDEN_CORE_SERVER_TASKS_SYMBOLS,
        ALLOWED_TASKS_PLUGIN_IMPORT_FILES,
        &mut violations,
    );

    violations
}

fn check_server_plugin_as_downcasts(workspace_root: &Path) -> Vec<String> {
    let server_src = workspace_root.join("crates/opensecond-server/src");
    let mut files = Vec::new();
    if let Err(err) = collect_rs_files(&server_src, &mut files) {
        return vec![err];
    }
    files.sort();

    let mut violations = Vec::new();
    for path in files {
        let Some(parts) = relative_components(workspace_root, &path) else {
            violations.push(format!(
                "source file `{}` is not inside workspace root `{}`",
                path.display(),
                workspace_root.display()
            ));
            continue;
        };
        let rel = parts.join("/");
        if ALLOWED_PLUGIN_AS_FILES.contains(&rel.as_str()) {
            continue;
        }
        let source = match fs::read_to_string(&path) {
            Ok(source) => source,
            Err(err) => {
                violations.push(format!("failed to read `{rel}`: {err}"));
                continue;
            }
        };
        for (idx, line) in source.lines().enumerate() {
            if line.contains(".plugin_as") {
                violations.push(format!("{rel}:{}: {}", idx + 1, line.trim()));
            }
        }
    }

    violations
}

fn allowed_internal_server_deps(crate_name: &str) -> Option<&'static [&'static str]> {
    let short_name = crate_name.strip_prefix(INTERNAL_SERVER_PREFIX)?;
    INTERNAL_SERVER_DAG
        .iter()
        .find(|(name, _)| *name == short_name)
        .map(|(_, allowed)| *allowed)
}

fn check_internal_server_source_deps(
    source: &Package,
    allowed: Option<&[&str]>,
    packages_by_id: &BTreeMap<&str, &Package>,
    adjacency: &BTreeMap<&str, BTreeSet<&str>>,
    violations: &mut Vec<String>,
) {
    let is_forbidden_dep =
        |target_name: &str| target_name == SERVER_PACKAGE || is_plugin_impl_name(target_name);
    let is_disallowed_layer_dep = |target_name: &str| {
        target_name.starts_with(INTERNAL_SERVER_PREFIX)
            && target_name != source.name
            && allowed.is_some_and(|list| !list.contains(&target_name))
    };

    for dep in &source.dependencies {
        let kind = dep.kind.as_deref().unwrap_or("normal");
        if is_forbidden_dep(&dep.name) {
            violations.push(format!(
                "`{}` declares forbidden {kind} dependency `{}`",
                source.name, dep.name
            ));
        } else if is_disallowed_layer_dep(&dep.name) {
            violations.push(format!(
                "`{}` violates internal server DAG with {kind} dependency `{}`",
                source.name, dep.name
            ));
        }
    }

    if !adjacency.contains_key(source.id.as_str()) {
        violations.push(format!(
            "`{}` missing from `cargo metadata` resolve graph",
            source.name
        ));
        return;
    }

    let mut queue = VecDeque::new();
    let mut visited = BTreeSet::new();
    let mut parents: BTreeMap<&str, &str> = BTreeMap::new();
    visited.insert(source.id.as_str());
    queue.push_back(source.id.as_str());

    while let Some(current) = queue.pop_front() {
        let Some(neighbors) = adjacency.get(current) else {
            continue;
        };
        for &next in neighbors {
            if !visited.insert(next) {
                continue;
            }
            parents.insert(next, current);
            if let Some(pkg) = packages_by_id.get(next) {
                if is_forbidden_dep(&pkg.name) {
                    let chain = dependency_chain(next, &parents, packages_by_id);
                    violations.push(format!(
                        "`{}` reaches forbidden crate `{}`: {chain}",
                        source.name, pkg.name
                    ));
                } else if is_disallowed_layer_dep(&pkg.name) {
                    let chain = dependency_chain(next, &parents, packages_by_id);
                    violations.push(format!(
                        "`{}` violates internal server DAG reaching `{}`: {chain}",
                        source.name, pkg.name
                    ));
                }
            }
            queue.push_back(next);
        }
    }
}

fn check_internal_server_dag(metadata: &Metadata) -> Vec<String> {
    let mut violations = Vec::new();
    let workspace_root = Path::new(&metadata.workspace_root);
    let packages_by_id: BTreeMap<&str, &Package> = metadata
        .packages
        .iter()
        .map(|pkg| (pkg.id.as_str(), pkg))
        .collect();

    let mut internal_crates: Vec<&Package> = Vec::new();
    let mut discovered_dirs: BTreeSet<String> = BTreeSet::new();

    for member_id in &metadata.workspace_members {
        let Some(pkg) = packages_by_id.get(member_id.as_str()).copied() else {
            violations.push(format!(
                "workspace member `{member_id}` missing from metadata packages"
            ));
            continue;
        };
        let Some(parts) = relative_components(workspace_root, Path::new(&pkg.manifest_path)) else {
            violations.push(format!(
                "package `{}` manifest `{}` is not inside workspace root `{}`",
                pkg.name,
                pkg.manifest_path,
                workspace_root.display()
            ));
            continue;
        };
        let part_refs: Vec<&str> = parts.iter().map(String::as_str).collect();
        if part_refs.starts_with(&["crates", "opensecond-server", "crates"]) {
            match part_refs.as_slice() {
                [
                    "crates",
                    "opensecond-server",
                    "crates",
                    short_name,
                    "Cargo.toml",
                ] => {
                    discovered_dirs.insert((*short_name).to_owned());
                    let expected_name = format!("{INTERNAL_SERVER_PREFIX}{short_name}");
                    if pkg.name != expected_name {
                        violations.push(format!(
                            "crate `{}` under `crates/opensecond-server/crates/{short_name}` must be named `{expected_name}`",
                            pkg.name
                        ));
                    }
                    internal_crates.push(pkg);
                }
                _ => {
                    violations.push(format!(
                        "crate `{}` under `crates/opensecond-server/crates/` must live at `crates/opensecond-server/crates/<name>/Cargo.toml`, found `{}`",
                        pkg.name,
                        part_refs.join("/")
                    ));
                }
            }
        }
    }

    for &(expected, _) in INTERNAL_SERVER_DAG {
        if !discovered_dirs.contains(expected) {
            violations.push(format!(
                "expected internal server crate `crates/opensecond-server/crates/{expected}` to be a workspace member"
            ));
        }
    }

    let Some(resolve) = metadata.resolve.as_ref() else {
        violations.push("`cargo metadata` output missing `resolve` graph".to_owned());
        return violations;
    };
    let adjacency = build_adjacency(resolve);

    internal_crates.sort_by(|a, b| a.name.cmp(&b.name));
    for pkg in internal_crates {
        let allowed = allowed_internal_server_deps(&pkg.name);
        if allowed.is_none() {
            violations.push(format!(
                "internal server crate `{}` is not registered in INTERNAL_SERVER_DAG",
                pkg.name
            ));
        }
        check_internal_server_source_deps(
            pkg,
            allowed,
            &packages_by_id,
            &adjacency,
            &mut violations,
        );
    }

    violations
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VisitState {
    Unvisited,
    Visiting,
    Done,
}

fn dfs_find_cycles<'a>(
    node: &'a str,
    graph: &BTreeMap<&'a str, BTreeSet<&'a str>>,
    state: &mut BTreeMap<&'a str, VisitState>,
    stack: &mut Vec<&'a str>,
    violations: &mut Vec<String>,
) {
    state.insert(node, VisitState::Visiting);
    stack.push(node);

    if let Some(neighbors) = graph.get(node) {
        for &next in neighbors {
            match state.get(next).copied().unwrap_or(VisitState::Unvisited) {
                VisitState::Visiting => {
                    let start = stack.iter().position(|&item| item == next).unwrap_or(0);
                    let mut cycle: Vec<&str> = stack[start..].to_vec();
                    cycle.push(next);
                    violations.push(format!(
                        "workspace dependency cycle: {}",
                        cycle.join(" -> ")
                    ));
                }
                VisitState::Unvisited => {
                    dfs_find_cycles(next, graph, state, stack, violations);
                }
                VisitState::Done => {}
            }
        }
    }

    stack.pop();
    state.insert(node, VisitState::Done);
}

fn check_workspace_cycles(metadata: &Metadata) -> Vec<String> {
    let mut violations = Vec::new();
    let packages_by_id: BTreeMap<&str, &Package> = metadata
        .packages
        .iter()
        .map(|pkg| (pkg.id.as_str(), pkg))
        .collect();

    let mut members: Vec<&Package> = Vec::new();
    let mut member_names: BTreeSet<&str> = BTreeSet::new();
    for member_id in &metadata.workspace_members {
        let Some(pkg) = packages_by_id.get(member_id.as_str()).copied() else {
            violations.push(format!(
                "workspace member `{member_id}` missing from metadata packages"
            ));
            continue;
        };
        member_names.insert(pkg.name.as_str());
        members.push(pkg);
    }

    let mut graph: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for pkg in members {
        let edges = graph.entry(pkg.name.as_str()).or_default();
        for dep in &pkg.dependencies {
            if member_names.contains(dep.name.as_str()) {
                edges.insert(dep.name.as_str());
            }
        }
    }

    let mut state: BTreeMap<&str, VisitState> = BTreeMap::new();
    let mut stack: Vec<&str> = Vec::new();
    let nodes: Vec<&str> = graph.keys().copied().collect();
    for node in nodes {
        if state.get(node).copied().unwrap_or(VisitState::Unvisited) == VisitState::Unvisited {
            dfs_find_cycles(node, &graph, &mut state, &mut stack, &mut violations);
        }
    }

    violations
}

#[test]
fn runner_never_depends_on_server_or_db() {
    let root = workspace_root_dir().expect("SDK crate must live under crates/<pkg>");
    let metadata = load_workspace_metadata(&root).expect("load workspace metadata");
    let violations = check_runner_dependencies(&metadata);
    assert!(
        violations.is_empty(),
        "runner boundary violations:\n- {}",
        violations.join("\n- ")
    );
}

#[test]
fn internal_server_crates_follow_strict_dag() {
    let root = workspace_root_dir().expect("SDK crate must live under crates/<pkg>");
    let metadata = load_workspace_metadata(&root).expect("load workspace metadata");
    let violations = check_internal_server_dag(&metadata);
    assert!(
        violations.is_empty(),
        "internal server crate DAG violations:\n- {}",
        violations.join("\n- ")
    );
}

#[test]
fn workspace_dependency_graph_is_acyclic() {
    let root = workspace_root_dir().expect("SDK crate must live under crates/<pkg>");
    let metadata = load_workspace_metadata(&root).expect("load workspace metadata");
    let violations = check_workspace_cycles(&metadata);
    assert!(
        violations.is_empty(),
        "workspace dependency cycle violations:\n- {}",
        violations.join("\n- ")
    );
}

#[test]
fn server_plugin_as_downcasts_restricted_to_composition_root() {
    let root = workspace_root_dir().expect("SDK crate must live under crates/<pkg>");
    let violations = check_server_plugin_as_downcasts(&root);
    assert!(
        violations.is_empty(),
        "`.plugin_as` downcasts are restricted to the composition root ({}):\n- {}",
        ALLOWED_PLUGIN_AS_FILES.join(", "),
        violations.join("\n- ")
    );
}

#[test]
fn core_db_never_joins_or_queries_plugin_tables() {
    let root = workspace_root_dir().expect("SDK crate must live under crates/<pkg>");

    let rooms_path = root.join("crates/opensecond-db/src/rooms.rs");
    let rooms_src =
        fs::read_to_string(&rooms_path).expect("read crates/opensecond-db/src/rooms.rs");
    assert!(
        !rooms_src.contains("thread_work"),
        "crates/opensecond-db/src/rooms.rs must not reference `thread_work`"
    );
}

#[test]
fn empty_core_forbids_legacy_vertical_db_stores_and_services() {
    const FORBIDDEN_DB_STORES: &[&str] = &[
        "notes.rs",
        "calendar.rs",
        "health_data.rs",
        "family.rs",
        "dark.rs",
        "chrome.rs",
        "calls.rs",
        "messaging/mod.rs",
        "lab.rs",
        "corrections.rs",
        "tasks.rs",
        "work_items.rs",
        "projects.rs",
        "goals.rs",
        "areas.rs",
    ];
    const FORBIDDEN_SERVER_SERVICES: &[&str] = &[
        "notes.rs",
        "calendar.rs",
        "health_data.rs",
        "dark.rs",
        "family.rs",
        "routines.rs",
        "browser.rs",
        "chrome.rs",
        "hands.rs",
        "live_screen.rs",
        "cloud_vm.rs",
        "provisioning.rs",
        "calls.rs",
        "voice.rs",
        "messaging.rs",
        "personal.rs",
        "lab.rs",
        "facts.rs",
        "learning.rs",
        "theme.rs",
        "tasks.rs",
        "work_items.rs",
    ];

    const FORBIDDEN_CORE_AGENT_ROUTES: &[&str] = &[
        "routes/agents.rs",
        "routes/agents_inbound.rs",
        "routes/delegation.rs",
        "routes/agent_permissions.rs",
        "mcp/tools/agents.rs",
        "mcp/tools/agent_memory.rs",
        "mcp/tools/delegation.rs",
    ];

    let root = workspace_root_dir().expect("SDK crate must live under crates/<pkg>");

    let mut violations = Vec::new();
    for rel in FORBIDDEN_DB_STORES {
        let path = root.join("crates/opensecond-db/src").join(rel);
        if path.exists() {
            violations.push(format!(
                "extracted vertical DB store must not exist: crates/opensecond-db/src/{rel}"
            ));
        }
    }
    for rel in FORBIDDEN_SERVER_SERVICES {
        let path = root.join("crates/opensecond-server/src/services").join(rel);
        if path.exists() {
            violations.push(format!(
                "extracted vertical server service must not exist: crates/opensecond-server/src/services/{rel}"
            ));
        }
    }
    for rel in FORBIDDEN_CORE_AGENT_ROUTES {
        let path = root.join("crates/opensecond-server/src").join(rel);
        if path.exists() {
            violations.push(format!(
                "extracted agents plugin route/tool must not re-appear in Core: crates/opensecond-server/src/{rel}"
            ));
        }
    }

    assert!(
        violations.is_empty(),
        "empty-core boundary violations:\n- {}",
        violations.join("\n- ")
    );
}

#[test]
fn core_is_empty_of_tasks_domain_artifacts() {
    let root = workspace_root_dir().expect("SDK crate must live under crates/<pkg>");
    let violations = check_core_empty_of_tasks_domain_artifacts(&root);
    assert!(
        violations.is_empty(),
        "core tasks-domain boundary violations:\n- {}",
        violations.join("\n- ")
    );
}

#[cfg(test)]
mod synthetic_checks {
    use serde_json::json;

    use super::{
        Metadata, check_internal_server_dag, check_workspace_boundaries, check_workspace_cycles,
    };

    fn parse_metadata(value: &serde_json::Value) -> Metadata {
        serde_json::from_value(value.clone()).expect("valid synthetic metadata JSON")
    }

    fn base_metadata() -> serde_json::Value {
        const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
        let ext_src = format!("git+https://github.com/opensecond/extensions?rev={SHA}#{SHA}");
        let workspace_members = vec![
            json!("sdk"),
            json!("alpha"),
            json!("beta"),
            json!("helper"),
            json!("server"),
            json!("db"),
        ];
        let mut packages = vec![
            json!({
                "id": "sdk",
                "name": "opensecond-plugin-sdk",
                "manifest_path": "/ws/crates/opensecond-plugin-sdk/Cargo.toml",
                "dependencies": []
            }),
            json!({
                "id": "alpha",
                "name": "opensecond-plugin-alpha",
                "manifest_path": "/ws/plugins/alpha/Cargo.toml",
                "dependencies": [
                    { "name": "opensecond-plugin-sdk", "kind": null }
                ]
            }),
            json!({
                "id": "beta",
                "name": "opensecond-plugin-beta",
                "manifest_path": "/ws/plugins/beta/Cargo.toml",
                "dependencies": [
                    { "name": "opensecond-plugin-sdk", "kind": null }
                ]
            }),
            json!({
                "id": "helper",
                "name": "opensecond-helper",
                "manifest_path": "/ws/crates/opensecond-helper/Cargo.toml",
                "dependencies": []
            }),
            json!({
                "id": "server",
                "name": "opensecond-server",
                "manifest_path": "/ws/crates/opensecond-server/Cargo.toml",
                "dependencies": []
            }),
            json!({
                "id": "db",
                "name": "opensecond-db",
                "manifest_path": "/ws/crates/opensecond-db/Cargo.toml",
                "dependencies": []
            }),
        ];
        let mut nodes = vec![
            json!({ "id": "sdk", "dependencies": [], "deps": [] }),
            json!({ "id": "alpha", "dependencies": ["sdk"], "deps": [{ "pkg": "sdk" }] }),
            json!({ "id": "beta", "dependencies": ["sdk"], "deps": [{ "pkg": "sdk" }] }),
            json!({ "id": "helper", "dependencies": [], "deps": [] }),
            json!({ "id": "server", "dependencies": [], "deps": [] }),
            json!({ "id": "db", "dependencies": [], "deps": [] }),
        ];
        for name in super::EXTRACTED_SERVER_PLUGINS {
            packages.push(json!({
                "id": name,
                "name": name,
                "manifest_path": format!("/cargo/git/checkouts/extensions/{name}/Cargo.toml"),
                "source": ext_src,
                "dependencies": [
                    { "name": "opensecond-plugin-sdk", "kind": null }
                ]
            }));
            nodes.push(json!({
                "id": name,
                "dependencies": ["sdk"],
                "deps": [{ "pkg": "sdk" }]
            }));
        }
        json!({
            "workspace_root": "/ws",
            "workspace_members": workspace_members,
            "packages": packages,
            "resolve": { "nodes": nodes }
        })
    }

    #[test]
    fn clean_synthetic_workspace_passes() {
        let violations = check_workspace_boundaries(&parse_metadata(&base_metadata()));
        assert!(violations.is_empty(), "{violations:?}");
    }

    #[test]
    fn rejects_direct_dependency_on_server() {
        let mut value = base_metadata();
        value["packages"][1]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "opensecond-server", "kind": null }));
        value["resolve"]["nodes"][1]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!("server"));
        value["resolve"]["nodes"][1]["deps"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "pkg": "server" }));

        let violations = check_workspace_boundaries(&parse_metadata(&value));
        assert!(
            violations
                .iter()
                .any(|msg| msg.contains("opensecond-plugin-alpha -> opensecond-server")),
            "expected direct server violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_transitive_dependency_on_server() {
        let mut value = base_metadata();
        value["resolve"]["nodes"][1]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!("helper"));
        value["resolve"]["nodes"][3]["deps"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "pkg": "server" }));

        let violations = check_workspace_boundaries(&parse_metadata(&value));
        assert!(
            violations.iter().any(|msg| msg
                .contains("opensecond-plugin-alpha -> opensecond-helper -> opensecond-server")),
            "expected transitive server chain, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_declared_dev_or_target_dependency_on_server() {
        let mut value = base_metadata();
        value["packages"][1]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "opensecond-server", "kind": "dev" }));

        let violations = check_workspace_boundaries(&parse_metadata(&value));
        assert!(
            violations
                .iter()
                .any(|msg| msg.contains("declares forbidden dev dependency `opensecond-server`")),
            "expected declared dev dependency violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_dependency_on_core_db_and_sibling_plugin() {
        let mut value = base_metadata();
        value["resolve"]["nodes"][1]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!("db"));
        value["resolve"]["nodes"][1]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!("beta"));

        let violations = check_workspace_boundaries(&parse_metadata(&value));
        assert!(
            violations
                .iter()
                .any(|msg| msg.contains("opensecond-plugin-alpha -> opensecond-db")),
            "expected opensecond-db violation, got: {violations:?}"
        );
        assert!(
            violations
                .iter()
                .any(|msg| msg.contains("opensecond-plugin-alpha -> opensecond-plugin-beta")),
            "expected sibling plugin violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_non_plugin_crate_under_plugins_dir() {
        let mut value = base_metadata();
        value["packages"][3]["manifest_path"] = json!("/ws/plugins/helper/Cargo.toml");

        let violations = check_workspace_boundaries(&parse_metadata(&value));
        assert!(
            violations
                .iter()
                .any(|msg| msg.contains("must be named `opensecond-plugin-*`")),
            "expected non-plugin crate violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_sdk_placed_under_plugins_dir() {
        let mut value = base_metadata();
        value["packages"][0]["manifest_path"] = json!("/ws/plugins/sdk/Cargo.toml");

        let violations = check_workspace_boundaries(&parse_metadata(&value));
        assert!(
            violations
                .iter()
                .any(|msg| msg.contains("must stay at `crates/opensecond-plugin-sdk`")),
            "expected SDK placement violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_plugin_crate_placed_under_crates_dir() {
        let mut value = base_metadata();
        value["packages"][1]["manifest_path"] =
            json!("/ws/crates/opensecond-plugin-alpha/Cargo.toml");

        let violations = check_workspace_boundaries(&parse_metadata(&value));
        assert!(
            violations.iter().any(|msg| msg
                .contains("plugin crate `opensecond-plugin-alpha` must live under `plugins/`")),
            "expected crates/ placement violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_mismatched_plugin_directory_name() {
        let mut value = base_metadata();
        value["packages"][1]["manifest_path"] = json!("/ws/plugins/other/Cargo.toml");

        let violations = check_workspace_boundaries(&parse_metadata(&value));
        assert!(
            violations
                .iter()
                .any(|msg| msg.contains("must match directory name (`opensecond-plugin-other`)")),
            "expected mismatched directory violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_sdk_dependency_on_server_or_db() {
        let mut value = base_metadata();
        value["resolve"]["nodes"][0]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!("server"));
        value["resolve"]["nodes"][0]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!("db"));

        let violations = check_workspace_boundaries(&parse_metadata(&value));
        assert!(
            violations
                .iter()
                .any(|msg| msg.contains("opensecond-plugin-sdk -> opensecond-server")),
            "expected SDK -> server violation, got: {violations:?}"
        );
        assert!(
            violations
                .iter()
                .any(|msg| msg.contains("opensecond-plugin-sdk -> opensecond-db")),
            "expected SDK -> db violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_declared_build_dependency_on_server_or_db() {
        let mut value = base_metadata();
        value["packages"][1]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "opensecond-db", "kind": "build" }));

        let violations = check_workspace_boundaries(&parse_metadata(&value));
        assert!(
            violations
                .iter()
                .any(|msg| msg.contains("declares forbidden build dependency `opensecond-db`")),
            "expected declared build dependency violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_external_plugin_depending_on_server() {
        let mut value = base_metadata();
        let idx = value["packages"]
            .as_array()
            .unwrap()
            .iter()
            .position(|p| p["id"] == "opensecond-plugin-proactive")
            .unwrap();
        value["packages"][idx]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "opensecond-server", "kind": null }));
        let node_idx = value["resolve"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .position(|n| n["id"] == "opensecond-plugin-proactive")
            .unwrap();
        value["resolve"]["nodes"][node_idx]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!("server"));

        let violations = check_workspace_boundaries(&parse_metadata(&value));
        assert!(
            violations
                .iter()
                .any(|msg| msg.contains("opensecond-plugin-proactive -> opensecond-server")),
            "expected external plugin server violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_external_plugins_with_mismatched_shas() {
        let mut value = base_metadata();
        let other = "fedcba9876543210fedcba9876543210fedcba98";
        let idx = value["packages"]
            .as_array()
            .unwrap()
            .iter()
            .position(|p| p["id"] == "opensecond-plugin-ops")
            .unwrap();
        value["packages"][idx]["source"] = json!(format!(
            "git+https://github.com/opensecond/extensions?rev={other}#{other}"
        ));

        let violations = check_workspace_boundaries(&parse_metadata(&value));
        assert!(
            violations
                .iter()
                .any(|msg| msg.contains("must share one commit SHA")),
            "expected mismatched SHA violation, got: {violations:?}"
        );
    }

    #[test]
    fn plugin_accessors_avoid_concrete_plugin_downcasts() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .expect("workspace root");
        let path = root.join("crates/opensecond-server/src/app/plugin_accessors.rs");
        let source = std::fs::read_to_string(&path).expect("read plugin_accessors.rs");
        assert!(
            !source.contains("plugin_as"),
            "plugin_accessors.rs must use PluginRegistry::service::<T>(), not plugin_as"
        );
        assert!(
            !source.contains("opensecond_plugin_"),
            "plugin_accessors.rs must not reference concrete opensecond_plugin_* crates"
        );
    }

    #[test]
    fn mcp_tools_mod_uses_dynamic_tool_registry() {
        fn strip_tests(src: &str) -> &str {
            src.split("#[cfg(test)]").next().unwrap_or(src)
        }

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .expect("workspace root");

        let tools_mod_src =
            std::fs::read_to_string(root.join("crates/opensecond-server/src/mcp/tools/mod.rs"))
                .expect("read mcp/tools/mod.rs");
        let tools_mod = strip_tests(&tools_mod_src);
        for forbidden in [
            "fn room_tools(",
            "fn family_tools(",
            "fn runner_tools(",
            "FAMILY_TOOLS",
            "RUNNER_ROOM_TOOLS",
            "files::SendFile",
        ] {
            assert!(
                !tools_mod.contains(forbidden),
                "mcp/tools/mod.rs must not contain `{forbidden}`"
            );
        }
        assert!(
            tools_mod.contains("fn register_core_tools("),
            "mcp/tools/mod.rs must delegate registration via register_core_tools"
        );

        let agent_set_src = std::fs::read_to_string(
            root.join("crates/opensecond-server/src/mcp/tools/agent_set.rs"),
        )
        .expect("read mcp/tools/agent_set.rs");
        let agent_set = strip_tests(&agent_set_src);
        for forbidden in [
            "AGENT_TOOLS",
            "IN_ITS_ROOM",
            "ITS_TASKS",
            "fn agent_tools(",
            "fn agent_task_tools(",
        ] {
            assert!(
                !agent_set.contains(forbidden),
                "mcp/tools/agent_set.rs must not contain `{forbidden}`"
            );
        }

        let inbound =
            std::fs::read_to_string(root.join("crates/opensecond-server/src/routes/inbound.rs"))
                .expect("read routes/inbound.rs");
        assert!(
            !inbound.contains("external_memory_tools("),
            "routes/inbound.rs must project tools through ToolRegistry::external_tools"
        );

        let gate = std::fs::read_to_string(
            root.join("crates/opensecond-server/crates/security/src/execution_gate.rs"),
        )
        .expect("read security/src/execution_gate.rs");
        assert!(
            !gate.contains("AGENT_TOOLS"),
            "services/execution_gate.rs must read ToolRegistry::core_agent_base_names()"
        );
    }

    fn internal_server_dag_metadata() -> serde_json::Value {
        json!({
            "workspace_root": "/ws",
            "workspace_members": [
                "foundation",
                "security",
                "infra",
                "chat",
                "agents",
                "server",
                "memory"
            ],
            "packages": [
                {
                    "id": "foundation",
                    "name": "opensecond-server-foundation",
                    "manifest_path": "/ws/crates/opensecond-server/crates/foundation/Cargo.toml",
                    "dependencies": []
                },
                {
                    "id": "security",
                    "name": "opensecond-server-security",
                    "manifest_path": "/ws/crates/opensecond-server/crates/security/Cargo.toml",
                    "dependencies": [
                        { "name": "opensecond-server-foundation", "kind": null }
                    ]
                },
                {
                    "id": "infra",
                    "name": "opensecond-server-infra",
                    "manifest_path": "/ws/crates/opensecond-server/crates/infra/Cargo.toml",
                    "dependencies": [
                        { "name": "opensecond-server-foundation", "kind": null }
                    ]
                },
                {
                    "id": "chat",
                    "name": "opensecond-server-chat",
                    "manifest_path": "/ws/crates/opensecond-server/crates/chat/Cargo.toml",
                    "dependencies": [
                        { "name": "opensecond-server-foundation", "kind": null },
                        { "name": "opensecond-server-infra", "kind": null }
                    ]
                },
                {
                    "id": "agents",
                    "name": "opensecond-server-agents",
                    "manifest_path": "/ws/crates/opensecond-server/crates/agents/Cargo.toml",
                    "dependencies": [
                        { "name": "opensecond-server-foundation", "kind": null },
                        { "name": "opensecond-server-infra", "kind": null },
                        { "name": "opensecond-server-security", "kind": null },
                        { "name": "opensecond-server-chat", "kind": null }
                    ]
                },
                {
                    "id": "server",
                    "name": "opensecond-server",
                    "manifest_path": "/ws/crates/opensecond-server/Cargo.toml",
                    "dependencies": [
                        { "name": "opensecond-server-agents", "kind": null }
                    ]
                },
                {
                    "id": "memory",
                    "name": "opensecond-plugin-memory",
                    "manifest_path": "/ws/plugins/memory/Cargo.toml",
                    "dependencies": []
                }
            ],
            "resolve": {
                "nodes": [
                    { "id": "foundation", "dependencies": [], "deps": [] },
                    { "id": "security", "dependencies": ["foundation"], "deps": [{ "pkg": "foundation" }] },
                    { "id": "infra", "dependencies": ["foundation"], "deps": [{ "pkg": "foundation" }] },
                    { "id": "chat", "dependencies": ["foundation", "infra"], "deps": [{ "pkg": "foundation" }, { "pkg": "infra" }] },
                    { "id": "agents", "dependencies": ["foundation", "infra", "security", "chat"], "deps": [{ "pkg": "foundation" }, { "pkg": "infra" }, { "pkg": "security" }, { "pkg": "chat" }] },
                    { "id": "server", "dependencies": ["agents"], "deps": [{ "pkg": "agents" }] },
                    { "id": "memory", "dependencies": [], "deps": [] }
                ]
            }
        })
    }

    #[test]
    fn clean_internal_server_dag_passes() {
        let violations =
            check_internal_server_dag(&parse_metadata(&internal_server_dag_metadata()));
        assert!(violations.is_empty(), "{violations:?}");
    }

    #[test]
    fn rejects_internal_server_layer_violation_foundation_to_security() {
        let mut value = internal_server_dag_metadata();
        value["packages"][0]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "opensecond-server-security", "kind": null }));
        value["resolve"]["nodes"][0]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!("security"));

        let violations = check_internal_server_dag(&parse_metadata(&value));
        assert!(
            violations.iter().any(|msg| msg
                .contains("`opensecond-server-foundation` violates internal server DAG")
                && msg.contains("opensecond-server-security")),
            "expected foundation -> security violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_internal_server_cross_layer_chat_to_agents() {
        let mut value = internal_server_dag_metadata();
        value["packages"][3]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "opensecond-server-agents", "kind": null }));
        value["resolve"]["nodes"][3]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!("agents"));

        let violations = check_internal_server_dag(&parse_metadata(&value));
        assert!(
            violations.iter().any(|msg| msg
                .contains("`opensecond-server-chat` violates internal server DAG")
                && msg.contains("opensecond-server-agents")),
            "expected chat -> agents violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_internal_server_dependency_on_plugin_impl() {
        let mut value = internal_server_dag_metadata();
        value["packages"][2]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "opensecond-plugin-memory", "kind": null }));
        value["resolve"]["nodes"][2]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!("memory"));

        let violations = check_internal_server_dag(&parse_metadata(&value));
        assert!(
            violations.iter().any(|msg| msg
                .contains("`opensecond-server-infra` declares forbidden normal dependency `opensecond-plugin-memory`")),
            "expected infra -> opensecond-plugin-memory violation, got: {violations:?}"
        );
    }

    #[test]
    fn rejects_internal_server_dependency_on_server() {
        let mut value = internal_server_dag_metadata();
        value["packages"][1]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "opensecond-server", "kind": "dev" }));

        let violations = check_internal_server_dag(&parse_metadata(&value));
        assert!(
            violations.iter().any(|msg| msg.contains(
                "`opensecond-server-security` declares forbidden dev dependency `opensecond-server`"
            )),
            "expected security -> opensecond-server dev violation, got: {violations:?}"
        );
    }

    #[test]
    fn clean_workspace_dependency_graph_is_acyclic() {
        let violations = check_workspace_cycles(&parse_metadata(&internal_server_dag_metadata()));
        assert!(violations.is_empty(), "{violations:?}");
    }

    #[test]
    fn rejects_workspace_two_node_dev_dep_cycle() {
        let mut value = internal_server_dag_metadata();
        value["packages"][4]["dependencies"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "opensecond-server", "kind": "dev" }));

        let violations = check_workspace_cycles(&parse_metadata(&value));
        assert!(
            violations.iter().any(|msg| msg
                .contains("opensecond-server -> opensecond-server-agents -> opensecond-server")),
            "expected 2-node dev-dep cycle, got: {violations:?}"
        );
    }
}
