# Threat model

> **Last reviewed:** 2026-10-16 · **Last updated:** 2027-01-02 · **Change:** minor (problem reports, updates) · **Target:** Microsoft Project

What ProjectCraft protects, from whom, and how, with the code that does it. Rules for working in
the code are in [`AGENTS.md`](../AGENTS.md); how to report a vulnerability is in
[`SECURITY.md`](../SECURITY.md). A claim here that the code doesn't keep is a bug: report it like
one.

## Assets

| Asset | Where it lives |
|---|---|
| The owner's plans: tasks, links, dates, calendars, resources and their rates, and in time costs and baselines | the `.projectcraft` file the owner chose, its `.bak` beside it, and memory while open |
| What a photograph's file says of where, when and with what it was taken | the plan, for one stored in it: the file is kept as it was. A PDF leaves it out |
| Personal data: the names, initials and groups of the people in a plan's Resource Sheet, and an email address and notes when typed or imported | the same files, and every Microsoft Project export of them; a CSV has names only |
| The owner's work in progress | memory (the session and its undo stack) until it is saved |
| The owner's report library: layouts, texts and pictures, which may come from any of their plans | the `reports` folder of the settings, readable by its owner only, or the browser's storage; an assistant needs `--allow save` for it |
| The words the owner added to the spelling checker, which may be names of people or customers | `words.txt` in the settings folder, readable by its owner only, or the browser's storage; never in a plan. An assistant can't add one |
| Which plans the owner has opened | the recent-files list (`recent-files.txt` in the settings folder: `apps/projectcraft/src/settings.rs`) |
| The owner's trust that the dates are right | the scheduler (`crates/model/src/schedule.rs`), deterministic: the same plan gives the same dates |

## What ProjectCraft does not do

- **No connection its owner didn't ask for.** ProjectCraft connects for a problem report, when the owner
  presses Send report (see "Problem reports"), and for updates, when they said yes or press the button (see
  "Updates"). No telemetry, no fonts or pictures from the web, no cloud storage. One crate, `projectcraft-net`, makes every connection, and `cargo xtask layers` fails if
  any other of ours depends on a TLS or HTTP library.
- **The browser version sends nothing either.** It is a static site; its page may only connect to
  where it came from (a content security policy in `index.html`), and fetches only the program. Files
  picked are held in the page's memory, saves are downloads, and the recovery copy is in the
  browser's storage, readable by whoever uses that browser profile and by other pages of the same
  origin (scheme, host and port): host it over `https` at a host name of its own, not in a folder of
  another site.
- **No code in a plan runs.** A project file is data (JSON); there are no macros, scripts or
  embedded objects. A custom field's formula only works out a value from the task's own fields: it
  has no way to read a file, reach the network or start a program.
- **No listening socket.** Nothing listens on a port unless the owner starts the window with
  `--control`, and then on this computer only (see "The control channel and MCP").

## Adversaries and what ProjectCraft does about them

### A hostile project file

A `.projectcraft` file from somewhere else: an email attachment, a shared drive, a download. It
may be malformed, enormous, or crafted to make the scheduler loop or overflow.

- **Parsers never crash.** No `unwrap`, `expect`, `panic!` or `unsafe` in production code
  (`unsafe_code = "forbid"` in the workspace `Cargo.toml`, the clippy denials at every crate root).
  Reading a file (`crates/engine/src/file.rs`) is capped at 128 MB before parsing, must be UTF-8
  JSON, refuses a newer `format_version`, and is validated after: at most `MAX_TASKS` tasks, ids
  non-zero and unique, durations and lags within `MAX_MINUTES` (version-1 day counts within `MAX_DAYS` before they migrate to minutes), links only to tasks that exist; at most `MAX_RESOURCES` resources with non-zero, unique Unique IDs, unique names, and Max Units and amounts of money within their caps; at most `MAX_ASSIGNMENTS` assignments (`MAX_TASK_ASSIGNMENTS` per task), each to a task and resource that exist, once per pair, with units of its resource's type within their caps.
  A property test feeds arbitrary bytes to the loader.
- **No runaway scheduling.** Durations and lags are clamped to `MAX_MINUTES` again in the scheduler, the calendar walk is bounded,
  arithmetic is checked or saturating, and a loop of links is found by the ordering pass
  (`order` in `crates/model/src/schedule.rs`) and reported as an error, never followed.
