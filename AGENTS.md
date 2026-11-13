# cpgit implementation guidance

Read `README.md`, `docs/security.md`, `docs/verification.md`, and the preserved
`git-service-build-plan.md` before changing the service. The owner approved the
standalone plan and its proposed defaults. Hub integration lives in its separate
repository and communicates through the restricted management bridge.

- Use native Git and OpenSSH. Do not introduce a Git protocol implementation,
  embedded SSH server, web GUI, backups, deploy keys or a general job platform.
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

## Authorized target context

`git.codepilot.com` is the owner-supplied droplet. After the isolated rehearsal,
the owner explicitly authorized public Git SSH on port 2222, then the named-URL
upgrade and shared Git/administrative SSH on port 22. Both listeners are active;
port 2222 remains for existing UUID URLs. Git-only Match rules preserve the
administrative policy. Management stays Unix-socket-only. Do not run the disposable
deployment/failure tests or rehearsal installer against this activated service.
The approved memory-rehearsal source was `sean-schertell/codepilot-website`. The owner
explicitly excluded `codepilot/zia-mapper`; do not copy it again or add an import
exception for it. Read `docs/rehearsals/2026-11-03-droplet.md` before target work.
Read `docs/deployments/2026-11-03-public-activation.md` for the original activation
and `docs/deployments/2026-11-04-friendly-urls.md` for current target state, shared
PAM/session limits, deployed Hub version and rollback constraints. Hub owner and
current repository admins can edit display/clone names; an old named address
retires on rename, while UUID access and immutable storage remain. Do not restore
aliases or change that ownership policy without owner direction.
The owner approved enrolling the existing GitLab key `sean@Seans-MacBook-Air.local`
for the regular `Sean Schertell` identity; signed external SSH authentication is
verified. See `docs/deployments/2026-11-03-personal-key.md` before identity changes.
The owner selected `cpgit` as the first live copy, with GitLab and existing remotes
preserved. It is active at immutable ID `cbf31b3e-15b7-401c-8eb9-fc35779cc785`,
and Sean has repository-admin membership. Read
`docs/deployments/2026-11-03-cpgit-import.md` before further target work.
The owner subsequently chose to keep development of `cpgit` on GitLab during early
development and use other projects for ongoing CP Git testing. Keep this checkout's
GitLab `origin` and upstream unchanged; deliver normal cpgit development commits to
GitLab only. Retain the existing CP Git copy as the previously verified snapshot;
do not keep pushing development changes to it or delete it without direction.
The owner selected `sean-schertell/gestalt-haus` for ongoing CP Git testing and
authorized resolving its unpublished commits. Original Kirin and GitLab main now
match the CP Git test copy at `db221dfd07c81a985923d8279a34d152eafed77c`.
Use `/home/sean/Projects/gestalt-haus-cpgit-test` for CP Git testing; its origin is
repository `a58fbd38-9fa8-442b-b9cf-162ef69bb1cb` on port 2222. Sean has
repository-admin membership. The original `/home/sean/Projects/gestalt-haus`
checkout retains its GitLab origin. Read `docs/deployments/2026-11-03-gestalt-haus-test.md`.
Other imports, production cutover and existing-client remote changes remain
pending owner direction. Do not install automatic mirroring or deploy the website.
Never print the private operator token.
