//! Container-runtime mounts: which mount points belong to a container runtime,
//! and are therefore left out of a sample unless the operator opts in (ADR 0038).
//!
//! A container host can expose thousands of mounts that are aliases of one
//! disk. On the development host on 2026-12-01, 3,203 of 3,215 reported mounts
//! sat under `/mnt/wsl/docker-desktop-bind-mounts/`, all of them `/dev/sdd`;
//! every filesystem capture wrote 3,208 rows to history and the snapshot's
//! `filesystems` array was 1.1 MB.
//!
//! The Bun runtime keeps a copy of this list in `src/container-mounts.ts`;
//! `tests/container-mounts.test.ts` fails when the two drift.

/// Roots under which a container runtime creates its mounts, written without a
/// trailing slash.
///
/// A mount matches when it lies strictly **beneath** a root, on a path-component
/// boundary: `/var/lib/docker/overlay2/abc/merged` matches `/var/lib/docker`,
/// while `/var/lib/dockerfoo` does not. The root itself does **not** match: a
/// filesystem mounted exactly at `/var/lib/docker` is the volume the runtime
/// stores its data on, one row at most, and whether it is full is what an
/// operator needs to see.
pub const CONTAINER_RUNTIME_MOUNT_PREFIXES: [&str; 5] = [
    // Observed on the development host (WSL2 with Docker Desktop), 2026-12-01:
    // 3,203 bind mounts of one disk.
    "/mnt/wsl/docker-desktop-bind-mounts",
    // The roots below are the conventional ones for Docker Desktop on WSL,
    // Docker Engine, containerd and Docker's runtime state. They are NOT
    // observed on the development host; they are listed because the same
    // per-container mount explosion happens under each of them.
    "/mnt/wsl/docker-desktop",
    "/var/lib/docker",
    "/var/lib/containerd",
    "/run/docker",
];

/// Whether `mount` lies beneath one of [`CONTAINER_RUNTIME_MOUNT_PREFIXES`].
///
/// Trailing slashes on `mount` are ignored, so `/var/lib/docker/` is the root
/// itself and does not match. Matching is by path component, never by
/// substring.
pub fn is_container_runtime_mount(mount: &str) -> bool {
    let mount = mount.trim_end_matches('/');
    CONTAINER_RUNTIME_MOUNT_PREFIXES.iter().any(|root| {
        mount
            .strip_prefix(root)
            .is_some_and(|rest| rest.len() > 1 && rest.starts_with('/'))
    })
}

#[cfg(test)]
mod tests {
    use super::{CONTAINER_RUNTIME_MOUNT_PREFIXES, is_container_runtime_mount};

    #[test]
    fn a_mount_beneath_each_root_matches() {
        // Break caught: a listed runtime root stops filtering its child mounts.
        for root in CONTAINER_RUNTIME_MOUNT_PREFIXES {
            let child = format!("{root}/abc123/merged");
            assert!(is_container_runtime_mount(&child), "{child}");
        }
    }

    #[test]
    fn the_observed_docker_desktop_bind_mount_matches() {
        // Break caught: the 3,203 mounts measured on 2026-12-01 still enter the sample.
        assert!(is_container_runtime_mount(
            "/mnt/wsl/docker-desktop-bind-mounts/Ubuntu/5b8f0a6c2d1e"
        ));
    }

    #[test]
    fn a_sibling_that_shares_a_prefix_string_does_not_match() {
        // Break caught: substring or plain starts_with matching drops real mounts.
        for mount in [
            "/var/lib/dockerfoo",
            "/var/lib/dockerfoo/data",
            "/var/lib/containerd-backup",
            "/run/dockerd",
            "/mnt/wsl/docker-desktop-data-old/x",
        ] {
            assert!(!is_container_runtime_mount(mount), "{mount}");
        }
    }

    #[test]
    fn the_root_itself_does_not_match_with_or_without_a_trailing_slash() {
        // Break caught: a dedicated /var/lib/docker volume disappears from the dashboard.
        for root in CONTAINER_RUNTIME_MOUNT_PREFIXES {
            assert!(!is_container_runtime_mount(root), "{root}");
            let slashed = format!("{root}/");
            assert!(!is_container_runtime_mount(&slashed), "{slashed}");
            let doubled = format!("{root}//");
            assert!(!is_container_runtime_mount(&doubled), "{doubled}");
        }
    }

    #[test]
    fn a_child_with_a_trailing_slash_still_matches() {
        // Break caught: a trailing slash lets a container mount slip through.
        assert!(is_container_runtime_mount("/var/lib/docker/overlay2/abc/"));
    }

    #[test]
    fn ordinary_host_mounts_do_not_match() {
        // Break caught: the filter removes the mounts the dashboard exists to show.
        for mount in [
            "/",
            "/home",
            "/mnt/c",
            "/mnt/wsl",
            "/mnt/wsl/docker",
            "/var/lib",
            "/run",
            "",
            "var/lib/docker/overlay2/x",
        ] {
            assert!(!is_container_runtime_mount(mount), "{mount}");
        }
    }
}
