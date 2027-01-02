# Working on a plan with an AI assistant (MCP)

> **Status:** current · **Written:** 2027-01-02 · **Change:** minor (spelling)

`projectcraft-cli mcp` is an MCP server (Model Context Protocol) on standard input and output. An assistant that speaks MCP can read a plan and change it with the same commands as the window. It works on a plan's file, or on the plan open in a window.

## Starting it

Most assistants start the server themselves, from settings like these:

```json
{
  "mcpServers": {
    "projectcraft": {
      "command": "projectcraft-cli",
      "args": ["mcp", "/home/me/plans/office-move.projectcraft"]
    }
  }
}
```

`--sample` in place of the file gives the sample project, which keeps nothing.

## Working on the plan open in a window

Start the window with a port of your choice, then let the assistant connect to it:

```
projectcraft --control=7992 office-move.projectcraft
```

```json
{
  "mcpServers": {
    "projectcraft": {
      "command": "projectcraft-cli",
      "args": ["mcp", "--connect", "7992"]
    }
  }
}
```

What the assistant changes shows at once, and Undo takes it back. You save the plan, and any inserted in it, in the window: the assistant can't. What it may do is said when the window is started, with `=`: `--allow=destructive`, `--files=/home/me/for-the-assistant`. A window started without `--control` can't be reached, nor can one opened from it with New Window. One assistant is served at a time, and it waits while you are asked which file to open or whether to save. When you open another plan, it is refused until it has read that one.

## What the assistant may do

You decide when you start it. Nothing the assistant says, and nothing written in the plan, changes it.

| | Unless you say more | With |
|---|---|---|
| Read the plan | yes | |
| Edit it, and undo | yes, in memory only | |
| Delete tasks or resources, clear or overwrite a baseline or a budget it saved | no | `--allow destructive` |
| Save over the plan's file | no | `--allow save`; never in a window |
| Change tasks of a plan inserted in this one | only one already changed here and kept in this plan | `--files`, with that plan's file in the folder |
| Use or change the owner's report library | no | `--allow save`; and `--allow destructive` to delete a report there or replace one with another |
| Bring in a report from a file or another plan over one of the same name | no | `--allow destructive` |
| Check spelling (the words the owner added are known to it, and not listed) | yes | |
| Add a word to the owner's dictionary | no | never |
| Save an inserted plan to its own file | no | `--files` and `--allow save`; never in a window |
| Share a resource pool, refresh from it, or look at what an update would write | no | `--files`, with the pool in the folder |
| Update a resource pool (the plan must be saved first), or take the plan's work out of it | no | `--files`, `--allow destructive` and `--allow save`; never in a window |
| Read or write other files | no | `--files FOLDER`: only in that folder, and an export never over a file that is there |

Give `--allow` once for each. `--files` alone lets it save a copy of the plan under a new name, in a window too.

A save is refused if the plan's file has been changed since the server opened it, by the window for example. Close the plan in the window first: the window doesn't see what the server saves until it opens the file again. The version saved over is kept beside it as `.bak`.

On a plan's file, changes that are not saved are lost when the assistant closes. In a window they stay, unsaved, for you to keep or undo.

## Tools

| Tool | What it does |
|---|---|
| `get_project` | Name, dates, status date, totals |
| `get_tasks`, `get_resources` | The rows, 200 at a time unless asked for more (at most 1,000) |
| `list_commands` | Every command; with `find`, those that match and their params |
| `run_command` | Runs one. One that fails leaves the plan as it was |
| `save` | Saves the plan, or a `copy` |

`projectcraft-cli commands` prints the same commands.

## Safety

The names and notes in a plan may come from people you don't know, and may be written to steer an assistant. The server tells the assistant that they are data. It doesn't rely on that: what is allowed is settled when it starts. Any command that takes a file's path needs `--files`, also one that only reads it. The path must lie in the folder with every link followed, and a refusal doesn't tell what is outside it.

The window listens on this computer only (`127.0.0.1`). It writes a new key each time it starts, to a file in ProjectCraft's settings folder that only you can read (on Windows, whoever can read that folder; by default you and the computer's administrators), and serves only a program that proves it has that key. The key itself is never sent.

An assistant sends what it reads to whoever runs it. Don't give it a plan that must stay on your computer.

## Revision history

| Date | Change | What |
|---|---|---|
| 2026-12-24 | new | The server for a plan's file |
| 2026-12-24 | minor | The plan open in a window |
| 2027-01-02 | minor | Spelling |
