# Roadmap

> **Last reviewed:** 2026-10-17 · **Last updated:** 2027-01-02 · **Change list:** minor (0.1.0, the first release) · **Target:** Microsoft Project (desktop)

ProjectCraft aims for parity with Microsoft Project's scheduling, as its documentation describes it. Each roadmap milestone has a pass/fail checklist; it is reached when every item passes.

## Headline numbers (2026-10-17)

| Number | Value | Kind |
|---|---|---|
| M1 tickets done | **16 / 16**, plus follow-ups #26, #28, #37, #39 | measured (GitHub issues) |
| M2 tickets done | **11 / 11** (#51–#61, levelling #61 included), plus #65 Project Options | measured (GitHub issues) |
| M4 tickets done | **9 / 9** (#97–#105) | measured (GitHub issues) |
| Commands / crates | 39 commands · 5 crates, 2 apps, `xtask` | measured (`projectcraft-cli commands`, source) |
| Tests | 550 `#[test]`s; property tests in 21 modules: the file reader, the MSPDI reader, Microsoft Project XML and CSV export round trips, its calendars, task fields and resources and costs, the CSV reader, the duration, predecessor and Resource Names parsers, outline changes, working times, resources, task types, costs, resource calendars, resource usage, levelling and the scheduler; files saved by M1 checked against the dates M1 gave them; three Microsoft Project XML parity fixtures checked against the dates Project works out | measured (source) |
| Builds verified | Windows, macOS and Linux (CI on each), the browser build (wasm) | measured |
| Reschedule time | 200 tasks: ~0.1–0.3 ms (gate 10 ms); 200 tasks with 30 resources on their own calendars and 300 assignments: ~1.3 ms on a developer machine (gate 10 ms); 2,000 tasks: ~2–5 ms; working time counted in minutes since M2 | measured (`cargo xtask perf`, release, CI runners) |
| Resource Names edit | 1,000 names on 5,000 tasks and 20,000 assignments: ~40–60 ms (gate 100 ms) | measured (`cargo xtask perf`, release, CI runners) |
| Level All | 200 tasks, 30 resources, 300 assignments: ~0.5–0.9 s on a loaded developer machine (gate 2 s); 5,000 tasks with 20,000 assignments ~0.1–0.3 s; 1,000,000 assignments stop at their round cap in ~5–10 s (gate 20 s) | measured (`cargo xtask perf`, release) |
| Microsoft Project XML import | 2,000 tasks, 30 resources, 300 assignments (2 MB), as Open does it (read, scheduled, compared with the file's dates): ~20 ms (gate 1 s) | measured (`cargo xtask perf`, release) |
| Microsoft Project XML export | the same plan: ~5 ms (gate 1 s) | measured (`cargo xtask perf`, release) |
| CSV export | the same plan, every column (194 KB): ~3 ms, importing it again ~7 ms (gate 1 s); 20,000 tasks (2 MB) ~30 ms | measured (`cargo xtask perf`, release) |
| Releases | 0.1.0 (December 2026), 0.2.0 (January 2027) | measured |

## M0 — Foundations ✅ (2026-10-15)
- [x] Workspace, layering, `cargo xtask ci`, CI on three systems
- [x] Tasks, milestones, FS/SS/FF/SF links with lag, project calendar
- [x] Critical-path scheduler with slack, refusing loops
- [x] Command registry, undo/redo, failed commands change nothing, hostile-params test
- [x] Gantt Chart view (task sheet + bars), `.projectcraft` JSON, CLI

## M1 — A plan you can run a real project on ✅ (2026-10-16)
- [x] Command param schemas and effects; `format_version`
- [x] Summary tasks (outline levels, indent/outdent, rolled-up dates; summary links and constraints hold their subtasks; circular outline changes refused)
- [x] ID as row number, Unique ID stable; insert, move and delete rows; selection and keyboard
- [x] Calendar exceptions and the timescale (weeks/months, zoom)
- [x] Constraints (Start No Earlier Than, Must Finish On…; As Late As Possible since #122) and deadlines; negative slack warning
- [x] Atomic save, Open/Save dialogs, autosave (on by default), recovery copy, recent files
- [x] About 15 worked examples citing Project's documentation; 200 tasks under 10 ms
- [x] Theme tokens (light/dark), `tl!` translation, look checked in screenshots (`ui_shot`)

## M2 — Resources and assignments ✅ (2026-10-17)
- [x] Working time in hours and minutes: part-day durations, working hours in calendars, files from M1 open with the same dates
- [x] Resource Sheet: work, material and cost resources
- [x] Assignments: Resource Names column, Assign Resources dialog, material quantities
- [x] Task types (Fixed Units, Fixed Duration, Fixed Work) and effort-driven scheduling, as Microsoft Project documents them
- [x] Resource calendars (leave and part-time working)
- [x] Costs: rates, cost per use, fixed costs, cost resources, rolled up to the penny
- [x] Overallocation shown in red; Resource Usage view
- [x] Stretch: manual resource levelling (delays only)
- [x] 200 tasks with 30 resources and 300 assignments reschedule under 10 ms

## M4 — Microsoft Project XML and CSV in and out ✅ (2026-10-17)
Imports open as a new project, dates recomputed by ProjectCraft's scheduler, with an import report of what was converted or dropped and which tasks' dates differ from the file's.
- [x] Tracer (#97): Open of a Microsoft Project XML file (or `file.import`, or `projectcraft-cli … --import FILE`) makes a new, untitled project of the file's task names, outline levels and durations and the project calendar's working week, scheduled by ProjectCraft, with the import report; the rest of the file is reported as converted, dropped or not yet imported
- [x] Calendars (#99): the project calendar comes in exactly, its weekday working times and its exceptions (non-working, or working with their own times; recurring ones worked out to their days); each other base calendar and each task calendar is a report line
- [x] Task fields (#100): each task's constraint (all of Project's types and their dates; As Late As Possible exactly since #122), deadline, task type and effort-driven setting, and the project's default task type and new-tasks-effort-driven option, come in exactly; priority and leveling delay too since #102; baselines, actuals and % complete (imported since M3), notes, hyperlinks, custom fields, splits and recurring tasks are a Dropped line each
- [x] Links (#98): Microsoft Project XML links of all four types come in with their lags and leads; elapsed and percent lags as they are (since M8); links to tasks not in the file, in other projects, to the task itself, repeated, between a summary and its own subtask, or closing a loop are dropped with a line; each task whose Start or Finish as ProjectCraft schedules it differs from the file's is a "Dates differ" line (task, file dates, our dates)
- [x] Resources, assignments and costs (#101): work, material and cost resources come in with their Max Units, standard and overtime rates, cost per use, Accrue At and own calendars (part-time weeks, leave); assignments with their units and work (a material's quantity, a cost resource's amount); task fixed costs; the currency's code, symbol and decimal places, amounts read exactly into its minor units; costs match the file's to the penny
- [x] CSV import (#103): Open of a `.csv` (or `file.import` with format `csv`, or `--import`) makes a new, untitled project named after the file; UTF-8 with or without a BOM, comma or semicolon found from the heading row; `Task Name` required; `Duration`, `Predecessors` (by row), `Resource Names`, `Outline Level`, `Constraint Type` and `Constraint Date`, and `Deadline` read; every other column, and every cell that can't be read, is an import-report line
- [x] Microsoft Project XML export (#102): File › Export › Microsoft Project XML… (or `file.export` with format `mspdi`, or `projectcraft-cli export SOURCE --format mspdi OUT.xml`) writes a copy of everything the project holds, with Unique IDs as UIDs, rows as IDs, and ProjectCraft's computed Start, Finish and slack; export → import → export is byte for byte the same and import → export → import the same project. Export gaps: a material used at a rate (`2 tons/d`) is written as the quantity it uses (the published schema has no rate field); a resource weekday set to the project's own times is written as following the project calendar; an assignment's duration is worked out again from its work and units (within a minute); the column chooser and the assignment-units option are not written
- [x] CSV export (#104): File › Export › CSV… (or `file.export` with format `csv`, or `projectcraft-cli export SOURCE --format csv OUT.csv`) writes the task sheet: ID, Task Name and the shown columns in the column chooser's order with their headings (hidden columns are not written), every cell exactly as the sheet shows it, and an `Outline Level` column when the plan has summary tasks; UTF-8 with a byte order mark, commas, CRLF, RFC 4180 quoting; Task Name and Resource Names cells that start like a spreadsheet formula get an apostrophe in front, which the CSV import takes off. The CSV import now also reads `Fixed Cost`, `Type`, `Effort Driven`, `Priority` and `Leveling Delay`, keeps a quoted name's spaces, takes the currency from the amounts' symbol, and makes a new resource named with an amount a cost resource and with a quantity a material. Export → import gives the same tasks in every column it reads. CSV gaps: Work, Cost, Start and Finish are worked out again, not read (a CSV holds no rates, calendars or constraints; the earliest Start is the project start), so a summary's rolled-up Duration can differ too; a resource's rates and Max Units aren't in a CSV; a lag too small to show (`+0w`) comes back as none; amounts in a currency ProjectCraft doesn't know read as unreadable; with the decimal units format a work resource's units (`0.5`) read as a material's quantity
- [x] Acceptance (#105): parity fixtures in `crates/interchange/tests/fixtures/parity/`, each with the Start and Finish dates Microsoft Project works out written in it and a `.expected` list of the "Dates differ" lines accepted as gaps below (any other difference fails the test, and so does a listed one that stops happening); a fixture made in Microsoft Project, ProjectLibre or GanttProject with invented tasks is added by dropping it and its `.expected` in the folder, with an `ATTRIBUTION.md` row. Three hand-written from Microsoft's published schema and scheduling rules: summaries, all four link types with lags and a lead, every constraint type, a deadline, holidays and a working Saturday morning (dates all match); resources on their own calendars, assignments, each task type and costs (dates all match); and each conversion below that moves dates (five accepted differences; As Late As Possible, the sixth, matches since #122). Every import fixture also round-trips through export. `cargo xtask perf` gates importing a 2,000-task Microsoft Project XML file under 1 s (about 20 ms)

Import gaps, until later work closes them (each is a line in the import report):
- Converted, and the task's dates can differ from the file's: an assignment's elapsed delay becomes the same number of working units (`3ed` is `3d`; a task's is kept since M142); contours other than flat become flat (a contoured assignment may finish sooner); a task's duration is its longest assignment's (work ÷ units on the resource's calendar), reported when that isn't the file's
- Converted, dates unaffected: a variable-rate material becomes a fixed quantity; an assignment on rate table B–E is costed at table A; budget resources become ordinary resources; inserted projects come in as ordinary tasks; a deadline is held to the day
- Dropped: rate tables B–E, rates and availability that change over time, overtime work, assignment delays, fixed-cost accrual at the start or end, timephased data
- Dropped since tracking (M3): interim plans, timephased actuals and baselines, Physical % Complete, actual overtime; actual work and cost are worked out by ProjectCraft and compared (a Converted line where the file's differ); a summary's progress comes from its subtasks; a baseline's saved date and a Milestone mark, which MSPDI has no field for, travel in a custom field of ProjectCraft's own (Text30, aliased ProjectCraft), so ProjectCraft round trips keep them
- Dropped for now: custom fields, outline codes, resource contact details, recurring tasks (their occurrences come in as ordinary tasks)
- Read by the published schema, not yet checked against a file saved by Microsoft Project (a file the owner makes in Project with invented tasks settles each): a percent lag's `LinkLag` read as tenths of a percent; `LevelingDelay` read as tenths of a minute, like `LinkLag` (Microsoft's element page shows `3` with the days format for three days); rates read per hour of work (per unit for a material) and every amount as a plain decimal of the currency; an `xs:duration` day (`P1D`) read as 24 hours (Project writes hours, `PT24H0M0S`); the Duration Project writes for a task whose assignments are on different calendars
- CSV: a file with no `Start`, `Actual Start` or constraint date starts on 1970-01-01, with a line saying so; since M3 the Tracking and Variance tables' columns and Milestone come in and go out (Actual Cost, Actual Work and Start, Finish and Duration Variance are worked out, so not read; only Baseline, slot 0, has columns); CSV export writes no constraints (the task sheet has no constraint column) and no calendar
- Not yet: appending or merging into the open project; a CSV column-mapping wizard

## M3 — Baselines, % complete, actuals, tracking Gantt (built 2026-12-20, awaiting the owner's review)
Record what happened and compare it with what was agreed; actual dates are scheduler inputs that hold a task where it really ran, and the scheduler still computes every date
- [x] Status date (#125): `project.setStatusDate`, saved in file format 3; a status-date line on both Gantts
- [x] Baselines (#126): eleven slots, whole project or selected tasks (their summaries recalculated), overwrite asks first, Clear Baseline, saved in the file and in Microsoft Project XML and CSV
- [x] Progress and actual dates (#127): `task.setProgress` with Microsoft Project's update rules (% complete, actual start and finish, actual and remaining duration); an actual start holds the task over links and constraints (negative slack and a warning on a conflict), completed tasks are never critical, levelling never moves a started or completed task
- [x] Roll-ups and variance (#128): summary % complete weighted by duration; actual and remaining work and cost per assignment, task, summary and project; start, finish, duration, work and cost variance, blank without a baseline
- [x] Update Project (#129): % complete as scheduled through the status date, whole project or selected tasks; refused without a status date
- [x] Milestone mark (#130): yes, no or auto; a marked milestone is drawn as a diamond at its start
- [x] Tracking Gantt (#131): each bar over its baseline bar with progress filled to its complete-through moment in working time; Entry, Tracking and Variance tables; Set Baseline, Clear Baseline, Update Project and Status Date (a date picker) dialogs; Task Information's General tab (name, duration, % complete, priority; dates shown); light and dark
- [x] Acceptance (#132): a tracked parity fixture with hand-worked dates; every new action a command in `hostile_params_never_panic`; a 2,000-task plan with a baseline and half its tasks in progress reschedules under the 10 ms gate (about 3 ms)
- Not yet checked against Microsoft Project itself: where a marked milestone with duration draws its diamond (its start), and whether 100% sets Actual Finish to the scheduled finish (Microsoft's documented default) or the status date
- Not in M3: earned value, progress lines, timephased actuals, splits and rescheduling uncompleted work, entering progress on summaries, typed actual costs, overtime, interim plans

## M4b — Know what an import or export keeps
Moving a plan between ProjectCraft and Microsoft Project never loses anything silently
- [x] Export report: before writing Microsoft Project XML or CSV, ProjectCraft says what the file won't keep and asks first (Save anyway or Cancel); an export that loses nothing just saves
- [x] Microsoft Project XML losses are measured by reading the export back, not guessed
- [x] CSV lists what the chosen table leaves out, only for what the plan holds
- [x] The report is a command result too: an export check that writes nothing, and a CLI option that refuses a lossy export
- [x] A map of every Microsoft Project field and what happens to it each way (`crates/interchange/tests/field_map.rs`), with the gaps listed here until closed

Gaps, each a line in the import report:
- [x] A link on an assignment (M56)
- [x] Tasks of other plans (M37)

## M6 — Open Microsoft Project files (.mpp) (in progress)
Open a plan saved in Microsoft Project's own file format (Project 2007 and later) as a new project, with the same import report as Microsoft Project XML; and write one, once Microsoft Project is known to open what ProjectCraft writes. Microsoft Project XML stays the safe way back to Project

## M7 — Calendars (built 2026-12-22, awaiting the owner's review)
Every calendar a Microsoft Project plan can have, kept as it was made
- [x] Several base calendars (Standard, 24 Hours, Night Shift or a copy to start from): new, rename, delete, and any of them as the project calendar; each work resource's own calendar is based on one of them
- [x] Task calendars: a task is worked in the time its calendar and its resources' share, or on its calendar alone
- [x] Exceptions with a name that repeat daily, weekly, monthly or yearly, and work weeks for part of the year; they stay as made and can be changed
- [x] Microsoft Project XML and `.mpp` files keep all of them both ways
- [x] Change Working Time: a month view that says which rule makes each day, Exceptions and Work Weeks tabs; Task Information's Calendar; the Resource Sheet's Base Calendar
- Not yet checked against Microsoft Project itself: which of two exceptions on one day wins (the later one here)

## M8 — The full task model
- [x] Task notes, hyperlinks, WBS codes and estimated durations
- [x] Inactive tasks: kept in the plan, counted for nothing
- [x] Manually scheduled tasks: typed dates that links and calendars don't move, Respect Links, and an option for new tasks
- [x] Elapsed durations and lags (`3ed`: nights and days off included) and percent lags (`+50%` of the predecessor's duration)
- [x] Schedule from the project finish date: tasks as late as possible, the start worked out; Project Information sets either date
- [x] Split tasks: the work stops and resumes, bars in pieces, no work in the gaps; Microsoft Project XML keeps them both ways, an `.mpp` file doesn't yet
- [x] Project summary task (View ▸ Project Summary Task: the whole project as row 0), Move Project, Mark on Track, and an option for new tasks to have estimated durations

## M9 — Resources and costs (built 2026-12-22, awaiting the owner's review)
- [x] Resource Information: email, code, booking type, generic, budget and inactive marks, notes and a hyperlink
- [x] Cost rate tables A to E with effective dates: work costs the rate in force on its day, and each assignment picks a table
- [x] Availability over time: periods with their own units, which overallocation and levelling follow
- [x] Work contours: the seven named shapes
- [x] Assignment delays, levelling delays and notes
- [x] Overtime work: part of the work, outside the working time, at the overtime rate
- [x] Levelling options: by the day, week or month, the order, a range of dates, only within slack, one resource, proposed resources, and keeping the delays there are

## M10 — Custom fields and outline codes
- [x] Custom fields on tasks and resources: Text, Number, Flag, Cost, Duration, Date, Start and Finish, each with a name of its own
- [x] Kept in Microsoft Project XML and `.mpp` files
- [x] Custom Fields tabs in Task and Resource Information, the Custom Fields dialog, and custom fields as task sheet columns
- [x] Lookup tables
- [x] Outline codes
- [x] WBS code definition and renumbering
- [x] Roll-ups on summary tasks

## M11 — Views, tables, filters and earned value
- [x] Earned value: planned and earned value, actual cost, variances, indices and the forecast at completion
- [x] Sort, filter, group and highlight, and hiding a summary's subtasks
- [x] Tables for tasks and resources, and custom fields on the Resource Sheet
- [x] Task Usage and Resource Graph
- [x] Calendar and Network Diagram
- [x] Timeline and Team Planner
- [x] Details split, Gantt formatting and project statistics

## M12 — Output: Excel, PDF, print and reports (in progress)
- [x] Excel workbook export: tasks, resources and assignments, with numbers a spreadsheet can add up
- [x] PDF of the task sheet and its Gantt bars, page setup and preview
- [x] Print the Resource Sheet and Calendar
- [x] Reports: Project, Cost and Resource Overviews; Critical, Late and Upcoming Tasks; Milestones
- [x] Excel workbook import (M70)

## M13 — Everyday editing
- [x] Cut, copy and paste tasks, also to and from spreadsheets; Fill Down
- [x] Find and Replace, Go To
- [x] Recurring tasks
- [x] Interim plans and the critical slack limit

## M14 — The smaller gaps
- [x] Compare Projects, tab-separated text files, `.mpt` templates opened
- [x] Formulas in custom fields
- [x] Graphical indicators
- [x] Week start and fiscal year

## M15 — New plans, critical paths and Gantt bars
- [x] New, and New from Existing for templates
- [x] Next Overallocation
- [x] A critical path for each chain of tasks
- [x] Which baseline the bars show, and slippage
- [x] A colour for a task's text and its bar

## M16 — Scheduling options
- [x] Constraint dates that give way to links
- [x] Autolink
- [x] New tasks that start today

## M17 — Printing the other views
- [x] A legend, and the project summary row
- [x] The Network Diagram and the Team Planner

## M18 — Resources: the form, formulas and marks
- [x] A Resource Form to edit in, and assignments' units in both forms
- [x] Formulas and graphical indicators in resource fields

## M19 — Bar styles
- [x] A colour for each kind of bar, lines between rows, and shading of days off

## M20 — Resource pool
- [x] A plan takes another's resources, with their rates, availability and calendars
- [x] Overallocation and levelling that allow for the work of other plans

## M21 — Assignment work
- [x] One assignment's work, typed in the Task Form and the Resource Form

## M22 — Usage views on paper
- [x] Resource Usage, Task Usage and the Resource Graph, printed and as PDF
- [x] An export to Microsoft Project XML says which dates Project can't hold

## M23 — Page setup
- [x] Your own headers and footers
- [x] A scale, or fitting to a number of pages

## M24 — Text styles
- [x] A text colour for critical, late, milestone and summary rows

## M25 — Several plans open
- [x] New Window and Open in New Window, a plan open in one at a time

## M26 — More from a `.mpp`
- [x] Outline codes with their lists, assignment notes, options and earned value settings come in
- [x] The break in a task that stopped and resumes later comes in
- [x] Assignment notes, options and earned value settings go out
- [x] A material's days no longer split a task when a Microsoft Project XML file is imported
- [x] Splits still to come checked against a file from Microsoft Project
- [x] Contours and splits of work not begun go out (M46)
- [x] Outline codes go out with their values (M47)
- [x] Contours and splits of work under way go out (M48)

## M27 — A plan's and a task's details
- [x] Project Properties: subject, author, manager, company and category, for headers and footers too
- [x] A task's contact, Hide Bar, and when its fixed cost accrues
- [x] A person whose work leveling leaves alone

## M28 — Money defaults
- [x] The currency symbol before or after an amount, with or without a space
- [x] Standard and overtime rates new people start with, and when new fixed costs accrue

## M29 — Budgets
- [x] Budget resources, each with an amount of work, material or money for the whole project
- [x] Budget Work and Budget Cost beside the plan's own, on the project summary row and in the Resource Sheet
- [x] A budget spread over time (M50)
- [x] Budgets in a `.mpp` (M84)
- [x] Budgets as baselines saved them, in a `.mpp` (M112)
- [x] What a task without resources cost by day, in a `.mpp` (M113)
- [ ] The same beside resources or a fixed cost (the export report names them)
- [x] The days of a baseline's budget of work or material in a `.mpp` (M115)
- [x] A plan linked to one of our `.mpp` files opens in Microsoft Project by itself, and follows a change to it (M117, confirmed 2026-12-25)

## M30 — Work around the status date
- [x] Entering progress can move the done part back, or the rest forward, to the status date, splitting the task between them
- [x] Update Project: 0% or 100% only, and rescheduling unfinished work to start after the status date

## M31 — Parts to the status date
- [x] Move the selected tasks' completed or incomplete parts to the status date
- [x] A task's own leveling options kept for Microsoft Project, in XML and `.mpp`

## M32 — Late predecessors
- [x] The rest of a task in progress waits for a finish-to-start or start-to-start predecessor that turns out late, unless tasks in progress aren't split
- [x] A task's break is counted in the working time of whoever works on it
- [x] The same for a task started with nothing done yet (M51)
- [x] And for a late predecessor of its summary (M78)

## M33 — Leveling that splits
- [x] Leveling splits work under way, and what is left of a started task, instead of delaying it whole
- [x] Only the overallocated resource waits when others work on the task too
- [x] Both on by default, each with a box in Leveling Options and in Task Information
- [x] Clear Leveling takes away only what leveling added
- [x] A split of one assignment rather than the whole task (M40)

## M34 — Typed actual costs
- [x] Actual costs typed for a task or one resource on it: any time where Project Options don't have them calculated, else once the task is complete
- [x] The remaining cost still comes from the remaining work, and the cost is the two together
- [x] Kept in Microsoft Project XML, with the options to spread costs and % complete to the status date

## M35 — Costs day by day
- [x] Task Usage and Resource Usage show work, work done, cost, actual cost or cumulative cost in each day
- [x] Typed actual costs and % complete spread to the status date, when asked
- [x] Several figures at once (M39)
- [x] Typing work into a day (M40)
- [x] The other figures on paper (M41)

## M36 — Leveling by the hour
- [x] Leveling minute by minute or hour by hour: two tasks at the same time clash though the day has room for both
- [x] Manually scheduled tasks leveled when asked
- [x] Contours and work typed by day counted by the minute and hour (M45)
- [x] Other plans' work counted by the minute and hour (M54)

## M37 — Links between projects
- [x] A task can follow one of another plan: it gets a row here, held at its dates there, and only the other plan can change it
- [x] Links Between Projects: what has changed in the other plan, to accept
- [x] Kept in Microsoft Project XML both ways
- [x] The other plan shows what follows it too, once told where to look (M60)
- [x] Links between projects read from a `.mpp` (M83)
- [x] A link to one task of another plan written to a `.mpp` (M88)
- [x] Links to any number of tasks of several plans in a `.mpp`, both ways (M100)
- [x] Inserted projects read from a `.mpp` and Microsoft Project XML as links, filled when the links are updated (M100)
- [x] Inserted projects written to a `.mpp`: one whose tasks aren't here as the link to its file, one with its tasks as this plan's own (M114)

## M38 — A start screen
- [x] The program opens on a start screen: a blank project, one from another plan, a template or a recent file; it can be turned off
- [x] Five templates of our own, done by roles rather than people
- [ ] Templates in other languages

## M39 — Several figures in the usage views
- [x] Work, work done and the costs together, a line of each under every task and resource

## M40 — Work typed by day
- [x] An assignment's work on a day typed in Task Usage or Resource Usage; none splits that resource's work alone
- [x] Kept in Microsoft Project XML both ways, day by day
- [x] Actual work typed by day (M42, M43)
- [x] Actual costs typed by day (M49, M52)
- [x] Typed days kept in `.mpp` until work starts, both ways (M79)
- [x] Typed days in `.mpp` once work has started (M86)
- [x] Typed days together with a split of the whole task, in both kinds of file, before work starts (M91)
- [x] The same in Microsoft Project XML once work has started (M92)
- [x] Delays, leveling delays and overtime of assignments whose work has started, and delays of contoured ones, in `.mpp` both ways (M96)
- [x] Work done counted by the time the task has reached, for each resource, as Microsoft Project counts it (M96)
- [x] The same in a `.mpp` with a delay (M101), and overtime beside a break or a contour (M102)
- [ ] Typed days together with a split in a `.mpp` once work has started, and overtime beside typed days (the export report names them)

## M41 — Usage figures on paper
- [x] Task Usage and Resource Usage print, and save as PDF, the figures the view shows, with materials and costs listed when there is money to show

## M42 — Actual work typed by day
- [x] The work done on a day typed in the usage views; what is left of the day is still to do, after the rest
- [x] The same where several resources work on a task (M43)

## M43 — Progress of each resource on a task
- [x] Each assignment can hold actual work of its own; the task is as far on as all of it together
- [x] Kept in Microsoft Project XML and `.mpp`, both ways
- [x] A started task waiting for a late one keeps its dates through Microsoft Project XML (M44)
- [ ] A split where two resources on different calendars finish a minute apart keeps its length in Microsoft Project XML

## M44 — Late predecessors held to the last moment
- [x] An As Late As Possible predecessor that can't start at its latest start no longer moves the project later round after round when a started task waits for it: such tasks are scheduled as soon as possible instead

## M45 — Leveling by the minute as work is spread
- [x] A work contour, or work typed by day, counts at the units of each stretch, and not at all on a day typed as none
- [x] The same on a task that is split (M58)

## M46 — Contours and splits in a `.mpp`
- [x] The work of an assignment not begun is written as it is spread: by its contour, with its task's breaks
- [x] A split opened in Microsoft Project

## M47 — Outline codes in a `.mpp`

- [x] A task's and a resource's outline codes go out as the listed values they are
- [x] Each code's list goes out: its values, their descriptions, and what parts the levels
- [x] A code's list comes in even when nothing uses it
- [x] The names of custom fields are written the way Microsoft Project keeps them
- [x] Which codes a list allows, and each level's kind and length (M97)
- [x] The lists of text, number and date fields (M98)
- [x] The lists of cost, duration, start and finish fields (M108; a flag field has none)
- [x] Formulas, what summary tasks show, and the marks of number fields, both ways (M98)
- [x] The marks of other fields, and formulas that read the project's own dates and hours (M109)
- [x] Filters and marks for values within a range, or out of it (M110)
- [x] Other marks for summary tasks than for the rest (M111)

## M48 — Work under way in a `.mpp`

- [x] What is left of a contoured or split task goes out from where it resumes, with when it stopped
- [x] A task waiting for a late predecessor keeps its wait
- [x] The rest of a contour is recognised when a file comes in, so nothing is said to be dropped
- [x] A break already past, both ways (M79)
- [x] Work done typed by day, in `.mpp` (M86)
- [x] Work done typed by day, in Microsoft Project XML (M90)
- [x] Past breaks checked in Microsoft Project (M82)

## M49 — Actual costs by day

- [x] What a resource's part in a task cost is typed on its day in Task Usage and Resource Usage, where actual costs can be typed
- [x] The days go to Microsoft Project XML and come back; a `.mpp` keeps their total, and the export report says so
- [x] An amount too wide for its day shows as … instead of nothing
- [x] A task's own line, and its fixed cost, by day (M52)

## M50 — Budgets over time

- [x] Budget Work and Budget Cost by day in Resource Usage and its printout: spread evenly over the project until a day is typed
- [x] A day's budget is typed on the resource's own line; the budget is then all its days
- [x] Files for Microsoft Project keep the whole budget in XML, and the export report says the days don't go
- [x] A budget's baseline (M53)

## M51 — Started tasks wait

- [x] A task with an actual start and nothing done yet waits for a late finish-to-start or start-to-start predecessor, unless tasks in progress are kept whole
- [x] The same for a late predecessor of its summary task (M78)

## M52 — A task's actual costs by day

- [x] A task's actual cost on a day is typed on its own line in Task Usage: shared as that day's costs are, else as the whole costs are
- [x] The fixed cost's part keeps its days; files for Microsoft Project take its total, and the export report says so

## M53 — Baselines of budgets

- [x] Setting a baseline of the entire project saves each budget and its days; clearing it removes them
- [x] Baseline Budget Work and Baseline Budget Cost on the project summary row, in the Resource Sheet and by day in Resource Usage
- [x] Budgets typed by day move with the project; a plan started over has no money spent
- [x] Typing over a budget's baseline (M57)

## M54 — Leveling round other plans

- [x] By the minute or the hour, a shared resource's work in other plans takes its share of each working day; tasks here go after it or beside it
- [x] The time of day another plan's work is at (M59)

## M61 — The task path

- [x] The tasks before and after the selected one coloured on the Gantt Chart, and those that set its start or whose start it sets
- [x] Details says what sets a task's start and goes to it, and warns of a constraint against its links, a missed deadline or a resource with too much to do
- [x] The task path on paper (M77)

## M118 — Ribbon

- [x] Tabs of named groups in place of the menus and toolbar, with icons
- [x] Groups open as menus in a narrow window; the ribbon folds to its tabs and stays so
- [x] Key letters with Alt

## M119 — Control by AI assistants and scripts (MCP)

- [x] Work on a plan file, or on the plan open in the window when its owner allows it

## M120 — Web version

- [x] The program in a browser, as a download to host oneself; plans stay on the person's own computer

## M124 — Plans kept as Microsoft Project XML (#146)

- [x] Save writes back to the `.xml` a plan was opened from, and Save As offers it; nothing is lost when ProjectCraft opens it again
- [x] An `.xml` another program wrote or changed is written over only when the owner says so
- [x] Microsoft Project opens a plan saved this way (it is what an export is, with a part of ProjectCraft's own after it)

## M125 — The critical chain (#145)

- [x] Focused and safe durations typed in the task sheet or Task Information, and kept in the file
- [x] Turned on: focused durations, tasks sharing a resource in order, and project, feeding and milestone buffers sized four ways; turned off, the plan is as it was
- [x] Buffers shrink as their chains slip; the fever chart follows each over the status dates
- [x] The finish simulated, the same each time for the same seed
- [x] Focused and safe durations and buffers in Microsoft Project XML and `.mpp`, in custom fields that bring the critical chain back
- [x] Microsoft Project shows the buffers and the fields of such a file (confirmed 2026-12-25, XML and `.mpp`)

## M128 — More of the everyday commands
- [x] Level Selection and Level Resource, beside Level All
- [x] Insert a summary over the selected tasks, and a milestone
- [x] Format Painter, Clear (formatting, notes, hyperlinks) and Fill Up
- [x] Leveling Gantt and Multiple Baselines Gantt

## M129 — Several tasks at once
- [x] Link and unlink the selected tasks (Ctrl+F2, Ctrl+Shift+F2), and buttons to indent and outdent
- [x] Move tasks later or earlier by a day, a week or four weeks
- [x] 0%, 25%, 50%, 75% and 100% complete, on a summary's subtasks too
- [x] Scroll to a task's bar; replace one resource with another in Assign Resources

## M130 — The rest of the reports
- [x] Burndown, Cash Flow and Earned Value, each a chart over time with its figures: planned, actual and baseline
- [x] Work Overview, Cost Overruns, Resource and Task Cost Overviews, Overallocated Resources, Slipping Tasks
- [x] The Report tab's menus: Dashboards, Resources, Costs, In Progress

## M131 — More views
- [x] Relationship Diagram: the selected task between those it follows and those that follow it
- [x] Descriptive Network Diagram: more about each task in its box
- [x] Task Sheet, without the chart
- [x] Folded summaries can show their subtasks' bars and milestones on their own bar

## M132 — Column widths
- [x] A heading's edge is dragged for the column's width, and double-clicked for the width that fits
- [x] Text on the left, in the centre or on the right of a column, on screen and on paper
- [x] An amount with no room for all of it shows as ###
- [x] The same edges and ### on the Resource Sheet (M144)

## M133 — Editing on the chart
- [x] A Gantt bar dragged: its middle for the dates, its end for the duration, its progress for the % complete
- [x] A bar dropped on another links the two
- [x] A menu for the tasks right-clicked, on the sheet and the chart
- [x] An empty row under the tasks, to type the next one in
- [x] Rows dragged by their numbers to another place in the plan
- [x] A new task drawn on the chart under the last one (M143)

## M134 — The status bar
- [x] How new tasks are scheduled, seen and changed from the status bar
- [x] Buttons there for the four views used most, and a zoom slider
- [x] A dashed line on the chart where today begins
- [x] A Task Mode column: manually or automatically scheduled, read and typed on the sheet

## M135 — Undo and Redo lists
- [x] What there is to undo and redo, by name, to go back or on several steps at once

## M136 — The rest of Task Information
- [x] A Predecessors tab: each link's task, type and lag
- [x] A Resources tab: each resource's units and cost
- [x] On Advanced, the constraint (all eight, with its date), the deadline, the task type and effort driven
- [x] On General, the task mode and whether it is on the Timeline

## M137 — `.mpp` in File › Export, and Task Mode from the start
- [x] File › Export › Microsoft Project…, with a warning every time that the file may miss things
- [x] Task Mode among the columns a plan opens with: an icon in a narrow column, its words in a wider one

## M138 — The rest of Resource Information
- [x] The name, type, initials, group, material label, maximum units and base calendar, and when its costs accrue
- [x] Its own calendar, a button away

## M139 — Custom fields on assignments
- [x] Values of their own for the tasks' custom fields, typed in Assign Resources ▸ Details
- [x] A field can roll down: an assignment with no value of its own shows its task's
- [x] Microsoft Project XML keeps them both ways
- [x] Read from a `.mpp` (M141), but for flags
- [ ] Written to a `.mpp` (the export report says they are dropped)

## M140 — Constraints at a time of day
- [x] A constraint date with a time holds the task to that minute; without one, to the day
- [x] Typed in Task Information and the sheet; moving a task by days keeps its time
- [x] Microsoft Project XML and `.mpp` keep it both ways

## M142 — Levelling delays in calendar time

- [x] A task's delay in elapsed time, scheduled by the clock, typed as `2ed` and kept in Microsoft Project XML, `.mpp` and CSV
- [x] A working-time delay written to Microsoft Project's files as the calendar time it comes to
- [ ] An assignment's delay in elapsed time (the import report says it becomes working time)

## M145 — Progress over time ✅ (2026-12-27)

- [x] Earned value, planned value and actual cost over time in the Earned Value report, by the days the work was done
- [x] Work done after the status date doesn't count in earned value until then, as Microsoft Project's documentation says (0.1.0 counted it)
- [x] Progress records: what the plan said on each status date, kept when asked (Project ▸ Progress Records…, or with Update Project), listed, replaced and deleted

## M146 — Reports of one's own ✅ (2026-12-27)

- [x] A report view: the built-in reports and one's own, following the plan as it changes
- [x] A designer: charts (column, bar, line, area, pie, doughnut), tables, text and shapes on a page, moved and sized by mouse or keyboard
- [x] Each chart and table with its own fields, filter, group, sort and outline level, by tasks, resources or time, custom fields included
- [x] Six built-in reports can be copied and changed
- [x] Reports printed, saved as PDFs, and made by the command line and by assistants
- [x] Pictures in reports (PNG and JPEG): stored in the plan, or linked to and included in a copy when wanted

## M147 and M148 — More for reports ✅ (2026-12-28)

- [x] M147: a library of reports to use in every plan, shared as files or copied from another plan
- [x] M148: thirteen more shapes, freeform drawing, callouts, and lines that follow what they join
- [x] Fills between two colours, see-through objects, and shadow, glow, soft edges, reflection, bevel and turning in three dimensions
- [x] Radar, stock and surface charts; columns, bars, lines, areas and pies with depth
- [ ] Gap: text has a shadow, a glow, an outline and two colours, but isn't turned, reflected or bevelled; charts and tables have no effects

## M149 — Calendars, resources and custom fields

- [x] Several days picked in the month become exceptions together, and several weekdays are given the same working times
- [x] What is typed in Change Working Time and not applied is asked about before another calendar shows or it closes
- [x] Dates typed anywhere run from 1984 to 2149, as in Microsoft Project; plans with others still open
- [x] A resource's logon account, kept in Microsoft Project XML
- [x] Assign Resources lists resources by type, group, booking, overallocation, or hours free while the task runs, and opens Resource Graph
- [x] A custom field set up as it is in another plan (Import Field)
- [ ] The logon account written to a `.mpp` (the export report says it is dropped)

## M150 — Group totals and automatic levelling

- [x] A group's heading shows what its tasks add up to: work, costs, dates, duration, % complete and custom fields, in the task sheet, Task Usage, print and PDF
- [x] Leveling Options are kept in the plan, and Level All uses them
- [x] A plan can level itself after each edit, in the same undo step; never on opening, undo or redo
- [ ] Gap: Leveling Options aren't in Microsoft Project XML or a `.mpp` (the export report says so)

## M151 — A shared resource pool

- [x] Several plans share the resources of one pool, and each sees the work the others give them, in overallocation and levelling
- [x] Refresh from the pool in one undo step; update it after seeing what will be written
- [x] A renamed plan and a copy are told apart, so no work is counted twice
- [x] Stop sharing, with or without taking the plan's work out of the pool
- [ ] Gap: which pool a plan shares isn't in Microsoft Project XML or a `.mpp` (the export report says so)

## M152 — Spelling

- [x] Spelling (Project tab, F7) stops at each word it doesn't know in task and resource names, notes and custom text fields, with suggestions
- [x] Ignore, Ignore All, Change, Change All and Add to Dictionary; each change is one undo step
- [x] British and American English, chosen for each plan, or off for a plan in another language
- [x] The owner's own words are kept on this computer, never in a plan
- [ ] Gap: no other languages, and nothing is underlined as it is typed

## M153 — Report a Problem

- [x] A Help tab with Report a Problem and About
- [x] The window shows everything that will be sent; only its owner's click sends it, privately, to the project
- [x] Diagnostics with nothing of a plan but how many tasks, resources and links it has, and which can be left out
- [x] Open on GitHub instead, filled in, for a public issue; the only way in the browser version
- [x] [`PRIVACY.md`](PRIVACY.md): what ProjectCraft connects to, when, and what is sent

## M154 — Updates

- [x] Looks for a new version once a day, once its owner has said yes, and when asked (Help tab)
- [x] The Windows installer's copy and the AppImage install it when the last window closes; the others tell of it
- [x] Only a release signed with the project's own key is installed
- [x] Going back to the version before, offered when a new one doesn't start
- [x] An organisation can switch it off for everyone on a computer
- [ ] Gap: on macOS new versions are only told of, until that version is signed
- [ ] Gap: after the first update on Windows there is no version to go back to yet

## Still to come from comparing with Microsoft Project

- [x] Projects inserted in a project (a master project), read-only and updated on request (M69)
- [x] Links between two inserted projects joined up (M81)
- [x] Inserted projects changed from the master, and saved to their own files when asked (M93)
- [x] Inserted projects' resources, work and costs, changed from the master too (M94)
- [x] The resources of an inserted project themselves (rates, availability, days off, names) changed from the master (M95)
- [x] When each assignment starts and finishes, in Microsoft Project XML both ways (M90)
- [x] Views and tables of one's own, saved under a name (M68)
- [x] Zoom to the whole project or the selected tasks (M62)
- [x] The units durations and work are typed in (M63)
- [x] How dates are shown and typed (M64)
- [x] The labels of units (M65)
- [x] Bold, italic and underlined text (M66)
- [x] A colour behind a task's text (M67)

## Later
- Milestone trend chart
- XER (Primavera) import — moved after M4
- Packaging and releases (as MailCraft: msi, AppImage, deb, rpm, flatpak, dmg): 0.1.0 is the first ([`docs/releasing.md`](docs/releasing.md)); the macOS version isn't signed yet
- Gap: currency exchange. Changing a project's currency keeps each amount's number (£12.50 becomes $12.50; rounded half to even when the new currency has fewer decimal places); converting amounts at an exchange rate is not done yet

## Progress log
| Date | What landed |
|---|---|
| 2026-10-15 | M0: repository set up; scheduler, engine, Gantt view, CLI |
| 2026-10-15 | M1 scope agreed: parity decisions, file format, groundwork for agents |
| 2026-10-16 | M1.0: every command has a params JSON Schema and an effect; unknown params refused; `commands` lists both (#4) |
| 2026-10-16 | M1.0: `format_version` in the file (refuse newer, migrate M0), validation on load, atomic save with `.bak` (#6) |
| 2026-10-16 | M1.4: duration entry takes `d`, `w` (×5) and `mo` (×20), clamped to `MAX_DAYS`; `h`, `m` and elapsed units refused with a clear message (#16) |
| 2026-10-16 | M1.2: the ID column is the row number; Predecessors shows and reads row IDs, links stay by Unique ID; commands documented as taking Unique IDs (#9) |
| 2026-10-16 | M1.3: Start/Finish No Earlier Than constraints (`task.setConstraint`); typing a Start or Finish sets SNET or FNET; worked examples (#11) |
| 2026-10-16 | M1.6: theme tokens (light/dark), `tl!` for UI text, `ui_shot` headless screenshots (#5) |
| 2026-10-16 | M1.5: File menu with Open, Open Recent, Save and Save As through native dialogs (`rfd`, desktop app only); recent files (10, missing ones pruned) kept in the settings folder; Save / Don't Save / Cancel prompt on close or open with unsaved changes; Ctrl+O, Ctrl+S, Ctrl+Shift+S (#17) |
| 2026-10-16 | M1.3: hard constraints (SNLT, FNLT, MSO, MFO) win over links; negative slack propagates to predecessors; per-task constraint-conflict warning from every schedule run (sheet indicator, CLI `!`); start drivers (project start, link, constraint) recorded; worked examples (#12) |
| 2026-10-16 | Specs, plans, decisions and glossary moved out of the repository (kept privately); no AI attribution in commits or pull requests |
| 2026-10-16 | SEC: cargo-deny (`deny.toml`, `cargo xtask deny`, a CI job); every action pinned to a commit SHA; zizmor and OpenSSF Scorecard workflows; Dependabot with a week's cooldown; CodeQL config; `SECURITY.md`, threat model and release rules |
| 2026-10-16 | M1.1: summary tasks: `outline_level`, `task.indent`/`task.outdent` (one undo step, subtree moves), roll-up of start, finish and duration, summary bar, Alt+Shift+→/←; worked example 13; links and constraints on summaries wait for #8 (#7) |
| 2026-10-16 | M1.5: autosave on by default (every 2 minutes while dirty, File > Autosave to turn off; saving never clears undo); recovery copy `<name>.projectcraft.recovery` (untitled: in the settings folder) at most every 30 s while dirty, deleted on clean save or close, offered back with Restore / Discard when newer than the file; `--sample` keeps nothing (#18) |
| 2026-10-16 | M1.4: calendar exceptions (non-working and working days); `calendar.setWorking`, `calendar.addException`, `calendar.removeException`; a week with no working weekday refused; old `holidays` load as exceptions; Project ▸ Change Working Time dialog; worked example 7 (#14) |
| 2026-10-16 | M1.1: summaries take links (as predecessor and successor) and every constraint type; a summary's link or constraint holds all its subtasks, through nesting; `ParentSummary` start driver; a link between a summary and its own subtask, or an indent or outdent that would make one, is refused as a circular relationship; worked examples 1, 2, 9, 10 (#8) |
| 2026-10-16 | SEC: on Unix every file ProjectCraft writes (project file via its atomic-save temp, `.bak`, recovery copy, settings files) is created 0600, and new settings and recovery folders 0700; no-op on Windows and the web (#37) |
| 2026-10-16 | M1.3: deadlines: `task.setDeadline` (no date clears); a deadline never moves a task but caps its late finish, so finishing after it gives negative slack back through the predecessors; missed deadlines flagged (sheet indicator, CLI `>`); deadline marker on the Gantt; Deadline column; worked examples (#13) |
| 2026-10-16 | M1.4: Gantt timescale in two tiers (weeks over days, months over weeks, years over months) from View ▸ Timescale or the toolbar; Zoom In / Zoom Out (Ctrl+= / Ctrl+-) in steps, clamped; zoom is view state (not saved, not undone); weekends and non-working exceptions shaded behind the bars, working exceptions not; only visible columns drawn (#15) |
| 2026-10-16 | M1.2: `task.insert` (above a task, at its outline level), `task.move` and `task.delete` on several tasks at once, each one undo step; a summary moves or deletes with its subtasks; Unique IDs kept and never reused, links survive reorder. Sheet: click, Shift-click and Ctrl-click select rows; arrows, Enter, F2, typing to edit, Escape, Insert, Delete, Alt+Shift+→/← on the selection (#10) |
| 2026-10-16 | M1.7: worked examples for SS, FF and SF links with lag moving a successor later and earlier, lead time, a refused A→B→A loop, and a loop in a loaded file reported (a 50,000-task ring included); a deterministic plan generator (summaries three levels deep, all link types with lag and lead, every constraint type, deadlines, holidays and working Saturdays); `cargo xtask perf` (part of `cargo xtask ci`) gates the median 200-task reschedule under 10 ms in release (about 0.1 ms) and reports 2,000 tasks (about 0.9 ms) (#19) |
| 2026-10-16 | M1.5: built-in file browser for Open and Save As when no system dialog can be shown (Linux with no file chooser portal and no zenity; `PROJECTCRAFT_FILE_DIALOG=builtin` forces it): folders and `.projectcraft` files, Up and Home, a typed folder or file name, `.projectcraft` added on Save As, asks before replacing; listing capped at 5,000 entries (#28) |
| 2026-10-16 | M1.3: a milestone constrained to start on a date (SNET, SNLT held, MSO) shows that date as Start and Finish, early and late, and its summary and the project finish roll it up; one after a finish-to-start link still shows the predecessor's finish; worked examples (#26) |
| 2026-10-16 | M1.1: finish-type holds from a summary are exact: an FF or SF link into a summary, or Finish No Earlier Than, Finish No Later Than or Must Finish On on it, puts the summary's finish on the date even when its subtasks' own links and constraints make its span depend on the hold (a bounded search, the same dates every run); the search is bounded so a hostile full-size plan (100,000 tasks of nested Finish No Earlier Than summaries) schedules in about 175 ms in release, gated under 250 ms by `cargo xtask perf`; the perf plan now has groups with Finish No Earlier Than (200 tasks about 0.1 ms, 2,000 about 1 ms) (#39) |
| 2026-10-16 | M2.1: Resource Sheet (View ▸ Resource Sheet): work (default), material and cost resources with name, type, material label, initials, group, Max Units, standard and overtime rates, cost/use and Accrue At; row ID plus permanent Unique ID never reused; money in whole pence shown with £, Max Units in hundredths of a percent (no floats); `resource.add`, `resource.rename`, `resource.set`, `resource.move`, `resource.delete` (destructive); names unique and capped, no `[ ]` or commas; resources validated on load; the sample has five invented resources; the threat model notes that project files hold people's names (#54) |
| 2026-10-16 | M2.0: calendars hold working times per weekday (default Mon–Fri 8:00–12:00 and 13:00–17:00; a day with none is non-working) and per exception (a worked Saturday 9:00–13:00); `calendar.setWorkingTimes`, `calendar.addException` takes `times`; project options hours per day / per week / days per month (8 / 40 / 20) via `project.setOptions`; Change Working Time edits weekday times and exception hours; additive file fields, validated on load; scheduling still in whole working days (#51) |
| 2026-10-16 | M2.0: Project › Options… dialog shows hours per day, hours per week and days per month; Apply sends the changed ones as one `project.setOptions` (one undo step); a value out of range or not a number says why and changes nothing; Cancel changes nothing (#65) |
| 2026-10-16 | M2.0: the scheduler counts working time in minutes on the calendar's working times; durations, lags and slack are working minutes, starts and finishes moments (date and minute); file format 2 (version-1 files migrate on open, day counts × the file's minutes per day); every M1 worked example keeps its dates (#52) |
| 2026-10-16 | SEC: the project file, `.bak`, recovery copy and settings files are saved through `craft-atomic` (storytold/craft-libs, pinned by `rev`): staging beside the file, full flush on macOS, Windows rename retry, owner-only from the first byte; ProjectCraft's own temp/rename/fsync code removed; native only (#67) |
| 2026-10-16 | SEC: on macOS quitting (window close, Cmd+Q from a new app menu whose Quit asks first) goes through `-[NSApplication terminate:]` via `craft-quit` from storytold/craft-libs, after the Save / Don't Save / Cancel prompt, so eframe never closes the window under AppKit; the close check runs in eframe's `logic`, so a close while minimized also asks first (the window comes back for the prompt); other platforms unchanged. `cargo xtask layers` keeps `craft-quit` to the UI and app layers (#66) |
| 2026-10-16 | M2.0: part-day durations and lags: `30m`, `4h`, `1.5d`, `2w`, `1mo` (decimals allowed), converted with the project's hours per day / per week / days per month and rounded to the nearest minute; the unit typed is kept for display (`4h` stays `4h`, days to two decimals), in the Duration and Predecessors columns (`3FS+4h`) and the CLI; elapsed units and percent lags refused with the reason; commands take the text or whole days as before; Gantt bars start and end part-way through a day, in proportion to the day's working time; part-day worked examples (#53) |
| 2026-10-16 | M2: a finish-to-finish successor (task or summary) never finishes before a milestone predecessor at the start of a day: it finishes at that moment (Monday 8:00, not Friday 17:00), the same working time, so slack is unchanged; an intermittent property-test failure fixed (#74) |
| 2026-10-16 | SEC: in the desktop app, opening or saving a project (and writing its recovery copy) removes the `.<name>.<pid>-<n>.craft_tmp` staging files a killed save left beside it (or beside its `.bak`) once they are an hour old; only regular files named exactly for that file, never a symbolic link, at most 10,000 folder entries looked at; a file that can't be removed stays and the status bar says so; native only (#72) |
| 2026-10-16 | M2.2: assignments: a resource on a task with units (work: percent of working time, default 100% or the resource's Max Units if lower; material: a fixed quantity `5 tons` or a rate `2 tons/d` that scales with the duration; cost: an amount per assignment); `assignment.add`, `assignment.setUnits`, `assignment.remove` and `task.setResourceNames` by Unique ID; Resource Names column typed as Project writes it (`Ann[50%], Bob, Concrete[2 tons/d]`), an unknown name making a work resource in the same undo step with a status message; read-only Work column (duration × units, summaries roll up their own and their subtasks'), each assignment's work in its tooltip; Assign Resources dialog (toolbar, Alt+F10); resource names beside the Gantt bars and in the CLI; summaries take resources; deleting a task or resource removes its assignments, and changing an assigned resource's type asks first and drops them; durations stay as entered; additive `assignments` file field, validated on load (#55) |
| 2026-10-16 | M2.5: costs: one currency per project (ISO code, default GBP, its symbol and decimal places; JPY with none and BHD with three handled), set with `project.setOptions` (`currency`, `currencySymbol`, `currencyDigits`) and in Project › Options…; changing it keeps each amount's value (no exchange rates), rounding half to even when there are fewer places; money stays whole minor units with integer maths; an assignment costs its work × the standard rate (a material its quantity × the rate) plus cost/use, rounded half to even once; a cost resource its amount; a task its assignments plus its fixed cost (`task.setFixedCost`); summaries and the project roll up; Cost (read-only, each assignment's cost in its tooltip) and Fixed Cost columns, the project total in the status bar and the CLI; overtime rate and Accrue At stored for tracking; hostile amounts saturate, never overflow; worked example from Microsoft's "Enter costs for resources"; additive file fields, validated on load (#58) |
| 2026-10-16 | M2.3: task types and effort-driven scheduling: each task is Fixed Units (the default), Fixed Duration or Fixed Work, and each work assignment keeps its own units, work and duration (the task's is the longest); editing units, duration or work recalculates as Microsoft's table says (worked examples for all nine cells, with its own numbers); effort-driven tasks keep their work as resources are added or removed (shared in proportion to units; Fixed Units and Fixed Work change duration, Fixed Duration changes units), resources assigned together first each work the whole duration, Fixed Work is always effort-driven and summaries never are (scheduled as Fixed Duration); `task.setType` and `task.setWork` (hours, or text with a unit); `project.setOptions` takes the default task type and whether new tasks are effort-driven (off by default), shown under New tasks in Project › Options…; Type and Effort Driven columns, and the Work column can be typed into; costs follow each assignment's work (an effort-driven task's cost stays as resources are added); additive file fields (assignment `work` and `duration`, worked out on load for older files; a task whose duration isn't its longest assignment's is repaired on open, never refused); an assignment at 0% doesn't hold the duration; `cargo xtask perf` gates Resource Names with 1,000 names on a 5,000-task, 20,000-assignment plan under 100 ms (#56) |
| 2026-10-16 | M2: `projectcraft-cli` removes the staging files a killed save left beside a project after opening it and after `--save`, as the desktop app does; one it can't remove stays, with one line on stderr, and the command still succeeds (#87) |
| 2026-10-16 | M2: a duration typed on a task whose work assignments are of different lengths sets every one to the new duration (Fixed Units and Fixed Duration recalculate each one's work, Fixed Work each one's units); Microsoft's published pages give the rule for one assignment but not this case, so the choice is documented in the code and pinned by a worked example for all three task types (#88) |
| 2026-10-16 | M2: column chooser for the task sheet: View › Columns… ticks each column to show or hide it (Duration, Work, Start, Finish, Predecessors, Resource Names, Cost, Fixed Cost, Deadline, Type, Effort Driven), Show All puts every column back; ID and Task Name always show; `view.setColumns` takes the headings left to right, one undo step; the arrows skip hidden columns; the choice is saved with the project (an additive `columns` field: older files open with every column, a column name this version doesn't know is dropped) (#86) |
| 2026-10-16 | M2: Assign Resources acts on every selected task, as Microsoft Project's: Assign adds the resource to the tasks without it (the others keep their units), new units and Remove go to those with it, each one command and one undo step; a tick where all selected tasks have the resource, a dash where only some do; units and work shown are the focused task's. `assignment.add`, `assignment.setUnits` and `assignment.remove` take `tasks` (a list) in place of `task` (#82) |
| 2026-10-16 | M2: deleting resources that have assignments in the Resource Sheet asks first (Delete / Cancel), naming how many tasks they are assigned to; Cancel or Escape changes nothing, Delete is one `resource.delete` and one undo step; a resource on no task is deleted at once (#83) |
| 2026-10-17 | M2: assignment units shown as decimals on request, as Project's "Show assignment units as a" option: `project.setOptions` takes `assignmentUnitsAs` (Percentage, the default, or Decimal), shown under Assignment units in Project › Options…; with Decimal, Resource Names (`Ann[0.5]`), Max Units in the Resource Sheet and Assign Resources show `0.5` and `1` and read a bare number as a decimal (up to four places); a number with `%` always reads as a percentage; additive file field, written only when Decimal, so older files load and save unchanged (#84) |
| 2026-10-17 | M2: a material resource's standard rate shows its material label, as Project shows material rates: `£2.50/ton` in the Resource Sheet and in the rate shown on a resource's name in Assign Resources (work resources `£45.00/hr`); typed with the label or without (`£2.50/ton`, `2.50 / Ton`, `£2.50`), any other label refused; a material with no label shows the amount alone (#85) |
| 2026-10-17 | M2.4: resource calendars: each work resource has its own calendar based on the project calendar, keeping only what differs (weekdays with their own working times, exceptions of its own such as leave or a short day); on a day its own exception comes first, then the project's, then its own weekday; a resource works only within the project calendar's working time (Microsoft Project also lets one work when the project doesn't: not yet); each work assignment is scheduled on its resource's calendar from the task's start and the task spans its earliest assignment's start to its latest's finish (Project's default, Ignore Resource Calendar No); a task without resources stays on the project calendar; late dates and slack are worked back on the same calendars; `calendar.setWorking`, `calendar.setWorkingTimes` (with `fromProject` to follow the project again), `calendar.addException` and `calendar.removeException` take a `resource`, refusing materials, costs and a week with no working day, and a project-calendar edit that would leave a resource no working weekday is refused, naming it (a file already so opens with that resource on the project calendar, and the status line names it); a resource made a material or cost loses its calendar; Change Working Time has a For calendar picker (the project calendar and each work resource), Use Project Times, and says which of a resource's own times aren't worked; calendars are counted from an index built once per schedule, never copied per resource, so the project calendar's exceptions cost a binary search (constrained tasks on main too); each task's assignments are walked from a known count a day at a time; `cargo xtask perf` gates under 1 s a hostile plan staffed on resource calendars (100,000 tasks, 181,800 assignments, 2,000 exceptions: about 0.09 s) and a plan at the assignment cap (1,000,000 assignments: about 0.23 s), and reports 200 tasks with 30 resources on their own calendars (under 1 ms); additive `calendar` field on resources, validated on load; worked examples (#57) |
| 2026-10-17 | M2.6: overallocation and Resource Usage: a work resource is overallocated on a working day when its work that day is more than Max Units × that day's working time on its calendar (counted day by day; flat contours, each assignment's work spread over the working minutes it spans and adding up exactly); materials and cost resources are never overallocated; an overallocated resource's row is red in the Resource Sheet, and a task with an assignment working on one of its overallocated days shows a red person (drawn in code) in the indicators column, which now holds two indicators side by side; View › Resource Usage lists each resource with its assignments, their total work and their work on a timescale of its own (days, weeks or months, zoomed apart from the Gantt Chart's), red on a red ground where a resource's work is over Max Units; worked out from the schedule once per change, bounded (5,000,000 assignment-days) so a hostile file is refused rather than walked; colours from two new theme tokens; worked examples with a part-time calendar, Max Units 50% and leave (#59) |
| 2026-10-17 | M2.4: resources work outside the project calendar's working time, as Microsoft Project schedules an assignment on its resource's calendar: a Saturday the project doesn't work, a working day of their own on a project holiday, hours before or after the project's day; the task spans them; when a resource on a task works outside the project's time, the scheduler counts offsets on the plan's working time (the project calendar with that time added), walks tasks without resources on the project calendar, counts lags on the project calendar, and gives slack and summary durations in project-calendar working time; other plans schedule as before; a resource's calendar needs a working weekday of its own or the project's; Change Working Time's "not worked" notes are gone; `cargo xtask perf` also gates the hostile staffed plan and the 1,000,000-assignment plan with one person working Saturdays outside the project's time under 1 s; worked examples (#95) |
| 2026-10-17 | M2: acceptance: `cargo xtask perf` gates the 200-task plan staffed with 30 resources on their own calendars and 300 assignments under 10 ms (about 1.3 ms); five files saved by M1 (the sample, the 200-task generated plan, summary links with a conflict and negative slack, a four-day week, and every link type with lead and lag from tasks and milestones) open with the dates M1 gave them, recorded by M1 itself beside each, the one deliberate change being #74's finish at a milestone's moment; a task finish-to-finish or start-to-finish with a lag or lead after a milestone at the start of a day now finishes at the end of working time, as in M1 (a one-day task no longer shows over two days); `hostile_params_never_panic` builds its junk from params that succeed for every command (task and tasks, times and fromProject, resource calendars, each resource type), and a test fails when a command has none (#60) |
| 2026-10-17 | M4.4: CSV import: Open lists and imports `.csv` as a new, untitled project named after the file, with the Import Report; `file.import` takes format `csv`; `projectcraft-cli run|schedule --import FILE.csv`; Save never writes the `.csv` (a `.csv` name is refused). Read as RFC 4180 (quoted cells with separators, line breaks and doubled quotes; CRLF, LF or CR), UTF-8 with or without a BOM, comma or semicolon found from the heading row. Headings matched to the task sheet's column names in any case: `Task Name` required (a file without it is refused, saying so); `Duration` (the Duration column's parser; a decimal comma reads as a point; `?` dropped with a line), `Predecessors` by row (the Predecessors parser; links to rows that aren't tasks, to the task itself, repeated, between a summary and its own subtask, or closing a loop are dropped, each with a line), `Resource Names` (the column's own parser: new names become work resources), `Outline Level` (kept to the outline rule), `Constraint Type` (code or name) with `Constraint Date`, and `Deadline` (dates as YYYY-MM-DD); `ID` is the row; the project starts on the earliest `Start` or constraint date, else 1970-01-01, with a line saying which; every other column has its own report line; blank rows are skipped but count for Predecessors; 100 MB, 1,000 columns, `MAX_TASKS` and `MAX_MINUTES` caps; property tests on arbitrary bytes, cells and damaged files (#103) |
| 2026-10-17 | M4.0: Microsoft Project XML import tracer: new `interchange` crate (on the model, below the engine, builds for wasm) reads MSPDI from Microsoft's published schema docs with `quick-xml`: DTDs and entities refused, 100 MB and nesting depth 64 caps, `MAX_TASKS` and `MAX_MINUTES` applied; imports the project's name, start, hours per day and week, days per month, the project calendar's working week (weekdays and working times), and each task's name, outline level (kept to the outline rule), duration (`xs:duration`) and duration unit (`DurationFormat`), keeping the file's Unique IDs when usable; the project summary task (UID 0) and blank rows are skipped; every other feature in the file (links, constraints, deadlines, calendar exceptions, other calendars, resources, assignments, currency, notes, baselines, progress, custom fields and more) is an import-report line saying converted, dropped or not yet imported, where and why; `file.import` (`format`, `path`) makes a new session in place of the open one, validated as a project file; Open lists and imports `.xml` and shows the Import Report (Copy Report, Close); an imported project is untitled and unsaved, and Save asks for a `.projectcraft` name (a `.xml` name is refused); `projectcraft-cli run|schedule --import FILE` prints the report to stderr; `projectcraft plan.xml` opens on the report; property tests on arbitrary and damaged files; billion laughs and depth bombs refused fast (#97) |
| 2026-10-17 | M4.1: Microsoft Project XML calendars: the project calendar's exceptions are imported, each `Exception` (non-working, or working with its own working times, or the default times when it gives none) over its `TimePeriod`, recurring ones worked out to their days (daily and by day count every n days, weekly on its days of the week every n weeks from the file's week start, monthly and yearly on a day of the month or by position: first to fourth or last day, weekday, weekend day or named weekday), stopping after its occurrences when entered by them; a later exception wins on a shared day; older files' `DayType` 0 weekdays are read when there is no `Exceptions` collection; unreadable exceptions are dropped, named in one line; each other base calendar is a Dropped line naming it, and each task calendar a Dropped line naming it and its tasks (or its UID when the file lacks it); hostile files: exception days capped at 100,000, exceptions held capped at 200,000, recurrences bounded by a 2,000,000-day budget, each with a report line; worked examples imported then scheduled (part-day weekdays, a non-working exception, exceptions with working times); property tests on arbitrary exceptions (#99) |
| 2026-10-17 | M4.1: Microsoft Project XML task fields: each task's `ConstraintType` with its `ConstraintDate` (Must Start On, Must Finish On, Start and Finish No Earlier and No Later Than kept to the day; As Late As Possible, not supported yet, imported as As Soon As Possible with a Converted line), `Deadline`, `Type` (Fixed Units, Fixed Duration, Fixed Work) and `EffortDriven` (a Fixed Work task always effort-driven), and the project's `DefaultTaskType` and `NewTasksEffortDriven`, imported; manually scheduled tasks are auto-scheduled, reported; baselines, actuals (start, finish, duration, work, cost), % complete, notes, hyperlinks, custom fields, priority, splits (work stopping and resuming on a later date) and recurring tasks (their occurrences kept as ordinary tasks) are each a Dropped line naming the first tasks; hostile files: an unknown constraint or task type code, a constraint with no readable date and an unreadable deadline are report lines, and constraint and deadline dates more than 100,000 days from the project start are moved in, reported; worked examples imported then scheduled for every constraint type, deadlines met and missed, and each task type and effort-driven setting with resources assigned; property tests on arbitrary codes and dates (#100) |
| 2026-10-17 | Fix: a zero-length summary task (over milestones) that starts at the start of a day with no slack has its late dates on that day, not the day before; found by the resource-calendar property test; regression test |
| 2026-10-17 | M4.1: Microsoft Project XML links, lags and date comparison: each `PredecessorLink` (`PredecessorUID`, `Type` 0 FF, 1 FS, 2 SF, 3 SS, `LinkLag` in tenths of a minute, `LagFormat`) becomes a link by the file's Unique IDs (kept even when the tasks are renumbered), its lag clamped to `MAX_MINUTES` in the format's unit; an elapsed lag (`em`, `eh`, `ed`, `ew`, `emo`) becomes the same number of working units and a percent lag (`%`, `e%`, read as tenths of a percent) that share of the predecessor's duration, one Converted line per lag; elapsed durations are converted the same way (replacing the tracer's read-as-working-minutes); a missing or unknown type is finish-to-start (unknown: a line), an unreadable or too long lag a line; links to tasks not in the file, cross-project links, self links, repeats, summary-to-own-subtask links and links closing a loop are dropped, a line each kind (the loop, self, repeat and summary checks now shared with CSV import); links capped at 1,000,000 a file; after import the project is scheduled and each task whose Start or Finish date differs from the file's is a new "Dates differ" report line (task, file dates, ours), at most 1,000 then one line for the rest; worked examples per link type and lag form imported and scheduled (#98) |
| 2026-10-17 | M4.2: Microsoft Project XML resources, assignments and costs: each `Resource` (`Type` 0 material, 1 work, 2 cost or `IsCostResource`) comes in with its name (made unique, `[ ] ,` swapped for `( ) ;`), initials, group, material label, `MaxUnits` (`1` is 100%), `StandardRate` and `OvertimeRate` (per hour for work, per unit of the label for a material, as Microsoft's Project Server reference has the same fields; `StandardRateFormat` is only how they are shown), `CostPerUse`, `AccrueAt`, and its own calendar: the resource calendar's weekdays (and those of another base calendar it is based on, reported) and its exceptions worked out to their days, kept as what differs from the project calendar; each `Assignment` with its `Units` (a share of full time, a material's quantity) and `Work` (`xs:duration`), a cost resource's `Cost`; a task's duration is then its longest assignment's (work ÷ units on the resource's calendar), a line when that differs from the file's; each task's `FixedCost`; the project's `CurrencyCode`, `CurrencySymbol` and `CurrencyDigits`; every amount read exactly as a decimal into the currency's minor units, rounded half to even when finer (a line); rate tables B–E with any amount and table A rates over time are a Dropped line per table, contours other than flat become flat with a line per contour, assignments on another rate table are costed at table A, and availability over time, overtime work, delays, progress and timephased data on assignments are Dropped lines; hostile files: resources capped at 100,000 and assignments at 1,000 a task and 1,000,000 a file (the rest dropped with a line), Max Units, rates, costs, units and work clamped to the model's limits, unknown type and Accrue At codes, unusable currency codes and symbols, and assignments to missing tasks or resources or repeated are lines, resource calendars' exception days and recurrence steps share one budget; the resource, calendar, assignment and currency "not yet imported" lines are gone; worked examples with work, material and cost resources costed to the penny and scheduled on a part-time calendar with leave, in pounds, yen and dinars; property tests on damaged files and arbitrary numbers (#101) |
| 2026-10-17 | M2.7: resource levelling: Resource ▸ Level All (`project.level`) clears levelling values, then delays tasks until no work resource is overallocated, looking day by day, in the Standard order (tasks it can't move, then predecessors, slack, start, priority, constraints, row); never splits a task, and never moves a summary, a milestone, a Must Start/Finish On task or one of priority 1000; a delay is the task's Leveling Delay, which the scheduler adds after its links and constraint (driver `LevelingDelay`); Resource ▸ Clear Leveling (`project.clearLeveling`); each one undo step; the status bar (and the CLI) says how many tasks it delayed and which resources are still overallocated; Priority (0–1000, default 500, `task.setPriority`) and Leveling Delay (`task.setLevelingDelay`) task fields, additive in the file and validated on load, as optional task sheet columns; bounded (a round cap scaled to the plan's size, delays that don't move a task taken back, a delay that would drag the other tasks along refused), the same result every run; worked examples from Microsoft's "Level resource assignments"; property tests; Level All on the staffed plan gated (#61) |
| 2026-10-17 | M4.3: Microsoft Project XML export: File › Export › Microsoft Project XML… (system dialog or the built-in browser, a `.xml` name suggested), `file.export` (`format`, `path`; effect `file`: the project and its undo history are unchanged) and `projectcraft-cli export SOURCE --format mspdi OUT.xml` write a copy atomically (craft-atomic), refusing any name but `.xml`, so never a `.projectcraft` and never the project's own file. Written by Microsoft's published schema in its element order, current MSPDI namespace, no clock: the project's title, start, finish, currency, hours per day and week, days per month and new-task defaults; the project calendar (weekdays with working times, exceptions as runs of days); each task's UID, ID, name, type, outline level, priority, duration in its unit, effort-driven, constraint and date, deadline, fixed cost, leveling delay and links with lags (tenths of a minute); computed Start, Finish, total slack, critical, summary, milestone and cost; resources (type, initials, group, material label, Max Units, rates, cost/use, Accrue At, own calendars based on the project's); assignments (units, work, a cost resource's amount). The importer now reads priority and leveling delay (`LevelingDelay` in tenths of a minute), keeps empty initials, and keeps a task's duration when an assignment's work rounds to it. Property test over generated projects (hostile text, every field) and the fixtures; `cargo xtask perf` gates exporting 2,000 tasks under 1 s (about 5 ms) (#102) |
| 2026-10-17 | Fix: a resource whose own weekday matches the project calendar's schedules exactly as one with no calendar of its own. A task walked back on a resource calendar past the project start now gets a late start before it (negative slack carried to its predecessors, as without a resource calendar) instead of stopping at the start, so a link reaching before the start no longer drives the task; and a task held by a link to finish at a milestone at the start of a day finishes at that moment on a resource calendar too. Worked-example regression tests and a property test comparing the two schedules |
| 2026-10-17 | M4.4: CSV export: File › Export › CSV… (system dialog or the built-in browser, a `.csv` name suggested), `file.export` format `csv` and `projectcraft-cli export SOURCE --format csv OUT.csv` write the task sheet's shown columns, atomically, `.csv` names only. The sheet's text now comes from one place, `model::SheetText` (the whole project read once), which the sheet draws and the export writes. UTF-8 with a BOM (so Excel reads non-ASCII names), commas, CRLF, RFC 4180 quoting of cells with a separator, quote, line break or spaces at their ends; formula-injection guard on the free-text cells (an apostrophe, taken off on import; threat model updated). The CSV import reads Fixed Cost, Type, Effort Driven, Priority and Leveling Delay (a summary's follow its subtasks, with a line), keeps a quoted Task Name's spaces, picks the currency from the first amount's symbol, and types new resources by their units. Property tests: generated projects (hostile names, formula-like names, every currency) and the sample export → import → export to the same cells in every column the import reads; hidden columns never written. `cargo xtask perf`: 2,000 tasks with every column ~3 ms (gate 1 s), importing it again ~7 ms, 20,000 tasks ~30 ms (#104) |
| 2026-10-17 | M4.6: acceptance: parity fixtures in `crates/interchange/tests/fixtures/parity/`, each a plan with the Start and Finish Microsoft Project works out and a `.expected` file of the "Dates differ" lines accepted as listed gaps; a test imports each and fails on any other difference or on a listed one that no longer happens, so files made in Microsoft Project, ProjectLibre or GanttProject (invented tasks, an `ATTRIBUTION.md` row each) are added without code. Three hand-written from Microsoft's published schema with their dates worked out by hand from Project's published rules: a boathouse repair (summaries, all four link types with lags and a lead, every constraint type but As Late As Possible, a deadline, holidays, a working Saturday morning) and a village hall kitchen (work, material and cost resources, a part-time calendar with leave, two people on different calendars, each task type, costs), dates all matching; an orchard replant with each conversion that moves dates (elapsed duration, elapsed lag, As Late As Possible, task calendar, constraint time of day, elapsed leveling delay), six accepted differences, the percent lag matching. Found and fixed: a constraint's time of day was left without a report line, so a task held to Start No Earlier Than 13:00 finished a day early with nothing saying why; now a Converted line when the time would move the task (regression tests). The parity fixtures round-trip through export too. `cargo xtask perf` gates importing a 2,000-task Microsoft Project XML file under 1 s (about 20 ms). Import gaps refreshed: converted, dropped, and what only a file saved by Microsoft Project can settle (#105) |
| 2026-10-17 | M2 reached: every item on its checklist passes, levelling (the stretch) included; 11 / 11 tickets |
| 2026-10-17 | M4: As Late As Possible constraint: `task.setConstraint` type `ALAP` (no date), saved in the project file as `"ALAP"` (files without it load as before). The scheduler holds such a task at its late start, as Microsoft's definition has it (ES = calculated LS): as late as it can without delaying its successors, its deadline or the project finish; its successors follow it and lose their slack too, and summaries roll up where it ends up. A subtask is also held to the start its summary's start-to-start and start-to-finish successors allow, the holds are worked out again when moving a subtask changes its summary's span (a few rounds at most), and holds that would still make the project finish later give way (the plan is then scheduled as soon as possible). Plans without it make the same single pass each way. Microsoft Project XML (`ConstraintType` 1) and CSV (`As Late As Possible` or `ALAP`) import it exactly, the Converted report line gone, and Microsoft Project XML export writes it; the orchard parity fixture's As Late As Possible task now matches (its successor's hand-worked dates corrected to follow it, and a task added to set the finish so the branch doesn't run on from another conversion). Worked examples with links, a lag, a start-to-start link, a chain, a milestone, a deadline, a summary and a resource calendar; a property test that it never finishes the project later or moves a task earlier (#122) |
| 2026-10-17 | Fix: a task or milestone with no slack never shows a late start before its start when a resource works outside the project calendar's time. Slack counts on the project calendar, so a late start earlier only by time outside it (a Saturday morning one resource works) is no slack: the late start is then the start, and the late finish never before the finish; before, a summary over a milestone could show a Friday late start beside a Monday start, and a task on that resource's calendar a Saturday one. Plans on the project calendar alone schedule as before. Found by the resource-calendar property test; worked-example regression tests, the shrunk case kept (#124) |
| 2026-11-23 | M3: status date, first part: `project.setStatusDate` sets the date progress is reported as of, or clears it with no `date` (one undo step; it moves no task, and the project never reads the clock for it). Saved in the project file, which goes to format 3 so a build that reads only format 2 refuses a file with tracking data instead of dropping it on save; format 2 files open unchanged with no status date, and a file newer than 3 is still refused. Worked examples and a hostile-params baseline. The Gantt status-date line, Microsoft Project XML `StatusDate` and the Entry / Tracking / Variance tables follow (#125) |
| 2026-12-20 | R10: egui and eframe 0.37 (as MailCraft and Veil), with the dependencies updated. The atomic save and the macOS quit and app menu now live in this repository (`crates/engine/src/atomic.rs`, `apps/projectcraft/src/quit.rs`), adapted from craft-libs, so there are no git dependencies. The timescale picker and the working-day picker gained accessible names |
| 2026-12-20 | M3: baselines, first part: `baseline.set` saves the schedule's start, finish, duration, work and cost of every task, and start, finish, work and cost of every assignment, into one of eleven slots (Baseline, Baseline1–Baseline10), for the whole project or the selected tasks, with the date it was saved if given; baselining selected tasks recalculates the summaries above them from their subtasks. `baseline.clear` clears a slot for the whole project or the selected tasks. A baseline is a copy and never changes when the schedule does; a task added later has none. Each is one undo step; overwriting a slot in use and clearing are destructive changes, so an agent needs the owner's confirmation. The project file also carries each task's Milestone mark and actual start, finish and duration, ready for progress entry; all of it is checked on open. Worked examples and hostile-params baselines. Dialogs, the Variance columns and Microsoft Project XML and CSV follow (#126) |
| 2026-12-20 | M3: progress, first part: `task.setProgress` takes % complete, actual start, actual finish, actual duration and remaining duration, following Microsoft Project's rules in a fixed order (actual start, %, actual duration, remaining duration, actual finish): % above 0 sets the actual start to the scheduled start, 100% sets the actual finish to the scheduled finish, an actual finish completes the task, remaining duration changes the duration; a milestone with no duration is 0% or 100%; summaries refuse it. Changing a started task's duration keeps the work done (a duration below it is refused). The scheduler pins a started task at its actual start over its links, constraint, As Late As Possible and levelling delay (a conflict shows negative slack and the warning), runs the remaining duration straight on, and fixes a complete task at its actual dates; complete tasks are never critical and don't drive the critical path; levelling never moves a started or complete task; tasks on resource calendars follow the same rules. The schedule gives each task's % complete, actual dates, actual and remaining duration. One undo step; worked examples, property tests and a hostile-params baseline. The Tracking table, Gantt progress fill and Microsoft Project XML and CSV follow (#127) |
| 2026-12-20 | M3: calculated tracking values in the schedule output: a summary's % complete from its subtasks' actual durations over their durations (so longer tasks weigh more; 100% only when every one is complete), with its actual and remaining duration; each assignment's actual work from its task's share done, and its actual cost by the resource's Accrue At (Prorated: the actual work at its rates; Start: all of it once the task starts; End: none until it is complete), a cost per use once the task starts and a task's fixed cost with its share done; remaining work and cost are what is left; all rolled up to summaries and the project, each assignment rounded once to the penny. Start, finish, duration, work and cost variance against Baseline, blank without one, never a misleading zero. Never stored; worked examples to the penny. The Tracking and Variance columns, CLI and CSV follow (#128) |
| 2026-12-20 | M3: Update Project: `project.update` sets % complete for the whole project or the selected tasks (a summary stands for its subtasks) as scheduled through the end of the status date: a task finishing by then is complete at its scheduled dates, one spanning it has the working time up to it done, one starting after it is left alone, and progress already entered is never lowered; no task moves. Refused with a clear message when no status date is set. One undo step, none when nothing changes. Worked examples and a hostile-params baseline. The dialog follows (#129) |
| 2026-12-20 | M3: milestone mark: `task.setMilestone` (yes, no or auto) marks a task with duration as a milestone or shows a task with none as a task; auto is a milestone when its duration is 0. The mark is kept when the duration changes, only changes how the task is shown (a marked task schedules as the task it is and takes any % complete), and is refused on a summary. The schedule output flags each milestone. One undo step; worked examples and a hostile-params baseline. The diamond, Milestone column and Microsoft Project XML and CSV follow (#130) |
| 2026-12-20 | M3: task sheet tables: View › Table switches the sheet between Entry (the project's own columns, which Columns… chooses), Tracking (Actual Start, Actual Finish, % Complete, Actual Duration, Remaining Duration, Actual Cost, Actual Work, Milestone) and Variance (Start, Finish, Baseline Start, Baseline Finish, and start, finish, work and cost variance, blank without a baseline); the table is view state, not saved. Typing an actual date, % complete, actual or remaining duration runs `task.setProgress` (one undo step; a summary's are rolled up and read-only; a % outside 0–100 says why and changes nothing); typing Yes, No or Auto in the Milestone cell, or choosing it in Task Information (Project › Task Information…, Shift+F2), runs `task.setMilestone`. Dates not set show NA (#125, #130) |
| 2026-12-20 | M3: Tracking Gantt (View › Tracking Gantt): each task's bar over its Baseline bar, the done part filled and the rest outlined, its % complete beside it; a milestone's diamond over its Baseline diamond; a summary over its Baseline; a task without a Baseline shows only its bar. The Gantt Chart draws a thin progress fill through each task bar; both Gantts draw the status date as a vertical line and reach past it and every Baseline finish. A task marked a milestone is drawn as a diamond at its start, with no bar. Project menu: Status Date… (starts at the status date, or today from the desktop app's clock; No Status Date clears it), Update Project… (shows the status date, whole project or selected tasks; without a status date it says so and offers Status Date…), Set Baseline… (slot 0–10, each listed with when it was saved; whole project or selected tasks; asks before overwriting a slot in use; saved with today's date) and Clear Baseline…. Each runs its command, one undo step (#126, #129, #131) |
| 2026-12-20 | M3.5: Microsoft Project XML tracking in and out: each task's `ActualStart`, `ActualFinish`, `ActualDuration`, `RemainingDuration` and `PercentComplete` come in as progress, trusting the durations (a % complete or remaining duration that says otherwise is a Converted line; % alone does what typing it does: that share of the duration done from the scheduled start), so imported actuals pin the schedule as typed ones do; `Milestone` comes in as the mark (a summary's is dropped with a line); task and assignment `Baseline` elements numbered 0–10 come in with their start, finish, duration, work and cost (a material's work as its quantity), interim plans, repeated numbers, baselines without dates in order and timephased baselines each a line; the project's `StatusDate`; `ActualWork` and `ActualCost` of tasks and assignments compared with ProjectCraft's, a Converted line where they differ; Physical % Complete and actual overtime dropped with a line; hostile values (actual dates a century away, a finish before the start, a % outside 0–100, an actual duration past the duration) left out or brought in with a line. All of it is exported too, with % complete, actual and remaining duration and actual work and cost as worked out; export → import → export stays byte for byte the same over generated tracked plans. A fourth parity fixture, a plan in progress with hand-worked dates (`garden-drainage.xml`), matches Project's dates; property test on arbitrary tracking fields (#126, #127, #128, #130) |
| 2026-12-20 | M3.6: CSV Tracking and Variance columns: a CSV export can write a table's columns after ID and Task Name (`file.export` with `table` Entry, Tracking or Variance; Entry, the default, is the shown columns, written as before, byte for byte): Tracking is Actual Start, Actual Finish, % Complete, Actual Duration, Remaining Duration, Actual Cost and Actual Work; Variance is Start, Finish, Baseline Start, Baseline Finish, Start Variance, Finish Variance, Work Variance and Cost Variance, from Baseline; a Milestone column (Yes or No) can go out too. The import reads them all: actual dates (the day's first and last working minute), % complete and the actual and remaining durations as progress, by the same rules as Microsoft Project XML; Baseline Start and Finish as Baseline, its work and cost the current ones less Work Variance and Cost Variance; Milestone as the mark; the earliest Actual Start can be the project's start. Worked-out columns (Actual Cost, Actual Work, Start, Finish and Duration Variance) are a Dropped line; hostile cells (unreadable, far dates, a finish before the start, a % outside 0–100, amounts past the caps) are left out or clamped with a line. Tests: a tracked plan's sheet round trips (generated plans; % and durations, shown rounded, settle after one import), hostile cells, a property test on arbitrary tracking cells (#125, #130) |
| 2026-12-20 | M3, owner review changes: an actual finish sets the duration on the calendar the task is worked on (its resources', else the project's), so a resource's day off isn't counted; the schedule gives each started task its complete-through moment, and the Gantt Charts fill progress to it in working time; Status Date picks the date from a calendar; Task Information (Shift+F2) has a General tab (name, duration, % complete and priority, each run as its command on OK; start and finish shown) beside Advanced (the Milestone mark); Microsoft Project XML keeps a baseline's saved date and a Milestone mark in a task custom field of ProjectCraft's own (Text30, aliased ProjectCraft), defined only when used, so files from Project import as before; the Variance table and its CSV gain Duration Variance (#125, #127, #128, #129, #131) |
| 2026-12-21 | M4b: export loss reports. Before writing Microsoft Project XML or CSV, File › Export says what the file won't keep and asks (Save Anyway or Cancel); an export that loses nothing just saves. Microsoft Project XML losses are found by reading the export back and comparing field by field; CSV losses by importing the CSV back, for the chosen table and only for what the plan holds. `file.export` returns the report, `file.exportCheck` reports without writing, and the CLI's `--no-loss` refuses a lossy export. Microsoft Project XML keeps the task sheet's columns and units format in our own field. The field map is still to come (#159) |
| 2026-12-21 | M6: Microsoft Project files (`.mpp`) open as a new project, from File › Open, `file.import` (`mpp`) and the CLI's `--import`: tasks, outline, links, calendars, resources, assignments, progress and baselines, with the same import report as Microsoft Project XML. Seven Project 2010-format plans import as exactly the project Project's own XML of them gives (resource calendars Project had left empty follow the project calendar). Project 2007 files import with their core fields: the actual start of a task started at 0% and some actual costs aren't read. An assignment's delay isn't read or reported. Files from Project 2003 and earlier are refused, with what to do instead |
| 2026-12-21 | Fix: costs in Microsoft Project XML are in hundredths of the currency, as files Project wrote show. ProjectCraft read fixed costs, costs per use, cost resources' amounts and baseline costs 100 times too high from Project's files, and wrote costs 100 times too low for Project. Rates were right. XML exported by an earlier build has the old amounts: export it again |
| 2026-12-21 | M6: a project can be written as a Microsoft Project file (`file.export` with `mpp`, and the CLI): experimental, checked by reading it back with ProjectCraft's own reader and not yet opened in Microsoft Project, so File › Export doesn't offer it. Dates outside 1984 to 2149 are refused, as the format can't hold them; assignment baselines are left out, with a report line |
| 2026-12-22 | M7: calendars: several base calendars (`calendar.add`, `calendar.rename`, `calendar.delete`, `calendar.setProject`), a base for each resource's own calendar (`resource.setBaseCalendar`), task calendars (`task.setCalendar`), named and recurring exceptions and work weeks (`calendar.addException`, `calendar.setWorkWeeks`), in the scheduler, file format 4, Microsoft Project XML and `.mpp` both ways, and the Change Working Time dialog, Task Information and the Resource Sheet. A 200-task plan staffed with 30 resources on ten calendars reschedules in about 6 ms (gate 20 ms) |
| 2026-12-22 | M8: inactive tasks (`task.setActive`, Project ▸ Inactivate, Task Information): their links drive no active task, and they add no work, cost or time; Microsoft Project XML and `.mpp` keep them both ways, a CSV export says it can't |
| 2026-12-22 | M8: manually scheduled tasks and summaries (`task.setMode`, `task.setDates`, `task.respectLinks`, the `newTasksManual` option): the dates typed hold and successors follow them; Microsoft Project XML and `.mpp` keep them both ways, a CSV export says it can't |
| 2026-12-22 | M8: elapsed durations and lags (`em`, `eh`, `ed`, `ew`, `emo`) count calendar time and percent lags (`%`, `e%`) follow the predecessor's duration, in the sheet, the commands, Microsoft Project XML, `.mpp` and CSV; a task that can work through the night starts with the project's working day, not at midnight |
| 2026-12-22 | M8: a project can be scheduled from its finish date (`project.setFinish`, Project ▸ Project Information…): the start is the latest that meets it, and tasks begin as late as possible; Microsoft Project XML keeps it both ways, an `.mpp` file keeps the dates |
| 2026-12-22 | M8: split tasks (`task.split`, `task.removeSplits`, Project ▸ Split Task…): the rest of the work moves later with no work or cost added; kept in Microsoft Project XML as day-by-day work with a gap, left out of `.mpp` and CSV files with a line in the export report |
| 2026-12-22 | M8: the project summary task (`view.setProjectSummary`), Move Project (`project.move`: constraint and manual dates go with the plan, deadlines if asked, actual dates and baselines stay), Mark on Track for the selected tasks, and the option New tasks have estimated durations |
| 2026-12-22 | M9: resource details (Resource ▸ Resource Information…, `resource.set`): email, code, booking type, generic, budget and inactive marks, notes and a hyperlink, kept in Microsoft Project XML and read from `.mpp` files; an inactive resource can't be given new work |
| 2026-12-22 | M9: cost rate tables A to E (`resource.setRates`, Resource Information's Costs tab) and the table each assignment is costed with (`assignment.setRateTable`, Assign Resources): rates change on a date, work costs its day's rate; kept in Microsoft Project XML and read from `.mpp` files |
| 2026-12-22 | M6: `.mpp` export writes what Project looks for to open a file: each table's counts and field lists, empty view tables, the document type and summary information. Still experimental: trial files built this way open in Project; the export itself is being tested |
| 2026-12-22 | M9: resource availability over time (`resource.setAvailability`, Resource Information): periods with their own units, and none outside them; overallocation and levelling follow them, and Max Units are the project start's; kept in Microsoft Project XML and `.mpp` files |
| 2026-12-22 | M6: Microsoft Project opened exported `.mpp` files but showed no tasks: tasks, links, assignments and calendars now name each other by GUID as well as Unique ID, an unfinished task says it has no actual finish (a zero there is a date in 1983), and the project has its own duration; not yet checked in Microsoft Project |
| 2026-12-22 | M9: work contours (`assignment.setContour`, Assign Resources): the seven shapes Microsoft Project names, each a tenth of the time at a share of the peak units; the work stays and the task takes longer, or a Fixed Duration task's units rise; day by day in overallocation, levelling and dated rates; kept in Microsoft Project XML and read from `.mpp` files; work edited by hand comes in flat with a report line |
| 2026-12-22 | M9: assignment delay, levelling delay and notes (`assignment.set`, Assign Resources' Details): a resource can start after its task does, and the task lasts until its last assignment is done; Clear Leveling takes back only what levelling added; kept in Microsoft Project XML, spread evenly over the same dates in `.mpp` files |
| 2026-12-22 | M9: overtime work (`assignment.set`, Assign Resources' Details): the part of an assignment's work done outside the working time; the task gets shorter (a Fixed Duration task's units come down), it costs the overtime rate and doesn't overallocate; kept in Microsoft Project XML, written as regular work in `.mpp` files with a report line |
| 2026-12-22 | M9: Leveling Options (`project.level`, Resource ▸ Leveling Options): overallocations by the day, week or month; ID Only, Standard or Priority, Standard order; a range of dates; only within slack; one resource; proposed resources, now left out unless asked for; and adding to the delays there are |
| 2026-12-22 | M10: custom fields on tasks and resources (`task.setField`, `resource.setField`, `project.setFieldName`), kept in Microsoft Project XML and `.mpp` files; a resource's flags aren't written in `.mpp`, and assignments' custom fields are now reported |
| 2026-12-23 | M10: Custom Fields tabs in Task and Resource Information, Project ▸ Custom Fields… to name them, and any custom field as a column of the task sheet and its CSV |
| 2026-12-23 | M10: lookup tables (`project.setFieldList`) and ten outline codes with code masks on tasks and resources, edited from Project ▸ Custom Fields… and kept in Microsoft Project XML; `.mpp` files don't carry them yet, which the report says |
| 2026-12-23 | M10: WBS codes from a prefix and a code mask (`project.setWbsCodes`), Renumber (`task.renumberWbs`), Project ▸ WBS Codes… and a WBS column, kept in Microsoft Project XML. A code follows its task's place, where Microsoft Project keeps a masked code until it is renumbered |
| 2026-12-23 | M10: roll-ups of custom fields on summary tasks (`project.setFieldRollup`): maximum, minimum, sum, averages and counts, set in Project ▸ Custom Fields… and kept in Microsoft Project XML; an `.mpp` keeps the values shown |
| 2026-12-23 | M11: earned value to the status date, in an Earned Value table and its CSV, by % complete or physical % complete (`task.setEarnedValue`), against any baseline; the settings are kept in Microsoft Project XML |
| 2026-12-23 | M11: filter or highlight, sort and group the task sheet's rows by up to three fields, from View, a column's heading or Arrange Rows, and hide subtasks (`view.setFilter`, `view.setSort`, `view.setGroup`, `view.setOutline`); saved with the project, not in Microsoft Project XML |
| 2026-12-23 | M11: Cost, Schedule, Summary, Usage, Work and Baseline tables for tasks, with late dates and free slack, also in CSV export; Cost, Summary, Usage and Work for resources; custom fields as Resource Sheet columns (`view.setResourceColumns`) |
| 2026-12-23 | M11: the Task Usage view, following the sheet's filter, sort and group, and the Resource Graph view of a resource's peak units against its Max Units |
| 2026-12-23 | M11: the Calendar view, a month of weeks with tasks as bars, and the Network Diagram view, tasks as boxes placed by their links; tables move to View ▸ Table |
| 2026-12-23 | M11: the Timeline, a band above any view with the tasks chosen for it (`task.setOnTimeline`), and the Team Planner view, where dragging a bar moves a task's start or gives its work to someone else (`assignment.move`) |
| 2026-12-23 | M11: link lines on the Gantt Chart; slack, late tasks, Baseline and the text beside bars on or off (`view.setGanttFormat`); a details pane to edit the selected task under any view; Project Statistics. M11 complete |
| 2026-12-23 | M12: Excel workbook export (File ▸ Export, `file.export`, the CLI), written by our own code from the published standard, with no new dependency |
| 2026-12-23 | M12: File ▸ Print… (Ctrl+P) with a preview, page setup saved with the project (`file.setPage`), and PDF export of the table shown and its Gantt bars; no new dependency |
| 2026-12-23 | M12: the Resource Sheet, the Calendar and seven reports (Project ▸ Reports), seen and saved as a PDF from the Print dialog (`file.export` with `print`) |
| 2026-12-23 | M13: an Edit menu: cut, copy and paste tasks with their subtasks, links and assignments (`edit.cut`, `edit.copy`, `edit.paste`), as text for spreadsheets and from them; Fill Down |
| 2026-12-23 | M13: Find and Replace (Ctrl+F, `edit.replace`) and Go To a task or a date (Ctrl+G); the sheet scrolls with the arrow keys |
| 2026-12-23 | M13: recurring tasks (`task.insertRecurring`), interim plans in Start1–10 and Finish1–10 (`baseline.setInterim`), and how much slack still counts as critical, kept in Microsoft Project XML. M13 complete |
| 2026-12-23 | M14: Compare Projects with an earlier version (`file.compare`, `projectcraft-cli compare`); tab-separated text files in and out; Microsoft Project templates (`.mpt`) open |
| 2026-12-23 | M14: formulas in tasks' custom fields (`project.setFieldFormula`): Visual Basic's operators and 54 functions over the task's fields, on summaries by formula or roll-up; kept in Microsoft Project XML |
| 2026-12-23 | M14: marks beside a custom field's values, chosen by tests on them (`project.setFieldIndicators`); the first day of the week and of the fiscal year (`project.setOptions`), on screen, in print and in Microsoft Project XML. M14 complete |
| 2026-12-23 | M15: File ▸ New and New from Existing (`project.startOver`), Next Overallocation, multiple critical paths (kept in Microsoft Project XML), and the baseline and slippage the bars show |
| 2026-12-23 | M15 complete: `task.setColours`, Edit ▸ Text Colour and Bar Colour, printed too |
| 2026-12-23 | M16: honour constraints, autolink and new tasks starting today, in Project Options and Microsoft Project XML |
| 2026-12-23 | M17: a legend and the project summary row in print, and the Network Diagram and Team Planner as pages |
| 2026-12-23 | M18.1: the details pane edits the selected resource, and an assignment's units can be typed or the assignment removed in either form |
| 2026-12-23 | M18 complete: formulas and marks in resource fields, over the resource's own fields and totals, kept in Microsoft Project XML (the formulas) |
| 2026-12-23 | M19: Bar Styles (`view.setBarStyles`), on screen, in print and in the legend |
| 2026-12-23 | M20.1: resources taken from a pool (`project.takeResources`) |
| 2026-12-23 | M20 complete: another plan's work counted (`project.countPlan`), in overallocation, levelling, Resource Usage and Resource Graph |
| 2026-12-23 | M21: one assignment's work (`assignment.setWork`), typed in both forms |
| 2026-12-23 | M22: Resource Usage, Task Usage and Resource Graph on paper; dates outside 1984 to 2149 reported on export |
| 2026-12-23 | M23: headers and footers (`file.setPageText`), scale and fit to pages (`file.setPage`) |
| 2026-12-23 | M24: text colours by kind of task, in the sheet and in print (`view.setBarStyles`) |
| 2026-12-23 | M25: a window for each plan; the same plan can't be open in two, and untitled plans keep separate recovery copies |
| 2026-12-23 | M26: outline codes, assignment notes, breaks, options and earned value settings come in from a `.mpp`; all but the codes and breaks go out |
| 2026-12-23 | M4b complete: the field map; settings ProjectCraft doesn't hold are said on import, and a break between Stop and Resume is kept |
| 2026-12-23 | M27: Project Properties (`project.setProperties`), a task's contact, hidden bar and fixed cost accrual (`task.setDetails`), and Can be leveled |
| 2026-12-23 | M28: where the currency symbol goes, default rates and the default fixed cost accrual (`project.setOptions`), in XML and `.mpp` too |
| 2026-12-23 | M29: budget resources have an amount (`resource.set` with `budgetAmount`), shown on the project summary row and in the Resource Sheet, and kept in Microsoft Project XML; one can no longer be put on a task |
| 2026-12-23 | M30: options for what entering progress moves to the status date (`project.setOptions`), and Update Project sets whole tasks only or reschedules unfinished work (`project.update` with `wholeOnly` or `rescheduleAfter`) |
| 2026-12-23 | M31: Completed Parts and Incomplete Parts to Status Date (`task.moveToStatusDate`); a task's leveling options are kept in files |
| 2026-12-23 | M32: the rest of a task in progress waits for a late predecessor, as in Microsoft Project; plans with one get later dates than before. Breaks are counted in the assigned person's working time |
| 2026-12-23 | M33: Level All splits tasks and delays assignments one by one, as Microsoft Project does by default; turn either off in Leveling Options. A task given priority 1000 keeps the leveling it already has |
| 2026-12-23 | M34: actual costs can be typed, in the Tracking table and in Assign Resources' Details; plans from Microsoft Project keep theirs |
| 2026-12-23 | M35: Task Usage and Resource Usage can show costs and work done in each day, not only the work |
| 2026-12-23 | M36: Leveling Options look minute by minute or hour by hour too, and can move manually scheduled tasks |
| 2026-12-23 | M37: a task can follow one of another plan, brought up to date when asked |
| 2026-12-23 | M38: a start screen with five templates and the recent files |
| 2026-12-23 | M39: the usage views show several figures at once |
| 2026-12-23 | M40: work typed day by day, which can split one resource's work on a task |
| 2026-12-23 | M41: the usage views print whichever figures they show |
| 2026-12-23 | M42: actual work typed day by day, on a task one resource works on |
| 2026-12-23 | M43: each resource on a task can have work done of their own |
| 2026-12-23 | M44: a started task waiting for an As Late As Possible one no longer pushes the project years later |
| 2026-12-23 | M45: leveling by the minute and hour counts contours and work typed by day as they are spread |
| 2026-12-23 | M46: contours and splits of work not begun go out in a `.mpp` |
| 2026-12-23 | M47: outline codes go out in a `.mpp` with their values, descriptions and separators; a list no task uses comes in; custom field names are kept as Project keeps them |
| 2026-12-23 | M48: contours, splits and waits of work under way go out in a `.mpp`, from where the work resumes |
| 2026-12-23 | M49: actual costs typed day by day in the usage views (`assignment.setDayActualCost`), and kept in Microsoft Project XML; an amount too wide for its day shows as … |
| 2026-12-23 | M50: a budget resource's budget by day in Resource Usage and on paper, and typed there (`resource.setDayBudget`); costs typed by day follow a change of the currency's decimal places |
| 2026-12-23 | M51: a task that has started with nothing done waits for a late predecessor: its start stays, its work and finish follow the link, and the chart shows dots between |
| 2026-12-23 | M52: what a task cost on a day is typed on its own line in Task Usage (`task.setDayActualCost`) and shared among its resources and its fixed cost |
| 2026-12-23 | M53: a baseline of the whole project saves its budgets, by day too, shown beside the budgets as they are now; a new plan made from an old one no longer keeps typed actual costs |
| 2026-12-23 | M54: leveling by the minute or the hour goes round the work other plans give a shared resource, as leveling by the day does |
| 2026-12-23 | M55: work typed by day and since stretched is spread in whole minutes everywhere, so its cost over a change of pay rate is the same after Microsoft Project XML |
| 2026-12-23 | M56: a hyperlink on an assignment, in Assign Resources beside its notes (`assignment.set`), and kept in Microsoft Project XML both ways |
| 2026-12-23 | M57: a day of a budget as the baseline saved it can be typed over in Resource Usage (`resource.setDayBudget` with `baseline`) |
| 2026-12-23 | M58: leveling by the minute or the hour counts a contour on a split task as it is spread, not at full units throughout |
| 2026-12-23 | M59: counting another plan's work keeps the times it is at, and leveling by the minute or the hour goes round those; a plan counted before has its work spread over each day until it is counted again |
| 2026-12-23 | M60: Links Between Projects shows the tasks of another plan that follow this one's, each after the task it follows (`project.showFollowers`); they move neither the finish nor the critical path |
| 2026-12-23 | M61: View › Task Path colours what comes before and after the selected task; Details says what sets its start and what is wrong with where it is; gaps found by comparing with Microsoft Project again listed |
| 2026-12-23 | M62: View › Timescale › Zoom to Entire Project and Zoom to Selected Tasks |
| 2026-12-23 | M63: Project Options sets the unit durations and work are typed in, and work is shown in; kept in Microsoft Project XML and `.mpp` |
| 2026-12-23 | M64: dates are shown, typed and printed in one of 13 formats, chosen in File ▸ Dates Shown As; files and commands keep `YYYY-MM-DD` |
| 2026-12-23 | M65: Project Options labels each unit one of three ways (`5d`, `5 dys`, `5 days`), with or without a space |
| 2026-12-23 | M66: text in bold, italics or underlined, for each kind of task and for tasks of one's choice (Ctrl+B, Ctrl+I, Ctrl+U), on screen and on paper |
| 2026-12-23 | M67: a colour behind the text of each kind of task or of tasks of one's choice, on screen and on paper |
| 2026-12-23 | M68: tables and views of one's own, saved with the project under a name; a saved table's columns can be exported and printed |
| 2026-12-23 | M69: another plan inserted whole under a summary task, as it was when last looked at; links to its tasks last through an update |
| 2026-12-23 | M70: an Excel workbook (`.xlsx`, `.xlsm`) opens as a new project: its first sheet with a Task Name column |
| 2026-12-23 | M71: a `.mpp` export says what each of its rows holds, which Microsoft Project needs to find task names |
| 2026-12-23 | M72: a `.mpp` export lists every field its rows have, which Microsoft Project works out the size of a row's index from; the command line no longer stops with an error when its output is cut short (`\| head`) |
| 2026-12-23 | M73: fix: a work resource's cost per use is charged for each unit assigned (three people at 300%: three times), as Microsoft Project does; it was charged once. A material's is still charged once |
| 2026-12-23 | M74: a `.mpp` export opens in Microsoft Project with its tasks' names, and says when each assignment's work is, how long tasks nobody works on last, where work under way stops, which resources are materials and costs, and the outline code values tasks have |
| 2026-12-23 | M75: Microsoft Project files: outline code values picked from their list in Project come in (they were left blank), and a `.mpp` export has them, the gap of a split task and the cost of cost resources as Project reads them |
| 2026-12-23 | M76: large plans are scheduled and leveled faster, with the same dates: the largest a plan can be, a million assignments, in about half the time |
| 2026-12-23 | M77: the task path on paper: with View ▸ Task Path on, the print preview and the PDF colour the selected task's path as the screen does, and the legend names the parts shown (`file.export`: `pathOf`, `pathShows`) |
| 2026-12-23 | M78: what is left of a started task waits for a late finish-to-start or start-to-start predecessor of any summary over it, as it does for its own. A date on the summary still holds the task as before |
| 2026-12-23 | M79: a `.mpp` file keeps breaks already past, on tasks under way or done, and work typed by day until work starts; both come in again. A wait after a past break is no longer lost. Not yet checked in Microsoft Project |
| 2026-12-23 | M80: checked in Microsoft Project: outline code values of a `.mpp` export are right. A split task is now marked as one, and a cost resource's cost takes no time, as in plans made there; still to be checked |
| 2026-12-23 | M81: where two inserted plans are linked to each other, the link is drawn between their own tasks, and the row each had for the other's task goes. Updating either keeps it so. The Microsoft Project XML report says when a part-time assignment's length is rounded |
| 2026-12-23 | M82: checked in Microsoft Project: a `.mpp` export's costs, split tasks, breaks already past and a wait for a summary's late predecessor are right there. Every gap is now marked, in contoured work and in days typed too; a day typed as none isn't in the task's duration there; a material's total quantity is written. Days typed in Microsoft Project come in from a `.mpp`, day for day |
| 2026-12-23 | M83: from a `.mpp` file, a task of another plan comes in as one, with its file and Unique ID, where it was taken for this plan's own and its cost counted; overtime work and an assignment's delay come in too; and an inserted project's row is reported |
| 2026-12-24 | M84: a `.mpp` file's budgets, and its assignments' Baseline and Baseline 1 with their dates, come in and are written; budgets by day, budgets in a baseline and assignments' Baseline 2 to 10 are named in the export report |
| 2026-12-24 | M85: a `.mpp` export keeps overtime work and assignment delays on tasks not begun, without a contour or a split (the rest are still named in the report), and gives each assignment its own finish, not its task's |
| 2026-12-24 | M86: work done typed by day comes in from a `.mpp` file on the days it was done and is written to one, and so are typed days once work has begun; each resource's work done is written at its own pace, not its task's |
| 2026-12-24 | M87: what an assignment cost by day, as typed, comes in from a `.mpp` file and is written to one; a task's own costs by day are still written as a total, which the report says |
| 2026-12-24 | M88: a `.mpp` export keeps a link to a task of another plan, by its Unique ID and as that plan's own `.mpp` file; with more than one, they are written as this plan's own tasks, which the report says |
| 2026-12-24 | M89: a `.mpp` file's WBS code definition and the lists of its text fields come in, a value chosen from a list as its text; formulas and roll-ups, whose settings aren't read, are named in the import report; and the levels of a WBS code come in from Microsoft Project's own XML |
| 2026-12-24 | M90: Microsoft Project XML has the work done of days typed as done, not as still to do, and when each work assignment starts and finishes; those dates tell a part-time assignment's length to the minute when they come in |
| 2026-12-24 | M91: days typed on a split task keep their work and dates in `.mpp` and Microsoft Project XML, both ways, before work starts; a day typed as none on a task's only resource goes out as a break of the task, as Microsoft Project has it, and the export report says so |
| 2026-12-24 | M92: days typed on a split task keep their work and dates in Microsoft Project XML once work has begun too |
| 2026-12-24 | M93: the tasks of an inserted project are changed from the master, held there until saved to its own file; splits checked in Microsoft Project both ways |
| 2026-12-24 | M94: an inserted project brings its resources, assignments and costs, at the figures of its own file |
| 2026-12-24 | M95: the resources of an inserted project are changed from the master |
| 2026-12-24 | M96: % complete is of time: a resource that starts late, finishes early or works unevenly has done what it does by then, and actual work typed by day takes the days it took, as in Microsoft Project. A `.mpp` export keeps assignment delays (Project ignored them before), leveling delays, overtime and contours of work under way, and assignment baselines 2 to 10 |
| 2026-12-24 | M97: a `.mpp` keeps, both ways: how WBS codes are made, a list's rules, scheduling from the finish date, a fiscal year named by its start, resource flags, who can't be leveled, and assignment hyperlinks. A person who can't be leveled no longer comes in from Microsoft Project as a material |
| 2026-12-24 | M98: a `.mpp` keeps, both ways, custom fields' formulas, what summary tasks show, graphical indicators of number fields, and lists of text, number and date fields. Formulas in Microsoft Project XML name fields as Microsoft Project does, and its own are understood. Fixed: Average couldn't be chosen for summary tasks |
| 2026-12-24 | M99: Microsoft Project XML is written in its published order, with the work left on each task and assignment. Microsoft Project read our earlier files with no units on assignments and without some links |
| 2026-12-24 | M100: a `.mpp` keeps links to any number of tasks of several other plans. An inserted project in a Microsoft Project file comes in as one: its name and dates, and its tasks once the links are updated |
| 2026-12-24 | M101: a cost resource is written to Microsoft Project XML as one, not as a person, and every assignment with its dates. A break in the work of a resource who starts after the task is read where Microsoft Project has it, and written to a `.mpp` too, with days typed. Checked against files saved by Microsoft Project |
| 2026-12-24 | M102: overtime of a resource on a split or contoured task is kept in a `.mpp`, with the break and the contour |
| 2026-12-24 | M103: Microsoft Project XML says what is left of each cost, and that a cost resource has no work: Microsoft Project took it for a day's and priced that. With M99 and M101, our XML opens in Microsoft Project with the same tasks, dates, links, units and materials |
| 2026-12-24 | M104: hyperlinks and the value lists of custom fields in our `.mpp` files, and listed dates in our XML, are written the way Microsoft Project reads them: it showed blank links, empty lists and dates of 1984 |
| 2026-12-24 | M105: in Microsoft Project XML a cost falls at one moment, a manual task's cost isn't told twice, and every task says whether its duration is estimated: Microsoft Project showed no cost, a fixed cost beside it, and a question mark |
| 2026-12-24 | M106: WBS codes made by a definition are read from Microsoft Project's `.mpp` files, and written so that it shows them; a typed code that doesn't fit is named in the export report |
| 2026-12-24 | M107: a plan that links to one of our `.mpp` files stays open in Microsoft Project, which closed when it read ours: the file now names the yes-or-no fields it looks for there |
| 2026-12-24 | M108: value lists of cost, duration, start and finish fields are written to and read from a `.mpp`, and told in Microsoft Project XML as it tells them |
| 2026-12-24 | M109: graphical indicators of text, cost, duration, date and flag fields, and formulas that read the status date, the current date, the project's start or finish, or the minutes in a day or week, are written to and read from a `.mpp` |
| 2026-12-24 | M110: filters and graphical indicators can test for a value within a range, or out of it (`10; 20`), on screen, in commands and both ways in a `.mpp` |
| 2026-12-24 | M111: summary tasks can have graphical indicators of their own, or none, set in the dialog and kept both ways in a `.mpp` |
| 2026-12-24 | M112: a budget as each baseline saved it is kept both ways in a `.mpp`, one of money with its days |
| 2026-12-24 | M113: actual costs typed by day on a task without resources or a fixed cost are kept both ways in a `.mpp` |
| 2026-12-24 | M114: a row that is a plan inserted from its own file, without its tasks here, is written to a `.mpp` as that link, beside links to tasks of other plans |
| 2026-12-24 | M115: a baseline's budget of work or material keeps its days in a `.mpp` too, and one Microsoft Project spread evenly comes in with its days |
| 2026-12-24 | M116: Level All takes about a tenth less processor time on large plans, with the same results. **Correction to M107:** a plan linked to one of our `.mpp` files still makes Microsoft Project close when it is opened by itself; with the plan it links to open first it works, and follows a change |
| 2026-12-24 | Release workflow after MailCraft's: a `v*` tag builds, signs and drafts a release for Windows (msi, portable), macOS (dmg), Linux (AppImage, deb, rpm, tar.gz, flatpak) and FreeBSD; dry runs unsigned; an app icon, in the Windows program too; `--version` |
| 2026-12-24 | M121: a plan with very many assignments is scheduled with about a fifth less processor time, the dates and amounts the same: people are found by a list, not a search, each assignment's dates and amounts are kept in one list in order, and work not begun is not divided up |
| 2026-12-24 | M119: `projectcraft-cli mcp` lets an AI assistant read a plan and change it with the same commands as the window, over MCP. What removes work, saving and files each need the owner's leave, given when it is started; files only in one folder, and none is written over (docs/mcp.md) |
| 2026-12-24 | M118: a ribbon in place of the menus and toolbar: Task, Resource, Report, Project, View and Format, each with its groups of buttons, beside the File menu. A group there is no room for opens as a menu; the ribbon folds to its tabs (Ctrl+F1 or a double click) and stays as it was left. Alt shows a letter on each tab, then on its buttons. The icons are our own, drawn in code |
| 2026-12-24 | M122: the everyday icons are Lucide's, held in the program so that they are the same on every platform; the File menu and Undo, Redo, Open and Save have icons too. Those of scheduling stay our own |
| 2026-12-25 | M123: Resource Names typed on a large plan take a third of the time: resources and assignments are looked up, not searched for each name. An edit to a plan with progress takes a fifth less time: copies of a plan share its tasks' links and baselines until one changes them |
| 2026-12-25 | Text still being typed in a cell is saved with Ctrl+S, and is asked about before another plan is opened or the window closed |
| 2026-12-24 | M119: a window started with `--control=PORT` lets an AI assistant work on the plan open in it: changes show at once, Undo takes them back, and the owner saves. On this computer only, with a key only the owner can read (`ring`) |
| 2026-12-25 | M120: ProjectCraft in a browser: the same window from one static folder, which each release has as a zip. Plans are picked or dropped, and saved as downloads; nothing is sent anywhere. Unsaved changes are kept in the browser and offered back (packaging/web/README.md) |
| 2026-12-25 | M124: a plan can live as Microsoft Project XML: Open keeps the `.xml` as its file and Save writes it back, with everything the format can't hold in a part of its own that other programs skip. The status bar says what they won't see; another program's file is asked about before it is first written over (#146) |
| 2026-12-25 | M125: the critical chain. Tasks take their focused durations, those sharing a resource follow one another, and the time taken out goes in buffers that protect the finish: the project's, one where each other chain joins, and before milestones chosen. Buffers are striped on the Gantt Chart and followed on a fever chart; Simulate Finish says how likely each finish date is. A file from Microsoft Project with ProjectCraft's fields turns it back on (#145) |
| 2026-12-25 | M117, M126: checked in Microsoft Project: a plan linked to one of our `.mpp` files opens by itself and follows a change, and a plan inserted in another shows its tasks, work and cost. Microsoft Project XML now tells it to keep the units, dates and days of work already under way, where it used to work them out afresh. Work done and work left are written apart for split tasks, contours and overtime under way; a contour that has begun goes out as each day's work, which the report says. The values are those Microsoft Project was seen to read rightly, for overtime not begun, under way, done, on a split and on a bell. It shares the overtime left out evenly, so a day with less work than its share has some of the other days', which the report says. All of it is confirmed in Microsoft Project; it shapes a bell with overtime that hasn't begun a little differently by day. In a `.mpp`, custom fields keep their names whichever fields are named |
| 2026-12-25 | M127: the Gantt Chart opens with Duration, Start, Finish, Predecessors and Resource Names, so its bars show in a small window too. The other columns are in View › Columns…, a plan with columns of its own keeps them, and a CSV, text file or workbook still has them all. |
| 2026-12-25 | M128: Level Selection moves only the selected tasks and their subtasks, and Level Resource only looks at one person; Summary puts the selected tasks under a new one, and Milestone adds a task of no duration; Format Painter gives the next task clicked the first one's colours and font, Clear takes away formatting, notes or links, and Fill Up copies the last selected cell upwards. Two more views: Leveling Gantt, with where each task would be without levelling under its bar, and Multiple Baselines Gantt, with the first three baselines. New commands `task.insertSummary`, `task.copyFormat` and `task.clear`; `project.level` takes `tasks` |
| 2026-12-26 | M129: the Task tab links the selected tasks one after another and unlinks them, indents and outdents, moves them later or earlier (a constraint, or new dates on a manually scheduled task), and marks them 0 to 100% complete; Scroll to Task shows a task's bar, and Assign Resources has Replace. New commands `task.link`, `task.unlink`, `task.shift` and `task.setPercent` |
| 2026-12-26 | M130: nine more reports: Burndown (work and tasks left), Cash Flow and Earned Value draw what is planned, what is done and the baseline over time, by day, week, month, quarter or year, with the figures in a table under the chart; Work Overview, Cost Overruns, Resource Cost Overview, Task Cost Overview, Overallocated Resources and Slipping Tasks. A baseline's work and cost are spread evenly between its dates, as earned value has them. The Report tab groups all sixteen in four menus. Linking tens of thousands of selected tasks is quicker. |
| 2026-12-26 | M131: View › Other Views has the Task Sheet by itself, the Descriptive Network Diagram (% complete, resources and cost in each box) and the Relationship Diagram, which follows a click to the next task; the Leveling Gantt and Multiple Baselines Gantt moved there too. Format › Roll Up Folded Summaries (`view.setGanttFormat` `rollUp`) draws the subtasks' bars and milestones on a folded summary's bar, on screen and on paper. The two new diagrams print as the Network Diagram. |
| 2026-12-26 | M132: the task sheet's columns are as wide as you drag them (one step to undo), or as wide as their longest cell with a double click, and each has its text on the side chosen in its heading's menu; `view.setColumnLook`. Kept with the project, not in files for other programs, which the export report says. A heading with no room ends in dots, and an amount shows as ###, never cut to a smaller one. |
| 2026-12-26 | M133: a plan is changed where it is drawn. A bar's middle is dragged to move the task (working days, as Move Task), its right end to finish on another day, the end of its progress for its % complete, and on to another bar to link them; what it would do is said as it goes, Escape lets go, and each is one step to undo. Right-clicked tasks have a menu, a bar double-clicked opens Task Information, a name typed in the row under the last task is a new one, and rows dragged by their numbers go elsewhere in the plan with their subtasks. |
| 2026-12-26 | M134: the status bar says whether new tasks are scheduled automatically or by hand, and changes it; has a button each for the Gantt Chart, Task Usage, Team Planner and Resource Sheet; and a slider for the zoom. The Gantt Charts have a dashed line where today begins (on screen: paper stays the same whenever it is printed). A Task Mode column, to sort, group and filter by too. |
| 2026-12-26 | M135: a list beside Undo, and one beside Redo, names each step, the next first; choosing one goes that far at once. |
| 2026-12-26 | M136: Task Information has what sets a task's dates: tabs for its predecessors (type and lag for each) and its resources (units, and the cost of each), and its constraint, deadline, type and mode. As Late As Possible and the Must and No Later Than constraints could only be set by a command before. |
| 2026-12-26 | M137: File › Export offers Microsoft Project's own `.mpp`. It is still experimental, so it asks before every one, even with nothing on its report: check the file in Microsoft Project and keep a copy in another format. Task Mode is among the columns a plan opens with, as in Microsoft Project, and so in every plan whose columns were never changed. |
| 2026-12-26 | Fixed: a lag that is a percentage of the predecessor's duration, such as `29FS-75%`, was read from and written to Microsoft Project's files as a tenth or ten times of it, so the tasks after it had other dates. The files hold whole percents: a finer one is rounded, and the export report says so. A Microsoft Project XML or `.mpp` file with such a lag that an earlier version wrote for another program is best exported again. |
| 2026-12-26 | M138: Resource Information has what only the Resource Sheet had: name, type, initials, group, material label, maximum units, base calendar and when costs accrue; and a button to the resource's own calendar. The dates of its rates show as every other date does. |
| 2026-12-26 | M139: an assignment has its own values of the tasks' custom fields (`assignment.setField`), which an import used to drop, and a field can roll its task's value down to them (`project.setFieldRollDown`). Microsoft Project XML keeps them both ways. An assignment has no outline codes yet, and a `.mpp` has neither; the reports say so. |
| 2026-12-26 | M140: a constraint can have a time of day (`task.setConstraint` with `YYYY-MM-DD HH:MM`, or typed after the date in Task Information, or as a Start or Finish in the sheet), and a task is held to that minute. Without one it is the day, as before. Microsoft Project XML and `.mpp` files keep it both ways; an import used to leave it, and the task could finish up to a day sooner. Moving a task by days or weeks keeps its time of day. The file format is version 6. |
| 2026-12-26 | Fixed: whether a plan's constraint dates win over its links was read from and written to Microsoft Project's files the wrong way round: `HonorConstraints` 0 is its own default, constraints honoured. An imported plan with a constraint against a link could have other dates, and a plan exported here had the option turned off there. Import such a plan, or export one, again. |
| 2026-12-26 | Fixed: a task after an inactive one follows what the inactive task follows, with the lag of that link, as in Microsoft Project; it used to lose its link and go back to the project's start. And in a plan where links win over constraint dates, a Must Start On or Must Finish On date of a task with links to active tasks sets only its late dates: it used to hold the task back to a later date. A summary's still holds its tasks. |
| 2026-12-26 | M141: a Microsoft Project `.mpp` file's own values of custom fields on its assignments come in, but for flags. An export to `.mpp` still leaves them out, and says so. |
| 2026-12-26 | Fixed: the lag of a link to a task with a calendar of its own counts on that calendar, as in Microsoft Project; it used to count on the project calendar. 24 hours of lag to a task on a 24-hour calendar is now the same time the next day, not three working days on. And a start date on the project's first day is the project's opening time for a task whose own calendar or resource starts earlier. |
| 2026-12-26 | M142: a task's levelling delay can be calendar time (`2ed`), as Microsoft Project always counts it: it is kept from its files, where it used to become working time, and typed as `task.setLevelingDelay` takes it. A delay of working time, as Level All sets, is written to Microsoft Project XML and `.mpp` as the calendar time it comes to, so the dates are the same there; it used to be written as it was, and the task started too soon in Microsoft Project. Export a levelled plan again. |
| 2026-12-26 | Fixed, where links win over constraint dates: a Must date after the project's finish is the task's late date (it was shown as the finish), without giving the tasks before it more slack; and a milestone's Must Start On date is its late date, not the day before. |
| 2026-12-26 | Fixed: a milestone delayed in calendar time to a moment outside working hours is at the next start of work; it was shown at the end of the day before. |
| 2026-12-26 | Fixed: an elapsed lag after a milestone at the start of a day counts from there: two elapsed days after Monday 8:00 is Wednesday. It counted from the end of the working day before, Friday, and gave Monday. |
| 2026-12-26 | Levelling the largest plans takes about a fifth less time. |
| 2026-12-26 | Fixed: a milestone at the project's start is at the start of the working day in a plan where something works round the clock; it was at midnight, and so was a delay counted from it. |
| 2026-12-26 | Fixed: importing a `.mpp` made from one of Microsoft Project's templates said that every task's baseline was dropped, though none had been set. |
| 2026-12-26 | M143: a bar drawn on the Gantt Chart under the last task is a new task on those working days. It starts no earlier than the first of them, or is held to it if new tasks are manually scheduled. `task.add` takes `start` and `finish` for the same. |
| 2026-12-26 | M144: the Resource Sheet's columns are dragged by their edges, and double-clicked for the width that fits. Saved with the plan (`view.setResourceColumnWidth`). |
| 2026-12-27 | M145: progress by day; earned value over time in the Earned Value report, and none of it for work done after the status date; progress records (`progress.record`, `progress.deleteRecord`, `project.update` with `record`); file format 7 |
| 2026-12-27 | M146: reports of one's own: the report view and designer, `report.create`, `report.copy`, `report.set`, `report.delete`, `report.addObjects`, `report.setObject`, `report.arrange`, `report.deleteObjects`, and `file.export` with `report`; six built-in reports drawn from the same definitions |
| 2026-12-27 | M146: pictures in reports: `report.addPicture`, stored or linked, `report.includeLinks`, pictures in PDFs, and `includePictures` for an assistant's copy |
| 2026-12-27 | M147: the report library: `library.save`, `library.use`, `library.rename`, `library.delete`, `report.saveFile`, `report.openFile` and `report.copyFrom` |
| 2026-12-27 | M148: drawing and effects in reports: 19 shapes, freeform, connectors (`joinFrom`, `joinTo`), fills between two colours, `clear`, `effects`, decorative text (`colourTo`, `outline`), radar, stock and surface charts, and charts with depth (`solid`) |
| 2026-12-28 | M149: several days and weekdays at once in Change Working Time, dates held to 1984 to 2149, logon accounts, filters and Graph in Assign Resources, and `project.importField` |
| 2026-12-28 | M150: totals on the headings of a grouped task sheet; Leveling Options kept in the plan (`project.setLeveling`), and levelling after each edit with Automatic on |
| 2026-12-29 | M151: a shared resource pool: `project.shareResources`, `project.refreshPool`, `project.checkPool`, `project.updatePool`, `project.leavePool` and `project.stopSharing` |
| 2027-01-02 | M152: spelling: `project.checkSpelling`, `spelling.addWord`, and `spelling` in `project.setOptions` |
| 2027-01-02 | M153: Help tab: Report a Problem and About; the `projectcraft-net` crate, the one place that connects; `PRIVACY.md` |
| 2027-01-02 | M154: updates: the daily check, signed downloads, installing when the last window closes, going back; `app.checkForUpdates`; releases signed by `packaging/sign-sums.sh` |
| 2027-01-02 | Fix: a decimal comma (`15,50`) in an amount or a Number field is refused. It was read as 1,550.00, 100 times too high, as typed and in CSV files. Commas between thousands are read as before (#214) |

## Revision history
| Date | Change | Summary |
|---|---|---|
| 2026-10-15 | major | First version |
| 2026-10-16 | minor | M1 progress; status line, headline numbers and revision history as MailCraft; links to private planning docs removed |
| 2026-10-16 | minor | Security hardening in the progress log |
| 2026-10-16 | minor | M1.1 summary tasks |
| 2026-10-16 | minor | M1.5 autosave and recovery copy |
| 2026-10-16 | minor | M1.4 calendar exceptions |
| 2026-10-16 | minor | M1.1 summary links |
| 2026-10-16 | minor | All M1 tickets landed; headline numbers refreshed; reschedule timings added |
| 2026-10-16 | minor | M1 reached |
| 2026-10-16 | minor | M2 checklist added |
| 2026-10-16 | minor | FF after a milestone at the start of a day (#74) |
| 2026-10-16 | minor | M2.2 assignments |
| 2026-10-16 | minor | M2.5 costs |
| 2026-10-16 | minor | Currency exchange listed as a gap; working time and Resource Sheet ticked |
| 2026-10-16 | minor | M2.3 task types |
| 2026-10-16 | minor | Headline numbers refreshed for M2 |
| 2026-10-16 | minor | CLI sweeps stale save temp files (#87) |
| 2026-10-16 | minor | Duration edit on assignments of different lengths (#88) |
| 2026-10-16 | minor | M4 scope and import gaps listed; XER moved after M4 |
| 2026-10-16 | minor | Task sheet column chooser (#86) |
| 2026-10-16 | minor | Assign Resources on every selected task (#82) |
| 2026-10-16 | minor | Asking before deleting an assigned resource (#83) |
| 2026-10-17 | minor | Resource-calendar gap listed (#95) |
| 2026-10-17 | minor | Assignment units as decimals (#84) |
| 2026-10-17 | minor | Material rates show their label (#85) |
| 2026-10-17 | minor | M2.4 resource calendars |
| 2026-10-17 | minor | M2.6 overallocation and Resource Usage |
| 2026-10-17 | minor | M2.4 resources work outside the project calendar (#95) |
| 2026-10-17 | minor | M2 acceptance (#60): staffed speed gate, M1 files, hostile params |
| 2026-10-17 | minor | M4.0 Microsoft Project XML import tracer (#97) |
| 2026-10-17 | minor | M4.4 CSV import (#103) |
| 2026-10-17 | minor | M4.1 Microsoft Project XML calendars (#99) |
| 2026-10-17 | minor | M4.1 Microsoft Project XML task fields (#100) |
| 2026-10-17 | minor | Fix: a zero-length summary's late dates |
| 2026-10-17 | minor | M4.1 Microsoft Project XML links, lags and date comparison (#98) |
| 2026-10-17 | minor | M4.2 Microsoft Project XML resources, assignments and costs (#101) |
| 2026-10-17 | minor | M2.7 resource levelling (#61); M2 tickets all done |
| 2026-10-17 | minor | M4.3 Microsoft Project XML export (#102) |
| 2026-10-17 | minor | Fix: resource-calendar late dates before the project start |
| 2026-10-17 | minor | M4.4 CSV export (#104) |
| 2026-10-17 | minor | M4 acceptance (#105): parity fixtures, import speed gate, import gaps refreshed; M4 done |
| 2026-10-17 | minor | M2 reached |
| 2026-10-17 | minor | As Late As Possible constraint (#122); M4 import gap closed |
| 2026-10-17 | minor | Fix: resource-calendar late start before start (#124) |
| 2026-11-23 | minor | M3: status date and file format 3 (part of #125) |
| 2026-12-20 | minor | R10: egui 0.37, atomic save and macOS quit in-house, no git dependencies |
| 2026-12-20 | minor | M3: baselines, milestone mark and actual fields in the model and commands (part of #126) |
| 2026-12-20 | minor | M3: progress entry and actual dates pin the schedule (part of #127) |
| 2026-12-20 | minor | M3: summary progress, actual and remaining work and cost, variance (part of #128) |
| 2026-12-20 | minor | M3: Update Project (part of #129) |
| 2026-12-20 | minor | M3: milestone mark (part of #130) |
| 2026-12-20 | minor | M3: Entry, Tracking and Variance tables, milestone mark in the sheet and Task Information (part of #125, #130) |
| 2026-12-20 | minor | M3: Tracking Gantt, status-date line, baseline, Update Project and Status Date dialogs (part of #126, #129, #131) |
| 2026-12-20 | minor | M3: Microsoft Project XML tracking in and out (part of #126, #127, #128, #130) |
| 2026-12-20 | minor | M3: CSV Tracking and Variance columns (part of #125, #130) |
| 2026-12-20 | minor | M3 section and checklist; milestone trend chart and driving-path view added to Later (#132) |
| 2026-12-20 | minor | M3: owner review changes (actual finish calendar, progress fill, date picker, Task Information General tab, MSPDI custom field, Duration Variance) |
| 2026-12-20 | minor | M4b (import and export loss reports) and M6 (.mpp import) planned |
| 2026-12-21 | minor | M4b: export report, read-back check, CSV check and command and CLI checks built (#159) |
| 2026-12-21 | minor | M6: `.mpp` files open; Project 2007 files included |
| 2026-12-21 | minor | Microsoft Project XML costs read and written in hundredths |
| 2026-12-21 | minor | M6: experimental `.mpp` export |
| 2026-12-22 | minor | M7: calendars built |
| 2026-12-22 | minor | M8: task details and inactive tasks |
| 2026-12-22 | minor | M8: manually scheduled tasks |
| 2026-12-22 | minor | M8: elapsed durations and lags, percent lags |
| 2026-12-22 | minor | M8: scheduling from the finish date |
| 2026-12-22 | minor | M8: split tasks |
| 2026-12-22 | minor | M8: project summary task, Move Project, Mark on Track |
| 2026-12-22 | minor | M9: resource details |
| 2026-12-22 | minor | M9: cost rate tables |
| 2026-12-22 | minor | M6: field lists and document streams in `.mpp` export |
| 2026-12-22 | minor | M9: availability over time |
| 2026-12-22 | patch | M6: references and actual finish in `.mpp` export |
| 2026-12-22 | minor | M9: work contours |
| 2026-12-22 | minor | M9: assignment delays and notes |
| 2026-12-22 | minor | M9: overtime work |
| 2026-12-22 | minor | M9: levelling options |
| 2026-12-22 | minor | M10: custom fields in the model and files |
| 2026-12-23 | minor | M10: custom fields on screen |
| 2026-12-23 | minor | M10: lookup tables and outline codes |
| 2026-12-23 | minor | M10: WBS code definition |
| 2026-12-23 | minor | M10: roll-ups; M10 complete |
| 2026-12-23 | minor | M11: earned value |
| 2026-12-23 | minor | M11: sort, filter and group |
| 2026-12-23 | minor | M11: tables |
| 2026-12-23 | minor | M11: Task Usage and Resource Graph |
| 2026-12-23 | minor | M11: Calendar and Network Diagram |
| 2026-12-23 | minor | M11: Timeline and Team Planner |
| 2026-12-23 | minor | M11 complete |
| 2026-12-23 | minor | M12: Excel export |
| 2026-12-23 | minor | M12: PDF and print preview |
| 2026-12-23 | minor | M12: reports |
| 2026-12-23 | minor | M13: copy and paste |
| 2026-12-23 | minor | M13: Find and Replace, Go To |
| 2026-12-23 | minor | M13 complete |
| 2026-12-23 | minor | M14: Compare Projects and text files |
| 2026-12-23 | minor | M14: formulas |
| 2026-12-23 | minor | M14 complete |
| 2026-12-23 | minor | M15: new plans, multiple critical paths, baseline shown |
| 2026-12-23 | minor | M15 complete |
| 2026-12-23 | minor | M16: scheduling options |
| 2026-12-23 | minor | M17: printing the other views |
| 2026-12-23 | minor | M18.1: the Resource Form |
| 2026-12-23 | minor | M18 complete |
| 2026-12-23 | minor | M19: bar styles |
| 2026-12-23 | minor | M20.1: resources from a pool |
| 2026-12-23 | minor | M20 complete |
| 2026-12-23 | minor | M21: assignment work |
| 2026-12-23 | minor | M22: usage views on paper |
| 2026-12-23 | minor | M23: page setup |
| 2026-12-23 | minor | M24: text styles |
| 2026-12-23 | minor | M25: windows |
| 2026-12-23 | minor | M26: more from a `.mpp` |
| 2026-12-23 | minor | M4b complete: the field map |
| 2026-12-23 | minor | M27: a plan's and a task's details |
| 2026-12-23 | minor | M28: money defaults |
| 2026-12-23 | minor | M29: budgets |
| 2026-12-23 | minor | M30: work around the status date |
| 2026-12-23 | minor | M31: parts to the status date |
| 2026-12-23 | minor | M32: late predecessors |
| 2026-12-23 | minor | M33: leveling that splits |
| 2026-12-23 | minor | M34: typed actual costs |
| 2026-12-23 | minor | M35: costs day by day |
| 2026-12-23 | minor | M36: leveling by the hour |
| 2026-12-23 | minor | M37: links between projects |
| 2026-12-23 | minor | M38: a start screen |
| 2026-12-23 | minor | M39: several figures in the usage views |
| 2026-12-23 | minor | M40: work typed by day |
| 2026-12-23 | minor | M41: usage figures on paper |
| 2026-12-23 | minor | M42: actual work typed by day |
| 2026-12-23 | minor | M43: progress of each resource on a task |
| 2026-12-23 | minor | M44: late predecessors held to the last moment |
| 2026-12-23 | minor | M45: leveling by the minute as work is spread |
| 2026-12-23 | minor | M46: contours and splits in a `.mpp` |
| 2026-12-23 | minor | M47: outline codes in a `.mpp` |
| 2026-12-23 | minor | M48: contours and splits of work under way in a `.mpp` |
| 2026-12-23 | minor | M49: actual costs typed by day |
| 2026-12-23 | minor | M50: budgets over time |
| 2026-12-23 | minor | M51: started tasks wait |
| 2026-12-23 | minor | M52: a task's actual costs by day |
| 2026-12-23 | minor | M53: baselines of budgets |
| 2026-12-23 | minor | M54: leveling round other plans |
| 2026-12-23 | patch | M55: typed days in whole minutes |
| 2026-12-23 | minor | M56: links on assignments |
| 2026-12-23 | minor | M57: baseline budgets typed |
| 2026-12-23 | minor | M58: leveling uneven work on split tasks |
| 2026-12-23 | minor | M59: when other plans' work is |
| 2026-12-23 | minor | M60: links between projects seen from both |
| 2026-12-23 | minor | M61: the task path |
| 2026-12-23 | minor | M62: zoom to fit |
| 2026-12-23 | minor | M63: units typed in |
| 2026-12-23 | minor | M64: date formats |
| 2026-12-23 | minor | M65: unit labels |
| 2026-12-23 | minor | M66: text fonts |
| 2026-12-23 | minor | M67: highlight |
| 2026-12-23 | minor | M68: saved views and tables |
| 2026-12-23 | minor | M69: master projects |
| 2026-12-23 | minor | M70: Excel import |
| 2026-12-23 | patch | M71: `.mpp` export |
| 2026-12-23 | patch | M72: `.mpp` export, command line output |
| 2026-12-23 | patch | M73: cost per use |
| 2026-12-23 | patch | M74: `.mpp` export |
| 2026-12-23 | patch | M75: `.mpp` import and export |
| 2026-12-23 | patch | M76: speed |
| 2026-12-23 | patch | M77: the task path on paper |
| 2026-12-23 | patch | M78: late predecessors of summaries |
| 2026-12-23 | patch | M79: past breaks and typed days in `.mpp` |
| 2026-12-23 | patch | M80: gaps and costs in `.mpp` |
| 2026-12-23 | patch | M81: links between inserted projects |
| 2026-12-23 | patch | M82: gaps in `.mpp` bars |
| 2026-12-23 | patch | M83: linked plans, overtime and delays from `.mpp` |
| 2026-12-24 | patch | M84: budgets and assignment baselines in `.mpp` |
| 2026-12-24 | patch | M85: overtime and assignment delays in a `.mpp` export |
| 2026-12-24 | patch | M86: work done by day in `.mpp` |
| 2026-12-24 | patch | M87: actual costs by day in `.mpp` |
| 2026-12-24 | patch | M88: a link to another plan in a `.mpp` export |
| 2026-12-24 | patch | M89: WBS definitions and text fields' lists from `.mpp` |
| 2026-12-24 | patch | M90: work done by day and assignments' dates in Microsoft Project XML |
| 2026-12-24 | patch | M91: days typed on a split task in both kinds of file |
| 2026-12-24 | patch | M92: days typed on a split task under way in Microsoft Project XML |
| 2026-12-24 | patch | M93: inserted projects changed from the master |
| 2026-12-24 | patch | M94: inserted projects' resources, work and costs |
| 2026-12-24 | patch | M95: inserted projects' resources changed from the master |
| 2026-12-24 | patch | M96: work done counted by time; delays and overtime under way in `.mpp` |
| 2026-12-24 | patch | M97: a project's own settings in a `.mpp` |
| 2026-12-24 | patch | M98: formulas, roll-ups, marks and lists in a `.mpp` |
| 2026-12-24 | patch | M99: Microsoft Project XML in its published order |
| 2026-12-24 | patch | M100: links to several plans, and inserted projects read as links |
| 2026-12-24 | patch | M101: cost resources in Microsoft Project XML, and breaks of a resource who starts late |
| 2026-12-24 | patch | M102: overtime beside a break or a contour in a `.mpp` |
| 2026-12-24 | patch | M103: costs of cost resources in Microsoft Project XML |
| 2026-12-24 | patch | M104: hyperlinks and value lists Microsoft Project shows |
| 2026-12-24 | patch | M105: costs of cost resources and manual tasks in Microsoft Project XML |
| 2026-12-24 | patch | M106: WBS codes by a definition, in a `.mpp` and in XML |
| 2026-12-24 | patch | M107: linked plans stay open in Microsoft Project |
| 2026-12-24 | patch | M108: value lists of every kind in a `.mpp` |
| 2026-12-24 | patch | M109: marks of every kind of field, and the project's own dates in formulas, in a `.mpp` |
| 2026-12-24 | patch | M110: filters and marks for a range of values |
| 2026-12-24 | patch | M111: summary tasks can have marks of their own |
| 2026-12-24 | patch | M112: budgets saved by baselines, in a `.mpp` |
| 2026-12-24 | patch | M113: what a task without resources cost by day, in a `.mpp` |
| 2026-12-24 | patch | M114: inserted projects, in a `.mpp` |
| 2026-12-24 | patch | M115: the days of every budget a baseline saved, in a `.mpp` |
| 2026-12-24 | patch | M116: Level All is quicker; M107 corrected: linked plans still close Microsoft Project |
| 2026-12-24 | minor | Release workflow and packaging; nothing released yet |
| 2026-12-24 | patch | M121: scheduling a plan with very many assignments is quicker |
| 2026-12-24 | minor | M119: a plan's file is worked on by an AI assistant (MCP) |
| 2026-12-24 | minor | M118: the ribbon |
| 2026-12-24 | patch | M122: Lucide icons |
| 2026-12-25 | patch | M123: typing many Resource Names is quicker |
| 2026-12-25 | patch | What is being typed in a cell is saved too |
| 2026-12-24 | minor | M119: the plan open in a window is worked on by an AI assistant |
| 2026-12-25 | minor | M120: the browser version |
| 2026-12-25 | minor | M124: plans kept as Microsoft Project XML; the web build off the Later list, as it is done (M120) |
| 2026-12-25 | minor | M125: the critical chain |
| 2026-12-25 | patch | M117, M126: linked plans open in Microsoft Project; work under way in its XML; names of custom fields in a `.mpp` |
| 2026-12-25 | patch | M127: fewer columns at first, so the chart's bars show |
| 2026-12-25 | minor | M128: more of the everyday commands, two more Gantt views |
| 2026-12-26 | minor | M129: linking, moving and percentages for several tasks |
| 2026-12-26 | minor | M130: nine more reports, with charts over time |
| 2026-12-26 | minor | M131: three more views; rolled-up bars |
| 2026-12-26 | minor | M132: column widths and sides |
| 2026-12-26 | minor | M133: editing on the chart |
| 2026-12-26 | minor | M134: the status bar; today's line |
| 2026-12-26 | minor | M135: Undo and Redo lists |
| 2026-12-26 | minor | M136: the rest of Task Information |
| 2026-12-26 | minor | M137: `.mpp` in File › Export; Task Mode from the start |
| 2026-12-26 | patch | Percentage lags in Microsoft Project's files |
| 2026-12-26 | minor | M138: the rest of Resource Information |
| 2026-12-26 | minor | M139: custom fields on assignments |
| 2026-12-26 | minor | M140: constraints at a time of day |
| 2026-12-26 | patch | Whether constraints are honoured, in Microsoft Project's files |
| 2026-12-26 | patch | Links through inactive tasks; Must dates where links win |
| 2026-12-26 | minor | M141: custom fields on assignments read from a `.mpp` |
| 2026-12-26 | patch | Lags on the successor's task calendar |
| 2026-12-26 | minor | M142: levelling delays in calendar time |
| 2026-12-26 | patch | Late dates of Must constraints where links win |
| 2026-12-26 | patch | No line for baselines never set in a `.mpp` |
| 2026-12-26 | minor | M143: a new task drawn on the chart |
| 2026-12-26 | minor | M144: the Resource Sheet's column widths |
| 2026-12-26 | minor | 0.1.0, the first release |
| 2026-12-27 | minor | M145 progress over time; M146 to M148 planned |
| 2026-12-27 | minor | M146 reports of one's own |
| 2026-12-27 | minor | M146 pictures in reports |
| 2026-12-27 | minor | M147 the report library |
| 2026-12-27 | minor | M148 drawing and effects |
| 2026-12-28 | minor | M149 calendars, resources and custom fields |
| 2026-12-28 | minor | M150 group totals and automatic levelling |
| 2026-12-29 | minor | M151 a shared resource pool |
| 2027-01-02 | minor | M152 spelling |
| 2027-01-02 | minor | A decimal comma is refused, not read as thousands |
| 2027-01-02 | minor | M153 Report a Problem |
| 2027-01-02 | minor | M154 updates |
