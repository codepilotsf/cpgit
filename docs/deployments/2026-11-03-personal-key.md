# Personal SSH key enrollment, 3 November 2026

The owner subsequently selected `cpgit` as the first live copy and received
repository-admin membership there; see [the live import record](2026-11-03-cpgit-import.md).
The enrollment checks below describe the initial identity before that grant.

The owner explicitly approved registering their existing GitLab SSH key,
`sean@Seans-MacBook-Air.local`, for personal access to `git.codepilot.com:2222`.
The public key was retrieved from the authenticated `sean-schertell` GitLab
account (key ID 28), and its Ed25519 fingerprint was checked before enrollment:

```text
SHA256:6rvB7PR6k48XH7JE1e2D06dg4gDpHw/GQ1I08j5h0nQ
```

The authenticated local management API created the enabled `Sean Schertell` user
`c94936e2-45e5-4b96-b6a9-16b69c5aa12c`, then registered key
`f1858c75-90b0-4d92-a5d8-853af7929006` under that identity. Both actions are audited.
This regular personal identity has no service-admin role and no repository grants.
The existing local operator identity/credential remains separate.

The matching public-key file was already present on the development host. Native
OpenSSH used its existing identity to perform a signed external login, with the
server host key pinned to the identity verified during public activation. No
private key was printed, transferred or committed. Authentication succeeded and
returned the expected message that interactive shells are disabled.

Additional external checks confirmed that the same key cannot run `id`, log in as
root on port 2222 or access an ungranted repository. The service key metadata shows
the expected fingerprint and no revocation; policy confirms the user is enabled
and has no repository memberships. See [the check report](2026-11-03-personal-key.json).

The owner can check authentication from their machine with:

```sh
ssh -T -p 2222 git@git.codepilot.com
```

For the first connection, the server's Ed25519 fingerprint is
`SHA256:C2f3kxwmA813mCFBPjugOwEqNcQr0f/CUO48wxRJuWs`.
Successful authentication alone does not grant repository access. An authenticated
clone/push requires a deliberately provisioned/imported live repository and an
explicit repository membership; that is the next scope decision.

The root-only enrollment record is `/etc/gitsvc/sean-personal-key.json`. It retains
the selected source key ID, fingerprint and resulting local identity/key IDs.
The GitLab key and its permissions were not changed. No live repository was
provisioned/imported and no client remote was changed during enrollment.
