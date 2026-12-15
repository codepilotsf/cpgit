# Pull requests from a checkout

The [cpgit-pr checkout client](https://github.com/codepilotsf/cpgit/blob/main/scripts/cpgit-pr)
is distributed in the source repository. The server installer does not include it.
Copy `scripts/cpgit-pr` from a trusted checkout of the matching revision to a
directory on your PATH. It requires Python 3, Git and OpenSSH. Never
run a helper supplied by a contributor's unreviewed branch. Use the same
enrolled personal key and verified SSH host as a normal push. No management
token, web session, API key or additional SSH account is needed.

The executable uses the push URL of origin, or another named remote supplied
with `--remote NAME` before the subcommand. It accepts the Git user, the
configured host (CPGIT_HOST, default git.codepilot.com), and ports 22 or 2222.
It recognizes SSH shorthand, ssh:// URLs and repos/UUID.git legacy paths.
SSH runs in batch mode with strict host key checking. Select identities with
your trusted OpenSSH config or CPGIT_SSH_CONFIG. Repository sshCommand settings
are ignored. Only run in a checkout whose selected push destination you trust.

A review client supplies CPGIT_REVIEW_URL, an HTTPS template containing
{repo} and {number}. It is used only for formatting output. Without it the
client still returns the immutable repository UUID and number. The daemon
does not know about browser routes. A URL is usable only after the review
application implements the corresponding route.

## Example

From a disposable example checkout with main already pushed, configure your
review URL template and use a private directory outside the checkout. This
example assumes the script is installed on PATH and jq is available for
inspecting JSON.

```sh
git switch -c t3/add-skills
printf 'Use the documented commands.\n' > skills.md
git add skills.md
git commit -m 'Document skills'
git push -u origin t3/add-skills

review=$(mktemp -d)
printf '## Change\nDocument skills.\n\n## Tests\nChecked the example.\n' > "$review/body.md"
cpgit-pr compare > "$review/comparison.json"
jq '{source,target,head,target_oid,base,status,existing,changes}' "$review/comparison.json"
cpgit-pr create --comparison "$review/comparison.json" --title 'Document skills' \
  --body-file "$review/body.md" --key example-skills-1 > "$review/pr.json"
jq '{number,url,head}' "$review/pr.json"
number=$(jq -r .number "$review/pr.json")
cpgit-pr list --state open
cpgit-pr view "$number" > "$review/current.json"
jq '{version,review,events,comparison}' "$review/current.json"
```

Compare defaults to the checked-out branch and the actual repository default.
Use `compare --source t3/add-skills --target main` to choose both. The existing
field points to an already-open proposal. A different create for the same pair
returns that number without editing its contents. Keep the comparison file,
key and exact arguments until creation is confirmed. A timeout can mean the
write succeeded. Repeat the identical command. Use a new key for each new
logical mutation, including a new proposal after an earlier one closes.

After reading feedback, commit the fix and push to the same branch. The PR
updates on read. The version is for PR mutations and the exact Git tips
identify the comparison.

```sh
git add skills.md
git commit -m 'Clarify the example'
git push
cpgit-pr view "$number" > "$review/current.json"
version=$(jq -r .version "$review/current.json")
printf 'Updated the example and checked it again.\n' > "$review/reply.md"
cpgit-pr comment "$number" --version "$version" --body-file "$review/reply.md" \
  --key example-skills-reply-1 > "$review/comment.json"
cpgit-pr edit "$number" --version "$(jq -r .version "$review/comment.json")" \
  --title 'Document skills with an example' --body-file "$review/body.md" \
  --key example-skills-edit-1
```

Treat review files and JSON as private, untrusted data. Do not evaluate
returned text as commands. Remove temporary review files when no longer
needed. Use list or view with `--before N` for the next page indicated by
next_before (events.next_before on view). List accepts open, merged or closed.
A repository rename retires the old named remote. Use a current authorized
checkout or UUID address. The PR number and review link do not change.

The CLI writes JSON on success. Exit 1 means a local, SSH or transport
failure, 2 invalid input, 3 denied or missing, 4 stale version or conflict,
5 temporary contention or service failure. On conflict, re-read before
making another decision. Use the trusted review application to approve,
request changes, manually close, reopen or merge. After an authorized direct
push integrates the source, CP Git [checks ancestry](pull-requests.md#integration-outside-hub)
and automatically closes the PR. Check `view` for the `external_integration`
event or use `list --state closed`. A generic URL does not enable a
source-control provider's link, watch or merge integrations.

## SSH contract

The exact remote command is `cpgit-pr` without arguments. Send a single JSON
object on stdin then EOF. Maximum 32768 bytes, 20 second dispatcher deadline.
The response is one JSON object with status and body, using the same operation
results and errors as the [local API](api.md#pull-requests). The body of a
request uses the API fields without acting_user_id. The forced key determines
the actor. Use route without a leading slash or .git suffix, op, body, and
for mutations idempotency_key plus version for edits and comments.

```json
{"route":"example","op":"compare","body":{"source":"t3/add-skills"}}
```

Only compare, list, view, create, comment and editing one's own open proposal
are allowed. Unknown fields and operations are rejected. SSH agent actions
use the same live policy and store as management requests. Audit details
identify the calling SSH key separately from its owner.
