# ProjectCraft roadmap

Draft, 31 December 2026. Proposed for the maintainers to agree.

ProjectCraft is a project scheduling program that aims for parity with Microsoft Project, as its documentation
describes it.

Every feature below comes from [`ROADMAP.md`](../ROADMAP.md) at the top of the repository, releases and issues. Each one names its source. "M" numbers
are milestones in that file. Several milestones are often one feature here.

The current documents do not state a next step, so none is given.

## Features

### PLAN-01 Plan tasks, links and the critical path

**Outcome:** A person can plan a real project: tasks, links, dates and what drives the finish.
**Status:** done. M0 and M1 are ticked complete.
**Depends on:** none.
**Source:** ROADMAP.md, M0 and M1.

- Summary tasks, milestones, all four link types and constraints work.
- The scheduler works out every date and the critical path.
- Files save safely and are recovered after a fault.

### PLAN-02 The full task model

**Outcome:** Tasks can be split, inactive, manual, elapsed, or planned back from the finish.
**Status:** done. All of M8 is ticked.
**Depends on:** PLAN-01.
**Source:** ROADMAP.md, M8.

- Every item of M8 is ticked.

### PLAN-03 Scheduling options

**Outcome:** A person can say how links, constraints and late work move the plan.
**Status:** done. All these milestones are ticked.
**Depends on:** PLAN-01.
**Source:** ROADMAP.md, M15, M16, M30, M31, M32, M44, M51 and M140.

- Constraint dates can give way to links, and can hold to the minute.
- Unfinished work can move round the status date.
- Started tasks wait for late predecessors.

### CAL-01 Working calendars

**Outcome:** Every calendar a plan needs can be made and kept, with exceptions and work weeks.
**Status:** in progress. Built 2026-12-22; M7 awaits the owner's review.
**Depends on:** PLAN-01.
**Source:** ROADMAP.md, M7 and M149.

- Several base, task and resource calendars work.
- Repeating exceptions and work weeks are kept.
- The owner has reviewed M7.

### RES-01 Resources, assignments and costs

**Outcome:** A person can assign people, materials and costs, and see who has too much to do.
**Status:** done. M2 is ticked complete.
**Depends on:** PLAN-01.
**Source:** ROADMAP.md, M2.

- Work, material and cost resources can be assigned.
- Costs roll up to the penny.
- Overallocation is shown.

### RES-02 Rates, availability and overtime

**Outcome:** Resources can change in rate and availability over time, and work overtime.
**Status:** in progress. Built 2026-12-22; M9 awaits the owner's review.
**Depends on:** RES-01.
**Source:** ROADMAP.md, M9, M27, M28, M138 and M149.

- Rate tables, availability, contours and overtime work.
- The owner has reviewed M9.

### RES-03 Leveling

**Outcome:** A person can spread work so that nobody has too much at once.
**Status:** in progress. Leveling works; two items are open in M142 and M150.
**Depends on:** RES-01.
**Source:** ROADMAP.md, M33, M36, M45, M54, M142 and M150.

- Leveling works by the day, hour or minute, splits work, and can run by itself.
- An assignment's delay can be in elapsed time.
- Leveling options are kept in Microsoft Project files.

### RES-04 Group resources

**Outcome:** Resources can be grouped, with totals, in the Resource Sheet and Resource Usage.
**Status:** planned. Issue #211 is open.
**Depends on:** RES-01.
**Source:** Issue #211.

- The Resource Sheet and Resource Usage can be grouped by their fields.
- The other acceptance criteria of issue #211 are met.

### COST-01 Actual costs by hand and by day

**Outcome:** A person can type what work really cost, in total or on a day.
**Status:** done. All these milestones are ticked.
**Depends on:** TRACK-01.
**Source:** ROADMAP.md, M34, M35, M49 and M52.

- Actual costs can be typed for a task or a resource, in total or by day.

### COST-02 Budgets

**Outcome:** A plan can hold a budget and compare it with its own costs.
**Status:** in progress. Budgets work; one .mpp item in M29 is open.
**Depends on:** RES-01.
**Source:** ROADMAP.md, M29, M50 and M53.

- Budgets can be set, spread over time and saved in a baseline.
- The budget details that M29 leaves open go to .mpp files.

### TRACK-01 Baselines and tracking

**Outcome:** A person can record what happened and compare it with what was agreed.
**Status:** in progress. Built 2026-12-20; M3 awaits the owner's review.
**Depends on:** PLAN-01.
**Source:** ROADMAP.md, M3; issues #125 to #132.

