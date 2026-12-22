//! What `tools/version.sh` says of a line `next/X.Y` against the version `dev` computes
//! (`docs/releases.md`, "The version"), on throwaway repositories with no network, away from the
//! user's git settings.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A repository of the test's own: a release `v0.1.0`, then a breaking change, which makes the
/// next version `0.2.0`.
struct Repo(PathBuf);

impl Repo {
    fn new(name: &str) -> Self {
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("version-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let repo = Self(folder);
        repo.git(&["init", "--quiet"]);
        repo.commit("feat(reader): read a file");
        repo.git(&["tag", "v0.1.0"]);
        repo.commit("feat(canvas)!: change what a canvas is");
        repo
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(&self.0)
            .env("HOME", &self.0)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE");
        for role in ["AUTHOR", "COMMITTER"] {
            command
                .env(format!("GIT_{role}_NAME"), "Test")
                .env(format!("GIT_{role}_EMAIL"), "test@example.com");
        }
        command
    }

    fn git(&self, arguments: &[&str]) {
        let output = self
            .command("git")
            .args(arguments)
            .output()
            .expect("git starts");
        assert!(
            output.status.success(),
            "git {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn commit(&self, message: &str) {
        self.git(&["commit", "--quiet", "--allow-empty", "-m", message]);
    }

    fn version(&self, channel: &str, branch: &str) -> Output {
        self.command(Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/version.sh"))
            .args([channel, "--branch", branch])
            .output()
            .expect("version.sh starts")
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap().trim_end()
}

#[test]
fn a_next_line_above_dev_s_version_is_published() {
    let repo = Repo::new("above");
    let output = repo.version("beta", "next/0.3");
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "0.3.0-next.1");
}

#[test]
fn a_next_line_at_dev_s_version_publishes_nothing_and_says_why() {
    let repo = Repo::new("equal");
    for channel in ["beta", "stable", "alpha"] {
        let output = repo.version(channel, "next/0.2");
        assert_eq!(output.status.code(), Some(3), "{channel}");
        assert_eq!(text(&output.stdout), "", "{channel}");
        let reason = text(&output.stderr);
        assert!(reason.contains("the same next version, 0.2.0"), "{reason}");
    }
    // dev itself publishes that version.
    let output = repo.version("beta", "dev");
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "0.2.0-beta.1");
}

#[test]
fn a_next_line_below_dev_s_version_fails() {
    let repo = Repo::new("below");
    let output = repo.version("beta", "next/0.1");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(text(&output.stdout), "");
    let reason = text(&output.stderr);
    assert!(reason.contains("below dev's 0.2.0"), "{reason}");
}
