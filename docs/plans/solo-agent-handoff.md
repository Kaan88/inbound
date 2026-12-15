# Handoff: working on Inbound alone (from Claude, 2026-12-15)

Written for GPT-6.3 Astra (Codex CLI), which takes over from Claude and works without a coordinator. It also
works for any other agent that leads alone. It turns Claude's way of working on this project, including the
rules Claude kept in its private notes, into one file. Where this file and `CLAUDE.md` disagree, this file is
newer; where the owner says otherwise, the owner wins.

## 1. Read first, in this order

1. `CLAUDE.md`: architecture, conventions, commands, known traps. Wherever it says "Claude" or "Opus", read "the
   agent leading the work" (you).
2. This file.
3. `GOAL.md` (objective), `ROADMAP.md` (milestone state; the "UI audit 2026-12-10" section is at the top),
   `PROGRESS.md` (newest entries first; authoritative status).
4. For Android work only: `docs/plans/android-parity-handoff.md`, `docs/android-operating-notes.md`,
   `docs/plans/android-mockup-acceptance.md`. Android is paused (below).
5. For a release: `docs/release-builds.md`.

## 2. Where things stand (2026-12-15, main after `34bf0f65`)

- **Releases:** desktop 0.9.3 (published 2026-12-13), extension 0.7.2 in all three stores (Chrome Web Store, Edge
  Add-ons, Firefox AMO), Android 0.1.5 (`android-v0.1.5`, `android-latest` feed). Nothing is in flight: no
  builds, workers, reviews or release drafts are running.
- **Android: paused** (owner, 2026-12-12: "leave android for now"). Small known items for when it resumes: the
  My TorBox filter chip row is wider than the phone screen with real counts (it scrolls; it loses its right
  margin), and TalkBack's Copy action on Details is untried.
