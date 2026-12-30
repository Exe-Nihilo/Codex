# Grimoire

A small, themeable IDE for Unreal C++, Blazor/.NET and Rust, written in Rust.

    cargo run --release -- E:\path\to\project

Without a folder it opens the start page.

## Projects

The start page lists your projects. Pin them, drag them into groups, or search.
"Found on this computer" suggests what Rider has in its list and projects next to
ones you know; press + to keep one. A project opens with the files it had open.
The list is in `~/.config/grimoire/projects.json`. The project name in the top bar
switches between projects, and Ctrl+click there opens a new window. It lists the
recent projects, then others found on this computer (those Rider opened come
first). Settings > Projects decides whether another project opens in this window,
in a new one, or asks.

## Window

- Top: menu, back and forward (also the mouse's side buttons), project, branch,
  build, run configuration, run, debug, stop and the window's own buttons. The
  empty part moves the window.
- Left strip: solution, commit and databases; below them run, debug, terminal,
  problems, search, usages and query results.
- The solution shows `.sln`, `.slnx`, Unreal and Cargo projects. "Files" shows the
  folders as they are. Right-click for new, rename, delete (to the recycle bin).

## Databases

Pick one in the left panel. "Connect" lists its tables, a double-click on one shows
its first 100 rows, and "New query" opens a tab for SQL. Above the SQL are the run
button and the database that tab uses. Results come up in the bottom panel. What
removes data, or changes it on another computer, asks first.

## Run configurations

They come from `launchSettings.json`, Docker Compose, tests, the Unreal project or
`Cargo.toml`. "Edit configurations…" changes, copies or adds them: program,
arguments, folder, environment, a command to run first and a page to open once the
program listens. Yours are saved in `~/.config/grimoire/runs.json`, never in the
project.

## Debugging

For C++ (Unreal above all) and Rust, on Windows. Click left of a line number for a
breakpoint, then press the bug button: it starts the chosen configuration and stops
there. The debug panel shows the threads, the calls that led there and the
variables; click a call to see its variables, or hold the mouse over a name in the
code. "Attach to a program" debugs one that already runs, such as an open Unreal
editor. Stopping lets that one go on; a program Grimoire started ends.

- It uses the debugger that is part of Windows and the symbols your build left. It
  downloads nothing.
- Unreal's own types read well through the engine's `Unreal.natvis`. A Development
  build leaves out some variables ("not available here"); DebugGame shows them all.
- Breakpoints move along with your edits and are saved in
  `~/.config/grimoire/breakpoints.json`, never in the project.
- One program at a time. No conditions on breakpoints, no changing of values, and
  no .NET, Docker or tests yet.

## Shortcuts

These are the usual ones. Settings > Shortcuts changes them: click the keys and
press new ones.

| Keys | Action |
|---|---|
| Ctrl+P / Ctrl+Shift+P | go to file / all commands |
| Ctrl+Shift+O, Ctrl+O | all projects, recent project |
| Ctrl+F / Ctrl+Shift+F | find in file / project |
| F12, Shift+F12, F2 | definition, usages, rename |
| Alt+O | switch header and source |
| F5, Shift+F5 | run or restart, stop |
| Alt+F5, Ctrl+Alt+P | debug, attach to a program |
| F9, Ctrl+Shift+F9 | breakpoint, remove all breakpoints |
| F5, Ctrl+Alt+F5 | while debugging: continue, pause |
| F10, F11, Shift+F11 | step over, into, out |
| Ctrl+Shift+B, Ctrl+F5 | build, pick another task |
| Alt+Left, Alt+Right | back, forward |
| Alt+L | show this file in the solution |
| Ctrl+Enter | run SQL (selection or whole tab) |
| Alt+1, Alt+2 | left panel, bottom panel |
| Alt+3, Alt+4, Alt+5 | problems, run output, debug |
| Alt+F, Alt+C, Alt+D, Alt+T | solution, changes, databases, terminal |
| Ctrl+Shift+T | change the master theme |
| Ctrl+Alt+S | settings |
| Ctrl+wheel | size of code |

## Master theme

Colors, corner radius, borders, gaps, transparency and blur come from
`~/.config/theme/current.json`, which every app can read. Grimoire checks it a
few times a second and restyles itself. The format is described in the Sanctum
repository. The library that reads it is in the `common` repository, which must sit
next to this one.
With blur set to `glass` it takes on the shell's look; pop-ups inside the window
are solid, because only what is behind the window can be blurred.
On Omarchy, its own `colors.toml` is used instead.

## Settings

The cogwheel or Ctrl+Alt+S. Changes count at once, in every open window, and are
kept in `~/.config/grimoire/config.toml`. That file can also be edited by hand:
comments and lines Grimoire doesn't know stay. Connection strings in a project's
`appsettings*.json` are found by themselves.

## Updates

A banner says when there is a new version. "Update now" installs it while you go on,
and "Restart" brings you to it. Settings > Updates checks at once, and turns off
automatic checks.

- A downloaded Grimoire looks for a newer release on GitHub once a day, when it
  starts, and checks its signature.
- One built with `cargo build --release` compares itself with its code every half
  minute. Updating builds the code in `target/update` and replaces the program only
  if that worked. The first time takes longest. It doesn't fetch from GitHub.

To make a release:

1. Raise the version in `Cargo.toml`, commit it, and push it with a tag of the same
   version: `git tag v0.2.0`, then `git push origin master v0.2.0`.
2. GitHub tests and builds it and makes a draft under Releases. Download
   `grimoire.exe` from there.
3. `.\release.ps1 <the download>` signs it and writes `update.txt` next to it.
4. Add `update.txt` to the draft and publish it.

## Plugins

A plugin is a folder in `~/.config/grimoire/plugins` with a `plugin.json`.
Settings > Plugins lists them all, those that are on first, with the settings of
each beside the list. It makes new ones too. C++, C# and Rust are on at first;
one of your own is off until you switch it on. A plugin that runs programs can do
whatever those can. Projects can't bring plugins with them.

```json
{
  "name": "My tools",
  "about": "What it does",
  "commands": [
    { "name": "Sort", "run": "sort.exe", "args": [], "input": "selection",
      "output": "replace", "keys": "Ctrl+Alt+Q", "files": ["txt"] }
  ],
  "on_save": [ { "run": "clang-format", "args": ["-i", "{file}"], "files": ["cpp", "h"] } ],
  "snippets": [ { "key": "todo", "text": "// TODO: $0", "files": ["cs"] } ],
  "languages": [ { "files": ["uplugin2"], "like": "json" } ]
}
```

- `args` may hold `{file}`, `{folder}`, `{project}`, `{line}`, `{word}` and
  `{selection}`. Programs are started directly, without a shell.
- `input`: `none`, `selection` (the whole file without one) or `file`.
- `output`: `run` (the run panel), `replace`, `insert`, `tab`, `message` or `none`.
- `files`: the endings it is for. Without it, every file.
- Snippets: type the key, then Tab. `$0` is where the cursor goes.
- `like`: text, cpp, csharp, razor, html, css, json, ini, sql, rust or script.

### Languages

A plugin can bring a whole language: its files, its code help and its projects.
C++, C# and Rust are plugins like that; their files are in [plugins](plugins).
A plugin for Go would be:

```json
{
  "name": "Go",
  "languages": [ { "files": ["go"], "like": "cpp", "id": "go", "icon": "Go", "colour": "cyan" } ],
  "server": { "run": "gopls", "get": "go install golang.org/x/tools/gopls@latest" },
  "project": {
    "found_by": ["go.mod"],
    "tasks": [
      { "name": "Build", "run": "go", "args": ["build", "./..."] },
      { "name": "Run", "run": "go", "args": ["run", "."], "run_menu": true }
    ]
  }
}
```

- `languages`: `id` is what the language server calls it, without one the same as
  `like`. `colour` of the icon: red, green, yellow, blue, magenta or cyan.
  `debug`: it becomes native code, so breakpoints work.
- `server`: the language server, with `args` and `options` (sent as it starts).
  `get` is shown when it is missing. With a `project`, it only starts in one.
- `project`: `found_by` is a file such as `go.mod` or `*.sln`. `show` lists folders
  that would be left out otherwise. Unreal and .NET projects are looked for first.
- `tasks`: `args` may hold `{file}` (the one it was found by) and `{project}`.
  `run_menu` puts it in the run menu too.
- `reader`: built-in code that finds the parts of a project. There is only `cargo`.
  With it, a task can be for `each` `program` or `example`, with `{package}` and
  `{program}`.

Unreal, .NET and Blazor projects are still part of Grimoire itself. The servers
for C++ and C# ask it about them with `"reader": "unreal"` and `"dotnet"`.

### Settings of a plugin

A plugin can ask for settings, which appear on its page in Settings > Plugins:

```json
"settings": [
  { "key": "race", "type": "switch", "name": "Find races", "about": "Slower", "default": false },
  { "key": "tags", "type": "text", "name": "Build tags" },
  { "key": "level", "type": "choice", "name": "Checks", "default": "all",
    "choices": [ { "value": "all", "name": "All of them" }, { "value": "few", "name": "Only a few" } ] }
]
```

- `type`: `switch`, `text`, `file` or `choice`.
- `{set.race}` stands for the answer anywhere in the file: `"args": ["-race={set.race}"]`.
  A switch is `true` or `false`. An argument that is only an empty answer is left out.
- Those with a `server` get two settings by themselves: whether there is code help,
  and where the program is.

## Third-party code

Two libraries: egui/eframe (window and text drawing) and ropey (text storage).
Optional outside programs: clangd, csharp-ls, rust-analyzer, git, dv.
clangd is found if it is on the PATH; otherwise choose it in Settings > Plugins > C++.

For Rust, get rust-analyzer with `rustup component add rust-analyzer`. It checks
in `target/rust-analyzer`, so it never holds up a build. Every program and example
of a workspace gets a run configuration.

Razor files get coloring and build errors, but no completion or navigation yet.

C++ intelligence reads the compiler settings your last normal Unreal build left
in `Intermediate`, so build once first. It never writes to the project.