- **No split or finish bombs.** A task holds at most `MAX_SPLITS` splits, in order inside its
  duration; an import keeps a bounded number of timephased periods for each assignment. Working
  out a start from the finish date tries a bounded number of schedules, and has a speed gate at the
  most tasks a plan holds.
- **No assignment surprises.** A resource holds at most `MAX_AVAILABILITY` periods and
  `MAX_TABLE_RATES` rates a table, in date order; an assignment's delays stay within
  `MAX_MINUTES`, its overtime below its work, and its notes within `MAX_NOTES`. A file that breaks
  one of these is refused on load, and an import brings it within them and says so. The critical
  chain has at most 2,000 buffers of each sort and 10,000 runs of a simulation (fewer for a large plan), and what a
  file says of it is checked the same way. Levelling has a
  cap on its rounds whatever its options, and a speed gate at the most assignments a plan holds;
  the options a file holds are checked on load, and opening a file never levels it.
- **No custom field surprises.** A field's name holds at most `MAX_FIELD_NAME` characters, a text
  value `MAX_FIELD_TEXT`, a list `MAX_LOOKUP` values and an outline code `MAX_CODE_LEVELS` levels;
  numbers and money keep to their caps, and a roll-up's sum is worked out in 128 bits and brought
  within them. A WBS code is cut at `MAX_WBS`. An import reads at most 200,000 listed values a
  file, meets a value that is its own ancestor at most once, and stops adding to a field's list
  after 1,000 codes it can't take. Text, outline codes and WBS codes are written to a CSV so that
  a spreadsheet doesn't take them for formulas.
- **No formula bombs.** A formula holds at most `MAX_FORMULA` characters, goes 100 levels deep and
  works with texts of up to 10,000 bytes, and all of a plan's formulas share one count of steps;
  past any of these a cell shows `#ERROR`. Formulas that read each other in a loop are refused, and
  in a damaged file show the same. What one gives is guarded in a CSV as typed text is.
- **No picture bombs.** A stored picture is at most 10 MB, a plan's 50 MB together, and a file that
  isn't a PNG or a JPEG is refused on load. Its width and height are read from its header and held to
  50 million pixels before any of it is decoded, what the decoder may take is capped, and one that
  fails, or panics, leaves an empty box. The window makes
  one a frame ready to show, only those on the screen, at the size they are shown or up to twice that and at
  most 2,048 pixels, and keeps at most 256 MB of them. The whole picture is decoded for it, and a
  linked one once more when its file is first read, on the screen or not. A property test feeds the decoders altered files.
- **No links that tell on the owner.** A report can link to a picture's file, and opening a plan must
  not make a request somebody can see. An address on the web or the network (`https:`, `file:`,
  `\\server`, `//server`) is never read. A file in the plan's folder is, with every symbolic link
  followed first; one anywhere else, by a full path, `..` or a symbolic link, only after the owner
  has been shown its path, and where a symbolic link in the plan's folder leads, and agreed. Until then
  nothing outside the folder is looked at, not even to see whether a path there is itself a link. Links are
  followed a step at a time after that too, and one that leads to a server is never taken. What is agreed to is that
  file: a link since led to another is asked about again. Somebody who can already write in the folders a link
  passes through could still swap one for the moment it is read; only a picture could be shown that way, and like any
  linked picture it would go into a plan or an export made with its pictures included. The agreement is never kept in the plan, and is asked again each time it
  is opened. An assistant's commands read only pictures in its `--files` folder, whatever the owner
  agreed to. A mapped network drive looks like any other: a picture on one is asked about when it is
  outside the plan's folder, and read when the plan is on that drive with it.
- **A shared report is as hostile as a plan.** A `.projectcraft-report` file is at most 80 MB, must say
  its version, and is held to every limit a plan's own reports and pictures are. Its linked pictures
  are asked about as any others outside the plan's folder. One damaged file in the library is named
  and hides none of the others.
- **A plan's words are looked up, never run.** The spelling check reads a plan's texts only when it is asked for.
  It passes over words of more than 64 letters, compares those of more than 20 only with words a letter or two
  away, and tells a command of at most 1,000. The crate that does the looking up (`spellbook`) has unsafe code
  inside; a property test puts arbitrary text through its check and its suggestions. Its word lists are built
  into the program. Of the file of the owner's words, one over 4 MiB is refused and left alone. One that is
  damaged, or has more than 10,000 words, is kept beside it as it was and said, by the window and by the check
  as a command; the words that can be used go on in its place.
