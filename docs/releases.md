# Releases

Every branch that matters publishes its own build, with a version computed from its commits,
never typed. CI makes the tags and the releases itself: no tag is pushed by hand. It follows
Flottille's (KristenJestin/flottille, `docs/releases.md`).

| Branch | Channel | Version (example) | Published as |
|---|---|---|---|
| `main` | stable | `0.2.0` | release `v0.2.0`, latest |
| `dev` | beta | `0.2.0-beta.12` | pre-release `v0.2.0-beta.12`, the last ten of a version kept |
| `stable/X.Y` | rc (no channel of `install.sh` offers it: `--version`) | `0.2.1-rc.1`, then `0.2.1` | a pre-release per push; its release on a tag, latest when above the latest (see "Stable lines") |
| `next/X.Y` | next (no channel of `install.sh` offers it: `--version`) | `0.3.0-next.7` | a pre-release per push and per merge of `dev` (see "The next version") |
| `feat/*`, `fix/*` | alpha | `0.2.0-alpha.feat-12-search.4` | a pre-release per push to its pull request, once that run's `verify` and `window` passed, all deleted with the branch |

Nothing is published anywhere but GitHub's releases of the repository. A published version is
never replaced, its tag never moved nor its files changed: each build is its own release, an
alpha's too.

Each line has a pre-release name of its own: `-beta.N` is `dev`'s alone, `-rc.N` a stable
line's (a release candidate), `-next.N` the next version's. The beta channel reads `-beta.`
releases only, so a line's build never takes it over, and two lines never publish the same
version. `rature --version` says the line's own channel, `rc` or `next`.

## Branches

| Branch | What it is |
|---|---|
| `main` | the latest stable released |
| `stable/X.Y` | the fix line of a released `X.Y` (see "Stable lines") |
| `dev` | the default and integration branch, the next version |
| `next/X.Y` | the version after `dev`'s, started early (see "The next version") |
| `feat/<n>-<topic>`, `fix/<n>-<topic>` | an issue, from the branch its pull request targets; no push run of its own: its pull request's run judges it and publishes its alphas |

Branches start from `origin/dev` and reach it by squash of a pull request, the only way into
`dev`. `main` only gets releases, and stays an ancestor of `dev`. `stable/*` takes pull requests
only, merged by squash; `next/*` too, but for the merges forward of `dev`.

## First publication

GitHub runs a branch's `delete` workflow, and lets a workflow be started by hand, from the
default branch's own files only. This is done: `dev`, which has both, is the default branch. With a
default branch that has neither, `alpha-cleanup.yml` would not run when a branch is deleted, so its
alphas would stay, and `release.yml` could not be started. So a repository published for the first
time follows this order:

