# Codex

A small, themeable IDE for Unreal C++, Blazor/.NET and Rust, written in Rust.

    cargo run --release -- E:\path\to\project

Without a folder it opens the start page.

## Projects

The start page lists your projects. Pin them, drag them into groups, or search.
The left side shows only pinned ones, a group or a kind such as Unreal, and leads
to plugins, settings and updates. Drop a project on a group there to move it.
"Add…" suggests what Rider has in its list and projects next to ones you know;
click one to keep it. A project opens with the files it had open.
The list is in `~/.config/codex/projects.json`. The project name in the top bar
switches between projects, and Ctrl+click there opens a new window. It lists the
recent projects, then others found on this computer (those Rider opened come
first). Settings > Projects decides whether another project opens in this window,
in a new one, or asks.

## Window

- Top: menu, back and forward (also the mouse's side buttons), project, branch,
  build, run configuration, start, stop and the window's own buttons. The empty
  part moves the window.
- The icon can be leather, purple or in the colours of the theme: Settings >
  Appearance. The program's file always has the leather one.
  A click on it leads to the start page and offers to save first.
- Left strip: solution, commit and databases; below them run, debug, terminal,
  problems, search, usages and query results.
- The solution shows `.sln`, `.slnx`, Unreal and Cargo projects. "Files" shows the
  folders as they are. Right-click for new, rename, delete (to the recycle bin).
- Each project remembers its open files with the line you were on, and which
  folders of the solution were open.

## Databases

Pick one in the left panel. "Connect" lists its tables, a double-click on one shows
its first 100 rows, and "New query" opens a tab for SQL. Above the SQL are the run
button and the database that tab uses. Results come up in the bottom panel. What
removes data, or changes it on another computer, asks first.

## Run configurations

They come from `launchSettings.json`, Docker Compose, tests, the Unreal project or
`Cargo.toml`. The menu has three columns: the target, what to start it as (such as
Editor or Game) and the mode, Run or Debug. The start button and F5 do what is
chosen there; Alt+F5 always debugs. "Edit configurations…" changes, copies or adds them: program,
arguments, folder, environment, a command to run first and a page to open once the
program listens. Yours are saved in `~/.config/codex/runs.json`, never in the
project.

## Debugging

For C++ (Unreal above all) and Rust, on Windows. Click left of a line number for a
breakpoint, choose Debug in the run menu and press start: the program stops there. The debug panel shows the threads, the calls that led there and the
variables; click a call to see its variables, or hold the mouse over a name in the
code. "Attach to a program" debugs one that already runs, such as an open Unreal
editor. Stopping lets that one go on; a program Codex started ends.

- It uses the debugger that is part of Windows and the symbols your build left. It
  downloads nothing.
- Unreal's own types read well through the engine's `Unreal.natvis`. A Development
  build leaves out some variables ("not available here"); DebugGame shows them all.
- Breakpoints move along with your edits and are saved in
  `~/.config/codex/breakpoints.json`, never in the project.
- A breakpoint can have a condition, such as `Health < 10 && bCritical`: Shift+F9,
  or right-click beside the line. It has two bars on its dot then. If the condition
  can't be worked out, the program stops and says why. It costs a moment each time
  the line is reached, so in code that runs thousands of times a frame it is slow.
- While the program is paused, double-click a value in the list to change it:
  numbers, true and false, enums by name, and pointers. Not whole texts such as an
  FString.
- Conditions can't look into a TArray by index with the engine's own natvis, and
  they compare numbers, enums and pointers, not texts.
- One program at a time. No .NET, Docker or tests yet.

## Writing code

These come from the language servers, so they work once one runs.

- Parameter hints show what a call takes while you write it, with the current one
  marked. Ctrl+Shift+Space shows them again, Escape hides them.
- Ctrl+K, Ctrl+D formats the file and Ctrl+K, Ctrl+F the selection. C++ goes by the
  project's `.clang-format`. Without one, Codex uses Epic's style and leaves your
  line breaks alone, except that opening braces get their own line. It writes nothing
  into the project for that.
- Ctrl+Shift+R lists what can be done to the code under the cursor or the selection:
  rename, extract a variable or a function, move a function's body and more,
  depending on the server. What was extracted asks for its name. clangd extracts a
  function only from two or more whole statements.
- "Change signature…" adds, removes, moves and retypes the parameters of a C++
  function, at its declaration, its definition and all calls. An Unreal function's
  `_Implementation` and `_Validate` go along. It lists what it can't change, such as
  delegates. Overrides in other classes may be missing from what clangd reports. The changes stay unsaved until you have seen them.

## Blueprints

In Unreal projects, Codex knows which Blueprints and other assets mention something
from your C++. It reads the list of names in each asset in the background, never
writes to them, and only looks again at those that changed. That list is kept in
`~/.cache/codex`.

- Usages (Shift+F12) shows them beside the usages in code. Click one to see it in the
  file manager, or right-click to copy its path for Unreal's content browser.
- In headers, classes, structs, enums and functions that Unreal knows have a line
  above them, such as "5 Blueprints". Click it for the list. Settings > Editor turns
  it off.
- Rename and "Change signature…" say which Blueprints mention it before you go on.

It can say that an asset mentions a name together with its class or one made from it,
but not in which graph, nor whether it is a call or an override. A Blueprint that has
something of its own with the same name counts too. What isn't saved in Unreal isn't
seen, and neither are single values of enums.

## Keybinds

These are the usual ones. Settings > Keybinds changes them: click the keys and
press new ones. For one with two steps, keep Ctrl held and press both.

| Keys | Action |
|---|---|
| Shift twice | search everywhere: files, symbols and commands |
| Ctrl+P / Ctrl+Shift+P | go to file / all commands |
| Ctrl+Shift+O, Ctrl+O | all projects, recent project |
| Ctrl+F / Ctrl+Shift+F | find in file / project |
| F12, Shift+F12, F2 | definition, usages, rename |
| Alt+O | switch header and source |
| Ctrl+Shift+R | refactor: rename, extract, change signature |
| Ctrl+K, Ctrl+D | format the file |
| Ctrl+K, Ctrl+F | format the selection |
| Ctrl+Shift+Space | what the call takes |
| Ctrl+. or a right click | quick actions, such as removing unused includes and usings |
| F5, Shift+F5 | run or restart, stop |
| Alt+F5, Ctrl+Alt+P | debug, attach to a program |
| F9, Shift+F9, Ctrl+Shift+F9 | breakpoint, its condition, remove all breakpoints |
| F5, Ctrl+Alt+F5 | while debugging: continue, pause |
| F10, F11, Shift+F11 | step over, into, out |
| Ctrl+Shift+B, Ctrl+F5 | build, pick another task |
| Alt+Left, Alt+Right | back, forward |
| Alt+L | show this file in the solution |
| Ctrl+Enter | run SQL (selection or whole tab) |
| Alt+1, Alt+2 | left panel, bottom panel |
| Alt+3, Alt+4, Alt+5 | problems, run output, debug |
| Alt+F, Alt+C, Alt+D, Alt+T | solution, changes, databases, terminal |
| Ctrl+Shift+T | change the theme |
| Ctrl+Alt+S | settings |
| Ctrl+-, Ctrl++ | collapse, expand |
| Ctrl+Shift+-, Ctrl+Shift++ | collapse all methods, expand all |
| Ctrl+wheel | size of code |

### Searching

Shift twice finds files, symbols and commands by parts of their names. `app.rs:120` opens
a file at a line, Tab goes to the next list, and without a name it lists recent files.
Symbols come from the language servers that run.

Ctrl+Shift+F searches the text of the project, a folder or the open files, also what
isn't saved yet, and shows the code around each match. Alt+C, Alt+W and Alt+X switch case,
whole words and regular expressions. `*.cs, !*.g.cs` limits it to some files.

### Collapsing code

The arrows beside the line numbers collapse methods, types and regions: `#pragma region`
in C++ and `#region` in C#. A click on the … opens them again, and so does going to
something inside. The View menu can collapse all methods or all regions at once.

## Theme

Codex follows the theme that all apps share, unless Settings > Appearance picks
another for it alone. There it can also have its own background (solid, blurred or
glass) and opacity on top of either theme, and the caret its colour: gray, one of
the theme's three accents or any other, flashing or not.

The colours of code can be those of the theme, of Rider or of Visual Studio, chosen
for each language on its page in Settings > Plugins. C++ has Rider's at first. The
language server tells variables, fields and types apart once it is ready; until then
Codex guesses.

Mistakes in JSON files, `.uproject` and `.uplugin` are underlined and listed among the
problems, without a language server. Comments and a last comma are fine in files whose
programs take them, such as `tsconfig.json`, `appsettings.json` and those in `.vscode`.

How far a notch of the mouse wheel goes is in Settings > Editor, in lines of code.
A click with the middle button scrolls towards the mouse, faster the further it is from
where you clicked, until the next click or Esc. Or hold the button and let go to stop.
On a tab, the middle button still closes it.

### The shared theme

Colors, corner radius, borders, gaps, transparency and blur come from
`~/.config/theme/current.json`, which every app can read. Codex checks it a
few times a second and restyles itself. The format is described in the Sanctum
repository. The library that reads it is in the `common` repository, which must sit
next to this one.
With blur set to `glass` it takes on the shell's look; pop-ups inside the window
are solid, because only what is behind the window can be blurred.
On Omarchy, its own `colors.toml` is used instead.

## Settings

The cogwheel or Ctrl+Alt+S. Changes count at once, in every open window, and are
kept in `~/.config/codex/config.toml`. That file can also be edited by hand:
comments and lines Codex doesn't know stay. Connection strings in a project's
`appsettings*.json` are found by themselves.

Settings > Appearance says what happens to tabs that don't fit: a drop-down with all
open files, more rows, or scrolling. "Widest tab" is how wide one may get.

## Updates

A pop-up in the bottom right corner says when there is a new version. "Update now" installs it while you go on,
with a moving bar in the status bar, and "Restart" brings you to it, with the window where it was. Settings > Updates checks at once, and turns off
automatic checks.

- A downloaded Codex looks for a newer release on GitHub once a day, when it
  starts, and checks its signature.
- One built with `cargo build --release` compares itself with its code every half
  minute. Updating builds the code in `target/update` and replaces the program only
  if that worked. The first time takes longest. It doesn't fetch from GitHub.

To make a release:

1. Raise the version in `Cargo.toml`, commit it, and push it with a tag of the same
   version: `git tag v0.2.0`, then `git push origin master v0.2.0`.
2. GitHub tests and builds it and makes a draft under Releases. Download
   `codex.exe` from there.
3. `.\release.ps1 <the download>` signs it and writes `update.txt` next to it.
4. Add `update.txt` to the draft and publish it.

## Plugins

A plugin is a folder in `~/.config/codex/plugins` with a `plugin.json`.
Settings > Plugins lists them all, those that are on first, with the settings of
each beside the list. It makes new ones too. Those that come with Codex are on at
first; one of your own is off until you switch it on. A plugin that runs programs can do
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
- Snippets are among the suggestions, or type the key, then Tab. `$0` is where the
  cursor goes.
- A `logo.png` beside `plugin.json` is its picture, at best 128 by 128.
- `like`: text, cpp, csharp, razor, html, css, json, ini, sql, rust or script.
- `code_colours`, beside `languages`: theme, rider or "visual studio". What people choose
  on its page comes first.

### Templates

Right-click a folder and choose "New from template…" for the ones that fit its project.
A plugin adds more with `templates`:

```json
"templates": [
  { "name": "Note", "about": "A page with a title",
    "files": [ { "name": "{name}.md", "text": ["# {name}", "", "Written in {name}.md"] } ] }
]
```

- `text` is one text, or a list with one line in each. A tab is `\t`.
- `for`: the classes it is for, such as `["AActor"]`, with all that build on them. It is
  then in "Create Unreal file…" instead. `not_for` leaves some of them out again.
- For those, there also are `{parent}`, `{prefix}` (A or U), `{include}` (of the parent),
  `{interface_parent}`, `{header}` (the new one, for its source), `{api}` (such as
  `GAME_API `), `{module}` and `{copyright}` (from `Config/DefaultGame.ini`).

"Create Unreal file…" comes from `classes` in Unreal's plugin: its `menu`, the `common`
classes at the top and `more` of them below. A search looks through every class of the
engine, its plugins and the project. The first time, reading an engine takes a while.
Header and source go to `Public` and `Private` in a module that has such folders, and
stay together in one that hasn't. The window has a switch for the other way.

### Languages

A plugin can bring a whole language: its files, its code help and its projects.
C++, C# and Rust are plugins like that, and so are Unreal and .NET (with Blazor),
which build on them. Their files are in [plugins](plugins). A plugin for Go would be:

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
  `debug`: it becomes native code, so breakpoints work. With `like` json, mistakes are
  underlined too, unless `id` says something else. The `id` jsonc allows comments.
  `regions`: how parts that can be collapsed begin and end, such as
  `["#region", "#endregion"]`. Methods are found in what is `like` cpp, csharp, razor or rust.
- `server`: the language server, with `args` and `options` (sent as it starts).
  `get` is shown when it is missing. With a `project`, it only starts in one.
- `project`: `found_by` is a file such as `go.mod` or `*.sln`. `show` lists folders
  that would be left out otherwise. Unreal, .NET and Rust are looked for first.
- `kind`: `"framework"` for one that builds on the languages of other plugins.

A task has a `name`, a program to `run` and its `args`. These may hold `{file}` (the
one the project was found by), `{name}` (of the project) and `{project}` (its folder).
It can also have:

- `run_menu`: `true` puts it in the run menu too, `"only"` nowhere else.
- `target` and `start_as`: its places in the first two columns of the run menu. Without
  them, a name such as `Shop: https` is split at the colon.
- `before`: the name of a task that has to succeed first.
- `needs`: a file, such as `docker-compose.yml`. Without it, the task is left out.
- `keep`: it goes on when Codex closes.
- `run` as a list: the first program that is there, or else the last.
- `each`: `"project"` puts it in the menu of each project of a solution, with that
  one's `{file}` and `{name}`. `files` says which endings those have.

`reader` names built-in code for what a file can't describe:

- `cargo` finds packages and programs. A task can be for `each` `"program"` or
  `"example"`, with `{package}` and `{program}`.
- `dotnet` reads solutions and `launchSettings.json`. `each` `"program"` works too.
- `unreal` finds the plugins of a project and its `{engine}`.

A `server` can have a `reader` too: `unreal` tells it how each file is compiled,
`dotnet` which solution is open.

### Source control

Git and Diversion are plugins as well. A project uses the one it has a repository
of, Diversion if it has both. The branch menu and the Changes panel switch to the
other one, or to none, for that project only.

`source_control` in a plugin has a `reader` (`git` or `diversion`, built-in code that
understands the program), a program to `run`, and `found_by`: what a repository has,
such as `.git`.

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
The font is JetBrains Mono, under the SIL Open Font License in `fonts/OFL.txt`. It
is part of the program and may be passed on with it.
Optional outside programs: clangd, csharp-ls, rust-analyzer, git, dv.
clangd is found if it is on the PATH; otherwise choose it in Settings > Plugins > C++.

For Rust, get rust-analyzer with `rustup component add rust-analyzer`. It checks
in `target/rust-analyzer`, so it never holds up a build. Every program and example
of a workspace gets a run configuration.

Razor files get coloring and build errors, but no completion or navigation yet.

C++ intelligence reads the compiler settings your last normal Unreal build left
in `Intermediate`, so build once first. It never writes to the project.
