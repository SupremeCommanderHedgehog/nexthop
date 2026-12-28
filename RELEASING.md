# Releasing nexthop

The release flow is driven by
[release-please](https://github.com/googleapis/release-please) — see
[ADR 0001](docs/adr/0001-conventional-commits-and-release-please.md)
for the rationale and trade-offs.

This document is the operational manual. If you are about to cut a
release, follow the steps in
[**Standard release**](#standard-release). If something has gone
sideways and you need to bump versions out-of-band, follow
[**Emergency release**](#emergency-release).

---

## Standard release

### 1. Wait for the release PR

Every time a `feat:`, `fix:`, or `BREAKING CHANGE` commit lands on
`master`, the `release-please` workflow (`.github/workflows/release-please.yml`)
updates (or opens, if it does not yet exist) a single release PR with:

- a new `CHANGELOG.md` section assembled from the Conventional
  Commit subjects since the last tag,
- version bumps in `src-tauri/Cargo.toml` and the `nexthop` entry in
  `Cargo.lock` and `src-tauri/fuzz/Cargo.lock`,
- a new entry in `.release-please-manifest.json`.

The PR is titled `chore(master): release <version>`. The version is
inferred from commit types (`feat:` → minor, `fix:` → patch,
`BREAKING CHANGE` → minor while < 1.0, major after).

### 2. Review the diff

- `CHANGELOG.md` — does the auto-assembled section match what you
  expect? Step 3 is the chance to reorder or rewrite it.
- Version files — sanity-check that all three (`src-tauri/Cargo.toml`,
  `Cargo.lock`, `src-tauri/fuzz/Cargo.lock`) moved to the same number.
- Any other diff lines — release-please occasionally touches its own
  manifest; nothing else should appear.

### 3. Push a commit of your own

The required checks do not start by themselves on the release PR: GitHub
does not run workflows for branches pushed by the Actions bot. A commit
of yours starts them. Use it to edit the changelog section for readers:

```sh
gh pr checkout <pr-number>
# Edit CHANGELOG.md
git commit -S -am "chore(release): <what the notes now say>"
git push
```

Make the same edit to the section in the PR description. release-please
takes the text of the GitHub release from there, not from `CHANGELOG.md`.
Keep the version heading and the lines around the section as they are,
because release-please parses them.

If there is nothing to edit, use `git commit -S --allow-empty`. The bot's
own commit is signed by GitHub and satisfies branch protection, so there
is no need to amend it.

Do this last. If more commits land on `master`, release-please rebuilds
the branch and your commit is lost.

### 4. Merge

Use the **Merge** (not squash, not rebase) strategy once CI is green, to
preserve the signed commits. release-please will reach into `master`'s new
state on its next run, see the tag it just produced, and start a
fresh release PR for the next cycle.

### 5. Check the release

release-please tags the merge commit as `v<version>`, publishes the
GitHub release with the section from the PR description as its body, and
starts `release.yml` on the tag. That builds one zip per platform, attests
them, and attaches them with their `SHA256SUMS` and the SBOMs. Check that
the run succeeded, that all six files are there, and that a downloaded
zip passes `gh attestation verify <zip> --repo
SupremeCommanderHedgehog/nexthop`. To repeat the build, run
`gh workflow run release.yml --ref v<version>`.

If the release text differs from the changelog, save the changelog section
to a file and run `gh release edit v<version> --notes-file <file>`.

To try the packaging without publishing anything, run the workflow
on a branch: `gh workflow run release.yml --ref <branch>`.

---

## Emergency release

If release-please is broken, the version can be bumped by hand. Branch
protection applies to everyone, so the bump still goes through a pull
request with green checks:

```sh
git switch -c chore/release-<new-version>
pwsh scripts/bump-version.ps1 <new-version>
# Edit CHANGELOG.md by hand: add a [<new-version>] - <YYYY-MM-DD> section.
# Set .release-please-manifest.json to {".": "<new-version>"}, so that
# release-please continues from this version.
git commit -S -am "chore(release): <new-version>"
git push -u origin HEAD
gh pr create --fill
```

Close the bot's release PR if one is open. Once yours is merged, tag the
merge commit:

```sh
git switch master && git pull
git tag -s v<new-version> -m "Release <new-version>"
git push origin v<new-version>
```

The tag starts `release.yml`, which creates the GitHub release and
attaches the files. Then replace its placeholder text with the changelog
section, saved to a file:

```sh
gh release edit v<new-version> --notes-file <file>
```

If GitHub Actions itself is down, wait: neither the checks nor the
attested builds can run without it.

---

## Adding a new version-tracked file

If a future change introduces another file that needs to track the
project version (a new crate, for example):

1. Add the path to `release-please-config.json#packages.".".extra-files`,
   either as a string (if the file is a JSON document with a
   `$.version` field) or as an object with explicit `type` + `path` +
   `jsonpath`. For Cargo.toml-shaped files, use the
   `# x-release-please-version` annotation pattern instead.
2. Update `scripts/bump-version.ps1` to handle the same file so the
   emergency path stays in sync.
3. Mention it in this document under
   [Emergency release](#emergency-release) so a maintainer running
   the manual flow updates it.
