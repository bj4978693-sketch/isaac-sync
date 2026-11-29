# Isaac Sync

Play The Binding of Isaac on more than one PC and keep the same progress everywhere.
Achievements, items found, stats and saved runs follow you: open Isaac Sync on your school
laptop and everything you did at home is already there.

## Install

1. Download **IsaacSyncSetup.exe** from [Releases](../../releases/latest) and run it.
2. Pick where to install it. An **Isaac Sync** shortcut goes on your desktop.

## Log in (once per PC)

- **Username**: your GitHub username.
- **Password**: a GitHub token. [Make one here](https://github.com/settings/tokens/new?scopes=repo&description=Isaac%20Sync)
  (tick `repo`, set an expiry, press *Generate*, copy it). Use the same one on every PC.
- **Game**: point it at `isaac-ng.exe`.

## How it works

Open **Isaac Sync** instead of Isaac. It downloads any saves another PC changed, starts the game,
and when you close Isaac it uploads your progress to a private repo on your account
(`isaac-saves`). If two PCs both changed a save, the newer one wins and the older copy is kept in
`%APPDATA%\IsaacSync\backups`.

The token is stored encrypted for your Windows user (DPAPI) and only ever sent to GitHub.
