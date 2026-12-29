# BuildCourier

Run trusted build and test commands on a Windows workstation over SSH. Keep editing in any IDE, follow progress in a browser and bring verified artifacts back to the client.

**Windows x64 · Rust · MIT · v0.1.0** &nbsp; [中文快速上手](docs/quickstart.zh-CN.md) · [How it works](docs/architecture.md) · [Windows CI](https://github.com/aarbbs/BuildCourier/actions/workflows/windows.yml)

## Try it

The portable ZIP includes the executable, an optional user installer and a small C# project. Download a successful **BuildCourier-windows-x64** workflow artifact from the main branch, extract the outer artifact, check the inner ZIP against its SHA-256 file and extract the ZIP. You can also [build from source](#build-from-source).

Open PowerShell in the extracted directory. This round trip uses an isolated local worker and Windows PowerShell 5.1.

```powershell
.\buildcourier.exe --local --project examples\hello run build
.\buildcourier.exe --local --project examples\hello run check
.\buildcourier.exe web
```

Open [127.0.0.1:8731](http://127.0.0.1:8731/). Use Ctrl+C to stop the read-only monitor. The dashboard includes a five-stage timeline, transfer sizes, recent output, job history and SHA-256 values. Its interface is currently in Chinese.

To install for the current Windows account, run `.\install.ps1` from the package. The optional `-AddToPath` switch adds the installation directory to the user PATH. The portable EXE works independently of the installer.

## Connect a workstation

1. Choose two trusted Windows x64 computers. The client needs OpenSSH Client. The worker needs OpenSSH Server with SFTP, its standard Windows command shell and the project's compilers and SDKs. No Rust installation is needed just to run the packaged tool.
2. Use a dedicated ordinary account. Verify the host key independently and configure public-key authentication in Windows OpenSSH. Confirm that `ssh -o BatchMode=yes -o StrictHostKeyChecking=yes build-pc hostname` succeeds. Replace `build-pc` with your own SSH alias. See [Microsoft's Windows OpenSSH guide](https://learn.microsoft.com/windows-server/administration/openssh/openssh_install_firstuse).
3. Run the following commands from the extracted package. The first deploys a matching copy of the EXE via SFTP and checks its protocol and digest. Repeat after upgrading.

```powershell
.\buildcourier.exe connect build-pc
.\buildcourier.exe --project examples\hello plan
.\buildcourier.exe --project examples\hello run build
.\buildcourier.exe --project examples\hello run check
.\buildcourier.exe web --remote
```

`web --remote` reads the worker's history over a separate SSH session. HTTP listens on the client loopback interface only. No SSH forwarding or new inbound HTTP firewall rule is required. On the worker itself run `buildcourier.exe --home <worker-root> web` from an account with access to that directory.

The default remote root is `BuildCourier` relative to the SSH account's initial directory. For a dedicated drive, first create a directory private to that account, then use `connect build-pc --remote-root F:/BuildCourier`. Custom roots require a drive letter and simple ASCII path components. Use `--ssh-config PATH` with `connect` for an alternative SSH config. Profiles are separate if you supply different `--home PATH` values on every command.

## Bring your project

Run `buildcourier init` in a Cargo project. Edit the generated `buildcourier.toml` or supply an external file using `--config PATH`. Give each independent project or worktree on a worker a unique name.

```toml
name = "sample"
include = ["Cargo.toml", "Cargo.lock", "src/**"]
exclude = ["src/scratch/**"]

[tasks.build]
command = ["cargo", "build", "--release", "--locked"]
artifacts = ["target/release/sample.exe"]
timeout = 1800

[tasks.check]
command = ["cargo", "test", "--locked"]
```

- Review `buildcourier plan` before sending a new project. Only matched files are copied. Ignored and protected paths are excluded. Include all build inputs, including resources and workspace members.
- Run `buildcourier run build` from a terminal, IDE task or script. Use `run check` or any other declared name. Progress streams by default. `--json` prints one final job record on completion. Check the exit code on errors. `run build --no-fetch` leaves outputs on the worker.
- Returned files keep relative paths under `%USERPROFILE%\.buildcourier\out\<project>\<task>`. Only trust outputs listed by a successful run. Files from earlier runs can remain. `status` shows recent client records.
- Start with the [Cargo](examples/cargo.toml), [CMake](examples/cmake.toml), [Node.js](examples/node.toml), [C#](examples/hello/buildcourier.toml) or [DeskTwill](examples/desktwill.toml) examples. Adapt inputs and executable paths. The Node example requires `run install` after dependency changes. Run the CMake build before its tests.

## Trust and limits

A task runs programs with the full rights of the worker account. Review the configuration, project code, dependencies and build scripts. Use a private workspace and an SSH account you control. Keep untrusted pull requests off this worker. Anyone with local access to the dashboard can read its output. Logs may contain sensitive data. The path filters cannot recognize arbitrary secrets.

Sources are compared by SHA-256 on each run. Cached outputs stay in the worker workspace. The tool sends only changed files and deduplicates identical return payloads. The first build can still download dependencies. Tasks sharing a project name are serialized by rejecting concurrent runs. Windows desktop interaction and profile-dependent APIs such as DPAPI may require a different logon context. See [limits and recovery](docs/architecture.md).

## Build from source

Use Windows x64, Rustup, MSVC Build Tools and the Windows SDK. The repository pins the Rust toolchain and locks crate versions.

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
.\scripts\package.ps1
```

The packaging script runs release tests and builds a static-CRT x64 EXE. The ZIP and its checksum land under `dist\`. Packages are unsigned. Check the source and provenance before installation.

## License

[MIT](LICENSE). Distribution packages include third-party license notices.
