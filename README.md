# DntRequest

DntRequest is a desktop API client for Windows. You and your AI agents can send requests with it without the agents seeing the secrets
of your environments. It is a native program: no account, no cloud, one exe.

**This is a pre-release for testing.** Things may change or break between versions. Keep a copy of collections you care about.

This repository holds the downloads and this page. The source code is not published.

## What it does

- **Secrets stay in the app.** An environment belongs to a collection. Secret values are stored encrypted, outside the collection
  folder, and are filled in when a request is sent. Agents, logs and exports show them as `{{name}}`. A request that carries a secret only
  leaves for hosts you allowed for that collection.
- **Collections are plain files.** A folder is a collection, a request is one `.req.json` file. They work with git and any text editor.
- **Requests.** HTTP with params, headers, raw, form, multipart, binary and GraphQL bodies; Bearer, Basic, API key and OAuth 2; WebSockets and
  server-sent events; captures, assertions and runs of a whole folder, also from the command line.
- **Import and export.** OpenAPI 3 / Swagger 2, Postman, Insomnia, HAR, Bruno, `.http` files and cURL. Export for Postman, copy as code.
- **Monitor.** A log of every request with who sent it, status and time; latency charts, dashboards made from response values, checks on a
  schedule, reports as CSV, Markdown or HTML.
- **MCP in both directions.** The app is an MCP server that other agents can use, and its own AI chat can use external MCP servers.
  Read, Write, Send and Delete are each set to Allow, Ask or Deny.
- **AI chat.** Works with a provider of your own that speaks the OpenAI API (address, model, key). Its changes wait for your review.
- **Split panels.** Work side by side in several panels, each with its own project and environment. See "Panels" below.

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

- **Switching it off.** Settings > About > "Check automatically" off: the app asks only when you press "Check now". "Update source" cleared: it never asks.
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

## Where your data is

The app was called Req Studio before, and its folders kept that name:

| Folder | What |
| --- | --- |
| `%USERPROFILE%\Documents\ReqStudio` | Your collections, unless you open another folder |
| `%APPDATA%\ReqStudio` | Settings, secrets (encrypted for your Windows user), request log, chats |

Secrets cannot be read by another Windows user or on another computer, so a copy of the folder does not carry them over. To remove the app, delete the exe
and, if you want, these two folders.

Apart from the update check, the app connects only to what you set up: the servers of your requests, your AI provider, your MCP servers.
The AI chat sends your messages, and what its tools read, to your AI provider, with known secret values replaced by `{{name}}`.

## Connecting an MCP client

1. In DntRequest open Settings > MCP and switch the app's own server on. It listens on this computer only, at `http://127.0.0.1:47821/mcp`.
2. Under "Client setup" choose "Claude Code" or "JSON config" and press "Copy with token".
3. Run the command, or put the JSON into the settings of your client. For Claude Code it looks like this:

   ```
   claude mcp add --transport http dntrequest http://127.0.0.1:47821/mcp --header "Authorization: Bearer <token>"
   ```

The token gives access to the tools: treat it like a password. "Regenerate" makes the old one useless. DntRequest has to be running while an agent uses it.
At first Read and Send are on Allow, Write on Ask and Delete on Deny. Each environment also says who may send with it. Monitor > "Agent
activity" lists what agents did.

An agent works in the project that is open. With several projects open each call has to name one in the argument `project`, and when panels of that project show
different environments also the `environment`. A call that does not is refused with the names to choose from; nothing is sent. An agent cannot switch a panel.

## Known limitations

- Windows x64 only. The exe is not signed.
- Updates are not signed either: they are as trustworthy as the GitHub account they come from (see "Updates").
- The app does not notice when other users of the computer can write to its folder. Put the exe in a folder only you can write to.
- No scripts before or after a request, no gRPC, no mock server. Scripts of imported collections are left out, and the import says so.
- A panel needs 400 x 260 pixels. Only request tabs can be moved to another panel, not settings, runs or WebSockets.
- Scheduled checks run only while the app is open and shows their project.
- A program that runs as your Windows user can read what the app stores.
- A secret that a server hashes, encrypts or sends back in pieces is not recognised in the response.
- A token in a response body is visible to agents and in the log unless a capture takes it.
- A value typed straight into a request is part of its file. Use a secret variable for passwords and keys.
- Renaming or moving a collection folder outside the app loses its secrets, allowed hosts and permissions.

## Reporting problems

Open an [issue](https://github.com/dungnt1312/DntRequest/issues) with the version (Settings > About), your Windows version, what you did, what you
expected and what happened. Issues are public: remove tokens, passwords, internal addresses and customer data from texts and screenshots.

## Licence

All rights reserved; free to use for testing. The open source software it contains is listed with its licences in `THIRD-PARTY-NOTICES.txt` in the zip.
