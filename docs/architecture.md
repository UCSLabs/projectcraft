# Architecture

> **Status:** current · **Written:** 2027-01-02 · **Change:** minor (the `net` crate)

ProjectCraft is a Cargo workspace of layered crates, as in [MailCraft](https://github.com/UCSLabs/mailcraft/blob/main/docs/architecture.md).

| Layer | Crate | Depends on | Job |
|---|---|---|---|
| L0 | `projectcraft-time` | — | `Date` (days since 1970-01-01), weekday, ISO text |
| L1 | `projectcraft-model` | time | `Project`, `Task`, `Link`, `Calendar`; `schedule()` (critical path) |
| L2 | `projectcraft-interchange` | model, quick-xml | other programs' files: Microsoft Project XML (MSPDI) and CSV import to a new project and an import report; MSPDI and CSV export; XER later |
| L2 | `projectcraft-net` | model, rustls | every connection ProjectCraft makes: sending a problem report, asking for and downloading a new version ([`PRIVACY.md`](../PRIVACY.md)). Empty in the browser |
| L4 | `projectcraft-engine` | model, time, interchange | `Session` (project, schedule, undo), `COMMANDS`, sample, JSON file, `file.import`, `file.export`, `file.exportCheck` |
| L5 | `projectcraft-mcp` | engine | MCP server: an AI assistant works on a plan through its commands, within what the owner allowed ([mcp.md](mcp.md)) |
| L6 | `projectcraft-ui-egui` | engine | Gantt Chart view |
| apps | `projectcraft`, `projectcraft-cli`, `projectcraft-web` | any | desktop shell (eframe), command line, the same window in a browser |

`cargo xtask layers` enforces that a crate depends only on lower layers and that nothing below L6 uses a UI toolkit, and that only `projectcraft-net` depends on a TLS or HTTP library. `cargo xtask wasm` checks that every crate up to L5, `ui-egui` and `projectcraft-web` builds for `wasm32-unknown-unknown`.

## Data flow
1. The UI or CLI calls `Session::run(id, params)`. Each `CommandSpec` declares a params JSON Schema and an effect (`read`/`edit`/`destructive`/`file`); params are checked against the schema first, so unknown or mistyped fields are refused.
2. The command edits a clone-protected `Project`; on error (or panic) the project is restored.
3. On a change, the old project goes on the undo stack and `model::schedule` recomputes `Session::schedule`.
4. The UI draws the task sheet and bars from `Session::project` and `Session::schedule`.

## Importing
`file.import` (`format`, `path`) and Open of a `.mpp`, workbook or `.csv` read the file with `interchange::import`: bytes in, a new `Project` and an `ImportReport` out, pure and deterministic. The project is validated as a `.projectcraft` file is and scheduled by ProjectCraft; nothing in the file's own dates is used: they are only compared, and each task whose dates differ is a report line. The session it makes replaces the open one whole (no undo back into the old project), keeps the report (`Session::import_report`), and has no file: Save asks for a `.projectcraft` name. Everything the project can't hold yet is a report line (converted, dropped or not yet imported, with where and why), never kept hidden.

A Microsoft Project file (`.mpp`, Project 2007 and later) is a Compound File, opened with the `cfb` crate. `interchange::mpp` decodes its tables into the Microsoft Project XML document Project would write for the same fields and imports that, so an `.mpp` and its XML give the same project and go through the same checks. An older `.mpp` is refused with what to do instead.

A plan's own file can also be Microsoft Project XML (`.xml`): Open keeps its path and Save writes it back. `Session::save_to` writes what an export does and, after the root element, a processing instruction with the whole plan as `.projectcraft` JSON and a hash of the XML before it (`interchange::with_own_part`). Other programs skip it. `Session::open` reads the plan from it while the hash holds, so nothing is lost; once another program has changed the file, it is read as any XML is, with a report.

## Exporting
`file.export` (`format`, `path`), File › Export and `projectcraft-cli export` write a copy with `interchange::export`: the project and its schedule in, text out, pure and deterministic (no clock, fixed order). The copy is written atomically; the project, its file and its undo history are unchanged. Only the format's own extension is accepted, so an export never writes a `.projectcraft` file. Every export comes with a report of what the file loses or changes, in the import report's shape (`interchange::Report`): a Microsoft Project XML export is imported again and compared with the project field by field, and a CSV lists what its table leaves out. `file.exportCheck` (the same params) works out the report and writes nothing; `projectcraft-cli export --no-loss` refuses an export with a loss.

A Microsoft Project file (`.mpp`, Project 2010's format) is written from scratch: the project's Microsoft Project XML put into the file's tables (`interchange::mpp`), in a container of ProjectCraft's own writing, with no times or random IDs, so the same project gives the same bytes. Project shows the dates and costs a file stores, so these are ProjectCraft's. Its report comes from importing the file again. It is experimental: the plans tested open in Microsoft Project, but others may lose something the report doesn't know of, so File › Export warns before every one, whatever the report says.

The task sheet's text comes from one place, `model::SheetText`: the whole project read once (rows, summaries, rolled-up work and cost, each task's assignments), then each cell as the sheet shows it. The Gantt Chart's sheet draws those cells and the CSV export writes them, so a CSV is always what the sheet shows. A plan whose columns were never changed shows Duration, Start, Finish, Predecessors and Resource Names, and its CSV, text file or workbook has Work, the costs, Deadline, Type and Effort Driven as well, so nothing is lost for not being on show.

## Scheduling
Times are offsets in working minutes from the first working minute of the project, counted on the calendar's working times; durations, lags and slack are working minutes, and a day of duration is the project's hours per day. The forward pass gives early start/finish per link kind (FS, SS, FF, SF, with lag); the backward pass from the latest early finish gives late dates; total slack is late start minus early start; slack ≤ 0 is critical. Offsets become moments (a date and a minute of the day) through one walk of the calendar.

A task with a work resource on a calendar of its own (the project calendar with the resource's own weekdays and exceptions on top, worked as they are, inside or outside the project calendar's working time) is worked assignment by assignment: each from the task's start for its own duration on its resource's calendar. The task spans its earliest assignment start to its latest finish; its late start is worked back on the same calendars. Offsets count the plan's working time: the project calendar, or, when a resource on a task works outside it (a Saturday, a project holiday, hours before or after the project's day), the project calendar with that time added, so every minute anyone works has an offset. Then every other task is walked on the project calendar too, lags count project-calendar working time (or the successor's task calendar's, if it has one), and slack and summary durations are converted back to it; in most plans nothing of this is needed. Calendars are counted, not copied: the project calendar is indexed once per schedule (its weekly pattern and its exceptions' corrections added up in date order), and each resource adds only its own days, so working minutes between two dates cost a few binary searches. Other tasks, those without resources included, are on the project calendar.

A project has several base calendars; one is the project calendar, and each resource's own is based on one of them. A calendar's named exceptions and work weeks are kept as rules, and the days they cover are worked out when they change, so the walk reads days only. On a day, a single day set by hand comes first, then the latest exception, then a work week, then the weekday. A task with a calendar of its own is worked in the time that calendar and each resource's share, or on it alone when resource calendars are ignored or nothing is shared. Before the walk, each such combination is turned into its differences from the project calendar, the same form a resource's own calendar has.

Not every task is worked straight through from where its links put it:
- **Manually scheduled** tasks hold the dates typed on them, which are inputs as actual dates are; their successors follow those dates.
- **Inactive** tasks keep their own dates and count for nothing: a task after one follows what that follows, and roll-ups and usage leave them out.
- **Elapsed** durations, lags and levelling delays run on a calendar where every hour is worked; a percent lag is worked out from the predecessor's duration at each schedule.
- **Split** tasks hold each break as the work done before it and its length in working time. The scheduler walks the work and the breaks together; `Schedule::segments` has the stretches worked, for the bars, the usage and the Microsoft Project XML.

A project scheduled from its finish date is still walked from its start. `Project::settle_start` works that start out after each edit: the latest day from which the plan, as soon as possible, ends in time, found by doubling back and then halving, so in a few dozen schedules at most. Its tasks are As Late As Possible by default.

`Schedule::project` is the whole project as one task, the sheet's row 0 (Project Summary Task).

## Resource usage
`model::usage` works out, from a project and its schedule, each work resource's work day by day and the days it is overallocated (regular work over the units it has that day × the day's working time on its calendar; overtime doesn't count). Each assignment's work is spread over the working minutes it spans on its resource's calendar (the span the scheduler recorded, or the task's start for the assignment's duration), rounded so the days add up to its work; the walk is bounded in total days. `Session::usage` works it out once per change, on first use; the Resource Sheet, the task sheet's indicator and the Resource Usage view read it. Materials and cost resources are not in it.

## Assignments
An assignment's work, units and duration hold each other through its task's type (`model::task_type`). Three more things shape it, all kept on the assignment:
- **Contour** (`model::contour`): how its work is spread over its duration. The shape's average is part of the sum, so a contoured assignment takes longer for the same work and units.
- **Delays** (`model::assignment_delay`): working time before it starts, its own and levelling's. The task lasts as long as its last assignment.
- **Overtime**: the part of its work done outside the working time. Only the rest, the regular work, makes its duration.

A resource's units can change over time (`model::availability`): Max Units is the figure at the project's start, and usage and levelling use each day's own.

## Custom fields
Tasks and resources each have the same 130 spare fields (`model::custom`): Text, Number, Flag, Cost, Duration, Date, Start, Finish and Outline Code, by number. A task or resource holds only the ones given a value, each of its field's own type; the project holds what a field is set up with: its name, its list, its formula and its roll-up. None of it moves a date.
- **Lists** (`model::lookup`): the values a field can take, as suggestions or the only ones. An outline code's list is a tree, and a code is the path to one of its values. Every code in use is in its list, so one typed that isn't is added.
- **Roll-ups** (`model::rollup`): what a summary shows in a field, worked out from its subtasks each time and never stored.
- **Formulas** (`model::formula`): what works out a task's or a resource's field from its other fields, in Visual Basic's terms. `Project::shown_fields` (and `shown_resource_fields`) works them out after the schedule, each after the ones it reads and then its roll-up; the session does it once a change and keeps the result with the schedule. A formula that asks what day it is gets the day the app gives.
- **WBS codes** (`model::wbs`): the outline number, or a prefix and a part for each level, worked out from the task's place. A code typed over one is kept until it is renumbered.

`interchange::custom` has each field's number in Microsoft Project XML, and `interchange::lookup` its lists.

## Reports
A **custom report** (`model::report`) says what to show and where, never the figures: its objects lie on one canvas as long as it needs to be, in tenths of a point, back to front. `interchange::report_data` works out what a chart or table shows (its own filter, sort and groups; the text is the sheets' own), `interchange::canvas` lays the objects out as page marks, and the screen draws the canvas while print and PDF cut the same marks into pages, so they can't differ. Fields are kept by their English names, custom fields by their original ones, and one a plan doesn't have is said on the object. Six built-in reports are definitions too (`interchange::builtin`); the others are drawn by `interchange::report`. The `report.` commands change nothing the schedule reads, so they don't schedule again.

A **picture** is kept in `Project.pictures` as the PNG or JPEG file it was, known by a number worked out from its bytes, so one used twice is stored once and undo's steps share it; one no report shows is dropped. A linked picture keeps only where its file is. `engine::pictures` alone reads links, when a report is drawn, printed or included, and hands `canvas` a copy of the plan with them stored in it, so nothing below the engine opens a file. `interchange::picture` reads the files; a page mark holds the file, which the screen decodes to a texture and the PDF embeds.

**Shapes and effects** are drawn in code. `interchange::shapes` gives each shape's outline; `model::CustomReport::settle` moves a joined line to its objects after every `report.` command, and `canvas` again where a table has pushed them down. A fill between two colours and see-through marks are marks of their own (`Mark::Blend`, `Mark::Solid`), written to a PDF as shadings and graphics states. Charts with depth and the bevel are flat shapes drawn back to front. `interchange::effects` makes what is blurred (shadow, glow, soft edges, reflection) and turned pictures into PNGs, as a PDF can't blur, so screen and print show the same dots; together they are limited, and past that an object is drawn without its effects and says so. Text can't be made a picture without its font's outlines: its shadow and glow are faint copies of it, and it has no other effect.

The **report library** (`engine::library`) is a folder of the settings, `reports`, with a file for each report: the report, its stored pictures, and what the custom fields it uses were called. The same file is what a report is shared as. The program says where the folder is; a page in a browser has it in memory, and the shell keeps each file in the browser's storage. Taking one into a plan makes a copy, as one undo step.

## Levelling
`model::level` delays tasks until no resource has more regular work than room, a round at a time, each round a reschedule; the rounds are capped by the plan's size. `LevelOptions` says how much time to look at together, which task gives way, and what to leave alone. Its default is what Level All does.

A plan keeps its own (`Project::leveling`), and Level All uses those. With `automatic` among them, `Session` levels in the same step after a command that changed tasks, assignments, resources, calendars or options, when that leaves a resource with too much to do; so the app, the CLI and an assistant get the same dates. Opening, undo and redo never level.

## Costs
**Progress over time.** `model::done` works out how much of each task was done on each day, from its actual start and the days typed; `Project::earned_value` and `Project::earned_through` share it, so the Earned Value table and the report's chart agree at the status date. A **progress record** (`model::history`) is another thing: what the plan said on a status date, stored when asked and never worked out again. Each record holds only the tasks that changed since the one before, and the undo history shares them (`Arc`). The scheduler reads neither.

An assignment's cost is its regular work at its standard rate and its overtime at its overtime rate, rounded once, plus the cost per use for each unit assigned (a material's once). Each resource has five rate tables, and a table's rates can change on a date. When they do, the cost depends on when the work happens: the scheduler's tracking pass spreads the work over its days, as the usage does, and prices each day at the rate in force. So costs are read from the schedule (`Schedule::assignment_amounts`); `Project::assignment_cost` without one uses each table's first rates.

**The critical chain** (`model::chain`) is a way of laying the plan out, not another scheduler: `start_chain` gives tasks their focused durations, levels them (each order tried, the earliest finish kept), links those that wait for a resource, and adds buffers as ordinary Fixed Duration tasks marked as such. What it changed is kept beside the plan (`ChainPlan::before`, `tied`, `cut`), so `stop_chain` puts it back. After each reschedule `settle_buffers` shortens every buffer by what its chain ends after its plan, and the plan is scheduled again; this is bounded. How the buffers stand is kept, one reading a status date, as the status date moves on. `model::chain_sim` schedules the plan with durations drawn between focused and safe from a seeded generator, some runs at a time so a window stays live. In Microsoft Project's formats the durations and buffers go in custom fields nobody uses (`interchange::chain_fields`), and an import that finds them turns the critical chain on from them.

**Earned value** (`model::earned`) compares the baseline's cost with the work done and the money spent up to a date: the status date, or the day the app gives when there is none. The model never reads a clock. A baseline holds totals, so its cost is spread evenly over the working time between its dates.

**Arranging rows** (`model::arrange`) filters, sorts, groups and folds the task sheet. The project holds the arrangement; `Session::rows` works the list of rows out once per change, and the sheet and its bars read it. It changes only what shows: IDs, links, outline and dates stay as they are, and a saved or exported file holds every task. A group's totals (`model::group_totals`) come from a made-up summary task over the group's rows, so the roll-ups, formulas and cells are those of any summary.

**Tables**: `interchange::Table` lists each task table's columns once, for the sheet and for CSV. `model::figures` works out the columns nobody types: late dates, slack, baseline and remaining amounts for tasks, and each resource's totals.

**Views**: each view of the window is one file of `ui-egui` that draws from `Session` (its schedule, usage and rows) and changes the plan only through commands, a drag included.

**The ribbon** (`ui-egui`'s `ribbon.rs`): tabs, each a table of named groups, and a group one function that draws its buttons. The same function fills the ribbon, or a menu when the window is too narrow for the group. Alt shows key letters, given out in the order the buttons are drawn, so a new button gets one by itself. The everyday icons are Lucide's, a font of those used (`assets/lucide-subset.ttf`); those of scheduling are our own, drawn in code (`icons.rs`).

**Excel workbooks** are read by `interchange::xlsx_import`: the first sheet with a Task Name column becomes the text a CSV of it would hold, and goes through the CSV importer, so one set of rules reads both. Its parts are unpacked by `interchange::zip` with `miniz_oxide`. They are written by `interchange::xlsx`. The task sheet's cells are the ones CSV writes (`csv_export::Cells`); dates, money, percentages and lengths of time go as numbers. The owner's text is only ever a string cell, so a spreadsheet can't run it as a formula.

**Printed pages** (`interchange::print`) are lists of marks (`page::Mark`: shapes, lines, text). The PDF writer (`interchange::pdf`) writes them and the Print dialog's preview draws them, so the two can't differ. Text goes into a PDF in hexadecimal, so a task's name can't end its string. The font is Helvetica, which every reader has: characters outside Western European ones print as `?`, and the export report counts them. `interchange::report` lists what can be printed (`Printout`): the task sheet, the Resource Sheet, the Calendar, the Network Diagram, the Team Planner and the reports, whose figures are the ones the tables show. `interchange::views` places the Network Diagram's boxes and the Team Planner's lines for the screen and for paper.

## Security
What the program protects, from whom, and which code does it: [threat-model.md](threat-model.md).

## Revision history
| Date | Change | Summary |
|---|---|---|
| 2026-10-15 | major | First version |
| 2026-10-16 | minor | Command schemas and effects; links to private planning docs removed |
| 2026-10-16 | minor | Link to the threat model |
| 2026-10-16 | minor | The scheduler counts working minutes |
| 2026-10-16 | minor | Resource calendars |
| 2026-10-17 | minor | Resource usage and overallocation |
| 2026-10-17 | minor | Resources work outside the project calendar's working time (#95) |
| 2026-10-17 | minor | `interchange` crate (L2) and `file.import`: Microsoft Project XML import (#97) |
| 2026-10-17 | minor | CSV import (#103) |
| 2026-10-17 | minor | Imports compare the file's dates with the scheduler's (#98) |
| 2026-10-17 | minor | Microsoft Project XML export, `file.export` (#102) |
| 2026-10-17 | minor | CSV export; the sheet's text in one place, `model::SheetText` (#104) |
| 2026-12-20 | minor | Export reports and `file.exportCheck` (M4b) |
| 2026-12-21 | minor | Importing Microsoft Project files (`.mpp`) through `interchange::mpp` and `cfb` |
| 2026-12-21 | minor | Microsoft Project files written (experimental) |
| 2026-12-22 | minor | Several base calendars, task calendars, exceptions and work weeks as rules |
| 2026-12-22 | minor | Manual, inactive, elapsed and split tasks, scheduling from the finish, the project summary task |
| 2026-12-22 | minor | Cost rate tables: costs from the schedule when a rate changes on a date |
| 2026-12-22 | minor | Availability, contours, assignment delays, overtime and levelling options |
| 2026-12-23 | minor | Custom fields, lists, outline codes, roll-ups and WBS codes |
| 2026-12-23 | minor | Earned value |
| 2026-12-23 | minor | Arranging rows |
| 2026-12-23 | minor | Tables |
| 2026-12-23 | minor | Views |
| 2026-12-23 | minor | Excel workbooks |
| 2026-12-23 | minor | Printed pages and PDF |
| 2026-12-23 | minor | Reports |
| 2026-12-23 | minor | Formulas in custom fields |
| 2026-12-23 | minor | Printed Network Diagram and Team Planner |
| 2026-12-23 | minor | Excel workbooks are read |
| 2026-12-24 | minor | MCP server |
| 2026-12-24 | minor | The ribbon |
| 2026-12-25 | minor | The browser app, and the engine's files in a page's memory (`disk`) |
| 2026-12-25 | minor | The critical chain |
| 2026-12-26 | patch | `.mpp` in File › Export, with a warning |
| 2026-12-26 | patch | Links through inactive tasks; a lag on its successor's task calendar |
| 2026-12-26 | minor | Levelling delays in calendar time |
| 2026-12-27 | minor | Progress by day and progress records |
| 2026-12-27 | minor | Reports of one's own |
| 2026-12-27 | minor | Pictures in reports |
| 2026-12-27 | minor | The report library |
| 2026-12-27 | minor | Shapes and effects |
| 2026-12-28 | minor | Group totals and automatic levelling |
| 2027-01-02 | minor | `net` crate (L2): the one place that connects |
