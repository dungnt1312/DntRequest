# DntRequest

DntRequest is a desktop API client for Windows. You and your AI agents can send requests with it without the agents seeing the secrets
of your environments. It is a native program: no account, no cloud, one exe.

**This is a pre-release for testing.** Things may change or break between versions. Keep a copy of collections you care about.

It is open source under the [MIT licence](LICENSE). This page describes the source in this repository; a download can be a little older, its release
notes say what it has. How to compile it: "Building from source" below.

## What it does

- **Secrets stay in the app.** An environment belongs to a collection. Secret values are stored encrypted, outside the collection
  folder, and are filled in when a request is sent. Agents, logs and exports show them as `{{name}}`. A request that carries a secret only
  leaves for hosts you allowed for that collection. Values taken from a response (captures) are secrets too, except those that agents can read anyway or that are too short
  to hide (under 4 characters).
- **Collections are plain files.** A folder is a collection, a request is one `.req.json` file. They work with git and any text editor.
- **Requests.** HTTP with params, path variables (`/users/:id`), headers, raw, form, multipart, binary and GraphQL bodies; Bearer, Basic, API key
  and OAuth 2; WebSockets and server-sent events; captures, assertions and runs of a whole folder, also from the command line. Responses can be
  kept as named examples, with secrets saved as names.
- **Secrets from a command.** A secret can come from a program of yours, for example a script that asks your company's login for a token. See
  "Hooks and commands" below.
- **Hooks.** A small JavaScript before a request or after its response: sign it, set a header, log in first, try once more after a 401.
- **Import and export.** OpenAPI 3 / Swagger 2, Postman, Insomnia, HAR, Bruno, `.http` files and cURL. Export for Postman, copy as code. A Postman
  collection keeps its order, descriptions, path variables and saved responses.
- **Monitor.** A log of every request with who sent it, status and time; latency charts, dashboards made from response values, checks on a
  schedule, reports as CSV, Markdown or HTML.
- **MCP in both directions.** The app is an MCP server with 40 tools that other agents can use, and its own AI chat can use external MCP servers.
  Read, Change, Send and Delete are each set to Allow, Ask or Deny.
- **Permissions of agents.** You decide whether agents are stopped for your yes. See "What agents may do without asking" below.
- **AI chat.** Works with a provider of your own that speaks the OpenAI API (address, model, key). Its changes are applied at once, or wait for your review if you turn that on.
- **Split panels.** Work side by side in several panels, each with its own project and environment. See "Panels" below.
- **Profiles.** Keep work and private projects apart, each in a window of its own. See "Profiles" below.

## Download and first start

For Windows 10 or 11, 64-bit (x64). Nothing has to be installed.

