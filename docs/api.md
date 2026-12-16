# Local API and CLI

The daemon serves HTTP/1 JSON on three native filesystem-protected Unix sockets. Only
`management.sock` exposes management routes; it requires the daemon UID and a
bearer token. This v1 has no TCP management listener. `lookup.sock` accepts only the
configured lookup UID, and `sessions.sock` accepts only the Git UID. The latter
two interfaces do not expose user creation, grants, tokens or arbitrary processes.
When explicitly configured, a fourth `web.sock` accepts only the separate web
UID and scoped browser sessions. It is not a TCP management listener or an
operator-token endpoint. See [browser management](web.md).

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
| `POST /v1/users` | Service admin: `display_name`, optional `email` for browser OTP enrollment. Returns stable local ID/version. |
| `GET /v1/users?after=ID` | Service admin, up to 100 records. |
| `PATCH /v1/users/ID` | Service admin: optional `display_name`, `enabled`, `service_admin`, `email`; expected version required. Self-disable/demotion is rejected. Email enrollment preserves the existing identity and revokes its browser sessions/codes. |
| `GET /v1/users/ID` | Service admin: user metadata, enrolled email and version. |
| `GET /v1/me` | Current caller ID, display name, effective service-admin status and user version. |
| `GET /v1/users/ID/keys?after=ID` | Owner/service admin: paginated labels, fingerprints and revocation state; no public-key text. |
| `POST /v1/users/ID/keys` | `label`, single-line `public_key`. Service admin or same user with `keys` scope. |
| `GET /v1/keys/ID` | Owner/admin: fingerprint, revocation and session-enforcement status; no submitted key text. |
| `POST /v1/keys/ID/revoke` | Permanent tombstone; response distinguishes policy commit from remaining affected sessions. |
| `POST /v1/tokens` | Admin: `user_id`, `scopes`, optional repository ID array `repositories`, optional Unix `expires_at`. Default expiry seven days. Secret returned once. |
| `POST /v1/tokens/ID/revoke` | Service admin. Bootstrap/recovery tokens have no automatic expiry. |
| `POST /v1/repositories` | Admin: `name`, optional `clone_name`, `default_branch`, `object_format` (`sha1`/`sha256`), `quota_bytes`; idempotency key required. |
| `GET /v1/repositories?after=ID&include_deleted=true` | Authorized metadata, at most 100 scanned records; follow `next_after` even if a filtered page is empty. |
| `GET /v1/repositories?acting_user_id=UUID&after=ID` | Service admin only. Adds private activity for the mapped regular user's readable repositories. The cursor is optional. |
| `GET /v1/repositories/ID` | Authorized metadata, lifecycle, admission barrier, quota/measurement, version, stable `clone_name` and `ssh_url`. |
| `PATCH /v1/repositories/ID` | Admin role: optional `name`, `clone_name`, `default_branch`; service admin only for `quota_bytes`. Expected version required. Default-branch changes return an operation and block admissions until coordinated. |
| `GET /v1/repositories/ID/memberships` | Repository/service admin. |
| `GET /v1/repositories/ID/member-candidates?after=ID` | Repository/service admin: paginated enabled IDs/display names, without email addresses. |
| `PUT /v1/repositories/ID/memberships` | Atomic `memberships: [{user_id, role}]` replacement; expected version. Roles: `reader`, `writer`, `admin`. No grant means deny. |
| `POST /v1/repositories/ID/archive` | Active → archived, drains writes. |
| `POST /v1/repositories/ID/unarchive` | Archived → active, rechecks storage. |
| `POST /v1/repositories/ID/delete` | Active/archived → deleted; no physical removal. |
| `POST /v1/repositories/ID/restore` | Deleted → archived; never restores old ACLs. Rejected after purge. |
| `POST /v1/repositories/ID/purge` | Service admin only: `confirm_name` equals the exact current display name; expected version and idempotency key required. Durable irreversible deletion. |
| `POST /v1/repositories/ID/exports` | Repository/service admin; active or archived; returns operation. Rejected after purge. |
| `GET /v1/exports/OP/content?offset=N` | Authorized download: JSON containing manifest, base64 data, `next_offset`, `eof`. Each chunk is at most 512 KiB; permission is checked each time. |
| `POST /v1/url-imports` | Service admin; `source_url`, `name`, optional `clone_name`, `username`, `token`; idempotency key required. Creates a durable URL import, returns 202. Token is transient. Requires isolated worker configuration. |
| `POST /v1/url-imports/OP/retry` | Service admin; optional fresh `username`, `token`; expected repository version and new idempotency key. Retries the same failed URL import, subject to current authority/purge fences. |
| `POST /v1/uploads` | Admin/local CLI registration of an opaque `upload_id` and validated `manifest`; API never accepts a filesystem pathname or URL. |
| `POST /v1/imports` | Admin: registered `upload_id`, optional `clone_name`, `quota_bytes`; imports into a new repository only. |
| `GET /v1/operations/ID` | Authorized progress, status, bounded error code and artifact ID. |
| `GET /v1/operations?after=ID` | Up to 100 scanned operations, filtered to current repository-admin/service-admin access; follow `next_after` through an empty filtered page. |
| `GET /v1/web-uploads?after=ID` | Service admin: that caller's retained browser uploads; excludes consumed inputs. |
| `POST /v1/repositories/ID/maintenance` | Service admin: `mode` = `check` or `repack`; coordinated explicit job. No aggressive GC or prune. |
| `POST /v1/emergency-denies` | Service admin: `target_type` (`user`, `key`, `repository`), `target_id`, `reason`. Deny only. |
| `POST /v1/emergency-denies/ID/clear` | Explicit audited removal of one deny. |
| `GET /v1/sessions` | Service admin: outstanding sessions, heartbeat age and current policy status; no capabilities. |
| `GET /v1/audit-events?after=N&repository_id=ID` | Up to 100 events; all events require service admin, filtered repository events require repository admin. |
| `GET /v1/storage` | Service-admin free bytes/inodes, safety floor, reservations, boundary assertion and `safe` flag. Diagnostics remain readable below the admission floor; write admission remains enforced. Archived/deleted data remains allocated. |

