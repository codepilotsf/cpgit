# Local API and CLI

The daemon serves HTTP/1 JSON on three filesystem-protected Unix sockets. Only
`management.sock` exposes management routes; it requires the daemon UID and a
bearer token. This v1 has no TCP management listener. `lookup.sock` accepts only the
configured lookup UID, and `sessions.sock` accepts only the Git UID. The latter
two interfaces do not expose user creation, grants, tokens or arbitrary processes.

The CLI uses `gitsvc [--config FILE] api METHOD PATH --token-file FILE`. Add
`--body-file FILE` or `--json JSON` for a body, `--if-match N` for a row version,
and `--idempotency-key KEY` for operations that require it. Token files must be
regular, private, and owned by the operator. `status`, `stage`, `download`, `init`,
`install-hooks` and `recover` are separate commands; `--help` documents arguments.

## Routes

| Method / route | Body or behavior |
| --- | --- |
| `GET /v1/health/live` | Process liveness; peer UID still required, bearer token optional. |
| `GET /v1/health/ready` | Service-admin status; commits a bounded SQLite write probe and checks volume identity/control headroom. Storage safety is reported separately. |
| `POST /v1/users` | Service admin: `display_name`. Returns stable local ID/version. |
| `GET /v1/users?after=ID` | Service admin, up to 100 records. |
| `PATCH /v1/users/ID` | Service admin: optional `display_name`, `enabled`, `service_admin`; expected version required. Self-disable/demotion is rejected. |
| `POST /v1/users/ID/keys` | `label`, single-line `public_key`. Service admin or same user with `keys` scope. |
| `GET /v1/keys/ID` | Owner/admin: fingerprint, revocation and session-enforcement status; no submitted key text. |
| `POST /v1/keys/ID/revoke` | Permanent tombstone; response distinguishes policy commit from remaining affected sessions. |
| `POST /v1/tokens` | Admin: `user_id`, `scopes`, optional repository ID array `repositories`, optional Unix `expires_at`. Default expiry seven days. Secret returned once. |
| `POST /v1/tokens/ID/revoke` | Service admin. Bootstrap/recovery tokens have no automatic expiry. |
| `POST /v1/repositories` | Admin: `name`, optional `clone_name`, `default_branch`, `object_format` (`sha1`/`sha256`), `quota_bytes`; idempotency key required. |
| `GET /v1/repositories?after=ID&include_deleted=true` | Authorized metadata, at most 100 scanned records; follow `next_after` even if a filtered page is empty. |
| `GET /v1/repositories/ID` | Authorized metadata, lifecycle, admission barrier, quota/measurement, version, stable `clone_name` and `ssh_url`. |
| `PATCH /v1/repositories/ID` | Admin role: optional `name`, `clone_name`, `default_branch`; service admin only for `quota_bytes`. Expected version required. Default-branch changes return an operation and block admissions until coordinated. |
| `GET /v1/repositories/ID/memberships` | Repository/service admin. |
| `PUT /v1/repositories/ID/memberships` | Atomic `memberships: [{user_id, role}]` replacement; expected version. Roles: `reader`, `writer`, `admin`. No grant means deny. |
| `POST /v1/repositories/ID/archive` | Active → archived, drains writes. |
| `POST /v1/repositories/ID/unarchive` | Archived → active, rechecks storage. |
| `POST /v1/repositories/ID/delete` | Active/archived → deleted; no physical removal. |
| `POST /v1/repositories/ID/restore` | Deleted → archived; never restores old ACLs. |
| `POST /v1/repositories/ID/exports` | Repository/service admin; active or archived; returns operation. |
| `GET /v1/exports/OP/content?offset=N` | Authorized download: JSON containing manifest, base64 data, `next_offset`, `eof`. Each chunk is at most 512 KiB; permission is checked each time. |
| `POST /v1/uploads` | Admin/local CLI registration of an opaque `upload_id` and validated `manifest`; API never accepts a filesystem pathname or URL. |
| `POST /v1/imports` | Admin: registered `upload_id`, optional `clone_name`, `quota_bytes`; imports into a new repository only. |
| `GET /v1/operations/ID` | Authorized progress, status, bounded error code and artifact ID. |
| `POST /v1/repositories/ID/maintenance` | Service admin: `mode` = `check` or `repack`; coordinated explicit job. No aggressive GC or prune. |
| `POST /v1/emergency-denies` | Service admin: `target_type` (`user`, `key`, `repository`), `target_id`, `reason`. Deny only. |
| `POST /v1/emergency-denies/ID/clear` | Explicit audited removal of one deny. |
| `GET /v1/sessions` | Service admin: outstanding sessions, heartbeat age and current policy status; no capabilities. |
| `GET /v1/audit-events?after=N&repository_id=ID` | Up to 100 events; all events require service admin, filtered repository events require repository admin. |
| `GET /v1/storage` | Service-admin free bytes/inodes, safety floor, reservations and boundary assertion. Archived/deleted data remains allocated. |

