# Standalone Git service implementation plan

Prepared for Sean and the agent implementing the service  
Planning date 2 November 2026  
Status Implementation handoff only

## 1 Purpose and recommended approach

Build a small, standalone Rust service that manages private Git repositories, identities, permissions, and repository lifecycle. Use the installed native Git executables for Git operations and OpenSSH for SSH transport. Do not implement the Git wire protocol, an SSH server, or a GitLab replacement.

The service must work without CodePilot Hub. Hub can later provide a Rails management interface, but cloning and pushing must never make a synchronous request to Rails. The Git service keeps and enforces its own durable permission state. It can initially run isolated on an existing server and later move to its own VM without redesigning the application.

Deliver the five capabilities Sean selected: **simple permissions, archive and recovery, an audit log, storage safeguards, and easy import and export**. Build the standalone service and operator CLI first; keep Hub integration a separate, small adapter. This document proposes concrete defaults where Sean has not made a choice. Those defaults are starting points, not claims about the current server or application.

This handoff does not authorize deploying anything, changing production repositories, changing DNS or remotes, creating credentials, migrating live traffic, or deleting source data. The next agent should first inspect the intended checkout and deployment environment, then implement within the authority of its actual task.

## 2 Confirmed scope and known context

### User selected capabilities and exclusions

Sean explicitly selected simple permissions, archive and recovery, an audit log, storage safeguards, and easy import/export. He explicitly excluded backups and deploy keys for now. He described historical GitLab CI/registry settings, protected rules, and old collaborator settings as unnecessary cruft rather than migration requirements. The current request is a detailed handoff plan, not implementation or cutover.

### Recommended design choices

The discussion considered Rust, a standalone service, and a private management API with an optional Hub client. This plan recommends that architecture, native Git with OpenSSH, and SSH-only Git access for v1. Those are engineering recommendations, not additional explicitly approved user requirements. Likewise, soft deletion, restore-to-archived behavior, role names, storage limits, API details, and deployment sizing below are proposed ways to implement the selected capabilities. Validate them during implementation inspection; do not represent them as prior user decisions.

### Existing context and its limits

Sean is a Rails expert. CodePilot Hub is described as a Rails 8.1 Preflight application with users and project memberships conceptually available. Its actual models, identifiers, authorization rules, job framework, and database schema have **not** been inspected for this plan. Do not invent model names or assume that a membership currently means write access.

The earlier GitLab inventory reported **66 projects**, approximately **3.23 GB of Git data**, and a largest repository around **1.2 GB**. LFS usage was effectively zero. The packed-object inspection found no blobs larger than 100 MiB; loose objects were not checked. These are inventory observations, not capacity guarantees or proof that all repositories are LFS-free. Preserve the original units until measurement establishes exact bytes.

### Explicit exclusions

Do not add CI runners, issues, merge requests, a code-browsing web GUI, a registry, LFS service, branch protection, webhooks, deploy keys, backups, replication, high availability, multi-node storage, billing, or a general workflow engine. No public management website is required. Do not introduce Redis, Kafka, Kubernetes, a separate job queue service, or PostgreSQL unless inspection reveals a concrete requirement that SQLite cannot meet.

**No backups is an acknowledged risk, not an unfinished requirement.** Archived and soft-deleted repositories remain on the same storage. Recovery can reverse a logical action while those bytes survive; it cannot recover a lost disk, destroyed VM, corrupted storage, or malicious removal. Manual exports are a portability feature, not a backup system. Do not quietly introduce backup jobs, retention policies, off-site copies, or backup acceptance gates.

## 3 Inspection prerequisites

The implementation agent should produce a short findings note before committing to deployment details. Inspect only relevant files and systems within its granted access.

1. Read the checkout's `AGENTS.md`, build instructions, and relevant `.agents/skills` files. Establish whether this is a new repository or an existing service skeleton.
2. Confirm the target Linux distribution, supported Git and OpenSSH versions, container or systemd conventions, available ports, CPU/RAM headroom, filesystem type, free bytes and inodes, and whether filesystem quotas are available.
3. Verify that the service can have persistent storage and a private control endpoint without exposing Hub's database, credentials, Docker socket, or other applications' directories.
4. Inspect Hub only if the integration phase is authorized. Identify actual user/project identifiers, membership semantics, deletion behavior, and a reliable background delivery mechanism.
5. Recheck source repository refs, default branches, object format, loose and packed object sizes, submodules, LFS pointers, and unexpected ref namespaces during migration preparation. Do not reintroduce GitLab metadata migration.
6. Confirm the allowed public hostname and SSH port before documenting live clone URLs. Examples below use reserved example names and are not proposed DNS changes.
7. Confirm the operator who can use the local recovery CLI. Do not ask Sean to choose every implementation detail that can be safely decided from the environment.

Use current, patched dependencies compatible with the target distribution. Pin the Rust toolchain, application dependencies, and deployment image. Verify the installed binaries rather than assuming that the latest online manual matches the host.

## 4 Architecture and trust boundaries

### Components

```text
Developer Git client
    │ SSH public key authentication
    ▼
Dedicated OpenSSH instance or isolated Git SSH configuration
    │ key lookup and forced command
    ▼
Rust SSH dispatcher ── local authorization and session IPC ──┐
    │ native Git process                                  │
    ▼                                                     ▼
Bare repositories                                  Rust service daemon
                                                   SQLite and audit log
Hub server or operator CLI ── private management API ───────┘
```

One Rust workspace can produce one binary with subcommands, plus an installed restricted-login entry point and fixed hook entry points. Suggested modules are `domain`, `db`, `api`, `ssh`, `git`, `jobs`, `storage`, `audit`, and `cli`. Avoid a large collection of independently deployed microservices.

The daemon owns policy, metadata, lifecycle jobs, and audit recording. The SSH dispatcher resolves an authenticated key to a service identity, asks the local daemon for authorization, and executes exactly one permitted native Git command. Hooks use a narrow local interface for policy rechecks and event recording. These calls are local to the Git service; they never contact Hub.

The service daemon is a valid dependency of SSH admission. If it or its permission database is unavailable, new Git operations fail closed with a useful temporary-unavailable message. Independence from Rails does not mean pretending to provide Git access with unknown authorization state.

### Operating system separation

Use a dedicated SSH account, such as `git`, with no general shell access. Keep the management daemon under a separate account, such as `gitctl`; use a dedicated restricted account for OpenSSH key lookup. The Git account must not read management credentials or write the policy database, runtime binaries, hook executables, or SSH configuration. The daemon and Git workers need deliberately configured repository access through a narrowly scoped group or equivalent deployment mechanism.