Lifecycle and purge requests require both an expected repository version and an
idempotency key. Create/import/export require idempotency keys. A retry with the
same caller, key, method, path, expected version and JSON returns the original
response; a different request conflicts. Keys remain through nonterminal
operations and at least seven days from creation, except purge replay records,
which are retained indefinitely as the minimal receipt for an irreversible
action. Replaying a purge key returns the stored `202` even if that operation has
since failed; callers must poll the operation rather than treat the replay as
success. Token creation rejects idempotency keys so its plaintext secret is never
persisted in a replay record. Permanent purge clears the contents of other
repository receipts. Their keys and digests remain for the retry window, so an
old create request returns 404 instead of creating another repository.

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

## Admission limits

A 429 response means the caller should wait before retrying. Keep the original
idempotency key. Successful replays consume no additional quota.

- A user can have 16 active SSH keys and register eight in a rolling hour.
  Revocation keeps the fingerprint reserved. A repository can reserve 32
  clone names in total and can switch back to any of its own retired names.
- The job queue admits 256 pending or running jobs, up to four per repository
  and 16 ordinary jobs per initiating user. Only one export can be outstanding
  per repository. The scheduler skips denied or blocked work and prefers
  another repository after each selection.
- Daily metadata budgets apply separately to management, replay receipts, Git
  sessions and ref intents, pull requests including automatic closures, and
  download audit rows. Each class allows 32 MiB per user and 128 MiB per
  repository in estimated costs, including fixed per-record allowances.
  Counters renew at UTC midnight and survive restarts. A rejected write rolls
  back its charge. Completion and recovery use the original admission.
  Emergency controls and purge have separate admission rules.
- Rejected management and SSH admissions record up to 1,024 denials per
  user per family per UTC day, subject to storage headroom. Excess requests
  remain denied. These limits do not expire existing audit history or bound
  total disk use across days. Monitor the policy volume and its hard quota.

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

## Permanent purge

`POST /v1/repositories/ID/purge` is restricted to a service-admin identity. The
body accepts exactly one field and rejects unknown fields:

```json
{"confirm_name":"Exact current display name"}
```

`If-Match` must contain the current repository version and `Idempotency-Key` is
required. A missing or stale version returns `428`/`412`; a name that does not
match the current display name exactly returns `409` with `name_mismatch`; an
already-purged repository returns `409` with `already_purged`; a provisioning
repository or an existing pending purge returns `409 conflict`. All of these
checks happen before the durable intent is written. Version and exact-name checks
run first, so a stale version on a purged repository returns `412`, not
`already_purged`.

A successful request returns `202` with `operation_id`, `status`,
`repository_id`, the new `version`, `previous_state`,
`new_writes_blocked: true`, and the remaining session count. Poll
`/v1/operations/ID`; `completed` means the bytes are gone. The operation changes
the repository to `purged` and sets `purged_at`; it is otherwise asynchronous and
durable.

Before deletion the operation sets an all-operation admission barrier, drains all
Git reads/writes and waits for running jobs on that repository. Queued sibling
jobs are cancelled in the intent transaction with an audited
`superseded_by_purge` result, so an export parked for storage cannot block purge.
Offline retries cannot revive those jobs behind the irreversible fence.
It holds the exclusive repository lock, then removes only the canonical
`repos/XX/UUID.git` tree plus export artifacts, staging directories, and consumed
uploads owned by that repository. Symlinks, unexpected hard links, files, or
unsafe ancestors fail the operation closed; the previous lifecycle label is kept
behind the barrier. That fence is durable: a sibling lifecycle job that finishes
or fails, a failed or partial purge, and a restart all keep reads, writes, exports,
downloads, metadata/membership edits, maintenance and lifecycle actions denied
until an explicit retry completes. New export content chunks are denied from the
committed intent, including after a failed attempt; a chunk already being read is
not drained and may fail or return a short body. A crash or restart resumes the
same durable intent idempotently. Concurrent sessions/jobs or a second purge
cannot bypass those checks.