1. Open [Releases](https://github.com/dungnt1312/DntRequest/releases) and take one of the two:
   - `DntRequest-vX.Y.Z-portable.exe`: the program as one file.
   - `DntRequest-vX.Y.Z-windows-x64.zip`: the same program (`ReqStudio.exe`) with a short text and the licences of the software it contains.
2. Check the download (see below).
3. Put the exe into a folder of its own that only you can write to, for example `%LOCALAPPDATA%\Programs\DntRequest`, and start it. The updater
   replaces the file in that folder. Whoever else can write there can replace the program, with or without the updater.

### The SmartScreen warning

The exe is not signed, so Windows may say "Windows protected your PC". If the checksum is right and you want to go on, choose
"More info", then "Run anyway".

### Checking the download

Each file has a `.sha256` file beside it. In PowerShell, in the download folder:

```powershell
Get-FileHash .\DntRequest-vX.Y.Z-portable.exe -Algorithm SHA256
Get-Content .\DntRequest-vX.Y.Z-portable.exe.sha256
```

Both must show the same 64 characters. This finds a broken download. It does not prove who made the file, because the checksum comes from the
same place.

## Updates

The app asks GitHub for a new version when it starts, at most every 6 hours, and offers it; it installs nothing until you press "Update".
Before version 1.0, versions marked "pre-release" are offered too. If the check fails, nothing happens except a note in Settings > About.

- **Switching it off.** Settings > About > "Check automatically" off: the app asks only when you press "Check for updates". "Update source" cleared: it never asks.
- **What is sent.** A plain request to `api.github.com` for the list of releases, without a token, your name or the name of your computer. GitHub sees
  your IP address and the name `ReqStudio-updater`, and gets back the marker it gave out for the last list. An update is downloaded from `github.com` and
  GitHub's download servers, no others.

Before a downloaded version replaces the one you have, the app checks that:

- both files, the exe and its `.sha256`, are at their address in that release of the repository named in "Update source";
- the size is the one GitHub announced, and at most 300 MB;
- the `.sha256` file is one line with the checksum of exactly this file, and the checksum is right;
- the version inside the exe is the version of the release, and newer than the one you run;
- the new exe starts (it is run once, without a window, after all other checks).

If one of these fails, your version stays. The old exe is kept as `ReqStudio.exe.old` beside the new one until the new one has opened its window.

**What is not checked: who made the file.** Releases have no signature, and the checksum comes from the same place as the exe. Whoever controls the
GitHub account `dungnt1312`, or the repository you enter as "Update source", controls what the updater installs. If that is not acceptable to you, clear "Update source".

## Panels

The two buttons at the right of the tabs split the window to the right or downwards; Ctrl+\ splits to the right. Each panel has its own project and
environment, both in the bar under its tabs, so the same request can go to dev in one panel and to staging in the other. The project can also be chosen above the
collection tree, which shows the project of the focused panel.

- Right-click a request tab for "Split right", "Split down" and "Move to panel 2", or drag the tab to another panel or to the edge of one. A tab moves within its project only.
- Its response goes along only when the other panel uses the environment it was sent with.
- When the window is too small for all panels, the focused one is shown, with a row of buttons above it for the others.
- Panels, tabs and unsaved edits are back after a restart.

In a narrow panel the buttons of a request are in its "..." menu, and tabs without room are behind ">>".

| Keys | What |
| --- | --- |
| Ctrl+Enter | Send |
| Ctrl+S, Ctrl+Alt+S | Save, save as a copy. The first time you are asked for a name and a collection or folder |
| Ctrl+\ | Split right |
| Ctrl+1, Ctrl+2, Ctrl+3 | Go to panel 1, 2 or 3 |
| Alt+L | Request and response below each other or side by side |
| Ctrl+K, Ctrl+Shift+P | Find a request or a command, commands only |
| Ctrl+/ | List of all shortcuts |

## Hooks and commands

**A secret from a command.** In the settings of a collection a variable can have the type "Command": a program that prints the value. It
runs when a request needs the value, without a shell, and the value is kept in memory for the time you set. An agent cannot change,
test or read a command.

**Hooks.** The tab "Hooks" of a request, a folder or a collection holds two scripts in JavaScript: "Before request" may change the request,
"After response" reads the answer. A script can read variables, set headers, print with `console.log`, send another saved request of the same
collection (`send`), keep a value as a secret (`vars.set`), fetch a secret again (`vars.refresh`) and send the request once more (`retry`).
It reaches no file, no program and no server of its own.

- A script that came with a file (a copied folder, git, another editor) waits under "Approvals" until you read and approved exactly its text. Until then nothing is sent that would run it.
- A script an agent wrote with the tools of the app runs without your review, and scripts may keep values in variables. Set "Hook scripts" and "Variables written by hooks" in Settings > Permissions to Ask if you want to read and confirm each first.
  A script can transform a secret so that masking no longer recognises it in an answer; choose Ask if agents you do not fully trust write hooks.
- The tab "Hooks" of a response shows what each script did. An agent sees this only for scripts that touched no secret and sent nothing,
  or where you turned on "Show output to agents (secrets masked)" below the script. A script can change a secret so that it is not recognised: turn
  this on only for scripts you have read. It ends when the script changes.
- In a run on a schedule or from the command line a script can send only requests that are part of the approved run. Exit code 3 means that
  something waits for you.
- Scripts of an imported Postman collection are kept as notes beside the request, "Imported script, not run". They never run.

## Profiles

A profile has its own collections, settings, secrets, request log, chats and MCP server, and a window of its own. Several can be open at once. What you had before
is the profile "Default". Make another one in Settings > Profiles; then the name at the left of the header shows whose window it is and opens the others.

- `ReqStudio.exe --profile "Work"` opens a certain profile. Settings > Profiles can put a shortcut for it on your desktop.
- Each profile has its own MCP port and token. An agent that should work in two profiles needs both servers; "Connect an agent" gives them different names.
- An update is installed only when no other window of the app is open.
- Deleting a profile deletes its data folder, not its collections.

Profiles keep your work apart. They are not a security boundary: all profiles of this Windows user are protected by the same Windows account.

## Where your data is

The app was called Req Studio before, and its folders kept that name:

| Folder | What |
| --- | --- |
| `%USERPROFILE%\Documents\ReqStudio` | Your collections, unless you open another folder |
| `%APPDATA%\ReqStudio` | Settings, secrets (encrypted for your Windows user), request log, chats |
| `Documents\ReqStudio-profiles` and `%APPDATA%\ReqStudio-profiles` | The same for other profiles, if you made any |

Secrets cannot be read by another Windows user or on another computer, so a copy of the folder does not carry them over. To move them, or before you install
Windows again, use Settings > Storage > "Back up secrets": it writes the secrets of the open project into one file with a password of your choice. On the other
computer copy the folders of your collections, open the project there and choose "Restore secrets". Approvals, cookies, client certificates, MCP connections and the
AI key are not in the file, and without the password nobody can open it. To remove the app, delete the exe and, if you want, these folders.

Apart from the update check, the app connects only to what you set up: the servers of your requests, your AI provider, your MCP servers.
The AI chat sends your messages, and what its tools read, to your AI provider, with known secret values replaced by `{{name}}`.

## Connecting an MCP client

1. In DntRequest open Settings > MCP server and switch on "Let agents use this app". It listens on this computer only, at `http://127.0.0.1:47821/mcp`.
2. Under "Connect an agent" choose "Claude Code" or "JSON" and press "Copy with token".
3. Run the command, or put the JSON into the settings of your client. For Claude Code it looks like this:

   ```
   claude mcp add --transport http dntrequest http://127.0.0.1:47821/mcp --header "Authorization: Bearer <token>"
   ```

The token gives access to the tools: treat it like a password. "Regenerate" makes the old one useless. DntRequest has to be running while an agent uses it.
At first Read, Change, Send and Delete are on Allow in Settings > Permissions; a delete goes to the trash. Each environment also says who may send with it: agents may, unless it is a production environment. Monitor > "Agent
activity" lists what agents did.

### What agents may do without asking

Settings > Permissions has a switch, Allow or Ask, for each of these: captures, variables of hooks, panels and scheduled checks, runs from the command line, another value of a secret, another server for a saved request, and hook scripts.
At first all are on Allow. What happens that way is listed under "Approvals" as "Allowed by setting" for a day, and "Revoke" makes it wait for you.

- **Relaxed** is the default, also after an update from 0.4.0 or older.
- **Strict** is how 0.4.0 worked: all switches on Ask, changes by MCP agents ask, deletes are refused, and changes of the chat wait for "Apply".

Sending is set apart from this, for each environment: to be asked before an MCP agent sends, set "MCP agents" to Ask in the settings of the collection, under Access.

Neither changes this: a secret goes only to hosts you allowed, agents never see its value, production environments refuse MCP agents and schedules until you allow them, and no agent can change a setting or approve anything.
An agent is always stopped when it moves a request to a server whose certificate is not checked, deletes an environment, or renames a production environment.

### Questions

A question stays open for 60 seconds. "Allow for this session" answers all further ones about changing (or deleting) in that project until you close the app; Settings > MCP server takes it back.
When you were not there, the question is under "Approvals": "Allow next time" lets the agent do exactly that once, within a day.

An agent that writes out the value of a secret is refused. After five times it can only read; one is forgiven every 10 minutes, but none with a value under 8 characters, and "Unlock agent tools" in Settings > MCP server ends it at once.

An agent works in the project that is open. With several projects open each call has to name one in the argument `project`, and when panels of that project show
different environments also the `environment`. A call that does not is refused with the names to choose from; nothing is sent. Only the list of the open projects needs no name. An agent cannot switch a panel.

An agent can write many requests or up to 100 variables in one call, or import a whole collection from text or from a file in a collection folder. It can also bring a collection up to date from a newer OpenAPI file. One question shows the whole batch, and it is written as a whole or not at all.
It can also import a Postman environment into a collection you have; every value becomes a secret.

What else an agent can do with your project:

- Folders: set a color (Red, Yellow, Green, Blue, Purple, Pink), put requests and folders in order, bring things back from the trash, also examples, panels and checks an agent deleted.
- Requests: search a text in all of them and in the names of folders, copy one. A copy has none of the switches only you may set, and its hooks wait for your approval when "Hook scripts" is on Ask. A search never finds a part of a secret.
- Response examples: write one, keep a logged answer as one, rename it.
- Dashboard: write and rename panels, refresh one. A panel that waits for your approval ("Panels and scheduled checks" on Ask) does nothing until you give it; an agent cannot.
- Log: read rows with headers and bodies, without credentials, and count requests over time. Rows of other projects are not shown.

An agent can also make, copy and rename environments, remove variables, and make scheduled checks, which stay paused until you approve them when "Panels and scheduled checks" is on Ask. It can delete examples, panels and checks (to the trash) and environments when you let it delete. The app
asks you each time before an environment is deleted or a production environment is renamed. Another name or another default follows "Send to another server", removing a secret "Replace a secret", in Settings > Permissions. A copied environment has the names of the secrets, not their values. Only you can approve a check, change who may send
or which hosts are allowed, and delete a production environment.

An agent cannot send a secret to a server whose certificate is not checked. For a test server of your own you can allow it: settings of the collection,
Access, Allowed hosts, "Agents need a valid certificate" off.

## Known limitations

- Windows x64 only. The exe is not signed.
- Updates are not signed either: they are as trustworthy as the GitHub account they come from (see "Updates").
- The app does not notice when other users of the computer can write to its folder. Put the exe in a folder only you can write to.
- No gRPC, no mock server. Scripts of imported Postman collections are kept as notes and do not run; the hooks of this app use their own small API.
- A hook you approved can read every variable of its request. A script that compares a secret with something an agent can write may tell the
  agent about it through what happens next: whether the request went out, how long it took, what the server answers.
- A saved request whose URL has a segment that really starts with a colon (`/:name`) now needs a value for it, or the colon written as `%3A`.
- A panel needs 400 x 260 pixels. Only request tabs can be moved to another panel, not settings, runs or WebSockets.
- Scheduled checks run only while the app is open and shows their project.
- A program that runs as your Windows user can read what the app stores.
- A secret that a server hashes, encrypts or sends back in pieces is not recognised in the response.
- A command that gives a secret runs with your rights. When it runs a script of your project, that script is checked for changes, the files beside it are not.
- Do not keep a short value, such as a PIN of 4 digits, as a secret an agent works with: it can be found with a few guesses, before the tools are locked.
- A token in a response body is visible to agents and in the log unless a capture takes it.
- A value typed straight into a request is part of its file. Use a secret variable for passwords and keys.
- Renaming or moving a collection folder outside the app loses its secrets, allowed hosts and permissions. A backup from before does not
  fit the moved folder on the same computer.

## Building from source

Needs Windows, [Rust](https://rustup.rs) (stable, MSVC toolchain) and the C++ build tools of Visual Studio.

```powershell
cargo run -p req-app          # the app, debug
cargo test --workspace
cargo build -p req-app --release
```

A debug build has no update source. To try things without touching your own data, name another data folder: `ReqStudio.exe --data-dir <folder>`.

| Path | What |
| --- | --- |
| `crates/req-core` | Files, sending, secrets, importers, agent tools, MCP client and server; no interface |
| `crates/req-app` | The desktop app (GPUI), program file `ReqStudio.exe` |
| `scripts/e2e` | Checks of the whole app in windows outside the screen |
| `docs/` | [Every feature in detail](docs/detailed-reference.md), [architecture](docs/system-architecture.md), [code standards](docs/code-standards.md), [changelog](docs/project-changelog.md) |

Development happens outside this repository; each update arrives here as one commit.

## Reporting problems

Open an [issue](https://github.com/dungnt1312/DntRequest/issues) with the version (Settings > About), your Windows version, what you did, what you
expected and what happened. For a crash or an error attach `app.log` (Settings > About > "Error log"): it holds none of your data. Issues are public: remove tokens, passwords, internal addresses and customer data from texts and screenshots.

## Licence

[MIT](LICENSE). The open source software the program contains is listed with its licences in
[THIRD-PARTY-NOTICES.txt](docs/public-release/THIRD-PARTY-NOTICES.txt), also in the zip. The icons are from [Lucide](https://lucide.dev) (ISC).