- **Desktop window port (decided direction, not started):** replacing WinUI (Windows) and Uno (Linux) with one
  window on the owner's Rust toolkit markdown-shared-rs. Studies, all committed:
  - `docs/plans/mdshared-port-antigravity/`: **Alternative B**, the owner's preferred direction. Plan, 52-scene
    mockup `mockup-alt-b.html`, inventory, shared implementation. Owner decisions 2026-12-14: TorBox drawer
    dropped (the owner's own idea), accessibility hardening deferred to a later phase, no search box in Options.
    First version 20.5-28.5 person-weeks (23.5-33.0 with pop-out windows).
  - `docs/plans/mdshared-port/`: Sol's Plans A and B, with mockups (earlier, independent study).
  - `docs/plans/host-rust-review.md`: review of porting the C# Host to Rust. Advice: don't port the Host; at
    most a measured pilot of the HTTP engine. Not acted on.
  - Nothing is started. Phase 0 (feasibility, 2-2.5 person-weeks) needs the owner's go.
- **WinUI is being retired and gets no fixes at all** (owner, 2026-12-15: "I intend to retire winui completely.
  no fixes for it please"). Not even small ones. If you find something serious in it (data loss, security), tell
  the owner and ask; don't fix it unasked. Anything found in WinUI goes into
  `docs/plans/mdshared-port-antigravity/inventory.md` section 8 as a port requirement (`PR-xx`).
- **Uno (Linux window) gets only necessary fixes** (owner, 2026-12-15): data loss, changes that land on the
  wrong machine, security, crashes or a broken core function. Anything else becomes a port requirement too.
  Dependabot PR #24 (Uno.Sdk 7, broken) stays held.
- Both rules cover older open WinUI/Uno rows in ROADMAP: check each against them before picking it up. The web
  UI, extension, Host, CLI and Android are not affected.

## 3. Next work: the next release's audit fixes

Source: the outside audit `%USERPROFILE%\Downloads\inbound-ui-audit-2026-12-10.md` (outside the repo; read
only) and its triage in ROADMAP "UI audit 2026-12-10". The owner decided (2026-12-13, narrowed twice on 2026-12-15):
fix these 7 for the next release. The 9 desktop findings, A1 and A2 included, are not fixed in WinUI; they
are port requirements `PR-01` to `PR-09`. Nothing is built yet.

| ID | Surface | Fix | Where to start |
| --- | --- | --- | --- |
| A3 | Web UI | Host-switch links go through the app's unsaved-changes dialog (one-line fix per the triage) | `src/DownloadManager.Server/wwwroot` |
| A29 | Web UI | Four animations ignore `prefers-reduced-motion` | `wwwroot` CSS |
| A18 | Web UI | Focus is lost after a menu opens a dialog (four places; same bug as Android F04) | `wwwroot` |
| A26 | Web UI | Confirmations: main action first, **Cancel focused** (owner's rule) | `wwwroot` |
| A33 | Web UI | Uploads and Settings show a raw "Failed to fetch"; say what failed and what to do | `wwwroot` |
| A34 | Extension | Three error states have no next step | `extensions/chrome/src` |
| A17 | Extension | Timeout text "Your changes are not saved" can be false (a late save is picked up); soften it | `extensions/chrome/src/options.ts` (~line 447) |

The audit's own fix suggestions are not always right; the triage corrected some. Check every finding against
the code first.

Plan:
1. All 7 on one branch (for example `fix/audit-2026-12-10`), in a worktree. Web UI and extension tests run
   from their folders; look at each changed web screen in a browser, in dark mode.
2. An **independent review before merge** (see section 5).
3. The extension fixes mean a new extension version (0.7.3) in all three stores at release time. That is the
   owner's release decision.
4. Record each fix in ROADMAP (the audit table's State column) and PROGRESS, with the evidence.

Other open items, none urgent:
- Dependabot PRs #72, #71, #57, #56 (open) and #24 (held, Uno). Issue #65 "Pinned tools behind upstream" stays
  open on purpose. GitHub shows 1 moderate alert: css-what under web-ext's addons-linter, a build tool only.
  npm's only fix is a major downgrade, so it is left and listed in PROGRESS.
- A stale local branch `worktree-agent-a00932924b7a1feb1` (a UI.B40 fix from 2026-11-23, never pushed). UI.B40
  was fixed on main another way and checked by the owner. Ask the owner before deleting it.

## 4. Rules from the owner (still in force)

Permissions:
- **Committing** waits for the owner's word, unless the task they gave clearly includes it. **After every commit,
  push the branch right away** (owner, 2026-11-16: "always push"). First check the pushed range for secrets,
  cookies and `docs/komodo.md` (that file never leaves this PC).
- **Merging to main** and **releases** happen only when the owner asks. Publishing a GitHub release is the owner's step.
  The "Protect release tags" ruleset is active and blocks moving or deleting `v*` tags. Don't change GitHub
  settings. An earlier "yes" is not permission for the next time.
- **Don't post on GitHub** (issues, PR comments, reviews) unless asked. Never `@`-mention anyone.
- During long unattended work, don't stop to ask. Put the question under "Open for the owner" at the top of
  `PROGRESS.md`, take the safer option, and continue. This never widens what you're allowed to do.
- When the owner reports a bug or asks for something, write it into ROADMAP and PROGRESS in the same turn, and
  answer every direct question in that same reply.

Git:
- The checkout `%USERPROFILE%\Downloads\idm` is shared with other sessions. **Never switch its branch.** Do
  branch work in a worktree under `.claude\worktrees\<name>`, the project's existing worktree location. Don't
  create new top-level folders. Before every commit, check `git branch --show-current`.
- When a branch is merged or abandoned, remove its worktree (`git worktree remove`, then `git worktree prune`).
  If it has uncommitted or unpushed work, ask first.
- Android work goes on short branches cut from main, which is fast-forwarded when done. Android releases
  (`android-v*`, `latest=false`) are separate from desktop releases.

Quality and acceptance:
- Never mark something `implemented` without linked evidence. Otherwise use `partial`, `unverified` or
  `blocked`. A review's PASS, yours or anyone's, is input, not evidence.
- **Mockups are the spec.** Once the owner has agreed a mockup, build from the mockup file itself and compare
  screenshots of the built screen side by side with it. Use real data, and the owner's phone for Android, not
  look-alike fixtures. If the mockup leaves something open, ask; don't skip it. Save agreed mockups in the
  repo.
- Screen walks in **dark mode only** for now. The light-mode pass comes at the very end.
- **Confirmations:** the main (destructive) action comes first and Cancel has the focus.
- **Text users see:** no claims about how a provider limits or charges an account without a source, and only
  the warnings that are needed.
- **Release notes and `changelog.json`** never say what was or wasn't tested. Known issues list real problems
  only.
- Keep compiler runs and warnings low: batch edits, build only the project that changed, run one combined test,
  and add no new warnings.
- The owner cares more about idle use (CPU, wake-ups, disk writes, polling) than about the window's memory.

Holds:
- Android is paused. arm64 is on hold (Android device work excepted). Linux tests are deferred (release builds
  for Linux still ship).
- The port is not started without the owner's go. Don't bring up other GUI-toolkit or "pick your UI" bundle
  ideas (ROADMAP D6/D7) unless the owner does.

## 5. How Claude worked (adapted for working alone)

Claude coordinated: it did risky work itself (concurrency, durability, security, IPC protocol, architecture),
gave routine work to cheaper workers, read every diff they returned, and owned the merges. A separate strong
model (Fable) reviewed each milestone and each release. Working alone, keep the same checks:

1. **Before building:** read the relevant code and the tracking files, and write down the outcome you expect to
   be visible to users. Check the plan against the owner's decisions in ROADMAP and PROGRESS.
2. **While building:** make small, coherent commits. Keep `PROGRESS.md` current at each checkpoint, so a new
   session can resume from the files alone.
3. **Self-review the full diff** before calling anything done. Do it as a separate pass, not while still writing.
4. **Independent review:** a milestone, a UI milestone (code plus the mockup comparisons) or a release isn't
   closed by your own review alone. Before merging or releasing, ask the owner to arrange it (Claude used Fable
   in Claude Code). If the owner says to go ahead without it, record that in PROGRESS. Fix the findings, then have
   the fixes approved by the same reviewer.
5. **Verify on the real thing:** run the app or the test, look at the screen, and compare hashes for downloads.
   Report exactly what was and wasn't verified.

Practical notes:
- Start executables (app, Host, CLI, test servers) from a POSIX shell, not PowerShell `Start-Process`. A Windows
  warning dialog can appear and the session hangs.
- The repo root has a Low integrity label. That explains the LocalAppData and Downloads write failures and the
  installer's "Error 5" (see `CLAUDE.md`, "Known traps").
- Every Android APK passes `python -I tools/AndroidApp/check-apk.py <apk> [--release]` and is started once on a
  device before it reaches the owner. If the check fails, delete `src/DownloadManager.Android/obj/Release` and
  `bin/Release` and rebuild.
- **Phone QA** (the owner's physical phone only): record the display settings first, set brightness to minimum
  and the timeout long enough, and restore and verify everything at the end. Ask the owner to connect the phone.
  Never ask them to send credentials, codes or private links.

## 6. Secrets

- Release and store keys are in `%USERPROFILE%\Downloads\secrets\`: update signing key, Chrome, Edge and AMO
  API files, Android release keystore. An encrypted backup lives in the owner's private repository. If you add
  or rotate a key, ask the owner to update the backup. Never print, log or commit a key value.
- TorBox: the API key and any direct download link (links carry the key) are credentials. Live tests on the
  TorBox account are allowed: adding, caching and deleting items there is fine. Use freely licensed test
  content. The owner knows about their own key's exposure and will rotate it, so don't keep raising it.
- Test VMs (a Linux container VM and a Windows clean-install VM on E:): their addresses and passwords are never
  written into files. Ask the owner when you need one.

## 7. Talking to the owner

Write short, plain English. Lead with the answer. Say what changed, what was verified and what wasn't. When
you need a decision, ask one direct question with the options, and put your recommendation first.