Lifecycle requests require both an expected repository version and an idempotency
key. Create/import/export require idempotency keys. A retry with the same caller,
key, method, path, expected version and JSON returns the original response; a
different request conflicts. Keys remain through nonterminal operations and at
least seven days from creation. Token creation rejects idempotency keys so its
plaintext secret is never persisted in a replay record.

`admin` token scope works only for a service-admin identity. `read` and `manage`
scopes are intersected with the user's current repository role and optional
repository restrictions. `keys` permits the caller's own key management and cannot
be combined with repository restrictions for those actions. Machine tokens do not
provide a trusted-human assertion mechanism; that belongs to the future Hub adapter.

Unknown fields are rejected. Nonmembers get the same `404` for inaccessible and
unknown repository metadata. Typical statuses are `201` for creation, `202` for a
durable pending operation, `409` for conflict, `412` for stale version, `428` for a
missing expected version, `422` for invalid input, `429` for admission limits, and
`503` for safety/storage/validation faults. Error responses contain a request ID
and a bounded code, never Git stderr, SQL errors, tokens or filesystem paths.

All HTTP bodies are bounded to 16 MiB; internal/client response buffers to 32 MiB.
Ref updates are bounded by count and 1024-byte ref names; object analysis has
count, output, CPU and wall-clock limits. Export artifacts expire after 24 hours
without an authorized download chunk; a chunk refreshes that idle lease. This is
a conservative extension of the plan's completion-based expiry to protect long
downloads. Staging/import artifacts are retained for explicit operator inspection
and retry, not removed merely because they are old.

## Clone names and URLs

Create/import responses include `clone_name`; repository detail/list responses
also include `ssh_url`, for example `ssh://git@git.example.com/cpgit.git`.
The public SSH endpoint defaults to port 22. An explicitly configured different
port is included in the URL. This configuration advertises the endpoint; it does
not configure or move OpenSSH listeners.

`clone_name` accepts 1–80 lowercase ASCII letters, digits and hyphens, starting
and ending with a letter or digit. Supply the name without `/` or `.git`.
An invalid name returns 422; an explicitly requested reserved name returns 409.
If omitted, the service converts the display name to lowercase ASCII words joined
by hyphens, truncates the base to 64 characters, and uses `repository` when no ASCII
word remains. Collisions get `-2`, `-3`, etc. This also applies to new imports.

Repository admins may PATCH `clone_name` with the expected version for an active
or archived repository. The change immediately retires the previous named route;
it remains reserved to this repository and is never reassigned. A repository may
explicitly select its own retired name again. Deleted and failed repositories
retain their reservations. Changing `name` updates only the display name. The
immutable UUID remains the management identifier and storage identity. Both `/NAME.git` and the
legacy `/repos/UUID.git` SSH route resolve through current permissions and lifecycle
checks. Git's `git@HOST:NAME.git` shorthand also works; its colon separates the
host from the path and implies the default SSH port unless client configuration
overrides it.

Upgrading a version-1 database assigns names to all retained repositories in
`created_at,id` order, including archived/deleted/error records, and audits each
assignment. The migration is atomic and does not move storage, update remotes or
change grants. Inspect the returned names after upgrade rather than assuming a
particular duplicate display name won the unsuffixed route. Schema 3 adds active
route selection and retired-name reservations, preserving schema-2 names.

A service-admin bridge may supply `acting_user_id` on a name/clone-name PATCH.
This restricts that edit to the selected enabled user's current repository-admin
role and emergency-deny policy, checked in the mutation transaction. It cannot
accompany quota/branch changes and is rejected from non-service-admin callers.
Successful audit records identify the selected actor. A caller without this
context retains its own existing authorization.

## Portable artifacts

`gitsvc download OP DEST --token-file FILE` creates a new destination with `bundle`
and `manifest.json`, verifies the final checksum, and never overwrites an existing
directory. The v1 manifest records identity, display name, object format, default
branch, complete branch/tag map, lifecycle at export, creation time, bundle size
and SHA-256. It contains no credentials and no automatically applied ACLs.

`gitsvc stage BUNDLE MANIFEST --token-file FILE` copies operator-selected local
input into the controlled upload area and registers an opaque ID. Then send
`{"upload_id":"..."}` to `/v1/imports` with a new idempotency key. A manifest from
an empty export has no refs and a zero-byte bundle. Nonempty bundles must be
self-contained, pass native Git verification/fsck, and match the full manifest.
Unsupported refs, incomplete history, oversized blobs and reachable LFS pointers
fail validation. Source fetching, submodules and LFS data transfer are outside the
service. No import can target an existing live repository.
