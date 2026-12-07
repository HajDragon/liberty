# Publishing Liberty on GitHub: license, README, CI/CD

Researched 7 December 2026. Nothing is published or pushed yet.
**Decided: GPL-3.0-or-later** (`LICENSE` and `NOTICE.md` are in place).
This is not legal advice.

## 1. Decide before anything goes public

### The license question is really one choice

| | **A. Open source: GPL-3.0-or-later** | **B. Source-available: PolyForm or FSL** |
|---|---|---|
| People can read the code | Yes | Yes |
| Others may sell it | **Yes** | No (Noncommercial) / not as a competitor (Shield, FSL) |
| Others may fork and compete | Yes, if their version stays GPL with source | No |
| May be called "open source" | Yes | No |
| Free Windows code signing from SignPath Foundation | Can apply | Not eligible |
| Outside contributors | Common | Rare |

**GPL does not stop commercial use.** It stops someone taking your code into a closed
product: whoever distributes a changed version must offer its source under the GPL.
They may still charge money for it.

### The options

| License | What others may do | What they may not do | Pick it when |
|---|---|---|---|
| **GPL-3.0-or-later** | Use, change, sell, redistribute | Distribute without source; relicense | You want real open source that stays open |
| **AGPL-3.0** | As GPL | Also: run a changed version as a network service without sharing it | Server software. Adds little for a desktop app |
| **MPL-2.0** | Mix your files into closed products | Keep changes to *your files* private | You want only light sharing rules |
| **PolyForm Shield 1.0.0** | Use for anything, including at work; change; share | Offer a product that competes with yours | **You want it free to use but not to be cloned** |
| **PolyForm Noncommercial 1.0.0** | Personal, hobby, study, charity, school, government use; change; share for those purposes | Any commercial use | You may sell commercial licences later |
| **PolyForm Strict 1.0.0** | Noncommercial use only | Change or redistribute (text not re-read for this plan) | Look, do not touch |
| **FSL-1.1** | Almost everything | Competing use. Each version becomes MIT or Apache-2.0 after two years | You accept that it opens up later |
| **No license** | View and fork on GitHub only | Anything else | Rarely: nobody can legally use it |

Elastic License 2.0, SSPL and BSL 1.1 mainly target hosted services; skip them.

Note on Noncommercial for this product: a developer using Liberty for paid client work
would be using it commercially. That rules out most of your likely users. Shield avoids this.

**Do not pick GPL-2.0-only:** some of Liberty's dependencies are Apache-2.0 only, which
is compatible with GPLv3 and not with GPLv2.

**Dependencies do not force your hand.** About 600 Rust crates and the JavaScript
packages listed no GPL-only license, so any option above is possible. The servers
Liberty downloads (nginx, PHP, MySQL, MariaDB and the rest) are not redistributed by you.

**My recommendation:** PolyForm Shield if limiting others is the priority (it is what you
described). GPL-3.0-or-later if free code signing and contributors matter more.

**Changing later.** As the only author you can relicense future versions. Versions
already released keep the terms they came with. If you accept outside contributions,
ask contributors to agree to relicensing first (a CLA), or you lose that freedom.

### Other blockers

1. **Your email is on every commit** (30 of them). Pushing publishes it for good. To
   avoid that: turn on "Keep my email addresses private" on GitHub, set the noreply
   address in this repository, and rewrite the author of the existing commits
   **before the first push**.
2. **The name.** IBM sells "WebSphere Liberty" and lists "Open Liberty" as a trademark;
   both are application servers, close to what yours does. Search trademark registers
   before investing in the name. No code license protects your name or logo either;
   add a short `TRADEMARK.md` saying forks must use another name and icon.
