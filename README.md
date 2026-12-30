# Grimoire

A small, themeable IDE for Unreal C++ and Blazor/.NET, written in Rust.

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
  build, run configuration, run, stop and the window's own buttons. The empty
  part moves the window.
- Left strip: solution, commit and databases; below them run, terminal, problems,
  search, usages and query results.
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
| Ctrl+Shift+B, Ctrl+F5 | build, pick another task |
| Alt+Left, Alt+Right | back, forward |
| Alt+L | show this file in the solution |
| Ctrl+Enter | run SQL (selection or whole tab) |
| Alt+1, Alt+2 | left panel, bottom panel |
| Alt+3, Alt+4 | problems, run output |
| Alt+F, Alt+C, Alt+D, Alt+T | solution, changes, databases, terminal |
| Ctrl+Shift+T | change the master theme |
| Ctrl+Alt+S | settings |
| Ctrl+wheel | size of code |

## Master theme

Colors, corner radius, borders, gaps, transparency and blur come from
`~/.config/theme/current.json`, which every app can read. Grimoire checks it a
few times a second and restyles itself. The format is described in the Sanctum
repository, which must sit next to this one because it holds the theme library.
With blur set to `glass` it takes on the shell's look; pop-ups inside the window
are solid, because only what is behind the window can be blurred.
On Omarchy, its own `colors.toml` is used instead.

## Settings

The cogwheel or Ctrl+Alt+S. Changes count at once, in every open window, and are
kept in `~/.config/grimoire/config.toml`. That file can also be edited by hand:
comments and lines Grimoire doesn't know stay. Connection strings in a project's
`appsettings*.json` are found by themselves.

## Plugins

A plugin is a folder in `~/.config/grimoire/plugins` with a `plugin.json`.
Settings > Plugins makes one, adds two ready-made ones (snippets for C#, Razor and
Unreal; who wrote a file and its history in git) and switches them on. A new one is
off until you do. A plugin that runs programs can do whatever those can. Projects
can't bring plugins with them.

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

## Third-party code

Two libraries: egui/eframe (window and text drawing) and ropey (text storage).
Optional outside programs: clangd, csharp-ls, git, dv.

Razor files get coloring and build errors, but no completion or navigation yet.
There is no debugger yet.

C++ intelligence reads the compiler settings your last normal Unreal build left
in `Intermediate`, so build once first. It never writes to the project.
