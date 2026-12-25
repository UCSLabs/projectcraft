# Working on a plan with an AI assistant (MCP)

> **Status:** current · **Written:** 2026-12-24 · **Change:** new

`projectcraft-cli mcp` is an MCP server (Model Context Protocol) on standard input and output. An assistant that speaks MCP can read a plan and change it with the same commands as the window. It has no network connection of its own.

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

## What the assistant may do

You decide when you start it. Nothing the assistant says, and nothing written in the plan, changes it.

| | Unless you say more | With |
|---|---|---|
| Read the plan | yes | |
| Edit it, and undo | yes, in memory only | |
| Delete tasks or resources, clear or overwrite a baseline or a budget it saved | no | `--allow destructive` |
| Save over the plan's file | no | `--allow save` |
| Change tasks of a plan inserted in this one | only one already changed here and kept in this plan | `--files`, with that plan's file in the folder |
| Save an inserted plan to its own file | no | `--files` and `--allow save` |
| Read or write other files | no | `--files FOLDER`: only in that folder, and an export never over a file that is there |

Give `--allow` once for each. Without `--allow save`, `--files` still lets it save a copy of the plan under a new name.

A save is refused if the plan's file has been changed since the server opened it, by the window for example. Close the plan in the window first: the window doesn't see what the server saves until it opens the file again. The version saved over is kept beside it as `.bak`.

Changes that are not saved are lost when the assistant closes.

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

An assistant sends what it reads to whoever runs it. Don't give it a plan that must stay on your computer.

## Revision history

| Date | Change | What |
|---|---|---|
| 2026-12-24 | new | The server for a plan's file |
