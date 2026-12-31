# Contributing to Cliepp

Thanks for helping with the Rust rewrite. One rule matters more than the
rest, because this repository is **public**:

## Never commit credentials — in any form

Do not commit, attach, or paste into issues/PRs:

- API keys, tokens, passwords, cookies, session data, private keys
- `.env` files or local config containing any of the above
- **Encrypted** credential files either (e.g. `ai-provider.json` ciphertext):
  ciphertext in a public repo is still a leak waiting for a key
- Screenshots, logs, fixtures, recorded test cases, or crash dumps that
  show a real key — check images and log files before attaching them

Using Cliepp with your own API key and then contributing is exactly how
keys leak: the app stores settings locally, and a careless `git add .`
sweeps them in. The root `.gitignore` blocks the known locations at every
depth (`.env*`, `*credentials*.json`, `ai-provider.json`, `data/`,
`*.key`, `*.pem`, …), but `.gitignore` does **not** protect a file that is
already tracked, and it cannot catch a key pasted into source code, a
fixture, or a screenshot. Always review `git status` and
`git diff --staged` before committing.

### Safe ways to work with keys

- Keep real keys in environment variables or your local, ignored `.env`;
  commit only variable **names** and placeholders, e.g. in `.env.example`:
  `LLM_API_KEY=YOUR_API_KEY_HERE`
- In tests and fixtures, use obviously fake values that cannot be mistaken
  for real credentials, e.g. `test-key-not-real`. Never use a real key
  "just for one test".
- Before pushing, scan what you are about to push. Install the bundled
  pre-commit hook (it is not installed automatically):

  ```sh
  git config core.hooksPath packaging/hooks
  ```

  The hook scans staged files for common secret patterns and blocks the
  commit on a match. CI also runs a gitleaks secret scan on push and pull
  requests (active workflow at `.github/workflows/windows-installer.yml`);
  secret scanning + push protection are enabled on the repository, and
  the Windows build job requires `secret-scan` to pass. Neither replaces
  reading your own diff.

## If a secret leaks: rotate first, then report

If a real credential reaches this repository — yours or anyone's:

1. **Rotate/revoke it immediately, before anything else.** Assume it is
   already harvested; public repos are scraped within minutes.
2. Then tell the maintainer privately (do not open a public issue quoting
   the secret) so the history can be rewritten.
3. Deleting the file or the commit is **not** enough: the secret stays in
   git history, forks, caches, and clones. Only rotation makes it safe;
   history rewrite (e.g. `git filter-repo`) only reduces exposure.

## Ground rules

- Repo layout: root holds only `README*`, `AGENTS.md`, `CONTRIBUTING.md`,
  `.gitignore`; code and assets live in `assets/`, `static/`, `rust/`,
  `packaging/`.
- Read `AGENTS.md` and `rust/MAP.md` before larger changes; decisions are
  recorded as ADRs in `rust/DECISIONS.md`.
- Keep changes small and focused; run `cargo test --locked` in `rust/app`
  before opening a PR.
