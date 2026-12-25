# ProjectCraft in the browser

> **Status:** current · **Written:** 2026-12-25 · **Change:** new

`projectcraft-<version>-web.zip` is the whole program as a static site: a page, a script and one `.wasm` file. There is no server part. **Plans stay on the person's computer:** the page sends nothing anywhere.

## Trying it

A browser doesn't run it from a folder (`file://`), so serve the unzipped folder:

```
python3 -m http.server 8000 --bind 127.0.0.1
```

and open <http://127.0.0.1:8000/>. `?sample` at the end opens the sample project.

## Hosting it

Copy the folder to a web server.

- **Serve it over `https`.** Over `http`, anyone on the way can put another program in its place, and that one could read the plans opened in it. (`http` on your own computer, as above, is fine.)
- **Give it a host name of its own**, `plans.example.org` and not `example.org/plans`: every page of one host can read what the others keep in the browser, and that is where the recovery copy is.
- `.wasm` must be served as `application/wasm`, else it starts slower or not at all.
- Compress it (gzip or Brotli): it is about 16 MB, and a third of that compressed.
- The `.js` and `.wasm` names change with their content, so they can be cached for good. `index.html` shouldn't be.
- It needs WebGPU or WebGL 2, which current Chrome, Edge, Firefox and Safari have.

## What differs from the desktop program

- **Open** takes a file from the browser's picker, or one dropped on the page. **Save**, Save As and Export are downloads; the browser decides where they go, and may add a number to the name.
- Changes that aren't saved are kept in the browser's storage as a recovery copy, at most every 30 seconds, and offered when the page is opened again. The browser asks before it leaves a page with changes. A plan of several MB can be too large for that storage; the status bar then says so.
- That copy can be read by anyone who uses the same browser profile, and by other pages of the same host. Saving, or Discard, deletes it. Each open tab has its own.
- A plan linked to or inserted in another is found once it has been picked in the same page.
- There is no autosave, no second window, no list of recent files and no `--control`.

## Building it

In a checkout of <https://github.com/UCSLabs/projectcraft>: `bash packaging/web/package.sh`, with `trunk` and the `wasm32-unknown-unknown` target installed.

## Revision history

| Date | Change | What |
|---|---|---|
| 2026-12-25 | new | The browser version |