3. **Assets are not yours to relicense.** `LICENSE` must say it covers the code only,
   and a `NOTICE.md` must list:

   | Asset | Terms | To do |
   |---|---|---|
   | Libron font | SIL OFL, file already in `ui/public/fonts` | Ship the file in the release zip |
   | 10 Pexels photos | Pexels License: fine in an app; not to be redistributed as a wallpaper or stock collection | Keep the credits |
   | 8 sidebar icons from SVG Repo | **Differs per icon; not checked** | Open each download page and note its license, or swap for Lucide (ISC) or Tabler (MIT) |
   | Laravel logo | Laravel's trademark | Check Laravel's trademark policy |

   For path A with SignPath, non-open assets are a likely objection ("no non-open-source
   components"). Replace the photos and unclear icons, or ask SignPath first.
4. **Third-party notices.** Shipping `.exe` files means shipping the MIT, Apache and BSD
   notices of what is inside. Generate `THIRD-PARTY-NOTICES.html` with `cargo-about`
   (and add the JavaScript packages) in the release job.
5. **Internal documents.** `docs/design.md` (still says no code exists), 
   `docs/laravel-integration.md` (compares you with Herd) and `docs/logo/` were working
   notes. Remove them or tidy them. This file too.

### Code signing (Windows warns about unsigned programs)

| Route | Cost | Condition |
|---|---|---|
| Ship unsigned | Free | Users click "More info", "Run anyway". Fine for a first release |
| SignPath Foundation | Free | OSI license, no dual-licensing, already released, MFA, a signing policy on the home page, manual approval per release |
| Azure Artifact Signing | About $10 a month | Individuals only in the US or Canada |
| Certificate from a CA | Roughly $100+ a year | Key must stay in hardware or a cloud signing service, so no `.pfx` file in GitHub secrets |

Signing does not remove SmartScreen warnings at once; reputation builds with downloads.

## 2. README

The current README is a developer's note. A visitor needs to know in ten seconds what
this is, see it, and know it is safe to run.

**Order**

1. Name, logo, one sentence: *"A local web development stack for Windows: Nginx, PHP and
   MySQL with `.test` sites, HTTPS and Laravel tools, in one portable folder."*
2. One large screenshot, then badges (build, latest release, license). No more badges.
3. **What you get**: short groups (Sites, PHP, Databases, Laravel, Coding agents, Looks),
   each two or three lines. Only claims you have tested.
4. **Install**: download the zip, unpack to an empty folder, start, Install, Start all.
   Requirements: Windows 10/11 64-bit, WebView2, Visual C++ runtime. Include the
   SmartScreen step while unsigned.
5. **Your first Laravel site**: five numbered steps with two screenshots.
6. **What Liberty changes on your PC, and how to undo it**: hosts file lines, its
   certificate authority, the optional PATH entry, ports used, the local control channel
   for coding agents, how database passwords work, and how to remove everything.
7. **Troubleshooting**: browser certificate warnings in Firefox and Zen, port 80 in use,
   502, blank page with strict security headers.
8. **Build from source**: build `hosts-helper` and `liberty-cli` first, then Tauri.
9. License, credits, trademark note.

Keep long reference text in `docs/`, linked from the README.

**Screenshots** (all new; the test captures showed development paths and were deleted)

| File in `docs/images/` | Shows |
|---|---|
| `dashboard` | Services running, two demo sites |
| `laravel` | Health checks and processes for a project |
| `database` | The data editor with sample rows |
| `php` | Versions and extension switches |
| `appearance` | Preferences with the photo grid |

- Run from a neutral folder such as `C:\Liberty`, with demo sites `shop` and `blog` and
  made-up data. No real names, paths or mail.
- Same window size for all (1240 x 800), PNG, under about 500 KB each.
- White and Colour dark versions of the main one, switched by the reader's GitHub theme:

  ```html
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/dashboard-dark.png">
    <img src="docs/images/dashboard-light.png" alt="Liberty dashboard with services running">
  </picture>
  ```

- Capture them with a script that drives the app, so they can be redone each release.

**Beside the README:** `LICENSE`, `NOTICE.md`, `SECURITY.md` (how to report a flaw
privately: this app touches the hosts file and certificates), `CONTRIBUTING.md`,
`CHANGELOG.md`, issue templates. On GitHub: description, topics (`laravel`, `php`,
`nginx`, `windows`, `tauri`, `local-development`), a 1280 x 640 social preview image.

## 3. CI/CD plan (GitHub Actions)

### First, one cleanup commit

- `cargo fmt --check` fails today in 474 places. Add a `rustfmt.toml` with a wide
  `max_width` to match the existing style, then format once.
- Fix the few Clippy warnings.

Without this the first run fails.

### `ci.yml`: every push and pull request

One Windows job:

1. Checkout, Rust (stable, pinned in `rust-toolchain.toml`), Node 24, pnpm 10, caches
2. `pnpm install --frozen-lockfile`, `pnpm check`, `pnpm build`
3. `cargo fmt --check`
4. `cargo clippy --workspace --all-targets --locked -- -D warnings`
5. `cargo test --workspace --locked`
6. `cargo deny check` (licenses and known security advisories)

The tauri crate needs the built UI, hence step 2 before 4. Watch the first run for the
IPv6 (`[::1]`) test, which has only run on your PC.

### `integration.yml`: started by hand, and weekly

The ignored tests in `crates/*/tests/real.rs` download real servers and use fixed ports.
Too slow and flaky for pull requests. Cache the downloads.

### `release.yml`: on a tag `v*`

1. Fail unless the tag matches the version in `tauri.conf.json` and the `Cargo.toml` files
2. Everything in `ci.yml`
3. Build `hosts-helper` and `liberty-cli`, then `tauri build --no-bundle`
4. Zip the three programs with `LICENSE`, `NOTICE.md`, the font license and the
   third-party notices; write `SHA256SUMS.txt`
5. (Later) sign the programs, before zipping
6. Attest the build with `actions/attest`, so users can check it came from your repository
7. Create a **draft** release with generated notes; you try the zip, then publish

No `tauri-action` and no installer: Liberty ships as a portable folder. Auto-update is a
later decision.

### Safety settings

- Workflow permissions read-only by default; only the release job gets write access
- Pin every action to a commit SHA. Current major versions: `actions/checkout` v7,
  `actions/setup-node` v7, `pnpm/action-setup` v6, `Swatinem/rust-cache` v2
- Dependabot for Cargo, npm and Actions
- Protect the main branch (CI must pass), turn on secret scanning and push protection
- No secrets in pull-request workflows

## 4. Order of work

1. Choose the license (and decide about the name and the email)
2. Sort out assets and internal documents
3. Format and lint cleanup
4. `LICENSE`, `NOTICE.md`, `SECURITY.md`, new README with screenshots
5. `ci.yml`, then `release.yml`
6. Create the repository **private**, push, get CI green
7. Make it public, tag `v0.1.0`, publish the draft release

## Sources

- [PolyForm Noncommercial](https://spdx.org/licenses/PolyForm-Noncommercial-1.0.0.html), [PolyForm Shield](https://scancode-licensedb.aboutcode.org/polyform-shield-1.0.0.html), [FSL](https://fsl.software/)
- [GNU license compatibility list](https://www.gnu.org/licenses/license-list.html), [GPL FAQ](https://www.gnu.org/licenses/gpl-faq.html) (not re-read: the site refused the fetch)
- [Licensing a repository](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/licensing-a-repository), [commit email privacy](https://docs.github.com/en/account-and-profile/how-tos/email-preferences/setting-your-commit-email-address)
- [SignPath Foundation conditions](https://signpath.org/terms.html), [Microsoft code signing options](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options), [hardware key rule (Entrust)](https://www.entrust.com/blog/2022/09/ca-browser-forum-updates-requirements-for-code-signing-certificate-private-keys/)
- [Pexels License](https://www.pexels.com/license/), [SVG Repo licensing](https://www.svgrepo.com/page/licensing/)
- [IBM trademarks](https://www.ibm.com/legal/copyright-trademark)
