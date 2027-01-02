<!-- The next release's text on GitHub, as it is written here. Bring it up to date in the pull request that sets the version. -->
ProjectCraft is a project scheduling program for Windows, macOS, Linux, FreeBSD and the browser. It has the task sheet with its Gantt Chart, links, working calendars, the critical path, resources and costs, baselines and tracking, and it opens and exports Microsoft Project's files.

**This is an early version: keep a copy of any plan you open with it.**

## Which file

| System | File |
|---|---|
| Windows | `windows-x64.msi` (or `x86`, `arm64`); `-portable.zip` needs no installing |
| macOS 11 or later | `macos-universal.dmg` (not signed: see below) |
| Debian, Ubuntu, Mint | `.deb` |
| Fedora, openSUSE | `.rpm` |
| Other Linux | `.flatpak`; or `.AppImage`, which needs glibc 2.35 or later (2022) |
| FreeBSD | `freebsd-x86_64.tar.gz` |
| A browser | `web.zip`: put it on a web server, or run one on your own computer (`HOSTING.md` in it) |

`SHA256SUMS.txt` has every file's checksum, and `gh attestation verify <file> -R UCSLabs/projectcraft` says which build made it.

**On a Mac:** this version isn't signed with an Apple certificate, so macOS stops it the first time. Open it once, then choose **Open Anyway** in System Settings › Privacy & Security. Check the file against `SHA256SUMS.txt` first.

**On Windows:** the publisher is UCS Care Group Limited.

## Microsoft Project files

- Opens `.mpp` and `.xml`. It then lists what it knows it converted or left out, and where its dates differ from the file's; some things may be missing without a line.
- Exports `.xml`, and `.mpp`, which is experimental: before you save, it lists what it knows won't be in the file, and it may miss things. Look an exported plan over in Microsoft Project before you rely on it.

## Changed since 0.1.0

- **Amounts with a decimal comma are refused.** 0.1.0 read `15,50` as 1,550.00, 100 times too high, without saying so; Number fields and CSV files too. If you typed or imported amounts that way, check them. Commas between thousands (`1,234.50`) are read as before, so `15,500` is still fifteen thousand five hundred.
- A shared resource pool (Resource › Share Resources): several plans share one pool's resources, and each sees the work the others give them, in overallocation and levelling. The pool changes only when you update it.
- The headings of a grouped task sheet show what their tasks add up to, on screen, in print and in PDFs.
- Leveling Options are kept in the plan, and a plan can level itself after each edit, in the same undo step. That is off unless you turn it on.
- Change Working Time takes several days or weekdays at once, and asks before it drops something typed and not applied.
- Assign Resources can list resources by type, group, booking, overallocation or hours free, and opens Resource Graph. A resource can have a logon account, and a custom field can be set up as it is in another plan.
- Dates typed run from 1984 to 2149, as in Microsoft Project. A plan that holds others still opens.
- A formula keeps reading the built-in field it was written for when a custom field is given the same name. A plan where that had gone wrong can show different values when opened.
- A report library: keep your reports for every plan, copy one from another plan, or share one as a file.
- Reports have more to draw with: more shapes, freehand drawing, lines that follow what they join, fills between two colours, shadows, glows, reflections and other effects, radar, stock and surface charts, and charts with depth.
- Reports of your own (Report › Custom): charts, tables, text, shapes and pictures (PNG and JPEG) on a page, saved with the plan. A picture can be linked to instead of stored; ProjectCraft asks before it reads one from outside the plan's folder, and never reads one from the web. Six of the built-in reports can be copied and changed. The Report tab's reports open in the window, with Print… there.
- A `.projectcraft` file saved by this version doesn't open in 0.1.0, as it can hold progress records and reports of your own. A Microsoft Project `.xml` saved by it does, without them, and 0.1.0 says so. Before going back to 0.1.0, save your work and close ProjectCraft: 0.1.0 can't read a recovery copy (`.recovery`) this version left after a crash, and writes over it.
- Earned value no longer counts work done after the status date until that date passes, as Microsoft Project's documentation says. Figures for such plans are lower than 0.1.0 gave.

## Not there yet

- Which pool a plan shares, and its Leveling Options, aren't in Microsoft Project files; the export says so.
- Custom reports in `.mpp` files are neither read nor written.
- Custom fields on assignments are read from `.mpp` files, but not written to them, and their flag fields (Flag1 to Flag20) aren't read, with no line to say so.
- One currency for a whole plan, and English only.
- Some of Microsoft Project's lesser-used features. [ROADMAP.md](https://github.com/UCSLabs/projectcraft/blob/main/ROADMAP.md) has what is done and what is next.

Something wrong, or a plan that comes out differently? [Open an issue](https://github.com/UCSLabs/projectcraft/issues); please don't attach a plan you wouldn't make public.