- **No calendar bombs.** A calendar holds at most `MAX_RULES` exceptions and as many work weeks,
  working out their days is bounded (`MAX_RULE_STEPS`), a file whose rules cover more than
  `MAX_RULE_DAYS` days in all is refused before any is worked out, and an edit past that is refused
  too, so every plan saved opens again. The scheduler refuses a plan whose calendars, combined,
  hold more than `MAX_WORKED_DAYS`.
- **A bad file is an error, not a crash:** the app prints why and exits, or the Open dialog
  reports it and keeps the project that was open.

### Imported files

Microsoft Project XML (MSPDI) and CSV now; Primavera XER later. Each is read by a parser of its
own in `crates/interchange` under the rules above: everything in the file is hostile, sizes and
counts are capped, and every parser has property tests that feed it arbitrary input
and is fuzzed ([fuzzing.md](fuzzing.md)). An import
becomes a project through the same validation as a `.projectcraft` file (`Session::import`,
`crates/engine/src/import.rs`), so the scheduler never sees anything the editing commands couldn't
have produced.

- **XML** (`crates/interchange/src/xml.rs`, over `quick-xml`): a file over 100 MB is refused
  before parsing, and so is one that isn't UTF-8. A document type definition (`<!DOCTYPE>`) is
  refused, so no entity can be declared (no billion laughs, no external entities, nothing is ever
  fetched); any entity other than XML's five and character references is refused; nesting is
  capped at 64, so a depth bomb is refused at the cap. The file's tasks are capped at
  `MAX_TASKS`, durations clamped to `MAX_MINUTES`, outline levels kept to the outline rule.
  Links are capped at 1,000,000 a file (the rest counted and reported), lags clamped to
  `MAX_MINUTES` with every conversion done in 128-bit arithmetic, and links that would close a
  loop dropped as for CSV; the report lines comparing the file's dates with ProjectCraft's stop
  at 1,000, then one line for the rest. Resources are capped at `MAX_RESOURCES` and assignments
  at `MAX_TASK_ASSIGNMENTS` a task and `MAX_ASSIGNMENTS` a file (the rest counted and reported);
  amounts, units and quantities are read as exact decimals (no floating point, 128-bit
  arithmetic, saturating) and clamped to the model's limits (`MAX_MONEY`, `MAX_UNITS`,
  `MAX_QUANTITY`, `MAX_WORK`); resource calendars' recurring exceptions share one budget of
  steps, and the exception days given to resources one cap, so a calendar shared by many
  resources can't multiply. Progress records: at most 500 a plan and 500,000 task rows together, checked on load for order, range and names. Reports: at most 100 a plan and 500 objects each, with the size, place, text, fields and tests of every object capped and checked on load, and 1,000 points a chart, 10,000 rows a table and 1,000 pages when drawn; a shape at most 500 points, each held to a few times its box, and effects reaching at most 50 points and 6 million dots a report, with at most 50 million dots of pictures read for them and decorated text counted too; the screen fills shapes up to a million corners a frame; objects pasted from the clipboard go through the same command as any other. Tracking: at most 22 `Baseline` elements are kept a task or
  assignment (numbers outside 0–10 and repeats dropped, so at most 11 reach the project), actual
  dates more than a century from the project start are left out, actual durations kept within
  the duration, and baseline amounts clamped as other amounts are; a progress import needing
  scheduled dates schedules the project once, not once a task.
- **CSV** (`crates/interchange/src/csv.rs`, a reader of its own, no new dependency): a file over
  100 MB is refused, and so is one that isn't UTF-8 (a BOM is allowed); records are read one at a
  time, so a file of blank lines or separators holds no more than one row; columns are capped at
  1,000 (the rest counted and reported); tasks at `MAX_TASKS`. Cells go through the editing
  commands' own parsers (duration, predecessors, Resource Names) with their clamps; a cell that
  can't be read is a report line, never a failure. Links that would close a loop are dropped with
  a strongly-connected-parts pass and a bounded search, so a loop of any size can't stall the
  import or reach the scheduler.