Purge is not deferred by the non-destructive free-space/inode admission floor,
because it only releases storage and the floor would otherwise deadlock the
low-capacity case it exists for. The persistent-volume identity is still verified,
the exclusive repository lock is still taken, and an exemption is recorded in
audit.

The retained tombstone is the UUID row, display name, lifecycle `purged`, version,
`purged_at`, reserved clone-name routes, audit history, and the purge operation and
its idempotency record. No repository objects or working data remain. Purged
repositories are omitted from `/v1/repositories` (including
`include_deleted=true`); the detail route still returns the tombstone to an
authorized service administrator. Restore, exports, maintenance, metadata/membership edits, and
all named/UUID SSH access stay denied permanently. Reserved clone names are never
reassigned.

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

## Repository activity

Only the authenticated management API supports the optional inventory actor.
The service checks the same current membership, enabled status, denies and
lifecycle rules as a PR read, including a final check after native Git reads.
Other rows retain management metadata and omit `activity`.

Each available `activity` contains `open_prs`, `last_pr_at` (last update of any
PR or null), and `last_commit` (default branch subject, author name and
committer timestamp, or null for a missing branch). Times are Unix seconds.
The bounded page shares one comparison slot and a five-second deadline.
On contention or a failed read, affected rows omit activity and the response
sets `activity_error` to true. Never interpret missing activity as zero PRs.

## Pull requests

Use authenticated POST on `/v1/repositories/UUID/pulls/OP` with no query.
Reads also use POST so the actor and branch names stay out of URLs. A trusted
service-admin caller supplies `acting_user_id` in the JSON body from its
authenticated session. Never accept it from form fields. See the
[policy and recovery guide](pull-requests.md).

| OP | Additional fields | Result |
| --- | --- | --- |
| list | state (open, closed or merged), optional before | items, next_before, role, writable, default_branch |
| compare | source, optional target (defaults to repository default) | source, target, head, target_oid, base, status, changes, existing (open number or null) |
| view | number, optional before | PR, comparison, events page, review, blocked (empty if eligible), role, writable, own |
| create | source, target, head, target_oid, title, body | number, repository_id, head, version, existing flag |
| edit | number, title, body | mutation receipt |
| comment | number, body | mutation receipt |
| close | number | mutation receipt |
| reopen, approve, request_changes, merge | number, head, target_oid | mutation receipt, plus result commit for merge |

Lists and conversations return 20 newest first. Pass the non-null next_before
as before for the next page. Branches and titles are limited to 200 bytes,
Markdown bodies to 8192. Treat all returned text as untrusted. Check
`changes.unavailable` and `changes.more_commits`. Preserve literal patch text.
Send the exact pair from compare or view. Mutations require Idempotency-Key
and, except for create, a quoted If-Match with the PR version. Keys are scoped
to the actor. Receipts remain until permanent purge. The same key with different
input conflicts. A separate create for an open pair returns the existing number.
A retry after a timeout must use the same payload, version and key. Re-read
after 409 or 412 before asking for a new decision. A 404 includes denied access,
429 indicates contention and 503 includes safety or storage failures.

## Essentials additions

`GET /v1/operations?status=pending|running|completed|failed` filters before the
existing bounded pagination and permission checks. Omit status for all states.
`GET /v1/health/ready` retains the storage diagnostic report even below admission
floors; `ready`/`write_available` become false there, while `read_available`
distinguishes service-wide read admission from shutdown (repository policy and
barriers still apply). A JSON `ready=false` requires callers to inspect the body;
HTTP 200 supplies the diagnostic response, not a readiness success assertion.

The peer-UID-restricted web socket adds `POST /browse` with a browser `session`,
`repository` UUID and optional `branch`, repository-relative `path`, directory
`after`, `branches_after` and `commit_page`. This is an internal GUI transport,
not a public management endpoint or an operator-token route. The daemon checks
current permissions before/after native queries. See [bounds and rendering](status-and-browsing.md).
Offline `backup create|verify|restore` operates independently of HTTP; see
[archive contents and recovery](backup-recovery.md).

## HTTPS URL import

See [URL import](url-import.md) for the public-address/TLS/redirect policy,
temporary credentials, worker deployment and retained-data semantics. A URL
operation returns safe `source_url` metadata only to service admins. Never place
source tokens in CLI `--json` arguments: use a private mode-0600 `--body-file`
for operator requests and remove that operator-owned credential input when done.
Browser forms send credentials only in the protected POST body. An accepted
request is pending until its operation actually completes.
