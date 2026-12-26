# Issues, pull requests and labels

The tracker is GitHub Issues on `astrovm/PkgDeck`. Discussions are off.
The repository has no issue template, no PR template and no contributing
guide. Everything below was read from the tracker with `gh`.
A convention that is observed but not written down is marked "observed".

## Issues

| Kind | Opened by | Rule |
| --- | --- | --- |
| **Missed mutants** | The weekly [Mutants workflow](../../.github/workflows/mutants.yml) | `scripts/mutants-post.sh` finds the open issue by this exact title and adds comments. It opens a new one only when none is open. Do not rename it and do not open a second one. A PR that covers the gaps closes it (observed, PR #450). |
| **Dependency Dashboard** | Renovate | Issue #223. Renovate owns its text. |
| Feature or task | Maintainer | Observed format: a title that states the outcome, then `## Goal` and `## Done when` with a checklist. Some add `## Validation`. |

- Search before you file. Include closed issues:
  `gh issue list -R astrovm/PkgDeck --state all --search "<words>"`.
- The duplicate policy is unknown. No issue uses the `duplicate` label.
- The convention for dependency links between issues is unknown.
- Who may file, close or reopen issues is unknown.

## Pull requests

Verified in the branch ruleset "Protect default branch":

- Squash merge only, with linear history. No force push to `main`.
- `CI / Required` must pass. No approving review is required.

Observed in the last 12 merged PRs:

- Titles use Conventional Commits with an optional scope, such as
  `fix(ui): ...` or `ci: ...`. The one exception is the automated Homebrew
  formula PR. The squash merge makes the title the commit subject on
  `main`. Nothing enforces the format.
- Branch names use `<type>/<topic>`, such as `fix/tiger-button-contrast`.
- Bodies have a `## Done when` section with a checklist of what was
  verified.

Branch names that change CI behavior (inspected in
[ci.yml](../../.github/workflows/ci.yml)):

- `release/homebrew-*` with only recipe changes runs only the Homebrew tests.
- A PR that changes only `docs/` or `*.md` files runs no tests. See
  [testing](testing.md#passes-that-do-not-exercise-the-behavior).

When a PR changes Rust code and a mutant is missed, the Mutants workflow
keeps one comment on the PR with the list. It does not block the merge.
For releases, see [publish a release](../distribution.md#publish-a-release).

## Labels

The repository does not triage with labels. No label marks a state, and no
labels are exclusive. Do not create labels.

| Label | Use found |
| --- | --- |
| `enhancement` | 1 issue |
| `dependencies`, `rust` | 3 PRs each, none recent |
| `accessibility`, `bug`, `documentation`, `duplicate`, `good first issue`, `help wanted`, `invalid`, `question`, `wontfix` | None |

Who may change labels is unknown. Recent Renovate PRs have no labels.