- Baselines, progress, actual dates and variances work.
- The Tracking Gantt shows each bar over its baseline.
- The owner has reviewed M3.

### TRACK-02 Earned value and progress over time

**Outcome:** A person can see how the plan stood on each status date.
**Status:** done. M145 is ticked complete.
**Depends on:** TRACK-01.
**Source:** ROADMAP.md, M11 and M145.

- Earned value is shown over time.
- Progress records can be kept, listed and replaced.

### TRACK-03 Work typed by day

**Outcome:** A person can type planned and actual work on a day, for each resource.
**Status:** in progress. Works in the views; two file items are open.
**Depends on:** TRACK-01.
**Source:** ROADMAP.md, M39 to M43.

- Work and actual work can be typed by day in the usage views.
- The open .mpp item of M40 and the open XML item of M43 are closed.

### CHAIN-01 Critical chain

**Outcome:** A person can plan with focused durations and buffers, and simulate the finish.
**Status:** done. M125 is ticked.
**Depends on:** PLAN-01.
**Source:** ROADMAP.md, M125; issue #145.

- Project, feeding and milestone buffers are sized and tracked.
- A fever chart and a simulated finish are shown.

### MULTI-01 Links between plans and master plans

**Outcome:** Tasks can follow tasks of another plan, and plans can sit inside a master plan.
**Status:** done. All these items are ticked.
**Depends on:** PLAN-01.
**Source:** ROADMAP.md, M25, M37 and "Still to come from comparing with Microsoft Project" (M69, M81, M93 to M95).

- Links between plans show what changed.
- Inserted plans can be changed from the master and saved.

### MULTI-02 A shared resource pool

**Outcome:** Several plans share people, and each sees the work the others give them.
**Status:** in progress. The pool works; the file gap in M151 is open.
**Depends on:** RES-01.
**Source:** ROADMAP.md, M20 and M151.

- Plans share one pool, refresh from it and update it.
- Which pool a plan uses is kept in Microsoft Project files.

### FIELD-01 Custom fields and outline codes

**Outcome:** A person can add their own fields, with lists, formulas and marks.
**Status:** done. All these milestones are ticked.
**Depends on:** PLAN-01.
**Source:** ROADMAP.md, M10, M14 and M18.

- Fields work on tasks and resources.
- Lookup tables, outline codes, formulas and indicators work.

### FIELD-02 Custom fields on assignments

**Outcome:** A task's custom fields can have their own value for each assignment.
**Status:** in progress. Works in the program and XML; writing to .mpp is open.
**Depends on:** FIELD-01.
**Source:** ROADMAP.md, M139; notes of release v0.1.0.

- Values can be typed and roll down.
- They are written to .mpp files.

### VIEW-01 Views, tables, filters and groups

**Outcome:** A person can look at the plan in the way the job needs.
**Status:** done. M11 and M131 are ticked.
**Depends on:** PLAN-01.
**Source:** ROADMAP.md, M11, M131 and M150.

- Gantt, calendar, network, usage, team and timeline views are there.
- Views can be sorted, filtered, grouped and saved.

### VIEW-02 Ribbon, status bar and columns

**Outcome:** The commands are easy to find and the sheet can be set out as wanted.
**Status:** done. All these milestones are ticked.
**Depends on:** none.
**Source:** ROADMAP.md, M118, M132 and M134.

- The ribbon folds and has key letters.
- Columns can be sized and aligned.

### VIEW-03 Bar styles, text styles and the task path

**Outcome:** The chart shows at a glance what matters.
**Status:** done. All these milestones are ticked.
**Depends on:** VIEW-01.
**Source:** ROADMAP.md, M19, M24 and M61.

- Bars and text can be coloured by kind.
- The task path is highlighted.

### EDIT-01 Everyday editing

**Outcome:** Tasks can be edited quickly, on the sheet, on the chart and several at a time.
**Status:** done. All these milestones are ticked.
**Depends on:** PLAN-01.
**Source:** ROADMAP.md, M13, M128, M129, M133, M135 and M136.

- Copy, fill, find and recurring tasks work.
- Bars and rows can be dragged.
- Undo and redo show a list.

### EDIT-02 Spelling

**Outcome:** Names, notes and text fields can be checked for spelling, with suggestions.
**Status:** in progress. Works in British and American English; other languages and underlining while you type are open.
**Depends on:** EDIT-01.
**Source:** ROADMAP.md, M152.

- Each word can be ignored, changed or added to your own list.
- Other languages can be checked.
- A wrong word is underlined as it is typed.

### START-01 Start screen and templates

