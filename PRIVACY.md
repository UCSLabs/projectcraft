# ProjectCraft privacy statement

ProjectCraft runs on your own computer. There is no ProjectCraft account, and your plans stay where
you keep them. The project receives nothing from you unless you press Send report in Help › Report a
Problem, and then only what that window showed you. It looks for new versions only if you say yes to that.

## What the project collects

Nothing by itself. ProjectCraft has no telemetry, no analytics, no crash reporting and no advertising.

## Where your data is

- **Your plans** are files where you saved them, with the previous save beside each as `.bak`.
- **Settings, recovery copies, your report library and the words you added to the spelling checker**
  are files in ProjectCraft's settings folder, for your user account only.
- **In the browser version** a plan is held in the page's memory, and the recovery copy, settings,
  library and added words in the browser's storage on your computer. The page connects only to the site it came
  from, whose host may keep its own log of visits. To report a problem it opens GitHub's page, as below.

## What ProjectCraft connects to

| When | To | What is sent |
|---|---|---|
| You press Send report in Report a Problem | the project's report relay, `mailcraft.work` | what the window shows, below |
| Once a day, if you said yes to that; or you press Check for Updates | GitHub (`api.github.com`) | a question for the project's newest release, from "ProjectCraft". Nothing about you, your computer, your plans or the version you have |
| A new version is downloaded: by itself if you said yes to that, or when you press Update | GitHub (`github.com` and its `githubusercontent.com` download hosts) | a question for that file |

Like any site, GitHub sees the IP address that asks, and treats it by its own privacy statement. Help › About
switches the daily check, and installing new versions, on and off. Only the Windows installer's copy and the
AppImage install new versions themselves; the others tell you of them. The browser version doesn't check.

Everything else works with no connection. Open on GitHub, What's new and the links in Help › About open a page in
your browser, which is then between you and that site.

An organisation can switch updates off for everyone on a computer: on Windows with
`msiexec /i <the .msi> DISABLEAUTOMATICUPDATES=1`, or the value `DisableAutomaticUpdates` (a DWORD of 1) under
`HKEY_LOCAL_MACHINE\Software\Policies\ProjectCraft`; on Linux and FreeBSD with a file
`/etc/projectcraft/no-automatic-updates`; on macOS with a file
`/Library/Application Support/ProjectCraft/no-automatic-updates`.

## Problem reports

Help › Report a Problem shows you everything a report holds before anything goes: the title and the
text you type, a GitHub username if you give one, the version and platform, and the diagnostics, which
you can untick. The diagnostics are the version, the platform, the kind of install, what draws the
window, light or dark, how many tasks, resources and links the open plan has, and the place in
ProjectCraft's own source code of the last internal error. Your plan is never attached, and no name,
text, file name or path is taken from it. Nothing is sent until you press Send report; a script or an AI
assistant can't send one.

- **What the relay sees.** The report, and your IP address, which it needs to limit how many reports
  come from one place (10 a day). The relay is shared with MailCraft, another program of ours. It never logs or
  keeps the address: it counts it only as a keyed hash whose key changes every day, and the day's counts are
  deleted when the next day's first report comes in. It runs on Microsoft Azure, whose monitoring
  (Application Insights) works out a rough location (country and region) from the address of each request and
  then keeps the address only as `0.0.0.0`. The relay's log holds one line for each report it took, with
  the report's number, and a line when one couldn't be filed, saying why; nothing of what was in the
  report.
- **Where reports go.** The relay files each report as an issue in a private repository of the project on
  GitHub, which only the project's maintainers can read. GitHub keeps it under its own terms.
- **Made public only as a copy.** When a report is a real problem, a maintainer may copy it into the
  project's public issues, after taking out anything personal they find, and mention your GitHub username
  there if you gave one. That is why the window asks you to leave out real names and costs.
- **Open on GitHub** sends nothing through the relay: it opens GitHub's own page in your browser, filled in
  without the diagnostics, for you to read and submit there, publicly, under your GitHub account.

## Questions

Ask in [the project's issues](https://github.com/UCSLabs/projectcraft/issues), which are public.

## Revision history

| Date | Change |
|---|---|
| 2027-01-02 | First version, with Report a Problem |
| 2027-01-02 | Updates |
