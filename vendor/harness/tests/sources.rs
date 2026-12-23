//! The workspace of LUNKO's Nym copies takes crates from crates.io, its own members, and exactly the
//! three paths `vendor/policy.json` lists — the two copies of Nym and the channel in `crates/lunko-nym` —
//! and nothing else: no git source, no other registry, no other path, no other part of this tree. Every
//! crate named in `copies` comes from its copy, never from crates.io.
//!
//! The graph is `cargo metadata` of this workspace for every platform, development dependencies
//! included: they run on the machine that builds and tests.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

/// The only paths the workspace may take besides its own members, from the root of the tree.
const THREE_PATHS: [&str; 3] = [
    "crates/lunko-nym",
    "vendor/nym-http-api-client-4.0.0",
    "vendor/nym-sdk-4.0.0",
];

fn vendor_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("vendor/ is there")
}

/// The root of the tree: the policy writes its paths from here.
fn tree_root() -> PathBuf {
    vendor_root()
        .join("..")
        .canonicalize()
        .expect("the tree is there")
}

fn cargo_metadata() -> Value {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--offline",
            "--manifest-path",
        ])
        .arg(vendor_root().join("Cargo.toml"))
        .output()
        .expect("cargo metadata did not start");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("cargo metadata wrote no JSON")
}

fn policy() -> Value {
    let text = std::fs::read_to_string(vendor_root().join("policy.json"))
        .expect("vendor/policy.json is missing");
    serde_json::from_str(&text).expect("vendor/policy.json is not JSON")
}

