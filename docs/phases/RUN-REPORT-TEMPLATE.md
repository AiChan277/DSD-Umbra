# Run report template (autonomous runs)

Copy to `docs/phases/RUN-<YYYY-MM-DD>-report.md` at the start of an autonomous run and **update it
after every task** (not only at the end), so the state is clear even if the run stops early. Plain
text, no emoji. Commit it with each task commit.

```markdown
# Autonomous run <YYYY-MM-DD>

| Field | Value |
|---|---|
| Agent | <name and model> |
| Started / last update | <date time> / <date time> |
| Start commit / last commit | <hash> / <hash> |
| Machine | <CPU, RAM, GPUs with driver versions> |
| Final gate | <ALL GATES PASSED or the failing gate> |

## 1. Checklist of changes

One line per task, in order. Ticked only when the task's Accept check and the gate passed.

- [x] M1-08 <title> - commit <hash>
  - Changed: <files or areas>
  - What I thought: <why this design, alternatives rejected, risks, anything the Licensor should know>
- [ ] M1-09 <title> - BLOCKED / FAILED / NOT STARTED
  - Reason: <short>

## 2. What failed

| Item | Command or test | Error (short) | What I tried | State |
|---|---|---|---|---|
| <task, gate or vendor row> | `<command>` | <message> | <attempts> | open / worked around / fixed later in <hash> |

## 3. What is new

* Features that work now, with how to try them (page, menu, shortcut or CLI flag).
* New CLI flags, files, crates, shaders, dependencies (with allowlist entry), ADRs, spec changes.
* Removed stubs (STATUS.md) and new stubs with their owning task.

## 4. Where the build is

| Artefact | Path | How to run |
|---|---|---|
| Release app (latest) | `D:\Project\DSD-Umbra\dist\latest\umbra-app.exe` | double-click, or `umbra-app.exe --info` |
| Build info | `D:\Project\DSD-Umbra\dist\latest\BUILD-INFO.txt` | commit, date, features, adapters tested |
| Debug build | `D:\Project\DSD-Umbra\target\debug\umbra-app.exe` | development only |
| Installer / portable zip (after M7-18) | `D:\Project\DSD-Umbra\dist\installer\` | <file names> |
| Milestone reports | `D:\Project\DSD-Umbra\docs\phases\` | |
| Pushed to | `https://github.com/AiChan277/DSD-Umbra` branch `main` up to <hash>, or "not pushed" | |

## 5. Needs the Licensor

Decisions, hardware (AMD), licences, accounts or settings only the Licensor can provide, each with
options and a recommendation.

## 6. Milestone status

| Milestone | Tasks done / total | Gate | Vendor rows (NVIDIA, Intel, AMD, WARP) |
|---|---|---|---|

## 7. Next steps

The next unchecked tasks and what blocks them.
```
