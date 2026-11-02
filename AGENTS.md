# cpgit implementation guidance

Read `README.md`, `docs/security.md`, `docs/verification.md`, and the preserved
`git-service-build-plan.md` before changing the service. The owner approved the
standalone plan and its proposed defaults. Hub integration is a separate phase.

- Use native Git and OpenSSH. Do not introduce a Git protocol implementation,
  embedded SSH server, web GUI, backups, deploy keys or a general job platform.
- Preserve immutable repository paths, key-fingerprint tombstones, current-policy
  checks, trusted fixed hooks, private authenticated management and audited intents.
  A process exit is not proof of a successful push; record actual refs.
- Archive/delete retain bytes. Restore is archived, with current permissions.
  There is no permanent purge. Never delete data or prune objects to free space.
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