- **Microsoft Project files** (`crates/interchange/src/mpp.rs`; the container is read by the `cfb`
  crate, pure Rust): a file over 100 MB is refused, and its streams are capped together at the
  same size; every read is bounds-checked; records are capped in number and length, and variable
  values can't add up to more than their stream, so overlapping offsets can't multiply a file's
  size in memory. What is decoded goes through the Microsoft Project XML import and its limits.
  Damaged containers, damaged tables and arbitrary calendars never panic
  (`crates/interchange/tests/mpp.rs`).
- **An import never touches the open project:** it makes a new, untitled one, and Save never
  writes over the imported file (it asks for a name, and refuses an `.mpp`, workbook, `.csv` or `.txt` one).
  Save As can be told to replace an imported `.xml`; it is kept beside the new one as `.bak`.
- **A plan kept as Microsoft Project XML** (`crates/interchange/src/own_part.rs`): after the XML the
  file holds the whole plan as a `.projectcraft` file does, read with the same checks and only while
  the XML before it is as ProjectCraft wrote it. The check tells an edited file from an unedited one; it
  isn't a signature, so a file made to deceive can show one plan here and another in other programs.
  Whoever gets such a file gets the whole plan, as with a `.projectcraft`; File › Export writes XML
  without that part. A file another program wrote or changed is written over only once the owner says so,
  never by autosave or the command line, and stays beside it as `.bak` until the next save. File › Export
  and `file.export` refuse to write over a file that holds a plan this way.
- Tests: billion laughs and depth bombs refused fast, arbitrary bytes and damaged files never
  panic (`crates/interchange/tests/mspdi.rs`, `crates/interchange/tests/mspdi_resources.rs`,
  `crates/interchange/tests/csv.rs`), and `file.import` is in
  `hostile_params_never_panic`.
- **Another plan's file is written only when asked:** changing a task of an inserted project changes
  a copy held in the open plan, checked as a file each time it is read. Only
  `project.saveInserted` writes it, to a `.projectcraft` file whose plan is still the one the copy
  was made from. The name kept in a plan is looked for in the plan's own folder, never by a path in it
  (`crates/engine/src/inserted.rs`).
- **A resource pool is read or written only when asked:** opening, saving and scheduling never touch
  it. A plan keeps the pool's file name, never its folder, and a name that is a path is refused on
  loading; where pools are is kept in the app's settings on this computer. Updating shows what would be
  written first, and refuses, changing nothing, when the pool is open in a window here, has changed
  since it was read, or isn't a `.projectcraft` file; when it can't be told whether a window has it
  open; and when the plan isn't saved, so that the pool never has work under an ID no file has. The write is atomic, the previous pool stays as
  `.bak`, and what is written is first checked to open again. The pool holds each sharing plan's file
  name, a random ID and its hours by day, never its tasks: whoever can read the pool sees those
  (`crates/engine/src/pool.rs`, `crates/model/src/pool.rs`). Not covered: another program, or a
  ProjectCraft on another computer, saving the pool in the moment between the last look and the write.
- **An export never overwrites a project:** `file.export` only takes a name with the format's
  extension (`.xml`, `.csv`, `.xlsx`, `.pdf` or `.mpp`), so never a `.projectcraft` or the project's own file; it is
  written atomically, all text is XML-escaped and characters XML can't hold are dropped
  (`crates/engine/src/export.rs`, `crates/interchange/src/mspdi_export.rs`), and `file.export` is
  in `hostile_params_never_panic` with every format.
- **CSV formula injection** (CWE-1236): a CSV the owner exports may be opened by someone else in
  a spreadsheet, and a plan may hold text from elsewhere (an imported file, a script driving the
  commands). A spreadsheet runs a cell starting with `=`, `+`, `-` or `@` (or a tab or carriage
  return) as a formula, which can fetch URLs or, in old configurations, run commands. The cells
  that hold free text, Task Name and Resource Names, are written with an apostrophe in front when
  they start like that (after any apostrophes of their own), so spreadsheets show them as text;
  ProjectCraft's CSV import takes that apostrophe off again, so the round trip is exact. Every
  other cell is written from a number, a date or a fixed word and can't start like a formula. Every
  cell holding a separator, quote or line break is quoted (RFC 4180), so no cell can spill into
  the next (`crates/interchange/src/csv_export.rs`). Limit: a spreadsheet that strips the
  apostrophe and saves again writes the bare text; and other programs that read the CSV must
  apply their own guard.
