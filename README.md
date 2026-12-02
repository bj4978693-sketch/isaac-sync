# Isaac Sync

![Sessions](docs/sessions.png)

Play The Binding of Isaac on more than one PC and keep the same progress everywhere.
Achievements, items found, stats and saved runs follow you: open Isaac Sync on your school
laptop and everything you did at home is already there.

## Install

1. Download **IsaacSyncSetup.exe** from [Releases](../../releases/latest) and run it.
2. Pick where to install it. An **Isaac Sync** shortcut goes on your desktop.

## Log in (once per PC)

Type a **username** and **password**. First time ever? Press **Create account**. On your other PCs,
log in with the same username and password. Then point it at `isaac-ng.exe`.

## How it works

Open **Isaac Sync** instead of Isaac. It downloads any saves another PC changed, starts the game,
and when you close Isaac it uploads your progress. If two PCs both changed a save, the newer one wins and the older copy is kept in
`%APPDATA%\IsaacSync\backups`.

Your password is stored encrypted for your Windows user (DPAPI). Online, only a salted hash of it is kept.

## The app

| Log in | Play | Sessions |
|---|---|---|
| ![](docs/login.png) | ![](docs/play.png) | ![](docs/sessions.png) |

- **Play** shows your last session (when, which PC, items found) and opens Isaac with your latest saves.
- **Sessions** lists every time you played, on any PC, with the items you found and achievements unlocked.
- It updates itself whenever a new version is released.

Built in Rust ([`rust/`](rust)). The screenshots use example data.