1. Push `dev`.
2. Make `dev` the default branch on GitHub (the repository's settings, "Default branch").
3. Only then push or delete `feat/` and `fix/` branches.

## Releasing

A release does not squash nor merge: **`main` moves forward to a commit of `dev`** (a
fast-forward), and is then that very commit.

- **The pull request `dev → main` is opened for review**, and never merged with the button. The
  `release` workflow (`.github/workflows/release.yml`) closes it: started by hand
  (`gh workflow run release.yml --ref dev`, or "Run workflow" from `dev`), with the commit of
  `dev` to release as its input, a full SHA or `dev` for its head (the default). Once `main` is
  the pull request's head, GitHub shows it merged.
- **What it checks**: it runs from `dev` only; its input `branch` is `dev` (the default) or a
  stable line `stable/X.Y`, never `next/*`; the commit is a full SHA or that branch's name; the
  commit is on that branch; for `dev`, `main` is its ancestor. Then it moves `main` through
  GitHub's API, not forced, so GitHub refuses anything but a fast-forward. Any of these refused,
  nothing moves and the run fails, saying why. Its job runs no code of any branch: no checkout, no
  git, only `gh`, the inputs reaching its script through its environment only.
- **Then the stable build**: a ref moved with the workflow's own token starts no `push` run, so
  the `release` workflow starts `ci.yml` on `main` itself. Run again when `main` is already the
  commit, it moves nothing and builds again, which publishes nothing already published.
- **`main` is not verified twice.** The commit released is a commit of `dev`, whose own push run
  verified it already: on `main`, the job `verified-on-dev` asks GitHub's API, with a token that
  can only read, for a run of `ci.yml` on that very commit, pushed to `dev`, that succeeded (a run
  succeeds only when its `verify` passed). Found, `verify` is skipped on `main`. Not found (no such
  run, a failed one, an error of the API), `verify` runs on `main` itself. `publish` runs only
  when `verify` passed in the run, or was skipped because that run on `dev` was found: never on a
  commit no `verify` passed on. `window` always runs, on the binary to publish, and must pass too.
- **A stable line's commit** (`gh workflow run release.yml --ref dev -f branch=stable/0.2 -f
  commit=stable/0.2`, or a full SHA of the line) **is tagged, and `main` does not move**. The
  version is the one of that commit's release candidate, which CI published on its push once its
  `verify` passed (`v0.2.1-rc.1` releases `0.2.1`): a commit without one is refused, and so is a
  commit that is the candidate of two versions. The workflow makes the annotated tag `v0.2.1` on
  it, its message naming the line (`stable/0.2`), through GitHub's API (a ref made, never one
  moved: a tag of that name on another commit is refused), then starts `ci.yml` on the tag, which
  builds and publishes it (see "What CI does"). Run again when the tag is there on that commit, it
  makes nothing and starts the build again. On the tag, `verified-on-dev` asks for the successful
  push run of that commit on its line.
- **The tag `vX.Y.Z` is put on the released commit**, the same on `main` and on `dev`.
- **The stable version is the one `dev` already had**: its beta's without the pre-release
  (`0.2.0-beta.12` releases `0.2.0`). Its changelog lists the commits of `dev` since the previous
  stable tag.
- A push to `main` that is not a commit of `dev` publishes nothing and fails its run. So does a
  run on a tag `vX.Y.Z` whose commit is not on `stable/X.Y`, or has no release candidate of
  `X.Y.Z` (`-rc.N`).
- **A commit of `next/*` is never released**: it is not a commit of `dev`, which `next/X.Y`
  reaches by a squash only.

## The version

`tools/version.sh stable|beta|alpha [--branch <name>] [--at <commit>]`, for HEAD and its branch
by default:

- **It counts from the last release**: the highest stable tag `vX.Y.Z`, compared as versions,
  but the releases of the stable lines (below), from its own commit on. Pre-release tags do not
  count. Without a stable tag, from `0.0.0` and
  the first commit. When nothing was committed since, the commit is the release's own: every
  channel exits 3, printing nothing, and CI publishes nothing (a beta or an alpha of it would be
  the next version, on the commit already released).
- **The next version** follows the Angular commits counted, merges left out: `feat` bumps the
  minor, `fix` and `perf` the patch, a `!` after the type or a `BREAKING CHANGE:` footer the
  major; nothing that bumps is the next patch. **Before 1.0, everything bumps one level less**: a
  breaking change the minor, a `feat` the patch.
- **`Release-As: X.Y.Z`**, a footer of a commit since the last release, sets the next version
  when it is above the computed one (equal changes nothing; with several, the highest wins). A
  value below it, or not `X.Y.Z`, makes `tools/version.sh` exit 1 naming the commit, and so fails
  the build. The squash that brought CI into `dev` ends with `Release-As: 0.1.0`: the first
  release is `0.1.0`.
- **Above every stable line.** A version of `dev` (and of its branches) is never at or below a
  release a stable line made: when it would be, it is the next minor above the highest of them,
  so a `v0.2.1` made on `stable/0.2` never makes `dev` compute `0.2.x`. A stable line's releases
  are told from `dev`'s by their tag, annotated and naming the line (`release.yml` makes it so);
  `dev`'s are the lightweight tags `publish` makes.
- **On a stable line `stable/X.Y`**, it counts from the highest `vX.Y.*` tag of the line's own
  history (the one it started from, or its latest release), and only the patch moves, whatever
  the commits say: `X.Y.(P+1)-rc.N`, then `X.Y.(P+1)`. The patch is also above every `vX.Y.*`
  tag out of its history (a `v0.2.1` that `dev` released makes the line `0.2.2`), so a line never
  takes a version `dev` released. `Release-As` is refused there (exit 1, naming the commit). A
  branch named `stable/X.Y` with no `vX.Y.*` tag in its history is refused (exit 1). **A line with
  no commit since its tag publishes nothing**: just cut, or right after its release, every
  channel exits 3, and CI's push run skips. A branch named otherwise (`stable/0.2.1`) is no
  line, and computes as `dev`.
- **First parents only**: the commits counted, the types that bump and the changelog follow the
  build's own line, a merge being one commit of it.
- **The beta and alpha numbers** count those commits: each squash into `dev` makes the next beta,
  and the first one after a release is `-beta.1`.
- **On `next/X.Y`** the beta is `X.Y.0-next.N`, `N` counted as for `dev` (the line's first
  parents since the last release, a merge of `dev` being one). `X.Y.0` is compared with the
  version computed as for `dev` on the line's own commits, since `next` is always above `dev`:
  above it, the build is published; **equal to it, every channel exits 3**, the reason on the
  standard error, and CI publishes nothing, its run passing with that reason in its log and its
  summary; below it, it is refused (exit 1) and the build fails. A branch named otherwise (`next/0.2.1`, `next/00.2`) is no line, and computes as `dev`.
  Once `dev` is released, `N` counts from that release and drops below the numbers already
  published, which then publish nothing: that lasts only until `next/X.Y` is merged into `dev` and
  deleted, right after the release. The rule "above `dev`" reads the line's own first parents,
  `dev`'s commits merged forward left out: a breaking change of `dev` made after the line started
  is not seen there.
- **An alpha names its branch**: each byte of the name but ASCII letters, digits and dashes is a
  dash, `feat/12-search` giving `alpha.feat-12-search.<n>`. CI and its cleanup follow that one
  rule; `feat/a_b` and `feat/a-b` share their alphas. A force-push numbers its alpha by the
  commits it holds: with fewer than before, the number is lower, and `install.sh`, taking the
  highest, installs a former alpha above it. When that version is already published (as many
  commits as before, or as few as an earlier push), nothing is published: the release stays the
  former commit's until a push gives a version not yet published.

`tools/changelog.sh [--at <rev>] [--branch <name>] | <range>` lists the Angular commits since
the last release (of the line, with `--branch stable/X.Y`), grouped (breaking changes, features,
fixes, performance, other), `- **<scope>**: <subject>`, in the commits' own language.

`tools/commit-message.sh <file>` checks one message, its first line not a comment (a pull
request's title); `tools/commit-message.sh --range <a..b|sha> [<rev-list argument>...]` every
commit `git rev-list` gives. The rule is AGENTS.md's ("Commits"): `<type>(<scope>): <subject>`, a
type of its list, a scope of its closed list always (read from its `- Scopes:` line: a new scope
is added there in the same pull request), `!` for a breaking change, the subject starting
lowercase, ending without a period, 72 characters at most. Git's own `Merge …` and `Revert …`
pass. Only new commits are checked: the history before it stays as it is. As in Flottille, the
length counts the ` (#n)` GitHub adds to a squash's subject on `dev`, so a title within six
characters of the limit makes the push run of `dev` fail its `commit-messages` (and `main` then
runs `verify` itself): keep titles a little shorter.

`Cargo.toml` keeps its own version. CI gives the computed one to the build
(`RATURE_BUILD_VERSION` and `RATURE_BUILD_CHANNEL`, read by `build.rs`).
`rature --version` says the version, the channel and the commit:
`rature 0.2.0-beta.12 (beta, 3f2a9c1d7b44)`; a build of `stable/X.Y` says `rc`
(`rature 0.2.1-rc.1 (rc, 3f2a9c1d7b44)`), one of `next/X.Y` says `next`
(`rature 0.3.0-next.7 (next, 3f2a9c1d7b44)`), a line's release `stable`. A build CI did not make is `local`:
`rature 0.1.0 (local, 3f2a9c1d7b44)`.

## What CI does

`.github/workflows/ci.yml` runs on every pull request, on a push to `main`, `dev`, `stable/*`
and `next/*`, and by hand (the `release`, `forward` and `backport` workflows start it). **A push
to a `feat/**` or `fix/**` branch runs nothing**: its pull request's run is its run, so that a
commit is judged once. A newer push cancels the older runs of its ref. On `dev`, `main`,
`stable/*`, `next/*` and a line's release tag, whose runs publish, a run that started is never
cancelled, but one still waiting is, by GitHub, when a newer one is queued: its commit gets no
build, and the newer run publishes the tip.

### What CI checks

- **`commit-messages`**: on a pull request, its commits and its title (which its squash takes
  as its subject) by `tools/commit-message.sh`; on a push to `dev`, `stable/*` or `next/*`, the
  commits pushed (`before..after`). The first push of a branch, which has no `before`, checks the
  commits it holds that no other branch of the repository holds, rather than the whole history,
  two of whose earliest subjects start with a capital. Not on `main`, nor on a pull request into
  it, nor on a run started by hand or by a workflow: what they build was judged on its push. On a
  pull request from a `forward/*` branch and on a push to `next/*`, the commits `dev` holds are
  left out: they were judged on their own pull requests, and their squash's ` (#n)` may pass the
  limit. On the pull request that brings this repository's own `next/X.Y` into `dev`, the title
  alone is checked: its commits were judged on their way into `next/X.Y`, and its squash alone
  enters `dev`. A fork's branch of that name has its commits checked as any other.
- **`verify`**, the required check: `cargo fmt --check`, `cargo clippy --all-targets --locked --
  -D warnings` and `cargo test --locked`, on Rust 1.95, then an HTML page rendered by Servo without
  a window (`crates/gpui-servo/examples/headless.rs`). No test opens a window. **A pull request
  runs the same `verify` as a push, the whole test suite**: Rature is one crate, with the HTML
  view's beside it, which `clippy --all-targets` compiles whole already, tests included, so running only the tests a pull request
  touches would save the tests' run, not their build. Flottille's selection of tests
  (`.github/scripts/pr-tests.sh`) serves its many crates and test binaries, which Rature has not.
  A pull request reads the caches the pushes write and writes none (`save-if`): its own would be
  read by it alone and evict theirs from the repository's 10 GB.
- **`window`**, once `build` packaged a binary: that binary's window on an HTML file, in a nested
  headless Weston, clicked, typed in, turned to its source and back by `r` and by the bar's
  button, then quit with exit code 0 (`tools/html-window.py`). Then each tool that
  opens a window is run beside a socket that stands for a desktop's X display, which it must leave as
  it is, and again with user namespaces turned off, when it must start nothing
  (`tools/test-nested.py`). The screenshots and what the tools wrote are the run's `window` artifact, for 3 days. `publish` waits for it: when it fails, nothing is published.
- **`verified-on-dev`**, on `main` and on a line's release tag only (see "Releasing"): `verify` is
  skipped there when the same commit's push run on `dev` (or on `stable/X.Y`, for its tag)
  succeeded.

### The caches

Servo is most of a cold build, and costs little once cached. Measured on `next/0.3`, compilation
and the tests' run only, before `verify` was built without debug info:

| | `verify` | `build` |
|---|---|---|
| cold | about 14 min | about 20 min |
| warm | 1 min 40 s to 3 min 45 s | 1 min 30 s to 2 min |

The same build takes up to 1.5 times longer from one run to another, and the wait for a free
runner comes on top.

- **What keeps a build warm is the cache's survival.** GitHub keeps 10 GB of caches for the whole
  repository and evicts the least recently read past them. Each line (`dev`, `stable/*`, `next/*`)
  has two, `verify`'s and `build`'s, that no other line reads but `dev`'s, the default branch's.
  A line whose caches are gone compiles Servo again on every pull request until its next push.
- **`verify` is built without debug info** (`CARGO_PROFILE_DEV_DEBUG: 0`), which makes its cache
  less than half as large, and quicker to restore. The binaries published are built by `build`,
  which this does not touch.
- **A change of `Cargo.lock` does not build Servo again**: `rust-cache` starts from the line's
  last cache and compiles what changed, and what depends on it. A new Rust version, or a new
  `prefix-key`, starts from nothing.
- To see them: `gh cache list --limit 100`.

### When apt's mirror is slow

`verify`, `build` and `window` install their system packages from Ubuntu's mirrors on each run, through
`tools/apt-install.sh`. The runner's first mirror, its cloud's own (`azure.archive.ubuntu.com` on
Azure), is slow at times. When the download from it fails or takes more than 2 minutes, the script says so in a warning, takes that
mirror off the runner's list and goes on from the next one (`archive.ubuntu.com`), for 5 minutes at
most. The packages are not kept from one run to the next: each run installs the archive's current
ones. In `window`, the checks have 20 minutes of their own, whatever the packages took.

When the other mirrors fail too, the job fails with an error that names them, before anything of
Rature is checked, and nothing is published. Then:

- **on a release**, start `release.yml` again on the same commit (`gh workflow run release.yml --ref
  dev -f commit=<full SHA>`, with `-f branch=stable/X.Y` for a line): `main` or the tag, already
  there, does not move, and the build starts again (see "Releasing"). Give the SHA, not `dev`, which may
  have moved on since;
- **on any other run**, run its failed jobs again (`gh run rerun <run> --failed`).

### What CI publishes

On a push to `dev`, `stable/*` or `next/*`, on `main` or a line's release tag when the `release`
workflow starts it, and on `next/X.Y` when `forward.yml` does, `ci.yml` runs two jobs beside its
checks. **A pull request from a branch of this repository named `feat/…` or `fix/…` runs them
too**, for its alpha, on the pull request's **head** commit and branch, not on the merge commit
GitHub makes for the tests (`alpha` decides it: a fork's token cannot write, and a branch of
another name, `ci/…` or `backport/…`, has no alpha). As in Flottille, the alpha is built from
the head while the run's `verify` judged GitHub's merge of it with the base, so an alpha whose
base moved since is not exactly the code verified.

- **`build`**: with a token that can only read, on Ubuntu 22.04, old enough a C library
  (glibc 2.35) that the binary runs on current Arch and Debian stable. It computes the channel
  (`main` stable, `dev` beta, `stable/*` rc, `next/*` next, a pull request's branch alpha, a
  line's release tag stable) and the version, builds with `cargo build --release --locked`,
  packages with `tools/package.sh` and writes the notes: the version, the channel, the commit,
  the install line (on `stable/X.Y`, `next/X.Y` and a line's release, of that very version, with
  `--version`), the window's system libraries and the changelog. A branch whose name holds
  another character than ASCII letters, digits and `._/-` fails the run, and nothing is
  published: the name goes as it is into the notes and the API's addresses. On a line's release
  tag `vX.Y.Z`, it checks that the commit is on `stable/X.Y` and holds a release candidate of
  `X.Y.Z`, and its changelog lists the line's commits since the line's previous tag.
- **`publish`**, the only job that writes, once `build` and `window` passed, and `verify` passed in the
  run, or was skipped because `verified-on-dev` found the commit's successful push run: **never on
  a commit no `verify` passed on**; for an alpha, the pull request's own `verify`. It runs no code of
  the repository, no git, only `gh`. It reads the branch's tip (or the tag's commit) again first:
  a branch that moved or was deleted publishes nothing. A version already published stays as it
  is; a draft left by a failed upload is made again. `main`'s release is marked latest; **a line's
  release is marked latest when its version is above the release marked latest** (the newest
  line's fix reaches the stable channel), never when below (an older line's would take the channel
  back); when the API does not say which is latest, nothing is published and the run fails: run
  it again. Every other build is a pre-release, never latest.

`.github/workflows/alpha-cleanup.yml` deletes a branch's alphas, with their tags, when the branch
is deleted. `.github/workflows/forward.yml` merges `dev` into `next/*` (see "The next version").

**The betas are pruned**: one is published per squash into `dev`.
`.github/workflows/beta-cleanup.yml`, a workflow of its own, keeps the **last ten betas of each
version** (`vX.Y.Z-beta.N`, by `N`) and deletes the older, each with its tag (`gh release delete
--cleanup-tag`). It is never a job of `ci.yml`: a failure (a deletion the settings refuse) or a
cancellation there would fail the push run of `dev` that `verified-on-dev` reads. It runs every six
hours and by hand, and **deletes at most thirty betas per run, two seconds apart** (each is two
writes, and GitHub's secondary rate limit refuses a burst), so a pile drains over a few runs. It
holds the token that deletes releases and nothing else (no checkout, no action, nothing of a
branch), and names the pre-releases whose tag is `v<X.Y.Z>-beta.<N>` and no other: **a release, a
release candidate, a next build or an alpha is never deleted by it**. A version is counted from
the commits, not from the tags, so pruning moves no number.

## Stable lines

- **`stable/X.Y` is made from the tag `vX.Y.0` (or the latest `vX.Y.*`) only when a fix must
  reach a released `X.Y`**: `git push origin vX.Y.0^{commit}:refs/heads/stable/X.Y`, by the
  maintainer. The tag must hold this `ci.yml`: a line runs its own commit's workflows, and an
  older `ci.yml` builds a line's push as an alpha and no tag at all. Only the latest line is
  meant to be kept: it is deleted when `X.(Y+1).0` is released. The machinery counts several
  lines at once right; the policy is what keeps one.
- **It receives only backports of fixes already merged into `dev`**: nothing reaches a line
  that is not in `dev`. Its versions and its release: "The version" and "Releasing" above.
- **A backport by label.** A pull request into `dev` labelled `backport X.Y`, once merged, is
  brought by `.github/workflows/backport.yml`, started by the push of its squash to `dev`, which
  finds the pull request of that commit and reads its labels; a label added after the merge is
  brought by starting it by hand, `gh workflow run backport.yml --ref dev -f pr=<number>`. It does
  not use `pull_request_target`, which would run with a write token on a pull request's event, and
  which GitHub blocks in a public repository unless an Actions policy allows it. It makes the
  cherry-pick of the squash (`-x`: its message ends with where it was picked from) on
  `backport/<pr>-X.Y` from `stable/X.Y`, and a pull request into the line, titled as the one it
  brings, merged by squash. A pull request opened with the workflow's token starts no run of its
  own, so the workflow starts `ci.yml` on the branch, whose `verify` and `commit-messages` are the
  checks of the pull request's head. When the pick does not apply, a comment on the pull request
  merged says so, and nothing is opened. Run again after a failure, it finishes what was left: a
  branch made whose pull request was not is given it, and the work branch
  `backport-work/<pr>-X.Y` of a run cut short is deleted first. Its job holds a token that writes
  the repository and runs no code of any branch: no checkout, no git, the cherry-pick made through
  GitHub's API (a commit with the line's files on the squash's parent, the squash merged into it,
  the files that gives put on the line's tip), the pull request's number, squash, title and labels
  read from the API, never from the event.
- **A backport by hand**, when the pick does not apply: `git switch -c backport/<pr>-X.Y
  origin/stable/X.Y`, `git cherry-pick -x <squash>`, the conflicts solved, `git push -u origin
  backport/<pr>-X.Y`, and a pull request into `stable/X.Y`, titled as the one it brings, merged by
  squash.
- **Releasing the line**: once the pull request is merged and the push run of `stable/X.Y`
  published its `-rc.N` (its `verify` passed), `gh workflow run release.yml --ref dev -f
  branch=stable/X.Y -f commit=stable/X.Y` (see "Releasing").

## The next version

- **`next/X.Y` is made from `dev` only when the maintainer starts the version after `dev`'s
  early.** It receives the pull requests aimed at that version (squash, the same CI) **and every
  commit of `dev`**, merged forward by `.github/workflows/forward.yml` after each push to `dev`:
  a merge commit `dev → next/X.Y` (`chore(repo): merge dev into next/X.Y`), never a squash, made
  through GitHub's API (no checkout, no code of any branch), then `ci.yml` started on `next/X.Y`
  (a ref moved with the workflow's token starts no push run).
- **When `dev` does not merge**, the workflow makes the branch `forward/<dev's commit, 12
  characters>-X.Y` at `dev`'s commit and a pull request from it into `next/X.Y`, and says so in its
  run. The conflict is left to resolve there: on that branch, the merge of `dev`'s commit made with
  `next/X.Y` as its first parent (`git switch -C forward/… origin/next/X.Y`, `git merge <dev's
  commit>`, the conflicts solved, `git push origin HEAD:forward/…`, a push forward since the branch
  is at `dev`'s commit), then the pull request merged with a merge commit, never a squash.
  **While a pull request from a `forward/*` branch into `next/X.Y` is open**, a later push to
  `dev` merges nothing and opens nothing (`dev`'s later commits hold the conflict too): its run
  says so and waits for that merge; the push to `dev` after it brings them. Run again after a
  failure, a branch made whose pull request was not is given it.
- **Its builds** are the pre-releases `vX.Y.0-next.N` (see "The version"), never latest, their
  notes installing that very version (`--version`): no channel of `install.sh` offers them.
  Once `dev`'s version is released, a line whose `X.Y.0` is what `dev` computes next publishes
  nothing more: its runs pass, saying so, until it is merged into `dev` (below).
- **The `release` workflow never releases a commit of `next/*`.**
- **When `dev`'s version is released**, `next/X.Y` is merged into `dev` once and deleted, and
  `dev` becomes that version:
  1. release `dev` (`vX.(Y-1).0`, say), as always;
  2. open the pull request `next/X.Y → dev`; its squash's body ends with `Release-As: X.Y.0`, so
     `dev`'s betas are `X.Y.0-beta.N` from it on;
  3. once merged, delete `next/X.Y` (and any `forward/*-X.Y` left).

## GitHub settings

The workflows cannot set these; the maintainer does, once, in the repository's settings
(Settings → Rules → Rulesets, each one *Active*, its bypass list the repository's admin only):

- **`main`** (target `main`): *Restrict deletions* and *Block force pushes*, nothing else. It
  moves forward by the `release` workflow alone, never by a pull request: requiring pull requests
  there would refuse that move.
- **`dev`** (target `dev`): *Restrict deletions*, *Block force pushes*, *Require a pull request
  before merging* with *Allowed merge methods* squash only, and *Require status checks to pass*:
  `verify` and `commit-messages`.
- **`stable/*`** (target pattern `stable/*`): the same as `dev`: deletion (a line ends by being
  deleted by the maintainer, as admin) and force-push blocked, pull requests required, squash
  only, `verify` and `commit-messages` required.
- **`next/*`** (target pattern `next/*`): *Restrict deletions* and *Block force pushes*, **and
  nothing else**. Pull requests are not required there: `forward.yml` merges `dev` into it
  through the API, and requiring pull requests with a bypass for GitHub Actions would let every
  workflow holding `contents: write` write `next/*`. Its pull requests are reviewed as any other;
  the forward ones are merged with a merge commit, the others by squash.
- **Tags `v*`, but the alphas' and the betas'** (a tag ruleset, target `refs/tags/v*`, excluding
  `refs/tags/v*-alpha.*` and `refs/tags/v*-beta.*`): *Restrict updates* and *Restrict
  deletions*. The exclusions are the tags the workflows delete: `alpha-cleanup.yml` a branch's
  alphas, `beta-cleanup.yml` the betas beyond the last ten of a version; a release, a release
  candidate and a next build stay protected. **Creating a tag is not restricted**: a personal
  repository cannot give GitHub Actions a bypass, and CI creates the tags of every build (and
  `release.yml` a line's).
- **Labels** `backport X.Y`, one per line kept (`gh label create 'backport 0.2'`), made with the
  line.
- **Settings → General → Pull Requests**: *Allow squash merging* on, and *Allow merge commits* on
  for the forward pull requests into `next/*` (the rulesets keep `dev` and `stable/*` squash only).

## The archive

`tools/package.sh <version> <binary> <out folder>` makes `rature-<version>-x86_64-linux.tar.gz`:
one folder `rature-<version>/` with `rature`, `LICENSE`, `LICENSE-fonts.txt`,
`LICENSE-third-party.txt`, `LICENSE-dependencies.txt` and `share/` (the desktop entry and the icons
of `packaging/linux`, the launcher's and the symbolic one), the same bytes from the same files. Its `.sha256` beside it is
read by `sha256sum --check`. Linux x86_64 only. `tests/packaging.rs` checks the archive's list of
files.

**`LICENSE-third-party.txt`** is the notice the MPL-2.0 asks for: the crates under it built into
the binary, Servo first of all, each with its version and the address of its source, what Rature
adds of its own, and the licence's text (`packaging/MPL-2.0.txt`). `tools/notice.sh` writes it from
`Cargo.lock` and the licence each crate's manifest names, through `cargo tree`, so an update of
Servo needs nothing here. It fails on a crate that names no licence, and on one under the MPL whose
source it cannot say. A crate that offers the MPL as one choice of several is not in it.

**`LICENSE-dependencies.txt`** gives the licences of everything built in: each crate of `Cargo.lock`
built for Linux x86_64 and Rust's own library, with its version, its licence and the numbers of its
texts, then each text once, with the components it applies to. `tools/notice.sh --dependencies
<version>` writes it, through `tools/licences.py`, which needs `python3` and nothing else:

- **The texts are those of the crates' own sources**, as cargo downloaded them: the licence, copyright
  and notice files (`NOTICE` included), those of the code a crate carries from elsewhere too
  (FreeType, zstd, what SpiderMonkey includes), but for its tests, examples and build tools. The
  syntaxes' come from the acknowledgements `two-face` holds, the standard library's from the notice
  the Rust toolchain ships.
- **A crate under several licences is given under one**, by the order of `CHOICE` in
  `tools/licences.py`, written there only: MIT first, whose text carries the copyright lines. The
  text of a licence not taken is left out; a file that is not known to be one is kept.
- **A crate that offers Apache-2.0 and whose sources give no text** is under it, with the licence's own
  text (`packaging/Apache-2.0.txt`).
- **Any other crate without its licence's text stops the packaging, named.** The text is then added to
  `packaging/licences/`, a file each: `for:` (the repository its manifest names, for all its crates,
  or a crate's name), `source:` (the text's address, at a commit), maybe `note:`, an empty line, the
  text. A file no crate built in needs any more stops it too, so that none is left behind.

**`tools/check-package.sh <archive>`**, run by `build` on the archive to publish, fails when the
notice is missing, does not name the Servo of `Cargo.lock` or lacks the licence, when
`LICENSE-dependencies.txt` is missing, lacks a crate of `Cargo.lock` built in or the text of one, and
when the binary needs a library to start (`readelf -d`) that the README's requirements do not name.

## Installing

```
curl -fsSL https://raw.githubusercontent.com/KristenJestin/rature/main/install.sh | sh
curl -fsSL https://raw.githubusercontent.com/KristenJestin/rature/dev/install.sh | sh -s -- --channel beta
curl -fsSL https://raw.githubusercontent.com/KristenJestin/rature/dev/install.sh | sh -s -- --channel alpha --branch feat/12-search
curl -fsSL https://raw.githubusercontent.com/KristenJestin/rature/dev/install.sh | sh -s -- --version 0.2.0-beta.12
curl -fsSL https://raw.githubusercontent.com/KristenJestin/rature/dev/install.sh | sh -s -- --version 0.3.0-next.7
curl -fsSL https://raw.githubusercontent.com/KristenJestin/rature/dev/install.sh | sh -s -- --version 0.2.1-rc.1
```

The stable install takes `main`'s `install.sh`, the one of the latest stable release. For a beta, an
alpha or a given version, take `dev`'s, or the line each release's notes give, of its own commit.
From a clone, `./install.sh` does the same. No Rust and no root are needed: `curl`, `tar`,
`sha256sum`, GNU `sort` (it compares versions) and `uname`, on Linux x86_64, all checked first. Its
body is one function called on its last line, so a download cut short runs nothing. It follows
Flottille's `install.sh`.

- **Which release**, read from GitHub's API (`/releases/latest`, `/releases/tags/v<version>`,
  `/releases?per_page=100`) with `curl`, `sed`, `awk`, `tr` and `sort`, no `jq`:
  - stable (the default): the latest release;
  - `--channel beta`: the `-beta.` pre-release **published last** of the 100 newest releases,
    not the highest version; a draft is never offered;
  - `--channel alpha --branch <name>`: the **highest version** among the branch's alphas,
    `*-alpha.<slug>.<n>` of the 100 newest releases, the slug made as CI makes it and matched
    whole, so `feat-a` never takes `feat-a-b`'s. A branch without one is said.
  - `--version X.Y.Z[-pre]`: that release exactly, of any channel (a next build's
    `X.Y.0-next.N` and a line's release candidate `X.Y.Z-rc.N` too, which no channel offers),
    checked as a version before it goes into an address, and refused with `--channel` or `--branch`. One that is not there is
    said with up to five close versions.

  `--branch` goes with `--channel alpha` only. An option without its value, or an unknown one,
  exits 2. A release that is not there (404), the network failing and GitHub failing are said
  apart.
- **The sum first**: the archive and its `.sha256` go to a `mktemp -d` folder removed on exit,
  and `sha256sum --check` runs before anything is installed: a mismatch installs nothing. The
  `.sha256` must be one line naming that archive, or nothing is installed either: `sha256sum`
  checks the file a line names, which could be another.
- **Installed**: the binary is written beside (`~/.local/bin/.rature.new`), then renamed over
  `rature`, so a window already open keeps its own file, and the former version until it is
  closed. `rt` is a relative link to it, never replacing an `rt` that is not Rature's: that is
  checked before the download, and the install stops (`--no-rt` installs without the link). The
  desktop entry and the icons go from the archive's `share/` to `$XDG_DATA_HOME`
  (`~/.local/share` by default), the entry's `Exec=` naming the binary's real path, quoted and
  escaped as the Desktop Entry spec says when it holds another character than letters, digits
  and `/._+-`. The launcher's files failing is said, not undone.
- **Then** `~/.local/bin/rature --version` is run and printed. A binary that does not answer (a
  system library missing) stays installed, and that is said. It also says when `~/.local/bin` is
  not in `PATH`.
- **`--uninstall`** needs no clone, no archive and no network: it removes `rature`, `rt` when it
  is Rature's link, `applications/rature.desktop`, `icons/hicolor/scalable/apps/rature.svg` and
  `icons/hicolor/symbolic/apps/rature-symbolic.svg`, and keeps the config and the state.

`RATURE_RELEASES` names another root of the API than
`https://api.github.com/repos/KristenJestin/rature`, for tests: `tools/test-install.sh` serves
fake releases and archives on `127.0.0.1` (with `python3`) and runs `install.sh` in a temporary
`HOME`, `XDG_DATA_HOME` and `TMPDIR`, under `dash` when it is installed (`TEST_SH` names another
shell).

## What only a real push proves

The version and changelog scripts were tried by hand on throwaway repositories; only what
`version.sh` says of a `next/X.Y` line has committed tests (`tests/version.rs`); the archive is made
from a binary, and `install.sh` runs against a fake API. `ci.yml`'s version step and the
commit-message script were run by hand in the same way. What cannot run off GitHub is the workflows
themselves. This is what their runs had shown on 2026-12-23, after the release of 0.4.0; a number is
a run's, at `https://github.com/KristenJestin/rature/actions/runs/<number>`.

**Shown by a run:**

| What | Run |
|---|---|
| A push to `dev` publishes a beta | 43691041810, the first one: `v0.1.0-beta.96` |
| A release moves `main` with the workflow's token, its pull request then shown merged, and starts `ci.yml` on `main` | 51080453419 (#233), then 51080911609 |
| `v0.1.0` is published, tagged on the commit released | 51080911609 |
| `verified-on-dev` finds the push run of `dev`, and `verify` is skipped on `main` | 51080911609, and the four releases since |
| A push to `next/X.Y` publishes a pre-release, not marked latest | 50136457981: `v0.2.0-next.107` |
| A push to `dev` is merged forward into `next/X.Y`, and `ci.yml` started there | 50133790420, then 50133838573 |
| A conflict opens a `forward/` pull request | 50536525460 (#67) |
| A later push waits for that pull request | 50808744640 |
| A pull request's run checks its commits and its title, and publishes the alpha of its head commit | 51327942333 (#293) |
| No alpha when `verify` fails | 51307456154 |
| A second push publishes the next alpha, the first one kept | 51305653652 (`.108`), then 51309014936 (`.110`), on `fix/286-icons-check-slow` |
| A pull request from a `ci/` branch publishes nothing | 50136645563 |
| Deleting a branch deletes its alphas, under the tag ruleset too | 51322451271, on that same branch |
| `beta-cleanup.yml` deletes the betas beyond the last ten | 51056625203, before the tag ruleset was made |

A push to a `feat/` or `fix/` branch running nothing shows as no run at all: `ci.yml` has had none on
such a push since 2026-12-17.

**Tried by hand**, with a temporary `HOME` and XDG folders: `main`'s `install.sh` reads GitHub's API
and installs the stable (`0.4.0`), a beta (`0.4.1-beta.1`) and a branch's alpha
(`0.4.1-alpha.fix-288-after-0-4.2`), `rature --version` printing each one's version and channel. It
was downloaded, then run: not piped from `curl`, and on a machine that has Rust.

**Not verified**, no run having shown it:

- `release.yml` refusing anything: a run started from another branch than `dev`, a commit that is not
  on `dev`, one of `next/*` among them. Its five runs were all started from `dev`, and succeeded.
- `verify` running on `main` for a commit without a successful push run on `dev`.
- The binary starting, and the curl lines installing, on a machine without Rust.
- A fork's pull request publishing nothing: there has been none.
- **Stable lines, all of it**: no `stable/X.Y` was ever made. Its first push publishing nothing, a
  backport's publishing `-rc.1`; a release of the line making the annotated tag, `ci.yml` started on
  it, `verified-on-dev` finding the line's run, the release marked latest only when above.
- **Backports, all of it**: no pull request was ever labelled `backport X.Y`. The cherry-pick through
  the API, its pull request, the `ci.yml` started taken as its checks, the comment when the pick does
  not apply. The runs of `backport.yml` found nothing to bring.
- `beta-cleanup.yml` deleting a beta under the tag ruleset: no version has had more than ten betas
  since it was made.
- The rulesets ("GitHub settings") refusing anyone. The five are active since 2026-12-22, but the
  maintainer's account, an admin's, bypasses them.