- **Excel workbooks** are read as hostile (`crates/interchange/src/xlsx_import.rs`,
  `crates/interchange/src/zip.rs`): all the parts read may unpack to 100 MB together, so a small file
  can't fill the memory; each part's checksum is checked; the XML goes through the same guarded
  reader as Microsoft Project's (no DTD, no entities, a depth limit); rows, columns and sheets are
  capped at what a spreadsheet holds; the cells then pass the CSV importer's limits. No formula is
  worked out, no macro is read and no link is followed. Arbitrary and damaged workbooks are tested
  (`crates/interchange/tests/xlsx.rs`).
- **Excel workbooks and PDFs, written.** Free text goes into a workbook only as
  escaped string cells, which a spreadsheet never runs as a formula
  (`crates/interchange/src/xlsx.rs`), and into a PDF only in hexadecimal, so it can't end its
  string or add an operator; a PDF holds no script, link or date
  (`crates/interchange/src/pdf.rs`). Both are tested with hostile names. Limit: a workbook or a
  PDF of a plan holds the names of its people and its costs like any other copy of it.
- **Pasted text** (`edit.paste`) comes from any program: it is read by the CSV importer with its
  caps, and the plan it makes is held to what a file is before it is kept. Tasks copied out are
  guarded against formula injection as a CSV is (`crates/interchange/src/rows.rs`).

### Hostile command parameters

Whatever drives the commands: the command line (`projectcraft-cli run --cmd …`) or the
MCP server, where the caller may be a script or an AI agent.

- **One door.** Every action is a command in one registry (`COMMANDS`, `crates/engine/src/lib.rs`);
  nothing edits a project any other way. `Session::run` checks the parameters against the
  command's schema first (unknown or mistyped fields are refused), strips control characters from
  names and caps them at 255 characters.
- **All or nothing.** A command that returns an error, or panics, leaves the project exactly as it
  was: `Session::run` restores it and turns an escaped panic into an error.
- `hostile_params_never_panic` (`crates/engine/src/lib.rs`) runs every command with junk
  parameters and checks both.

### Losing the owner's work

Not an attacker, but the reason the program exists: a crash, a full disk or a power cut while
saving.

- **Atomic saves.** The project file, its `.bak`, the recovery copy and the settings files are
  written through the engine's own atomic save (`crates/engine/src/atomic.rs`): the new content goes into a hidden
  staging file beside the file, is flushed to disk (a full flush on macOS), and is renamed into
  place, then the folder is flushed; on Windows a rename blocked for a moment by a virus scanner
  or indexer is retried. A symbolic link is kept and the file it names is written. Once the new
  content is written, and before it replaces the old, the previous save is copied to
  `<file>.bak` the same way (`replace_file` in `crates/engine/src/file.rs`). The file on disk is
  always the previous save or this one, never half of either; on any error the original is
  untouched and the staging file removed. A crash or power cut mid-save can leave a staging file
  (`.<name>.<pid>-<n>.craft_tmp`, owner-only) beside the file; it is never read. A test injects a
  disk that fails at the flush and at the rename and checks the old file survives whole.
- **Never crash** (above) is the main defence: an error is reported and the project stays open.
- **Autosave and a recovery copy.** Unsaved changes are kept in a recovery copy beside the plan, or
  in the settings folder for an untitled one, written with the same atomic replace and read back
  through the same validation as any project file (a recovery file is hostile input too). It is
  removed once the plan is saved.
- **One window for a plan.** Each window is a program of its own. A plan open in one can't be opened
  or saved over in another, and untitled plans keep separate recovery copies: operating system locks
  on empty files in the settings folder (`crates/ui-egui/src/windows.rs`), let go when the program
  ends however it ends. They don't reach other users or computers sharing a folder.

### The control channel and MCP

**The MCP server** (`projectcraft-cli mcp`, `crates/mcp`, [mcp.md](mcp.md)) works on one plan's file.
The danger is an assistant steered by words in the plan that someone else wrote. The server tells the
assistant they are data, but doesn't rely on it:

