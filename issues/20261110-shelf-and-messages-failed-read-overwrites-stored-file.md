# Apps overwrite stored user data after JSON decoding fails

**Status:** Open
**Systems:** apps/shelf/app.ts, apps/messages/app.ts, apps/agents/app.ts, apps/recorder/app.ts, apps/weatherlight/app.ts
**Severity:** P2
**Author:** Claude (original report), Codex (reopening)
**Date:** 2026-11-10

A saved file that fails JSON parsing loads as the app's empty or sample state.
The next ordinary operation writes that state over the original file, which may
contain recoverable data.

- Shelf's `load` catches parsing errors and installs the seed library
  (`apps/shelf/app.ts`). A later `change` persists it.
- Messages catches parsing errors and sets `loaded = true`, keeping the
  seven baked conversations (`apps/messages/app.ts`).
- Agents catches parsing errors and sets `loaded = true`, keeping an empty
  conversation list (`apps/agents/app.ts`).
- Recorder's `json` returns its empty fallback when parsing fails
  (`apps/recorder/app.ts`). Saving a take or transcript overwrites its index.
- Weatherlight's `readJson` returns its empty fallback on a parsing error
  (`apps/weatherlight/app.ts`). The next visit or purchase write
  replaces the original record.

The load state needs to distinguish missing, loaded and unreadable data
regardless of whether the failure came from the filesystem or the decoder.

## Reproduction

At `87343e7b9`, each app's exported `answer` ran with a scratch storage
implementation. Its `readFile` returned the invalid JSON
`{"recoverable":"dummy"`. The storage implementation recorded calls to
`writeFile` and `atomicWriteFile`. Each operation below performed one write
that replaced the original bytes.

| App | Operation | Replacement |
| --- | --- | --- |
| Shelf | `setGoal(20)` | Three seed books and the new goal |
| Messages | `command("read", "demo", "", 0)` | Seven baked conversations |
| Agents | `command("new", "", "device\u007cnone", 0)` | Only the newly created conversation |
| Recorder | `keepTake(...take-1.m4a, 1000, 0, 1)` | Only the new take's metadata |
| Weatherlight | `reviewAsked()` | Empty visit days with `asked: "1"` |

## Direction and acceptance

Treat malformed stored data as a failed load. Preserve its bytes, report
that recovery is needed and refuse automatic writes based on fallback
state. If the app offers a reset, make it an explicit operation that keeps
recoverable original data. Apply schema validation before accepting a
parsed value as loaded state.

For each app, cover valid data, `ENOENT`, an I/O error and invalid JSON.
Only `ENOENT` may silently create first-launch data. Ordinary edits after a
failed decode must not overwrite the stored file.

## Earlier resolution

The original 2026-11-10 report reproduced Shelf and Messages overwriting
stored files after `readFile` failed with errors such as `EIO`. Its fix
changed all five apps to treat only `ENOENT` as no file (Recorder and
Weatherlight also accept the non-writing bake case). The open failure occurs
after `readFile` succeeds.
