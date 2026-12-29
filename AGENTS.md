# BuildCourier development

Read [README.md](README.md) and [docs/architecture.md](docs/architecture.md) before changing the protocol. When working on an existing private installation, consult `.local/HANDOFF.md` if it exists. Keep its contents local. Never commit connection files, private machine details, logs, real outputs or credentials.

## Scope and decisions

- BuildCourier is an independent MIT-licensed Windows-first project. Maintain a single Rust binary, IDE-independent TOML tasks and an embedded read-only progress viewer. No project-specific code in the engine.
- Use an ordinary SSH account with strict host key verification. Keep deployment explicit, bind HTTP only to loopback and avoid privilege changes. Do not take over an existing build directory or change another project's tooling.
- Verify manifests, paths and artifact digests on receipt. Respect the source and artifact separation. A cached build should transfer no identical file payloads. Measure worker time separately from wall time.
- Preserve the pinned stable Rust toolchain and lockfile. The exact client and worker executable must match. Reconnect after updating a build. Bump the protocol for incompatible wire changes.

## Verification

Run `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` and `.\scripts\package.ps1`. Exercise the extracted hello project with both build and check. Use `--local` for the isolated round trip when no remote machine has been configured. For SSH changes test a real worker with permission, including an unchanged repeat, a changed source and a failed command. Keep machine-specific results out of this repository.

For DeskTwill validation, use the external sample configuration and the upstream project's own scripts. Keep source and deliverables in separate directories. Distinguish a remote compile, a local test run and interactive checks when reporting results.