- **What is allowed is settled when the owner starts it** (`Policy`), and nothing in a plan or a
  message changes it. Looking and undoable edits always; removing work and saving over the plan's file
  only with `--allow`.
- **Files only in one folder** (`--files`, `files.rs`). Every command whose schema has a `path` needs
  it, also those that only read. With every link followed the path must lie in the folder; a refusal
  reads the same whatever is there outside. An export or a copy takes its name first and never writes
  over a file. An inserted plan's file, which a change to its tasks reads, must lie in the folder too,
  as must one inserted in that (`Session::hold_to`), and is written only with `--allow save`. Someone
  who can already write in the folder can swap a folder in it for a link at the moment of a write.
- **A save is refused if the file has changed** since the server opened or last saved it. One saved by
  another program in the moment between that look and the write isn't seen; it is kept as the `.bak`.
- **Messages are hostile input:** a line of at most 1 MiB, pages of at most 1,000 rows, and a property
  test that feeds arbitrary lines and arguments.

What an assistant reads goes to whoever runs the assistant: that is the owner's choice.

**The control channel** (`projectcraft --control=PORT`, `crates/mcp/src/control.rs`) lets the same
server work on the plan open in a window. The dangers are another user, another program or a web page
on this computer that finds the port.

- **Off unless the owner asks for it**, and then on `127.0.0.1` only.
- **A key of 32 random bytes** from the operating system, new each start, in a settings file only the
  owner can read: made anew each time, and refused if others could read it (Windows: as the settings
  folder, which is the owner's and administrators' unless `PROJECTCRAFT_PROFILE_DIR` says another). Each side sends a random challenge and answers the other's with an HMAC-SHA256 of
  both, compared in constant time (`ring`). So the key never crosses the connection, a program that
  takes the port first learns nothing from a bridge, and an answer is no use a second time. Whoever
  hasn't proved itself within five seconds, or speaks first as a web page does, is let go unheard.
- **The window decides.** What is allowed was said when it was started; the bridge passes messages and
  can't widen it. Each goes through `Session::run`. The assistant can neither save over the plan nor
  open another, and the status bar says when it changed something. It waits while the owner is asked
  about a file, so that an answer doesn't lose a change made after the question, and is refused after
  another plan is opened until it has read that one: tasks are named by number.

Once let in, messages are not encrypted: they stay on this computer. A program that runs as the owner
can read the key, and the plan's file as well.

### Problem reports

A report goes from the owner's computer to the project's relay, which files it in a private repository. The
wrong thing in it, or a hostile answer, is what there is to fear.

- **Only what the window shows, on the owner's click.** The diagnostics are a fixed list (`engine::diagnostics`):
  of a plan only how many tasks, resources and links it has, and of an internal error only the source file and
  line, never its text. A test fills a plan with marked names and looks for them. No command sends a report.
- **HTTPS only, checked by the system's own certificate verifier**, to the one address the build names. Redirects
  aren't followed, nothing is sent twice by itself, and the request names neither the computer nor the owner.
- **The answer is hostile.** At most 4 KB of it is read, in 20 seconds to connect and 20 more; only the relay's own
  answers are understood, and nothing of one is shown but the report's number. Property tests read arbitrary bytes.
- **Opening a page** passes only an `https://` address of the project to the system's opener, never through a shell.

### Updates

A copy that installs an update runs what it downloaded, so whoever could pass a file off as a release would run
code on every owner's computer.

- **Trusted by our own signature alone.** `SHA256SUMS.txt` of each release is signed with an ed25519 key that is in
  the protected `release` environment and offline; a copy carries its public key and a spare's
  (`net::download::RELEASE_KEYS`). A file is taken only when that signature holds, the list has its checksum, and its
  name says a version newer than the one running. Whoever takes over the repository can't make one.
- **Checked again just before it is installed**, from the disk. On Windows the file is held open from that check
  until Windows Installer is done, so nothing changes it between; the AppImage's copy is checked once more in its
  new place, before it is renamed over the old one.
- **GitHub's answers are hostile.** An answer of at most 512 KB in 10 seconds, a download of at most 400 MB, only
  HTTPS and only GitHub's hosts for releases, redirects too. No text of a release is shown, and its page's address
  is made here. Property tests read arbitrary answers, lists and signatures.
