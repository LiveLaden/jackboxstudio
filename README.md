# Jackbox Studio

A cross-platform desktop launcher for creating, sharing, and installing custom
question packs for Jackbox games. **Trivia Murder Party 2** (The Jackbox Party
Pack 6) is supported today; **Push the Button** support is in progress.

The app is being developed on Linux first, with Windows builds planned. It edits
only the user's local game installation. Exported question packs contain
user-authored question data, not Jackbox game files.

`.tmp2pack` files are text-only JSON. The launcher generates the game's spoken
question audio locally at install time, so sharing a pack does not include
Jackbox assets or require the recipient to install a separate TTS program.
An example pack is in `examples/test-question.tmp2pack`.

## Development

Requirements: Node.js, pnpm, Rust, `tar`, and the Linux WebKitGTK/GTK
development libraries required by Tauri. The first source build downloads the
pinned offline English voice model and lexicon into an ignored resources folder;
release bundles include those resources.

On Linux, file and folder selection uses XDG Desktop Portal so KDE can provide
its native chooser.

```sh
pnpm install
pnpm desktop:dev
```

For a frontend-only preview, run `pnpm dev`. A production frontend build is
`pnpm build`; native Linux packaging is `pnpm desktop:build`.

## Current scope

- TMP2 multiple-choice question packs (four choices, one correct answer).
- Local draft autosave, pack import, and pack export.
- Steam install detection and manual game-folder selection.
- Offline English speech generation and per-question audio sidecars.
- Backup-protected “Test this question” mode replaces only the normal trivia
  pool with repeats of the selected prompt; restore the original pool afterward.
- Normal append/install remains locked until the forced question is confirmed
  in an actual game round.

This is an early prototype. Push the Button support, compatibility with other
TMP2 pools, packaging for Windows, and the in-game test still need validation
before distribution.