Use separate Unix sockets for management and internal Git-session operations. Protect sockets by filesystem permissions and validate peer credentials. The internal interface must not expose user creation, token creation, arbitrary file access, or arbitrary process execution. Session capabilities must be short-lived, bound to the admitted key, repository, operation, and daemon boot, and unavailable to remote clients.

This is application-level repository isolation, not a claim that every repository has its own operating-system sandbox. A native Git vulnerability compromising a shared Git worker account could affect other repository data available to that account. Mitigate with patched Git/OpenSSH, no custom executable hooks, no untrusted local logins, restricted mounts, and an isolated service container or VM. Do not claim that Unix-socket peer identity alone proves which human used a shared `git` account; the trusted forced-command/key mapping is essential.

### Proposed persistence layout

```text
/var/lib/gitsvc/
  control/service.sqlite3        # daemon-only policy, jobs, and audit data
  repos/ab/<repository-id>.git/   # immutable service-generated disk identity
  staging/<operation-id>/        # incomplete provisioning or import
  exports/<operation-id>/        # temporary on-demand export artifacts
  locks/<repository-id>.lock     # cross-process coordination
  ssh-host-keys/                 # persistent host keys with restricted access
/run/gitsvc/
  management.sock
  key-lookup.sock
  sessions.sock
```

