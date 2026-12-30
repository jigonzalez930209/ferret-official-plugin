# Git

The history of your project, its branches and what you have changed, without the terminal.

## First steps

1. Open a folder that is in a repository. Each file shows its **state** next to its name.
2. Right-click the empty space and choose **Git: Branches and History** to see the graph.
3. The first time it changes something, Ferret asks for permission. Answer once.

## What the letters mean

| Mark | Meaning |
|---|---|
| `M` | Modified: you have changed it |
| `A` | Added: ready for the next commit |
| `U` | New: Git does not follow it yet |
| `R` | Renamed |
| `!` | Conflict: two changes clash and you have to choose |
| A dot on a folder | Something inside has changed |

## Saving your work

1. Select the files and choose **Git: Stage**.
2. In the empty space, choose **Commit…** and write what you did. To commit only some files, select them and choose **Git: Commit Only This…**
3. **Push** sends it to the server. **Pull** brings what others did.

## The graph

- Each branch keeps its **lane and its color**.
- **Click** a commit to see its files; **right-click** it for what you can do with it.
- **Double-click** the name of a branch to switch to it.
- **Right-click the name of a branch** and **Compare** to see what it has that the current one does not.
- The search finds commits by their text.

## Asking about a file

Right-click a file for **Git: Show Changes**, **Git: History** and **Git: Who Changed Each Line**.

## If something goes wrong

- **You have changes and cannot switch branch**: commit them, or use **Put Changes Aside** and later **Bring Changes Back**. With several things put aside, **Choose What to Bring Back** shows them with their files.
- **A merge has conflicts**: choose **Solve the Conflicts** over the graph. Each file marked with `!` shows what each side changed, and you keep one, or open it, fix it and choose **I Have Fixed It**. When none is left, **Finish** makes the commit. **Abort** goes back to how it was before.
- **It cannot sign in**: it never asks for passwords. Use an SSH key in the agent, or the credential helper of Git.

## Your work is safe

- There is no forced push, and nothing throws commits away. Only merged branches can be deleted.
- A repository can name programs of its own to run. Before changing one, it shows them and asks whether you **trust** it.
- It needs Git 2.31 or newer, and Ferret 0.24 or newer for the graph and the actions.
