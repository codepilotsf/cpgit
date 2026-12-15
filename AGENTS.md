# cpgit implementation guidance

Read `README.md`, `docs/security.md`, `docs/verification.md`, and the preserved
`git-service-build-plan.md` before changing the service. The owner approved the
standalone plan and its proposed defaults. Hub integration lives in its separate
repository and communicates through the restricted management bridge.

- Use native Git and OpenSSH. Do not introduce a Git protocol implementation,
  embedded SSH server, deploy keys or a general job platform. Reuse the existing
  optional GUI and offline backup commands.
- Preserve immutable repository paths, key-fingerprint tombstones, current-policy
  checks, trusted fixed hooks, private authenticated management and audited intents.
  A process exit is not proof of a successful push; record actual refs.
- Archive/delete retain bytes. Restore is archived, with current permissions.
  The owner-authorized exception is the explicit service-admin permanent purge:
  expected version, stable idempotency key, exact typed display name, durable
  draining/deletion, and UUID/name/route tombstones. It is never automatic,
  never a storage-pressure remedy, and never prunes Git objects for space.
  Do not add any other data-deletion path.
- Application quotas/reservations are not a hard disk boundary. Validate the actual
  target volume/project quota and distinct OS identities before deployment.
- Do not deploy, create production credentials, migrate source data, change DNS or
  client remotes, or publish a release without separate owner authorization.
- Run focused checks while developing. Final code changes require `mise exec --
  bash scripts/check`; refresh `cargo audit` for dependency changes. Rootless test
  coverage and missing target-host checks must remain distinguished in reporting.
- Preserve unrelated work. Ask one focused question at a time only for unresolved
  direction, a conflict, a material problem or missing required information.

Use only the runtime-discovered global Impeccable installation if a future UI task
needs it; do not install or copy it into this repository.

## Development repository

Use [codepilotsf/cpgit](https://github.com/codepilotsf/cpgit) on GitHub for
all development. Base branches on `origin/main` and open pull requests there.
The former GitLab repository and the copy hosted on CP Git are historical
snapshots. Do not push to them or configure mirroring.

Keep site-specific operational records, credentials and personal or customer
data out of this public repository. Use disposable fixtures for verification.
Never run failure tests or rehearsal installers against an active service.
