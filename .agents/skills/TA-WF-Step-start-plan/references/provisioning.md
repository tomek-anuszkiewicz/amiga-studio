# Worktree commands

## Create a task worktree

Run this command directly from the surviving checkout.

```powershell
./tools/worktree/worktree.ps1 add <branch> -Base <base>
```

The script handles local asset copying. If the command fails, report the error
and stop.

## Prepare the Windows compiler cache

From the selected worktree, run this command once in PowerShell before handing
off the checkout or starting a build.

```powershell
./tools/worktree/update-sccache.ps1
```

If the selected revision lacks the script, invoke the updated primary
checkout's script by its full path and keep the selected worktree as the
working directory. Report the cache status from the command, including any
deferred refresh or unavailable activation. Use direct compilation if the
cache is unavailable. The
[guide to reusing Windows compiler results](../../../../docs/developers.md#reuse-windows-compiler-results)
describes the cache setup.

## Run detached diagnostics

Use `./tools/worktree/worktree.ps1 test <name> -Base <commit>` for bounded diagnostics in a
detached checkout. Reproduce any intended uncommitted inputs explicitly in
addition to the baseline HEAD. Run acceptance checks in the real task checkout.
Before removing the disposable checkout, confirm ownership and check for active
commands and unfinished work in the checkout, including uncommitted changes.
Run `./tools/worktree/worktree.ps1 remove <name>` from a surviving checkout and report
any failure to remove the worktree. This procedure serves
technical diagnostics only. It does not dispatch public lifecycle operations.

Before removing a real task worktree, preserve useful local outputs using
[TA-WF-Main-close-task](../../TA-WF-Main-close-task/SKILL.md). The existing worktree script
continues to own removal and its own safeguards. Never force removal, prune
unrelated registrations or recursively delete leftovers after Git failure.
Check whether the directory exists and whether Git lists it as a worktree.
