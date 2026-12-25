---
name: housekeeping
description: Clean up build artifacts and temporary state after building, testing, tryouts, releases or worktrees — target/ dirs, temp HOME/tryout dirs, test services, merged worktrees, coverage output — so the machine does not fill up. Use whenever you finish a build/test/tryout/worktree task.
---

# Housekeeping

Builds and verification runs leave tens of GB behind. Clean up before you finish a task.

## Checklist

- [ ] **Worktrees.** `git worktree list`; for each merged worktree run
      `git worktree remove <path>` (not `rm -rf`), then `git worktree prune` and delete the
      merged branch. Every worktree carries its own `target/` (10–15 GB) — share it with
      `CARGO_TARGET_DIR` or clean it before removing the worktree.
- [ ] **Build artifacts.** After a verification run, `cargo clean` or remove `target/` when
      the artifacts are not needed. `target/llvm-cov-target` and `target/wasm32-wasip2`
      count too. Never commit `target/`.
- [ ] **Temp state.** Remove `/tmp/ar-*`, `/tmp/tryout-*`, temporary `HOME` /
      `ATOMIC_ROUTER_INSTALL_DIR` dirs and test fixture dirs after use.
- [ ] **Services.** Stop any router/test services started for tests
      (`atomic-router service uninstall`, `launchctl`, `systemctl --user`, kill background
      test servers) so nothing keeps running.
- [ ] **Reports.** Keep coverage reports/ADRs; prune raw dumps — `lcov.info`, `coverage/`,
      `~/.freehand/atomic-router-work/*/out.jsonl` (keep `out.json`/reports).
- [ ] **Work dirs.** Clean children of `~/.freehand/atomic-router-work` too: worktree
      copies and their `target/` dirs.
- [ ] **Verify.** `du -sh target`, `df -h .`; report what was cleaned.

## Do not delete

Source, `Cargo.lock`, committed `ui/dist`, docs, session reports/ADRs, the shared
`~/.cargo` cache (optional: `cargo cache`), or real user data under `~/.atomic-router`
(only temp-`HOME` state created by tests).
