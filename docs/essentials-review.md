# Lightweight essentials: reconciliation and GUI security review

## Baseline and integration

The essentials branch began at `d81cb86`. The existing console is committed on
`t3/server-gui-direction` (`651af53`, followed by `9f08ed8`); those commits were
fast-forwarded here. The other worktree's unfinished public website was left
untouched. The existing Rust/Axum console, email OTP, private web bridge,
installer, approved design and tests are reused; no parallel GUI or auth store
was introduced. This brief explicitly expands the older plan's exclusions to
allow offline instance recovery and bounded read-only browsing. Other exclusions
remain: no branch protection, CI, PRs/issues, web editing, LFS or new daemon.

Already implemented: users/personal keys, current reader/writer/repository-admin
policy, separate service administration, key tombstones/revocation, lifecycle and
purge safeguards, portable bundle import/export, audit, durable jobs, quotas,
readiness/storage/session endpoints, GUI management/status lists and OTP.

Added: offline complete-instance recovery archives/runbook, explicit previous
browser-session revocation on reauthentication, HTTPS HSTS, a combined status view
with operation filters and recovery pointers, and bounded native Git browsing.

## Security findings and evidence

This is a source review plus disposable tests, not a claim of production
vulnerabilities or acceptance of a live deployment.

- **Credential boundary:** the separate web UID has no operator token, SQLite,
  SMTP secret or repository access. A peer-UID-checked Unix endpoint accepts
  browser sessions and rechecks policy in the daemon. Operator-token creation
  and bridge impersonation remain forbidden. No new public operator API.
- **Authorization:** every web page first validates its session. Backend requests
  independently resolve current user enabled/version/deny state and repository
  role. Repository admins cannot create service admins, inspect other users'
  keys or permanently purge. Browsing additionally denies deleted/purged or
  all-barrier repositories, even for a service admin. Revocation is checked
  again after native queries, with the policy mutex released during Git work.
- **Authentication:** administrator-enrolled email identities, no passwords or
  signup. Existing codes are single-use, expire after ten minutes, allow five
  guesses, and have per-account and service-wide rate limits. Codes/sessions are
  stored as hashes; SMTP requires verified TLS outside loopback development.
  Login returns the same response for absent/disabled/throttled accounts.
- **Sessions:** random credentials rotate after authentication; a successful
  reauthentication now revokes the previous session cookie in the same SQL
  transaction. New sessions expire after 30 days. Logout, account version/email
  edits, disable and emergency denies invalidate access. Disaster recovery
  invalidates restored sessions/codes. Production cookies remain host-only
  `__Host-`, Secure, HttpOnly, SameSite=Lax, Path=/, with Max-Age. Development
  exceptions require explicit loopback HTTP. HTTPS responses now include HSTS
  without extending it to other subdomains.
- **CSRF/origin:** mutation POSTs require exact configured Host and Origin plus
  session-derived CSRF. Login uses a separate random cookie/form nonce. The
  private backend independently checks mutation CSRF. Forwarded headers cannot
  choose origin or authority. Duplicate form fields/cookies fail closed.
- **Content and secrets:** Single-use invitations carry a private token in a
  fragment that the browser removes before preview. The HTTP request target,
  local storage and audit records contain no tokens. Responses use
  no-store caching, restrictive CSP and escaped policy values. Native errors
  are mapped to bounded error codes, without filesystem paths/native stderr.
  CommonMark output omits raw HTML and passes through maintained Ammonia HTML
  sanitization; active tags, styles/IDs and images are excluded. Relative
  Markdown links are percent-decoded and normalized only into same-repository,
  same-branch browse URLs; safe HTTP(S) links remain supported by the sanitizer.
  Other schemes, protocol-relative, absolute and root-escaping links lose their
  `href`. Link destinations, titles and total rewritten link output have fixed
  size and total budgets so repeated references and long paths cannot amplify
  the response. File source/raw views are HTML-escaped and commit diffs are
  escaped per line. No repository assets are fetched, scripts executed, symbolic
  links followed or submodules expanded.
- **Consequential actions:** typed-name confirmation, original row version,
  stable idempotency, backend service-admin checks and durable draining remain.
  HTTP 202 and replay are shown as an operation to poll, never completion.
  Failed purge retains its fence and explicit retry; no automatic removal path.

`cargo test --locked` covers OTP replay/guess limits/expiry, audit failure, wrong
peer UID, session rotation/logout/version invalidation, CSRF, production cookie
attributes/origin policy and malicious Markdown. `tests/web.py` covers actual
email sign-in, unauthenticated/cross-user access, repository/service-admin
separation, direct-backend access checks, stale edits, wrong purge name/version,
revoked content reads, native bundle flows and browsing. Existing real SSH/CLI,
policy and purge tests remain in the required final check.

## Local operator account recovery

Recover the **existing** identity; do not create a replacement user or expose a
web reset endpoint. With a working mode-0600 operator token, use local
`gitsvc api GET /v1/users` to find its ID/version, then PATCH its email as in
[web operations](web.md#add-the-gui-to-an-existing-service). This revokes sessions
and pending codes. Check private SMTP configuration/delivery and request a fresh
code. No password hashing is needed because there are no passwords.

If the operator credential or admin status is lost: block new Git logins, stop
web/daemon/listener/workers (including shared-port session scopes), then run the
existing `recover --workers-stopped restore-admin USER_UUID` and/or
`bootstrap-token` as the daemon UID. An emergency deny requires its separate
explicit `clear-deny`; do not silently clear one during account recovery. Store
the new token privately, revoke old credentials deliberately, reenroll the email
with a current version, verify readiness, and resume access. Recovery actions are
audited. See [offline recovery](operations.md#offline-recovery-commands).

## Limits and deployment acceptance

All repositories still share the Git OS account. Keep native Git/OpenSSH patched
and preserve VM/container isolation, distinct identities, fixed trusted hooks,
private sockets, hard storage boundaries and worker cgroups. This work adds no
per-repository isolation architecture or deployment authorization.

Local tests use one OS identity and loopback HTTP/SMTP/OpenSSH. They do not prove
production UID separation, public HTTPS/certificate issuance/renewal, SMTP relay
access, quota enforcement or recovery on a second physical host. Verify those on
a separately authorized replacement/target. Backup consistency requires the
operator's maintenance window and complete external-secret inventory. No backup
scheduler, remote-store integration, alert service or recovery guarantee is
provided by the status page.

## Primary references

- [SQLite consistent backup and VACUUM INTO](https://www.sqlite.org/backup.html)
- [Git bundle scope](https://git-scm.com/docs/git-bundle)
- [OWASP sessions](https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html)
- [OWASP CSRF](https://cheatsheetseries.owasp.org/cheatsheets/Cross-Site_Request_Forgery_Prevention_Cheat_Sheet.html)
- [CommonMark parser](https://docs.rs/pulldown-cmark/) and [HTML sanitizer](https://docs.rs/ammonia/)