- **Nothing is installed while a window is open.** Every window holds a lock; the last to close installs. Unsaved work
  gets its usual question first. It sees its own user's windows only: on a computer with several users, Windows
  Installer asks about the others'.
- **A version that doesn't start can be gone back from**, and is never installed by itself again. The `.msi` gone back
  to is checked by its release's signature too; the AppImage kept is as open to its owner's other programs as the one in use.
- **An assistant** can ask for a check while the daily one is on, and for nothing else (`app.checkForUpdates`).
- An organisation can switch all of it off for everyone on a computer ([`PRIVACY.md`](../PRIVACY.md)).

### Other programs and users on the same computer

A project file holds people's names (its resources), which is personal data. It is protected as
the plan is: owner-only on Unix (below), never sent anywhere, and its owner decides
where it is kept and who it is shared with. Deleting a resource removes its name from the next
save, but the `.bak` keeps the previous save until the one after.

- On Unix (Linux, macOS, the BSDs) every file ProjectCraft writes is owner-only, mode 0600: the
  project file, the `.bak`, the recovery copy, and the settings files (`recent-files.txt`,
  `autosave.txt`). Each is staged owner-only, so it is 0600 from its
  first byte and never readable by others for a moment. The atomic save keeps the mode of a file it
  replaces, so an existing file or `.bak` with wider permissions is first tightened to 0600; one
  owned by another account can't be tightened and keeps its mode. Settings and recovery folders
  ProjectCraft creates are 0700; a folder that already exists, such as the one the owner saves
  into, is left as it is. `replace_file`, `write_private` and `create_private_dir_all` in
  `crates/engine/src/file.rs`, with Unix-only tests there and in `crates/ui-egui/src/recovery.rs`.
- On Windows the files get the folder's access list, like any document; the settings folder is in
  the owner's profile. The web build writes no files.
- The recent-files list holds paths only, read back capped at 64 KB, and entries that no longer
  exist are dropped.
- Error messages name the file that failed (on standard error, or in the app). They never carry
  a plan's contents. There is no log file.

### A supply-chain compromise

A malicious or vulnerable dependency, GitHub Action or build step.

- **Dependencies:** `cargo deny check` ([`deny.toml`](../deny.toml); `cargo xtask deny`, a step of
  `cargo xtask ci` and a CI job that `ci-ok` requires) fails on a RustSec vulnerability, allows
  only OSI-permissive licences (no GPL, LGPL or AGPL) plus one exception each for two crates (the fonts'
  licence, and MPL-2.0 for the spelling checker), and only crates.io as a source (no git dependencies). `Cargo.lock` is committed.
