# Execution model

A client, a per-job worker and a local HTTP viewer share one versioned Windows executable. The client owns source selection and output verification. The worker owns a private workspace and tool cache for each project. An IDE can call the same CLI that a terminal or a CI runner uses.

## Connection

The client calls the system OpenSSH tools with host checking enabled, batch mode and forwarding disabled. SFTP uploads a copy of the executable under a digest-based name. A probe compares the reported full SHA-256 and protocol number before saving a host profile. This check detects version mismatch. Trust in the remote computer and its private installation directory is required before deployment.

Each job starts a worker through an SSH command without a terminal. The standard Windows OpenSSH command shell must start in a consistent directory and leave stdout clear for binary data. The local mode starts the same worker as a subprocess in a separate profile. Profiles default to `%USERPROFILE%\.buildcourier`. `--home` overrides that location. Paths specified by `--config` and `--ssh-config` are relative to the invoking process.

## Job lifecycle

1. **Manifest.** The client walks the source tree without following links. It applies project gitignore rules, explicit input globs and exclusions. Paths are relative, UTF-8 and use forward slashes. Glob matching is case sensitive. `*` covers one path component and `**` covers nested paths. Every included file is hashed before sending a request. Unknown configuration keys fail validation.
2. **Sync.** The worker locks `projects/<name>/worker.lock`. The workspace under `work` persists across builds. Existing content is hashed locally and the worker requests changed files by index. The receiver writes each file through a temporary sibling and verifies the digest before replacement. A pending manifest supports reconciliation after a dropped transfer. Removed inputs are deleted only when previously tracked and still matching the last manifest. Remote edits to a source path still present on the client may be replaced. Keep the working tree dedicated to builds.
3. **Execute.** Each task consists of an executable and individual arguments. Use an explicit trusted shell for shell syntax. The task runs from the synchronized workspace with no interactive stdin. The worker captures stdout and stderr on separate threads, forwards lines and keeps a bounded preview. Nonzero status fails the job. The command timeout defaults to 3600 seconds, configurable from 1 through 86400. The worker attempts process-tree termination on timeout or communication failure. Detached processes can outlive the task.
4. **Return.** Each declared artifact glob must match a file. A successful command can leave old files in a persistent output directory, so prefer explicit outputs and make each build responsible for refreshing them. The client checks returned paths against the allowlist, skips matching local files and requests at most one payload per distinct digest and length. It verifies each destination before acknowledging transfer. `--no-fetch` records digests only.
5. **Record.** Both peers save a run summary and text log in `runs`. Updates replace individual files atomically. A whole job is not transactional. Use the final manifest and process status when consuming artifacts. Job timing starts on the worker after client scanning and connection setup.

## Framing and resource limits

Control messages are length-prefixed JSON with a little-endian u32 byte count. File payloads are unencoded bytes of the declared length in sorted request order. File operations use bounded chunks. The control frame limit is 32 MiB, with a maximum of 100,000 entries and 16 GiB per manifest. The frame cap can be reached first. Very large trees with many small files still incur local hashing and metadata I/O on both machines.

The dashboard binds only to 127.0.0.1. It accepts GET requests for the embedded page and recent records and validates the Host header. It has no command endpoint or third-party assets. Remote monitoring uses one additional SSH connection with periodic snapshots and idle heartbeats. The view shows up to 24 jobs, 128 artifacts per job and 80 log chunks per job. Each preview chunk shows up to 1,200 characters. Very long lines split at 16 KiB and non-UTF-8 output can display replacement characters. Records without updates for two minutes are labeled stale. A long transfer may cause this temporarily.

## Boundaries and recovery

- Source filters skip common build trees, including `target`, `dist`, `node_modules`, `.venv` and `.cache`. Protected names, including `.local`, `.git`, `.ssh`, `.env`, `.env.*` and common private key extensions, are excluded in both directions. Review `plan` and use narrow inputs. User-defined secret filenames are not automatically recognized.
- The SSH account can execute arbitrary trusted project commands. The project lock prevents concurrent jobs for the same name. It provides no isolation between users or projects. Run separate trust domains under separate accounts. Use a private directory and avoid accounts with administrative rights.
- A disconnected client may retain a stale record. Use `web --remote` for the worker's latest state, then rerun the job after the lock is released. If a modified stale source prevents removal, review the worker copy before archiving it or selecting a fresh project name. A project name is shared across clients of the same worker.
- No automatic cleanup is performed for old EXEs, logs, build caches or stale artifacts. Review those files and their permissions on both machines. Stop active jobs before maintenance. Logs are plain text and may contain data emitted by the project.
- Standard SSH sessions can have different PATH, profile, DPAPI and desktop availability from interactive logons. Keep interactive, GUI and user-encryption tests in a suitable authorized session. The first release has no scheduled-task adapter.