/// Where a path package lives, as `a/b` under `root`; `None` when it is outside.
fn under(root: &Path, manifest: &str) -> Option<String> {
    let dir = Path::new(manifest).parent()?;
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let inside = dir.strip_prefix(root).ok()?;
    let parts: Vec<String> = inside
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Every problem the graph has against the policy; none means the policy holds. `root` is the tree's.
fn problems(metadata: &Value, policy: &Value, root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let registry = policy["registry"].as_str().unwrap_or("");
    let members = policy["members"].as_object().cloned().unwrap_or_default();
    let paths = policy["paths"].as_object().cloned().unwrap_or_default();
    let copies: Vec<&str> = policy["copies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let workspace: Vec<&Value> = metadata["workspace_members"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let mut used = Vec::new();

    for package in metadata["packages"].as_array().into_iter().flatten() {
        let name = package["name"].as_str().unwrap_or("?");
        match package["source"].as_str() {
            Some(source) => {
                if source != registry {
                    found.push(format!("{name} comes from {source}: only crates.io"));
                }
                if copies.contains(&name) {
                    found.push(format!("{name} comes from crates.io, not from its copy"));
                }
            }
            None => {
                let manifest = package["manifest_path"].as_str().unwrap_or("");
                let member = workspace.contains(&&package["id"]);
                match under(root, manifest) {
                    Some(path) if member && members.contains_key(&path) => used.push(path),
                    Some(path) if member => found.push(format!(
                        "{name} is a member at {path}, which the policy does not list"
                    )),
                    Some(path) if paths.contains_key(&path) => used.push(path),
                    Some(path) => found.push(format!(
                        "{name} is at {path}, a path the policy does not list"
                    )),
                    None => found.push(format!("{name} is at {manifest}, outside the tree")),
                }
            }
        }
    }
    for path in members.keys().chain(paths.keys()) {
        if !used.contains(path) {
            found.push(format!(
                "the policy lists {path}, which no crate comes from"
            ));
        }
    }
    for copy in &copies {
        let present = metadata["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|package| package["name"] == *copy && package["source"].is_null());
        if !present {
            found.push(format!("{copy}: its copy is not in the graph"));
        }
    }
    found
}

#[test]
fn the_copies_take_only_crates_io_and_the_listed_paths() {
    let found = problems(&cargo_metadata(), &policy(), &tree_root());
    assert!(found.is_empty(), "vendor/ breaks its policy: {found:#?}");
}

/// A small graph shaped like `cargo metadata`, under a made-up root; `members` are the workspace's.
fn graph(packages: Value) -> (Value, PathBuf) {
    let root = std::env::temp_dir().join("lunko-vendor-policy-check");
    let manifest = |dir: &str| {
        root.join(dir)
            .join("Cargo.toml")
            .to_string_lossy()
            .into_owned()
    };
    let mut list = vec![
        json!({ "id": "harness", "name": "lunko-nym-vendor", "source": null, "manifest_path": manifest("vendor/harness") }),
        json!({ "id": "process", "name": "lunko-nym-process", "source": null, "manifest_path": manifest("vendor/lunko-nym-process") }),
        json!({ "id": "sdk", "name": "nym-sdk", "source": null, "manifest_path": manifest("vendor/nym-sdk-4.0.0") }),
        json!({ "id": "api", "name": "nym-http-api-client", "source": null, "manifest_path": manifest("vendor/nym-http-api-client-4.0.0") }),
        json!({ "id": "channel", "name": "lunko-nym", "source": null, "manifest_path": manifest("crates/lunko-nym") }),
        json!({ "id": "tokio", "name": "tokio", "source": "registry+https://github.com/rust-lang/crates.io-index", "manifest_path": "" }),
    ];
    let mut members = vec![json!("harness"), json!("process")];
    for package in packages.as_array().cloned().unwrap_or_default() {
        if package["member"] == true {
            members.push(package["id"].clone());
        }
        list.push(package);
    }
    (
        json!({ "packages": list, "workspace_members": members }),
        root,
    )
}

#[test]
fn the_check_catches_every_other_source() {
    let (clean, root) = graph(json!([]));
    assert_eq!(problems(&clean, &policy(), &root), Vec::<String>::new());

    let outside = std::env::temp_dir().join("elsewhere").join("Cargo.toml");
    let at = |dir: &str| {
        root.join(dir)
            .join("Cargo.toml")
            .to_string_lossy()
            .into_owned()
    };
    let cases = [
        (
            json!({ "id": "evil", "name": "evil", "source": "git+https://example.invalid/evil#0123", "manifest_path": "" }),
            "evil comes from git+https://example.invalid/evil#0123: only crates.io",
        ),
        (
            json!({ "id": "other", "name": "other", "source": "sparse+https://registry.example.invalid/", "manifest_path": "" }),
            "other comes from sparse+https://registry.example.invalid/: only crates.io",
        ),
        (
            json!({ "id": "sdk2", "name": "nym-sdk", "source": "registry+https://github.com/rust-lang/crates.io-index", "manifest_path": "" }),
            "nym-sdk comes from crates.io, not from its copy",
        ),
        (
            json!({ "id": "stray", "name": "stray", "source": null, "manifest_path": at("vendor/stray") }),
            "stray is at vendor/stray, a path the policy does not list",
        ),
        (
            json!({ "id": "part", "name": "another-part", "source": null, "manifest_path": at("crates/another-part") }),
            "another-part is at crates/another-part, a path the policy does not list",
        ),
        (
            json!({ "id": "extra", "name": "extra", "member": true, "source": null, "manifest_path": at("vendor/extra") }),
            "extra is a member at vendor/extra, which the policy does not list",
        ),
        (
            json!({ "id": "far", "name": "far", "source": null, "manifest_path": outside.to_string_lossy() }),
            "outside the tree",
        ),
    ];
    for (package, problem) in cases {
        let (metadata, root) = graph(json!([package]));
        let found = problems(&metadata, &policy(), &root);
        assert!(
            found.iter().any(|line| line.contains(problem)),
            "the check let through {problem:?}: {found:#?}"
        );
    }
}

#[test]
fn the_policy_names_exactly_three_paths() {
    let policy = policy();
    let mut paths: Vec<&str> = policy["paths"]
        .as_object()
        .expect("paths")
        .keys()
        .map(String::as_str)
        .collect();
    paths.sort_unstable();
    assert_eq!(
        paths, THREE_PATHS,
        "vendor/policy.json must name exactly three paths: the two copies and crates/lunko-nym"
    );
    for member in policy["members"].as_object().expect("members").keys() {
        assert!(
            member.starts_with("vendor/"),
            "a member of vendor/ lives in vendor/, not at {member}"
        );
    }
}

#[test]
fn the_check_catches_a_copy_left_out() {
    let (mut metadata, root) = graph(json!([]));
    metadata["packages"]
        .as_array_mut()
        .expect("packages")
        .retain(|package| package["name"] != "nym-http-api-client");
    let found = problems(&metadata, &policy(), &root);
    assert!(
        found
            .iter()
            .any(|line| line == "nym-http-api-client: its copy is not in the graph"),
        "a copy left out went unseen: {found:#?}"
    );
}