Keep the SQLite database on a local filesystem. WAL supports concurrent readers but still only one writer, and it is not a network-filesystem deployment strategy. Use short transactions, `foreign_keys=ON`, a bounded busy timeout, WAL checkpoints, and a durability setting appropriate to permissions and audit records, proposed as `synchronous=FULL`. Choose a patched SQLite build after reviewing current release notes. [SQLite WAL](https://www.sqlite.org/wal.html), [SQLite synchronous setting](https://www.sqlite.org/pragma.html#pragma_synchronous).

Repository names and Hub IDs never become filesystem paths. Generate opaque immutable repository IDs and derive storage paths exclusively from those IDs. A display-name change must not move the directory. Reserve a repository's public route through archive and soft deletion so restoration cannot collide with another repository.

## 5 Identities and simple permissions

### Roles

| Role | Git read | Git write | Repository management | Service administration |
|---|---|---|---|---|
| Reader | Yes | No | None | None |
| Writer | Yes | Yes | None | None |
| Repository admin | Yes | Yes | Name, default branch, memberships when locally managed, archive, soft delete, restore, export | None |
| Service admin | Explicitly authorized operator access to all repositories | Subject to lifecycle and safety checks | All repositories and quotas | Users, keys, tokens, authority mode, emergency denies |

No groups, inherited namespaces, per-branch permissions, or custom policy language in v1. One effective role per user/repository pair is enough. No grant means deny. Every repository is private. Repository admins cannot grant service-admin privileges or exceed service-wide storage policy.

Writers may force-push and delete branches or tags because branch protection is out of scope. Explain that repository recovery does not undo a force-push or resurrect a deleted branch as a product feature. Git reflogs or surviving objects may help an operator, but the service must not promise that they exist indefinitely.

### Users and SSH keys

Use stable service user IDs, optional stable external references, display names, enabled/disabled status, and timestamps. Display names are not security identifiers. Users may have multiple individually named personal SSH public keys; deploy keys are not part of this model.

Accept a single parsed public key per request, not arbitrary `authorized_keys` text. Reject embedded options, certificates unless explicitly added in a later phase, private keys, extra lines, and malformed encodings. Propose Ed25519 and modern RSA public keys with an explicit minimum RSA size; confirm compatibility with the installed OpenSSH policy. Do not enable obsolete signature algorithms for convenience.

Compute a canonical fingerprint from the decoded key material. Enforce uniqueness across all users, including revoked-key tombstones, so one key cannot ambiguously authenticate as two people or be silently reassigned. Key comments are labels only. Revoking a key disables it permanently; registering a replacement creates a new key record. Disabling a user disables all their Git access without deleting their keys or audit history.

### Revocation and active sessions

Check current policy at authentication/key lookup, at Git command admission, and again in the receive hook before accepting updates. Every check uses the service's committed policy revision, not a stale process-local cache with an unspecified lifetime.

Revocation has two outcomes that the API must distinguish:

- **New access blocked:** after the policy transaction commits, subsequent command admissions using the removed permission, disabled user, or revoked key are denied.
- **All affected sessions ended:** existing sessions have drained or been terminated and can no longer continue transferring data or changing refs.

Default to immediately blocking new access and requesting termination of affected active sessions, with bounded graceful termination followed by process-group termination where needed. Return an enforcement status and outstanding session count; do not say revocation is fully enforced while affected sessions remain. Use process handles or boot-scoped identity checks, not a stale PID that may have been reused.

A clone may already have delivered objects before revocation. A push that has passed its final policy check may race with revocation and update refs before termination. Previously transferred data cannot be recalled. Record the actual outcome; the narrow Git ref-update window is not transactionally coupled to the SQL permission change. The terminal enforcement status means the remaining sessions have ended, not that earlier authorized effects have been rolled back.

## 6 OpenSSH and safe command execution

Use an isolated SSH configuration. A separate listener, such as port 2222 on a shared host, is a proposed deployment default rather than a requirement. Keep operator SSH access separate.

Use `AuthorizedKeysCommand` to perform a bounded local lookup of the presented key. Its program must be installed at a fixed absolute path with appropriate ownership. Set `AuthorizedKeysFile none` so an alternate file cannot bypass the lookup. The helper returns only a service-generated line similar to:

```text
restrict,command="gitsvc-session KEY_UUID" ssh-ed25519 PUBLIC_KEY_DATA
```

`KEY_UUID` is generated by the service and contains no user-controlled shell syntax. Do not interpolate key labels, emails, paths, or submitted comments into options. The key-lookup process gets no administrative capability. [OpenSSH key lookup configuration](https://man.openbsd.org/sshd_config#AuthorizedKeysCommand), [OpenSSH authorized key options](https://man.openbsd.org/sshd.8#AUTHORIZED_KEYS_FILE_FORMAT).

Disable passwords, keyboard-interactive authentication, root login, PTYs, user startup files, agent forwarding, TCP forwarding, Unix-socket forwarding, X11 forwarding, and tunnels for the Git listener/account. Only public-key authentication is allowed. Bound unauthenticated connections, authentication attempts, sessions per connection, and idle time. Validate effective configuration with the installed `sshd` test modes, not merely the text of a config fragment.

OpenSSH invokes forced commands through the account's login shell with `-c`. For this design, install a tiny Rust restricted-login entry point that recognizes only the exact service-generated `gitsvc-session KEY_UUID` form, then enters the dispatcher without invoking a general-purpose shell. It rejects interactive invocation and all other forms. Do not configure a competing global `ForceCommand` that discards the per-key identity. Test this entire chain against real OpenSSH on the target distribution. [OpenSSH forced-command behavior](https://man.openbsd.org/sshd_config#ForceCommand).

### Git command grammar

The dispatcher treats `SSH_ORIGINAL_COMMAND` as untrusted input. Support only these command forms, with an explicitly tested optional single-quote wrapper around the repository route:

```text
git-upload-pack 'repos/REPOSITORY_UUID.git'
git-receive-pack 'repos/REPOSITORY_UUID.git'
```

The initial canonical clone URL can therefore be:

```text
ssh://git@git.example.com:2222/repos/REPOSITORY_UUID.git
```

Use immutable-ID URLs first. Friendly slugs can be metadata; mutable SSH aliases are unnecessary for v1. Define how the leading slash in the URL is normalized, accepting only the exact documented route form. No general path normalization, percent-decoding tricks, arbitrary quoting, or shell tokenizer is needed.

Reject extra arguments, extra commands, semicolons, pipes, substitutions, newlines, NULs, backslashes, traversal components, unsupported absolute paths, leading options, overlong commands, `git-upload-archive`, SCP, SFTP, shell requests, and executable overrides. Authentication-only `ssh -T` may print a short identification message on stderr and exit without opening a shell.

Map the route to a database ID, authorize the operation, and construct the actual disk path internally. Prevent symlink escapes and directory replacement races using trusted parent directories and descriptor-relative checks where available. Execute a pinned absolute native Git binary with an argument vector, never `sh -c`, string interpolation, or a caller-supplied executable.

Build a clean child environment. Do not inherit arbitrary `GIT_*`, loader variables, `PATH`, user config locations, or client-provided hook/config variables. Allow only explicit locale, runtime paths, and internal session context. Git protocol v2 can use a narrowly validated `GIT_PROTOCOL=version=2` if supported and tested; otherwise document fallback. Preserve Git's own quarantine variables inside trusted receive hooks rather than overwriting them.

Use an empty controlled template directory for new repositories. Never install imported hooks, repository config, alternates, custom object paths, credential helpers, or shell commands. Pin the server's hooks directory and policy-sensitive Git configuration at invocation. Disable automatic maintenance in request paths and schedule it explicitly. `receive.maxInputSize` limits an incoming pack stream, not total repository storage; `receive.fsckObjects` enables received-object checks. [Git configuration](https://git-scm.com/docs/git-config).

Protocol stdout belongs exclusively to Git. Send diagnostics to stderr and structured service logs elsewhere. Propagate disconnects and signals to the whole child process group; bound CPU, wall-clock time, stderr capture, and concurrent workers.

## 7 Repository lifecycle and recovery

### Stable states

| State | Clone and fetch | Push | Management behavior |
|---|---|---|---|
| Provisioning | Denied | Denied | Visible to admins with operation progress |
| Active | Allowed by role | Allowed by role and safeguards | Normal operation |
| Archived | Allowed by role | Denied | Unarchive, export, or soft delete |
| Deleted | Denied | Denied | Hidden from normal listings; admins can inspect and restore |
| Error | Denied by default | Denied | Operator diagnosis and explicit repair/retry |

Operational conditions such as low disk, quota exceeded, maintenance, and a pending transition are separate fields, not dozens of new lifecycle states.

Supported transitions are `provisioning → active`, `active ↔ archived`, `active/archived → deleted`, and `deleted → archived`. Restoring to archived is the proposed safe default; a separate explicit unarchive action re-enables writes. An incomplete provisioning operation may enter `error`, then retry through provisioning after inspection.

No automatic permanent purge and no public permanent-delete endpoint in v1. Archived and deleted repositories still count toward storage. Do not reclaim their data automatically when disk is low.

### Transition protocol

1. Authorize the caller and verify an expected repository version.
2. Persist the requested transition and its audit event. Set an admission barrier: block new writes for archive; block all new Git operations for delete or restore.
3. Drain affected sessions. Use a short bounded wait in the request, then return an operation ID if work remains. Never claim the final state prematurely.
4. Acquire the repository coordination lock, validate on-disk identity, and commit the final state and audit outcome.
5. Release the barrier according to the resulting state.

Keep data at the same immutable path for all stable states. Archive and delete are durable metadata changes, not moves into a second directory tree. This avoids unnecessary copy/rename failure modes. If the directory is missing or corrupt during restore, return an explicit error; do not replace it with an empty repository and call that recovery.

Recovery restores repository availability and retained metadata, **not stale permissions**. Current user status, current key status, current membership authority, emergency denies, and current quotas all still apply. A Hub-managed repository cannot regain access through an old ACL embedded in an export or deletion record.

## 8 Data model and invariants

Implement schema migrations before business endpoints. The following is a concrete logical schema; exact SQL types and indexes can follow the chosen SQLite crate.

| Table | Essential fields and constraints |
|---|---|
| `users` | `id`, `external_source`, `external_id`, `display_name`, `enabled`, `version`, timestamps; unique external identity when present |
| `ssh_keys` | `id`, `user_id`, canonical public key, unique fingerprint, label, `revoked_at`, timestamps |
| `repositories` | `id`, display name, unique immutable route, object format, lifecycle state, admission barrier, default branch, quota bytes, measured bytes/time, `version`, timestamps |
| `memberships` | `repository_id`, `user_id`, role, authority scope; unique repository/user pair |
| `authority_scopes` | ID, `local` or `hub` mode, source ID, epoch, accepted sequence, payload digest, applied timestamp |
| `emergency_denies` | Target type/ID, reason, actor, creation and cleared timestamps; deny-only override |
| `api_tokens` | ID/prefix, digest, caller identity, allowed scopes/repositories, expiry, revoked timestamp; never plaintext |
| `operations` | ID, kind, repository ID, phase, status, bounded error, progress, timestamps; durable job state |
| `idempotency_records` | Caller/key, request digest, response or operation ID, expiration; unique caller/key |
| `sessions` | Boot ID, session ID, key/user/repository, operation, policy revision, process handle metadata, start/end status |
| `audit_events` | Monotonic event ID, timestamp, actor, action, target, result, correlation ID, policy/version fields, bounded structured details |
| `schema_migrations` | Migration version and applied timestamp |

Use foreign keys and constraints, not only application checks. Never cascade-delete audit history when a user or repository is disabled/deleted. UUIDs in examples are placeholders, not a demand for a particular UUID variant. Store timestamps in UTC and machine sizes in integer bytes.

Use row versions/ETags for concurrent management edits. One daemon owns normal metadata writes. Git subprocesses report through narrow IPC rather than opening the management database directly. Do not hold a SQL transaction open while a clone, import, or filesystem scan runs.

Per-repository coordination must work across the daemon, SSH wrapper, maintenance process, and recovery CLI. Use OS-backed locks plus session bookkeeping; in-memory mutexes alone are insufficient. Serialize repository writers, imports, exports requiring a stable snapshot, and maintenance. Multiple readers may run together within global limits. Establish one lock ordering and test it; no callback may wait on a lock held by the process waiting for that callback.

## 9 Private management API and CLI

### Authentication and exposure

Default to a Unix-domain management socket. Optionally expose loopback HTTP for local tooling. A remote Hub client requires an explicitly configured private network endpoint with TLS, or another authenticated private transport. Do not bind an unauthenticated endpoint to `0.0.0.0`, publish the management port through a public reverse proxy, or treat a firewall as the only authentication mechanism.

Use high-entropy bearer tokens for machine clients with separate identities and scopes. Hash tokens for storage, compare safely, support expiry and revocation, and show secrets only once when an operator intentionally creates them. This plan neither creates nor supplies credentials. Never accept authentication in URL query strings. Tokens are management credentials, not Git authentication or deploy keys.

A local CLI uses the same domain operations and audit semantics through the private socket. Provide a restricted offline recovery mode for an authorized host operator if the daemon cannot start. Require exclusive service ownership/lock before offline mutations. Recovery commands may repair bootstrap administration, revoke a compromised token/key, or set emergency denies; they must not silently rewrite Hub-managed grants.

For repository-scoped human actions through Hub, bind the trusted caller to an asserted service user and check that user's role. The Hub machine credential authorizes the integration, not every human behind it to perform every action. Record both the machine caller and asserted human. Reserve service-admin token operations for explicit administration; never trust a freely supplied `actor_user_id` as authorization by itself.

### Endpoint contract

Prefix routes with `/v1`. Use structured error codes, request IDs, pagination, bounded bodies, request deadlines, and no stack traces or raw filesystem paths in public responses.

| Method and route | Purpose |
|---|---|
| `GET /v1/health/live` and `/ready` | Process liveness and authenticated operational readiness |
| `POST /v1/users` | Create a local service identity |
| `PATCH /v1/users/{id}` | Edit local identity or disable it; managed fields reject local edits |
| `POST /v1/users/{id}/keys` | Register a personal SSH public key |
| `POST /v1/keys/{id}/revoke` | Revoke key and report active-session enforcement |
| `POST /v1/repositories` | Provision an empty bare repository |
| `GET /v1/repositories` and `/{id}` | List or inspect authorized repository metadata |
| `PATCH /v1/repositories/{id}` | Change permitted metadata/default branch/quota within caller limits |
| `PUT /v1/repositories/{id}/memberships` | Replace local ACL atomically; disabled for Hub-owned ACLs |
| `POST /v1/repositories/{id}/archive` | Start read-only transition |
| `POST /v1/repositories/{id}/unarchive` | Re-enable writes after checks |
| `POST /v1/repositories/{id}/delete` | Soft delete only |
| `POST /v1/repositories/{id}/restore` | Restore to archived |
| `POST /v1/imports` | Import an operator-staged artifact by opaque upload ID |
| `POST /v1/repositories/{id}/exports` | Create an on-demand portable export |
| `GET /v1/operations/{id}` | Inspect provisioning/import/export/transition progress |
| `GET /v1/exports/{id}/content` | Authenticated, permission-rechecked artifact download |
| `PUT /v1/authority-scopes/{id}/snapshot` | Apply a complete versioned Hub membership snapshot |
| `GET /v1/authority-scopes/{id}` | Read applied revision and synchronization health |
| `POST /v1/emergency-denies` | Service-admin deny-only override |
| `POST /v1/emergency-denies/{id}/clear` | Explicitly clear an emergency override |
| `GET /v1/audit-events` | Filter/paginate authorized audit records |
| `GET /v1/storage` | Current measurements, reservations, and safety status |

Token administration can remain CLI-only in v1. Artifact upload can initially be CLI staging through a controlled directory and opaque registration ID; a resumable upload protocol is not necessary. The API must never accept an arbitrary host pathname as an import or export target.

### Example requests and results

```http
POST /v1/repositories
Authorization: Bearer <operator-supplied-token>
Idempotency-Key: <unique-client-operation-id>
Content-Type: application/json
```

```json
{
  "name": "Example application",
  "default_branch": "main",
  "quota_bytes": 5368709120,
  "authority_scope_id": "local"
}
```

```json
{
  "repository_id": "<repository-uuid>",
  "state": "provisioning",
  "operation_id": "<operation-uuid>",
  "version": 1,
  "ssh_url": "ssh://git@git.example.com:2222/repos/<repository-uuid>.git"
}
```

```http
POST /v1/repositories/<repository-uuid>/archive
If-Match: "7"
Idempotency-Key: <unique-client-operation-id>
```

```json
{
  "operation_id": "<operation-uuid>",
  "status": "waiting_for_sessions",
  "new_writes_blocked": true,
  "remaining_write_sessions": 1
}
```

Use `202` for accepted asynchronous work, not completed work. Use `409` for state/authority conflicts, `412` for stale ETags, `422` for invalid policy, `413` for oversized bodies/artifacts, `429` for admission limits, and `503` for temporary safety/availability failures. Nonmembers should not be able to distinguish unknown repository IDs from inaccessible ones.

Require idempotency keys for provisioning, import, export, and lifecycle actions. The same caller/key/body returns the same operation; the same key with different input returns a conflict. Retain records through the operation and a documented retry window, proposed as seven days. Make ordinary state changes idempotent where possible rather than requiring clients to reason about ambiguous timeouts.

## 10 Provisioning and crash recovery

Provisioning must be restartable and must never expose a half-created repository:

1. Validate metadata, route uniqueness, authority, quota, and available capacity.
2. In one transaction allocate the immutable ID, provisioning row, operation, and audit intent.
3. Create a staging directory on the same filesystem as final repositories. Initialize a bare repository with the controlled template, object format, default branch, hooks, and configuration.
4. Validate ownership, permissions, bare status, allowed files, and repository identity. Flush relevant files and directories according to the platform's durability primitives.
5. Rename the staging directory atomically to its final path without replacing an existing repository. Flush the parent directory where required.
6. Mark the repository active and record completion. If the process crashes after rename but before the SQL update, reconcile the existing directory and operation rather than creating another repository.

An empty repository is valid. Its default branch may be an unborn symbolic `HEAD`. The default branch setting is metadata, not branch protection; when changing it on a populated repository, validate the intended branch and report if it does not exist.

On startup, reconcile nonterminal operations, repository directories, interrupted sessions, reservations, and incomplete artifacts. A database row with missing storage is an error. An unexplained directory is quarantined for inspection, not silently adopted or deleted. Staging cleanup may remove only proven service-created temporary data not owned by a live operation. Never infer safety from age alone.

SQL and Git filesystem changes are not one transaction. Use durable intents, explicit phases, idempotent steps, and outcome reconciliation. Treat uncertain push outcomes honestly. Do not use automatic retries for actions that might duplicate data or overwrite a different target without checking the durable operation record.

## 11 Storage safeguards

### Proposed initial defaults

These values are starting points for a small, low-concurrency installation and must be checked against the actual host and largest-repository rehearsal.

| Setting | Proposed default |
|---|---|
| Repository quota | 5 GiB, adjustable by service admin |
| Maximum newly introduced blob | 100 MiB uncompressed |
| Normal incoming pack limit | 512 MiB per push |
| Concurrent receive operations | 1 globally at first; always 1 per repository |
| Concurrent upload operations | 4 globally |
| Expensive import/export/maintenance jobs | 1 globally |
| Free-space admission floor | Greater of 5 GiB or 15 percent of the relevant filesystem |
| Receive wall-clock limit | 15 minutes, separately configurable for approved imports |
| Export artifact expiry | 24 hours after completion, with active downloads protected |
| Hub reconciliation interval if enabled | 60 seconds; stale warning after 5 minutes |

The 512 MiB normal push limit may be smaller than an initial import pack for the 1.2 GB repository. Use the explicit import path or a temporary per-operation limit approved by the operator. Do not globally disable storage safeguards to make migration work.

### Layered enforcement

**Admission:** Before starting a write, import, export, or maintenance job, check filesystem bytes and inodes, existing reservations, repository status, and the job's estimated temporary-space budget. Keep a daemon-wide reservation ledger so concurrent jobs cannot each promise themselves the same free space. Reservations are conservative estimates, not hard allocation guarantees.

**Transport:** Set a finite incoming pack limit and child resource/time limits. Reject new writes while a repository is already over quota or the global safety threshold is crossed. Bound object/ref counts and policy-analysis runtime so a small pack with pathological structure cannot consume unbounded work.

**Before ref updates:** A trusted pre-receive hook rechecks permissions, lifecycle state, key/user status, free capacity, repository quota, ref namespace, and incoming content policy. Reject when current repository allocation plus incoming quarantine allocation exceeds the quota, counting quarantine once and allowing a conservative allowance for indexes and finalization. This is a conservative admission test, not an exact final-size prediction. Check newly reachable objects introduced by proposed refs, using native Git plumbing in the quarantine context; batch object-size queries and avoid examining the entire history for every push. Restrict supported refs to branches and tags for v1, and explain that this is a supported-storage boundary, not protected-branch policy. Permit normal force updates and ref deletion.

Git receives incoming objects into quarantine before the pre-receive hook and promotes them after a successful hook. A rejected pre-receive hook prevents ref updates, but the incoming data has already needed temporary disk space. Never update refs from that hook. [Git receive-pack and quarantine](https://git-scm.com/docs/git-receive-pack).

**After the operation:** Measure actual repository usage and release reservations. Post-receive processing records outcomes and usage; it cannot retroactively reject a push whose refs have already changed. If an accepted push leaves the repository above its configured quota, mark it over quota and deny further writes pending explicit resolution. Do not roll back accepted refs automatically. [Git hook lifecycle](https://git-scm.com/docs/githooks).

### Quotas are not a disk boundary

An incoming compressed pack, expanded objects, indexes, temporary packs, unreachable objects, SQLite WAL, logs, exports, and repacking can all consume storage. An estimate based on blob sizes or existing packed bytes is not an exact prediction of final filesystem usage. Rejected or interrupted work also needs headroom before cleanup succeeds.

Measure actual allocated repository storage without following symlinks. Include loose objects, packs, refs, reflogs, and auxiliary files; count deleted/archived repositories. Track staging and exports separately and include them in total service consumption. `git count-objects -v` is useful diagnostic data, not a complete filesystem quota meter. [Git object statistics](https://git-scm.com/docs/git-count-objects).

For shared-host deployment, use a dedicated filesystem/volume with a hard size boundary or supported filesystem project quota for the entire Git data area. A normal Docker bind mount plus a memory limit does **not** impose a disk quota. If that hard disk boundary is unavailable, document the remaining shared-disk risk and obtain a deployment decision before placing unrestricted Git writes beside important applications. Do not present pre-receive hooks as proof that the host cannot fill.

Run a lightweight free-space/inode monitor during long jobs. Stop admitting expensive work early; cancel an active job if it breaches an emergency threshold. Keep room for audit/error reporting and cleanup, including on the control-data filesystem if separate. Test real ENOSPC/EDQUOT failures on a disposable bounded filesystem. Never auto-delete repositories, force-prune objects, or clear audit history to create space.

## 12 Audit log and operational events

Record who attempted what, on which repository or identity, when, and with what outcome. Capture API caller, asserted human where applicable, SSH key fingerprint/ID, repository ID, source address when available, policy revision, operation/session/request IDs, and bounded result details.

Required event families are identity/key creation and revocation, user enable/disable, token administration, membership changes, authority snapshot application/rejection, emergency denies, repository creation/lifecycle changes, quota changes, Git operation admission/denial/completion, actual successful ref updates, import/export activity, storage blocks, maintenance, and recovery actions.

For pushes, distinguish requested ref changes from confirmed successful changes. Store ref name, old object ID, and new object ID, not file contents or commit messages. Bound event size and support multiple event rows for a large but allowed ref update set. A successful SSH authentication is not proof that a push succeeded; a zero process exit alone is not a substitute for recording actual accepted refs.

Commit metadata changes and their audit events in the same SQL transaction. Persist Git-operation intent before launching work and receive intent before allowing updates. Hooks report successful updates, and the wrapper records process completion. If the process dies between Git changes and audit completion, reconcile against recorded intent and current refs while blocking conflicting writes. Mark genuinely ambiguous outcomes as `unknown` or `reconciled`, not invented success. The log is not transactionally inseparable from Git's ref store.

If durable audit intent cannot be recorded, deny new mutations and new Git sessions rather than silently operating without a trail. Already committed Git changes cannot be undone because a later event insert fails. Surface that as an operational fault and reconcile it.

Never log bearer tokens, private keys, raw authorization headers, full submitted key text, credential-bearing source URLs, Git object contents, unbounded client commands, or unfiltered stderr. Redact before logging and before storing operation errors. Treat names and error strings as untrusted output to prevent log injection.

Audit records are append-only through the application API. They are not tamper-proof against a host administrator or a compromised database owner. Do not add a cryptographic ledger or external logging platform in v1. Keep audit records indefinitely initially, measure their growth, rotate ordinary diagnostic logs with size caps, and offer paginated audit export. Any later audit-retention policy is a separate explicit decision, not silent cleanup.

## 13 Import and export without lock-in

### Supported data boundary

Preserve complete reachable commit history for all selected branches and tags, exact object IDs, annotated tags, and default-branch metadata. Do not flatten repositories into working-tree ZIP files. The initial supported namespace is `refs/heads/*` and `refs/tags/*`; inventory other refs and report exclusions explicitly. GitLab merge-request/internal refs and old application metadata are not automatically migrated.

Native `git clone --mirror` captures more than ordinary branches and tags, including other advertised ref namespaces. Use it as an operator staging tool where helpful, then intentionally select supported refs for import rather than assuming every mirrored ref belongs in the new service. [Git mirror cloning](https://git-scm.com/docs/git-clone#Documentation/git-clone.txt---mirror).

Do not copy an existing `.git` directory wholesale into service storage. Imports must not bring executable hooks, unsafe config, alternates, symlinks, credential helpers, or remote credentials. Do not recursively fetch submodules. Preserve `.gitmodules` as repository content and report external dependencies for a later explicit decision. LFS pointers are ordinary Git blobs; without an LFS service they do not magically contain the large-file data.

### Import workflow

1. An operator obtains a mirror or self-contained Git bundle using their existing authorized source access. Source fetching happens outside the service's public API.
2. The CLI registers a controlled staged artifact and manifest, producing an opaque upload ID. Reject arbitrary URLs and arbitrary host paths in API input. This removes a general SSRF/file-read surface rather than adding a complex URL allowlist.
3. Create a new inaccessible repository in staging. Imports into an existing nonempty live repository are out of scope for v1; never overwrite it implicitly.
4. Validate the bundle/ref manifest and reject missing prerequisites, unsupported object formats, shallow/incomplete history, unsupported refs, prohibited large blobs, and any discovered LFS requirement needing a separate decision.
5. Transfer supported refs into a freshly initialized bare repository through controlled native Git commands. Rebuild configuration and `HEAD` from validated service metadata.
6. Run integrity and policy checks, compare the complete branch/tag name-to-object-ID map with the source manifest, and measure usage including loose objects.
7. Publish using the same atomic provisioning protocol. Attach only explicitly configured current permissions; do not import old GitLab collaborators.

If a large repository needs a higher import allowance, record it on that operation, retain the hard global storage boundary, and audit the exception. A failed import stays inaccessible and retryable; cleanup targets only that operation's staging directory.

### Export workflow

Offer two practical paths: ordinary SSH mirror cloning by an authorized reader, and a private API/CLI export artifact for portability. An artifact consists of a self-contained Git bundle plus a small JSON manifest containing repository identity/name, object format, default branch, included ref map, lifecycle state, creation time, and checksums. Permission metadata may be listed for review but must never be auto-applied on import. Do not include management tokens or private SSH host keys.

Take a coordinated stable snapshot of refs and prevent conflicting writes during artifact generation in this small v1. Generate to a temporary file, verify it, write the manifest, then atomically publish the completed artifact. Handle empty repositories with an explicit empty-repository manifest rather than a failing bundle command. Recheck authorization on download, use opaque artifact IDs, and clean up only expired temporary exports not in use.

Git bundles support offline transfer of refs and objects, and verification can detect missing prerequisites. Use self-contained bundles for the import/export contract; do not require an earlier export to restore one. [Git bundles](https://git-scm.com/docs/git-bundle).

### Migration rehearsal and eventual cutover

First rehearse an empty repository, an ordinary repository with branches and annotated tags, and the largest repository. Verify exact supported refs, full reachable history, default branch, fresh clone, a test push to an explicitly disposable branch, permissions, archive/restore, and export/reimport round trips.

For all 66 projects, produce a per-repository result with source, destination, refs compared, integrity result, size, exclusions, and outstanding issues. Preserve source repositories unchanged. A real cutover later needs explicit authorization, a write freeze or final-delta procedure, verified destination parity, and deliberately changed client remotes. Avoid dual-write divergence. Do not change production remotes, disable GitLab, or delete sources as part of building or rehearsing this service.

## 14 Optional CodePilot Hub integration

### One writer for membership policy

Every authority scope is either locally managed or Hub-managed. In standalone mode, the Git service's admin API is the membership authority. In Hub mode, Hub is the sole normal writer of membership and managed-user enabled state for the assigned scope; the service stores the applied enforcement snapshot.

Do not merge independently edited ACLs from both systems. Local grant endpoints must reject changes to Hub-managed membership fields. Service admins retain a **deny-only** emergency override and an explicit authority-transfer procedure. Local SSH key registration/revocation and service safety settings remain service-owned unless a later design explicitly transfers them.

Hub role mappings must be derived from the actual application authorization model. Never map an unrecognized role to writer. Use stable external IDs, not email matching. Associate Hub projects with immutable service repository IDs through a uniqueness-constrained mapping; deleting a Hub row must not silently hard-delete Git storage.

### Versioned snapshot contract

For this small installation, a complete snapshot per authority scope is simpler than a distributed event-replay engine. Include the full managed identity status and repository membership set for that scope. Apply validation, removals, additions, version update, and audit event atomically.

```json
{
  "source_id": "codepilot-hub",
  "epoch": "<operator-established-authority-epoch>",
  "sequence": 42,
  "users": [
    {"external_id": "<hub-user-id>", "enabled": true}
  ],
  "repositories": [
    {
      "repository_id": "<service-repository-uuid>",
      "memberships": [
        {"external_user_id": "<hub-user-id>", "role": "writer"}
      ]
    }
  ]
}
```

Require a complete declared scope so omission means removal only within that scope. Reject unknown repository ownership, unresolved identities, duplicate memberships, and invalid roles before applying anything. Define managed identities explicitly; omission of a previously managed identity disables it for that authority rather than silently leaving stale grants.

The service accepts only the configured source/epoch and a greater sequence. A duplicate sequence with the same canonical payload digest is an idempotent success; a different digest is a conflict. Older sequences are rejected. Since snapshots are complete, skipped sequence numbers can be accepted deliberately; this is not safe for partial deltas. Epoch changes require a service-admin authority-transfer operation and must never reset automatically after a Hub restart.

In Hub, commit the intended change and durable delivery work together, using the application's actual transaction/job facilities. Send immediately, retry with bounded backoff, and reconcile a full snapshot periodically. The UI must distinguish pending from applied changes, especially revocations. Show the last applied revision, timestamp, error, and active-session enforcement status.

### Outages and recovery

Proposed availability policy: continue using the last committed service snapshot if Hub is down; do not expire all access merely because Rails is unavailable. Surface stale synchronization as degraded integration health, not Git-service unavailability. This deliberately means a revocation still queued only in Hub is **not yet enforced**. Never tell the operator otherwise.

Emergency local denies allow an operator to block a user/key/repository without Hub. Snapshot replay cannot clear those denies. Clearing them requires an explicit audited local action. If Hub is abandoned, an operator can deliberately transfer the scope back to local authority, preserve the current snapshot, and invalidate the old integration's authority/epoch. Hub cannot become the only way to recover administrative access.

A first Hub UI needs only repository status/clone URL, membership status, SSH key management, archive/restore actions, storage status, audit view, and integration errors where appropriate. Do not build a code browser or duplicate the service's policy logic in Rails.

## 15 Deployment and operating procedures

### Proposed configuration shape

```toml
[service]
data_root = "/var/lib/gitsvc"
management_socket = "/run/gitsvc/management.sock"
public_ssh_host = "git.example.com"
public_ssh_port = 2222

[limits]
default_repository_bytes = 5368709120
max_blob_bytes = 104857600
max_receive_pack_bytes = 536870912
max_concurrent_receives = 1
max_concurrent_uploads = 4
max_expensive_jobs = 1
minimum_free_bytes = 5368709120
minimum_free_percent = 15
receive_timeout_seconds = 900

[artifacts]
export_expiry_hours = 24

[hub]
enabled = false
stale_warning_seconds = 300
```

Keep credentials out of the ordinary config file and repository. Configuration validation should reject contradictory limits, unsafe relative data roots, public management binds without explicit secure configuration, and nonexistent Git executables. Log effective nonsecret settings at startup.

Package as a small OCI image or a versioned Linux binary with systemd units, following the actual host's conventions. A single isolated deployment containing the Rust process and OpenSSH is acceptable; do not require orchestration infrastructure. Persist repositories, control data, and SSH host keys outside the ephemeral image. Host keys must survive a normal restart or image upgrade.

A starting shared-host budget might be two CPU cores, 2 GiB memory, a bounded PID count, and one expensive job at a time, but these are unvalidated proposals. Rehearse the largest repository within limits before promising they are sufficient. Set limits explicitly: Docker does not impose CPU or memory limits merely because the service is containerized. [Docker resource constraints](https://docs.docker.com/engine/containers/resource_constraints/).

Do not mount the Docker socket, the host root, Hub's application directory, or unrelated secrets. Use a read-only runtime filesystem where practical and writable mounts only for defined data/runtime paths. Grant only the privileges the selected OpenSSH packaging needs; do not use a privileged container. Keep normal Git workers unprivileged.

### Health and maintenance

Liveness answers whether the daemon is running. Readiness verifies schema compatibility, policy readability, writable audit/control storage, expected repository mount identity, working internal sockets, and safe command-admission capability. Expose Git read availability, Git write availability, low-storage status, failed operations, active sessions, and Hub sync age separately. A stale Hub integration does not make healthy standalone Git access fail readiness.

Useful metrics are repository bytes, free bytes/inodes, reserved temporary bytes, active/queued Git operations, admission rejections by reason, operation durations, export/staging bytes, audit growth, and last maintenance/check timestamps. Structured logs and a CLI status command are sufficient initially; do not require a monitoring platform.

Run controlled maintenance under the same repository locks and capacity admission as other writes. Disable opportunistic background GC from user-facing operations. Schedule conservative repacking only when justified and when temporary headroom exists; do not run aggressive GC or immediate pruning by default. Git documents corruption risks from pruning concurrently with writers, so exclusive coordination matters. [Git maintenance cautions](https://git-scm.com/docs/git-gc#_notes).

Run integrity checks after imports and when diagnosing errors, with scheduled checks sized to the actual workload if useful. An integrity check is validation, not repair or disaster recovery. Classify expected dangling-object observations separately from missing/corrupt reachable objects. [Git integrity checking](https://git-scm.com/docs/git-fsck).

Write short runbooks for installation/bootstrap, user/key changes, emergency revoke, archive/restore, quota increase, low disk, interrupted import, stuck session, audit failure, upgrade, and relocation. Relocation is an explicitly initiated offline maintenance operation: drain work, stop writers, checkpoint/close SQLite cleanly, transfer the complete persistent state including host keys, verify ownership and integrity, then switch the endpoint only when authorized. Do not casually copy a live SQLite database file alone or describe relocation as an automatic backup feature.

## 16 Focused verification plan

Prefer a small set of strong integration tests using actual Git and OpenSSH over hundreds of mocks. Use disposable repositories, disposable keys, and a disposable bounded filesystem. No production keys or repositories are needed.

1. **SSH safety:** valid clone/push; wrong key; duplicate key; disabled user; revoked key; no interactive shell, PTY, SCP/SFTP, forwarding, extra commands, traversal, malicious quoting, environment overrides, or unsafe imports. Test an existing multiplexed SSH connection after revocation.
2. **Permission matrix:** reader, writer, repository admin, service admin, no membership, archived/deleted repository, and emergency deny. Confirm denied callers cannot enumerate private repository metadata.
3. **Git fidelity:** empty repository, multiple branches, annotated/lightweight tags, force-push, deletion, default-branch change, and a fresh clone. Confirm protocol stderr/stdout separation.
4. **Lifecycle races:** archive/delete during a push and clone; restore with revoked membership; retry the same request; concurrent stale ETags; daemon restart during each transition.
5. **Provisioning recovery:** terminate before initialization, before rename, after rename, and before final SQL commit. Verify one repository and one durable operation, never a half-visible or overwritten destination.
6. **Storage:** oversized blob, oversized pack, repeated rejected pushes, quota exceeded, loose objects, temporary reservations, export headroom, low inodes, real ENOSPC/EDQUOT, and process timeout/OOM. Verify no unrelated data cleanup.
7. **Audit:** correct actor and actual successful refs; denied operations; no secrets; audit-store failure; crash between ref update and completion event; honest unknown/reconciled status.
8. **Import/export:** exact branch/tag object-ID parity and full-history round trip; empty repository; malicious metadata; unsupported refs; incomplete bundle; LFS-pointer detection; largest-source rehearsal under chosen resource limits.
9. **Hub contract if implemented:** Hub offline while clone/push work, pending revocation, duplicate/out-of-order/conflicting snapshots, omitted members, epoch reset rejection, emergency deny survival, and explicit return to local authority.
10. **Deployment:** restart retains data and host keys; management API unreachable publicly; Git account cannot write control data; shutdown drains/cancels children; recovery CLI refuses concurrent unsafe access.

Run formatting, linting, unit tests for parsers/state transitions, and the focused integration suite against the final code. Report passed, failed, and not-run checks separately. Record installed Git/OpenSSH/SQLite versions and reproducible test commands. Test the exact deployment configuration, not just a local library function.

## 17 Delivery phases and acceptance criteria

### Phase 0 Inspect and settle the small design

Deliver the findings note, chosen dependency/runtime versions, target repository layout, threat-boundary notes, and a short decision record for API transport, storage boundary, and authority ownership. Resolve any unavailable disk-isolation capability before shared-host deployment. Do not start by building a Rails UI.

**Accepted when:** the next steps are grounded in an inspected environment, proposed defaults are distinguishable from user requirements, and no hidden GitLab replacement scope has appeared.

### Phase 1 Standalone secure Git access

Implement schema, local CLI bootstrap, private authenticated API, users/personal keys, simple memberships, atomic repository creation, OpenSSH dispatcher, native Git execution, fixed hooks, and basic audit intents/outcomes. Deliver a working local disposable demonstration.

**Accepted when:** an allowed writer can push, a reader can clone but not push, a nonmember is denied, arbitrary SSH commands are rejected, and stopping Hub has no effect because Hub is not involved.

### Phase 2 Recovery and operational safeguards

Implement archive/soft delete/restore, session-aware revocation, idempotency/version checks, storage admission and hard-boundary deployment configuration, crash reconciliation, bounded jobs, health/status, and complete audit behavior. Add the focused failure tests and runbooks.

**Accepted when:** archive is read-only, deleted repositories are inaccessible yet recoverable without disk moves, restores do not revive revoked access, no purge exists, and real disk/process/crash failures leave an explainable recoverable state.

### Phase 3 Portability and migration rehearsal

Implement controlled bundle import/export and ref manifests, validation, large-repository allowances, and operation progress. Rehearse representative repositories; prepare the all-project migration report only if source read access and that work are authorized.

**Accepted when:** supported refs and reachable history survive export/import exactly, the largest repository fits the deployment envelope or has a clear sizing adjustment, and source GitLab projects remain unchanged.

### Phase 4 Optional Hub adapter

Inspect the actual Rails models and implement stable mappings, the single-writer snapshot contract, durable delivery/reconciliation, pending/applied UI status, and minimal management actions. This phase should not modify the Git data path.

**Accepted when:** Rails outages do not stop Git, sync lag and unenforced revocations are visible, stale snapshots cannot restore access, and an operator can deny access or recover administration independently of Hub.

### Separate release authorization

The implementation deliverable is code, tests, deployment definitions, API documentation, and runbooks. A later authorized release may install it and rehearse on the target host. Production migration and endpoint changes require their own explicit go-ahead. Do not equate a finished implementation with authorization to deploy or retire GitLab.

## 18 Starting prompt for the implementation agent

> Build the standalone Rust Git service described in this plan, beginning with inspection and the secure standalone core. Read the target checkout's AGENTS.md, relevant .agents/skills, and test/build instructions first. Identify the intended repository and deployment environment before editing. Sean is a Rails expert using CodePilot Hub, described as Rails 8.1 Preflight, but its actual models have not been inspected. Do not invent those models or make Rails a synchronous dependency of Git.
>
> Use native Git and OpenSSH, not custom protocol implementations. V1 includes SSH-only private repositories, personal SSH keys, reader/writer/repository-admin permissions, independent service administration, archive and soft-delete recovery, audit logging, storage safeguards, and portable import/export. Skip backups and deploy keys explicitly. Also skip CI, issues, merge requests, code browsing, registry, LFS service, branch protection, webhooks, replication, and broad platform work.
>
> Treat this document's numerical settings and component choices as proposed defaults to validate, not facts about the host. Preserve the core invariants: immutable disk IDs; no client command evaluated by a shell; unique key identity; private authenticated management; service-owned enforcement state; single-writer Hub membership authority if integrated; explicit revocation/session semantics; no automatic permanent purge; no unsafe import URLs or copied hooks/config; and no promise that application quota checks are a hard disk boundary.
>
> Implement in the phases above, with focused real-Git/OpenSSH tests and crash/disk-failure checks. Keep the design small and explain any necessary deviation. The earlier inventory was 66 GitLab projects, about 3.23 GB total Git data, largest about 1.2 GB, effectively no LFS, and no packed blobs over 100 MiB; loose objects were not checked. Do not migrate obsolete GitLab metadata or assume that inventory is complete.
>
> Only take actions authorized by the task that gives you this prompt. This plan itself does not authorize deployment, production cutover, source deletion, DNS changes, credential creation, or changing client remotes. Finish with implemented capabilities, exact verification results, known limitations, and the next authorized step. If opening a PR is authorized, make it a draft unless instructed otherwise.

## 19 Technical references

The linked official documentation was checked while preparing this plan. Implementation must also check the actual installed versions. Architecture, defaults, API shape, and failure semantics above are proposed design decisions, not claims that these tools provide the whole service automatically.

- [OpenSSH server configuration](https://man.openbsd.org/sshd_config) and [authorized key restrictions](https://man.openbsd.org/sshd.8).
- [Git receive-pack](https://git-scm.com/docs/git-receive-pack), [hooks](https://git-scm.com/docs/githooks), and [configuration](https://git-scm.com/docs/git-config).
- [Git clone](https://git-scm.com/docs/git-clone), [bundle](https://git-scm.com/docs/git-bundle), and [integrity checking](https://git-scm.com/docs/git-fsck).
- [Git object statistics](https://git-scm.com/docs/git-count-objects) and [garbage collection](https://git-scm.com/docs/git-gc).
- [SQLite WAL](https://www.sqlite.org/wal.html) and [PRAGMA reference](https://www.sqlite.org/pragma.html).
- [Docker CPU and memory resource constraints](https://docs.docker.com/engine/containers/resource_constraints/).