**Outcome:** A new plan starts from a blank project, a template or a recent file.
**Status:** in progress. Templates in other languages are open.
**Depends on:** none.
**Source:** ROADMAP.md, M15 and M38.

- The start screen and five templates are there.
- Templates are offered in other languages.

### FILE-01 Microsoft Project XML and CSV

**Outcome:** A plan moves to and from Microsoft Project XML and CSV, with a report of the differences.
**Status:** done. M4 is ticked complete.
**Depends on:** PLAN-01.
**Source:** ROADMAP.md, M4; issues #97 to #105.

- Import and export work both ways.
- An import report lists what was changed or dropped.

### FILE-02 Say what a file will not keep

**Outcome:** Before an export, a person is told what would be lost.
**Status:** done. All of M4b is ticked.
**Depends on:** FILE-01.
**Source:** ROADMAP.md, M4b.

- The report is shown before saving and is offered to scripts.

### FILE-03 Open and write .mpp files

**Outcome:** A plan can be opened from, and saved to, Microsoft Project's own file.
**Status:** in progress. M6 is marked in progress; .mpp export is experimental.
**Depends on:** FILE-02.
**Source:** ROADMAP.md, M6, M26, M46 to M48, M137 and M149; release v0.1.0.

- Files of Project 2007 and later open with a report.
- Export is no longer experimental.
- The open .mpp items in the roadmap are closed.

### FILE-04 Keep a plan as Microsoft Project XML

**Outcome:** A person can save straight back to the XML file they opened, with nothing lost.
**Status:** done. M124 is ticked.
**Depends on:** FILE-01.
**Source:** ROADMAP.md, M124; issue #146.

- Save writes back to the same file.
- A file another program changed is only replaced after a yes.

### FILE-05 Import Primavera XER files

**Outcome:** A person can open a plan made in Primavera.
**Status:** planned. Listed under "Later".
**Depends on:** FILE-02.
**Source:** ROADMAP.md, "Later".

- An .xer file opens with an import report.

### OUT-01 Excel, PDF and printing

**Outcome:** A plan can be shared as a workbook, a PDF or on paper.
**Status:** in progress. Every item is ticked, but M12 is still headed "in progress".
**Depends on:** VIEW-01.
**Source:** ROADMAP.md, M12, M17, M22, M23 and M41.

- Workbooks go in and out.
- Every main view prints, with page setup and a preview.
- M12 is marked complete.

### REPORT-01 Built-in reports

**Outcome:** A person can show cost, progress and problems without building a report.
**Status:** done. M130 is ticked.
**Depends on:** TRACK-02.
**Source:** ROADMAP.md, M12 and M130.

- Burndown, cash flow, earned value and the overviews are there.

### REPORT-02 Reports of your own

**Outcome:** A person can design a report, keep it in a library and share it.
**Status:** done. Marked complete; M148 records a small gap in text, chart and table effects.
**Depends on:** REPORT-01.
**Source:** ROADMAP.md, M146, M147 and M148.

- Charts, tables, text, shapes and pictures can be laid out.
- Reports can be reused in other plans.

### REPORT-03 Milestone trend chart

**Outcome:** A person can see how milestone dates have moved over time.
**Status:** planned. Listed under "Later".
**Depends on:** TRACK-02.
**Source:** ROADMAP.md, "Later".

- Each milestone's date is shown over the status dates.

### MONEY-01 Convert a plan to another currency

**Outcome:** Amounts are converted at an exchange rate when the currency changes.
**Status:** planned. Changing currency keeps each number today.
**Depends on:** RES-01.
**Source:** ROADMAP.md, "Later".

- Amounts are converted at a rate the person gives.

### AGENT-01 Control by scripts and AI assistants

**Outcome:** An assistant can work on a plan, within what its owner allows.
**Status:** done. M119 is ticked.
**Depends on:** none.
**Source:** ROADMAP.md, M119; docs/mcp.md.

- It works on a file, or on the plan open in the window.

### WEB-01 ProjectCraft in a browser

**Outcome:** The same program runs in a browser, with plans kept on the person's computer.
**Status:** done. M120 is ticked and shipped in 0.1.0.
**Depends on:** none.
**Source:** ROADMAP.md, M120.

- The browser version is a download to host.

### REL-01 Releases for every system

**Outcome:** People can install ProjectCraft without a warning from their system.
**Status:** in progress. 0.2.0 is out; the macOS version is not signed.
**Depends on:** none.
**Source:** ROADMAP.md, "Later"; docs/releasing.md; release v0.1.0.

- Installers exist for Windows, macOS, Linux and FreeBSD.
- The macOS version is signed.
