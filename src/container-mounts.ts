/**
 * Container-runtime mounts: which mount points belong to a container runtime
 * and are left out of a sample unless the operator opts in (ADR 0038).
 *
 * Mirrors `agent/crates/tinytop-collectors/src/container_mounts.rs`.
 * `tests/container-mounts.test.ts` fails when the two copies drift.
 */
export const CONTAINER_RUNTIME_MOUNT_PREFIXES = [
  // Observed on the development host (WSL2 with Docker Desktop), 2026-12-01:
  // 3,203 bind mounts of one disk.
  "/mnt/wsl/docker-desktop-bind-mounts",
  // Conventional roots for Docker Desktop on WSL, Docker Engine, containerd
  // and Docker's runtime state. NOT observed on the development host.
  "/mnt/wsl/docker-desktop",
  "/var/lib/docker",
  "/var/lib/containerd",
  "/run/docker",
] as const;

/**
 * Whether `mount` lies strictly beneath one of `CONTAINER_RUNTIME_MOUNT_PREFIXES`
 * on a path-component boundary. Trailing slashes are ignored, so the root itself
 * (e.g. `/var/lib/docker` or `/var/lib/docker/`) does not match.
 */
export function isContainerRuntimeMount(mount: string): boolean {
  const trimmed = mount.replace(/\/+$/u, "");
  return CONTAINER_RUNTIME_MOUNT_PREFIXES.some((root) => {
    if (!trimmed.startsWith(root)) return false;
    const rest = trimmed.slice(root.length);
    return rest.length > 1 && rest.startsWith("/");
  });
}
