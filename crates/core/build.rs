use std::{env, process::Command};

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn main() {
    println!("cargo:rerun-if-env-changed=SIGMUND_RELEASE_TAG");
    println!("cargo:rerun-if-env-changed=GITHUB_HEAD_REF");
    println!("cargo:rerun-if-env-changed=GITHUB_REF_NAME");
    println!(
        "cargo:rustc-env=SIGMUND_TARGET={}",
        env::var("TARGET").unwrap()
    );
    let mut version = env::var("CARGO_PKG_VERSION").unwrap();
    let mut reference = "unknown".to_string();
    let mut commit = "unknown".to_string();
    // Don't inherit the identity of an enclosing repository when building a source archive.
    if git(&["rev-parse", "--show-prefix"]).as_deref() == Some("crates/core/") {
        let branch = git(&["symbolic-ref", "-q", "HEAD"]);
        for path in ["HEAD", "index", "packed-refs"]
            .into_iter()
            .chain(branch.as_deref())
        {
            if let Some(file) = git(&["rev-parse", "--git-path", path])
                && std::path::Path::new(&file).exists()
            {
                println!("cargo:rerun-if-changed={file}");
            }
        }
        // Detect tracked edits outside the core crate too.
        if let Some(files) = git(&["ls-files", "--full-name", "../.."]) {
            for file in files.lines() {
                println!("cargo:rerun-if-changed=../../{file}");
            }
        }
        commit = git(&["rev-parse", "HEAD"]).unwrap_or(commit);
        reference = ["GITHUB_HEAD_REF", "GITHUB_REF_NAME"]
            .iter()
            .find_map(|key| env::var(key).ok().filter(|v| !v.is_empty()))
            .or_else(|| git(&["branch", "--show-current"]).filter(|v| !v.is_empty()))
            .unwrap_or_else(|| "detached".into());
        let dirty = git(&["--no-optional-locks", "status", "--porcelain", "-uno"])
            .is_none_or(|s| !s.is_empty());
        if let Ok(tag) = env::var("SIGMUND_RELEASE_TAG") {
            assert_eq!(tag, format!("v{version}"));
            assert_eq!(
                git(&["rev-parse", &format!("refs/tags/{tag}^{{commit}}")]).as_ref(),
                Some(&commit)
            );
            assert!(!dirty, "Cannot label a modified checkout as a release");
            reference = tag;
        } else {
            version.push_str(&format!("-dev+{}", &commit[..commit.len().min(8)]));
            if dirty {
                version.push_str(".dirty");
            }
        }
    } else {
        assert!(
            env::var_os("SIGMUND_RELEASE_TAG").is_none(),
            "Tagged builds require a Git checkout"
        );
    }
    println!("cargo:rustc-env=SIGMUND_VERSION={version}");
    println!("cargo:rustc-env=SIGMUND_REF={reference}");
    println!("cargo:rustc-env=SIGMUND_COMMIT={commit}");
}