- **Workflows:** every third-party action is pinned to a full commit SHA, kept current by
  Dependabot with a week's cooldown; crates are updated by hand, with Dependabot alerts for known
  vulnerabilities (it sends none for actions pinned by SHA); checkouts don't keep credentials;
  workflows get read-only permissions unless a job needs more.
  [zizmor](https://docs.zizmor.sh/) checks the workflows on every change to them, and
  [OpenSSF Scorecard](https://scorecard.dev/) scores the repository weekly.
- **Releases:** only a `v*` tag on `main` that CI passed, pushed by someone on the allow-list, is
  signed; programs are compiled in jobs without secrets and handed on by digest; every release is
  a draft until a maintainer publishes it ([`releasing.md`](releasing.md)).
- Rust only, no handwritten JavaScript.

## Out of scope and known limits

- **Malware running as the owner.** A program with the owner's rights can read and change every
  plan. ProjectCraft doesn't defend against its own user's account being compromised.
- **Plans aren't encrypted at rest.** ProjectCraft relies on the operating system's disk
  encryption (BitLocker, FileVault, LUKS, GELI).
- **The `.bak` file** keeps the previous save, so something deleted from a plan is still on disk
  there until the next save.
- **Unsigned builds.** The macOS version isn't signed or notarized yet. Check a download against its
  release's `SHA256SUMS.txt` and build attestation, or build from source.
- **The web build** runs in the browser's sandbox and inherits the browser's security.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-10-16 | major | First version: assets, what the program doesn't do, adversaries and mechanisms with their files, known limits |
| 2026-10-16 | minor | Owner-only permissions on Unix: files written 0600, new settings and recovery folders 0700 (#37) |
| 2026-10-16 | minor | Resources: project files hold people's names (personal data, no contact details); resources validated on load (#54) |
| 2026-10-16 | minor | Durations and lags capped in working minutes; version-1 files migrate with the day cap kept (#52) |
| 2026-10-16 | minor | Saves, `.bak`, recovery copy and settings written through craft-atomic; craft-libs allowed as a pinned git source (#67) |
| 2026-10-16 | minor | Assignments validated on load: counts capped, tasks and resources must exist, units in range (#55) |
| 2026-10-17 | minor | Microsoft Project XML import: DTDs and entities refused, 100 MB and depth 64 caps, imports validated as project files, never written back (#97) |
| 2026-10-17 | minor | CSV import: own RFC 4180 reader, records streamed, 1,000-column cap, loops of links dropped in bounded time (#103) |
| 2026-10-17 | minor | Microsoft Project XML links: 1,000,000-link cap, lags clamped, loops dropped, date-comparison lines bounded (#98) |
| 2026-10-17 | minor | Microsoft Project XML resources and costs: resource and assignment caps, exact decimal money and units clamped to the model, one exception budget for resource calendars (#101) |
| 2026-10-17 | minor | Microsoft Project XML export: `.xml` names only (never a project file), atomic write, text escaped (#102) |
| 2026-10-17 | minor | CSV export: `.csv` names only, atomic write, RFC 4180 quoting, Task Name and Resource Names guarded against formula injection with an apostrophe the import takes off (#104) |
| 2026-12-20 | minor | Atomic save and macOS quit brought into the repository from craft-libs; git sources no longer allowed |
| 2026-12-20 | minor | Microsoft Project XML tracking import: baselines capped a task and assignment, actual dates within a century, one schedule for imported progress |
| 2026-12-21 | minor | Microsoft Project files (`.mpp`): stream, record and value caps; damaged files tested |
| 2026-12-22 | minor | Calendar exceptions and work weeks as rules: counts, days and combinations capped |
| 2026-12-22 | minor | Split tasks and timephased periods capped; the search for a start from the finish date bounded |
| 2026-12-22 | minor | Resources can hold an email address and notes (personal data), kept from imported files |
| 2026-12-22 | minor | Availability, rates, delays, overtime and assignment notes capped; levelling options bounded |
| 2026-12-23 | minor | Custom fields, lists, outline codes, roll-ups and WBS codes capped; outline and WBS codes guarded in a CSV |
| 2026-12-23 | minor | Excel workbooks and PDFs: free text can't become a formula or a PDF operator |
| 2026-12-23 | minor | Pasted text read and checked as a file is |
| 2026-12-23 | minor | Formulas in custom fields: what they can't reach, and their caps |
| 2026-12-23 | minor | Autosave, the recovery copy and one window for a plan |
| 2026-12-23 | minor | Reading Excel workbooks |
| 2026-12-23 | minor | Dependabot opens one grouped pull request for actions and none for crates: its alerts cover crates, not actions pinned by SHA |
| 2026-12-24 | minor | Inserted projects changed from the plan they are in |
| 2026-12-24 | minor | The release workflow: who can sign, and jobs that build kept apart from jobs that sign |
| 2026-12-24 | minor | The MCP server for a plan's file |
| 2026-12-24 | minor | The control channel |
| 2026-12-25 | minor | The browser version |
| 2026-12-25 | minor | The critical chain's buffers and simulation capped |
| 2026-12-25 | minor | The parsers are fuzzed |
| 2026-12-26 | patch | Which builds are signed |
| 2026-12-27 | minor | Progress records capped and checked on load |
| 2026-12-27 | minor | Reports capped and checked on load |
| 2026-12-27 | minor | Pictures: decoding, links and what a PDF holds of them |
| 2026-12-27 | minor | The report library and shared reports |
| 2026-12-27 | minor | Shapes and effects capped |
| 2026-12-28 | minor | Dependency licences: MPL-2.0 allowed for the spelling checker's crate alone |
| 2026-12-28 | minor | Levelling options kept in a plan are checked |
| 2027-01-02 | minor | The spelling checker and the owner's words |
| 2027-01-02 | minor | Problem reports: the first connection, and the one crate that makes it |
| 2027-01-02 | minor | Updates |
| 2027-01-02 | patch | The cap on the owner's words, and who is told of a damaged file |
