# DntRequest in detail

The [README](../README.md) is the short version.

Personal desktop API client (Windows, Rust + GPUI): collections, request tabs, environments, an AI
chat that creates / edits / runs requests through tools, and MCP in both directions. Native, no
account, no cloud. Built on the shell of [TftCoaching](https://github.com/dungnt1312/TftCoaching).

The app was called Req Studio before. The program file (`ReqStudio.exe`), its folders and its `REQ_STUDIO_*` variables keep
that name, so nothing of yours has to move.

## What it does

Every request, of you or of an AI agent, goes through one gateway: it fills in the variables at send time,
keeps secrets on the hosts you allowed and shows and logs them as `{{name}}` only.

- **Collections as files.** A collection is a folder, a request is one `<name>.req.json`, a
  collection's environment is `<collection>/environments/<name>.env.json` (secret values are kept
  outside the folder). Git-friendly and writable by hand or by an AI.
  Default workspace: `%USERPROFILE%\Documents\ReqStudio`; the project picker above the collection tree (also
  in the bar under the tabs) opens another one and lists recent ones. When the workspace folder is a git repository, the tree marks new (U) and modified (M) items. Inside a larger
  repository, or in a git worktree, it does so after you switch on "Trust this repository" in the collection settings.
- **Requests.** Method, URL, params, path variables (`/users/:id`), headers, raw / form / multipart / binary / GraphQL body (files are streamed),
  Bearer / Basic / API-key / OAuth 2 auth, `{{variables}}` from the environment chosen for the collection in the bar under the tabs.
  Per request: timeout, redirects, TLS verification, proxy, HTTP version, cookies. History of sent
  requests. A path segment that starts with `:` gets a row under Params; its value is percent-encoded, and nothing is
  sent while one is empty. Write a segment that really starts with a colon as `%3A`. Saving a new request asks for its name and the collection or folder; "Save as…" (Ctrl+Alt+S) saves a copy.
- **Panels.** Split the window (the two buttons at the right of the tabs, Ctrl+\, or the menu of a tab): each panel has its own project, environment and
  tabs, so dev and staging, or two projects, stand side by side. Everything is back after a restart. A panel needs 400 x 320 px; in a smaller window
  only the focused one is shown, with chips above it for the others.
- **Import and export.** OpenAPI 3 / Swagger 2 (import again to see and apply what changed), Postman, Insomnia,
  HAR, Bruno, `.http` files and cURL. A Postman collection keeps its order, descriptions and path variables. A cURL command pasted into the URL field fills the open request (with
  Undo) and sends nothing. Export a collection for Postman; copy a request as cURL, raw HTTP,
  JavaScript, Python, Go or Rust (Ctrl+Shift+C). Secrets are always written as `{{name}}`.
- **Streams and WebSockets.** Server-sent events show live. A WebSocket is saved next to the requests.
- **OAuth 2.** Sign in with the browser (PKCE) or client credentials, per environment. Agents can use the
  token on allowed hosts, but not see it, get one or change where it comes from. A run renews an expired token
  with its refresh token; it never opens the browser.
- **Folders share settings.** Right-click a folder: base URL, auth, headers and variables for every
  request below it. "Docs" there holds a description in Markdown, for a collection too ("Shared settings and docs").
- **Certificates.** Settings > Certificates: private authority and client certificate per host.
  Agents and schedules may present a client certificate only when you tick it there.
- **Cookies.** Kept per environment, encrypted, outside the workspace; listed in the collection settings.
  Your own sends return them to their domain, like a browser. Agents and schedules send one back to the server that set it;
  anywhere else in its domain (another port, or http after https) the host must also be an allowed host of the collection, like for secrets.
- **Responses.** Pretty / Raw / Tree / Preview, a JSONPath or text filter, headers, cookies,
  timing and redirects, test results, what was sent (secrets hidden until "Reveal"), large and binary bodies,
  history with a diff of two responses.
- **Examples.** "Save as example" above a response keeps it with its request (name, note, status, headers, body), for docs and for others.
  Secrets, cookies and fields that look like credentials are saved as names, never as values. "Examples" lists them: open, rename, delete.
  Saved responses of a Postman collection come along with its import; the export does not write them.
- **Captures.** Take a value from an answer (JSONPath, header, cookie, regex) and keep it as a variable for
  the next requests, for example a login token. It is stored as a secret, for the environment or for one run.
  A value that is no secret, because it is the address of the request or stands in a visible variable, or that is too short to hide (under 4 characters), is kept as a visible variable, and the result says so.
  One an agent wrote or of a copied folder is applied too; with Settings › Permissions on Ask it waits until you confirm it in the
  Captures section.
- **Assertions.** Check status, headers, body values, time and size after every send; the response has a Tests tab.
- **Dynamic values.** `{{$timestamp}}`, `{{$isoTimestamp}}`, `{{$uuid}}`, `{{$guid}}`, `{{$randomInt}}`, `{{$randomString}}`.
- **Runs (Ctrl+Shift+R).** Right-click a folder > "Run folder": choose and order the requests, iterations,
  delay; see results live, open each answer, run the failed ones again, export JUnit XML or JSON.
  A scheduled check can run a folder too. GraphQL and OAuth 2 requests take part; an event stream is read until
  the request's time limit; WebSockets are left out.
- **Monitor (Ctrl+M).** Every send with caller, status and time, OAuth 2 token requests included; numbers and
  charts, dashboards made from response values, scheduled checks, reports as CSV, Markdown or HTML. It is about one
  project, chosen beside its title, or all of them. Schedules run while the app is open and shows their project.
  - *Latency:* p50, p95, p99 and average as tiles and as a chart ("Latency"), and per request in the table ("By
    request", slowest p95 first). Range and filters apply to all of them.
  - *Value from response:* a panel that charts one number of every logged response of a saved request, whoever sent
    it: Dashboards > Add panel > "Value from response", or "Chart this value…" on a number of a JSON response (Tree
    view, or a JSONPath filter with one match). JSONPath or header, last / avg / min / max / sum per bucket, a
    unit. It sends nothing itself. Only the number is stored, so it also works for collections whose log keeps
    no bodies; kept bodies fill in the past once. A number that matches a secret is never stored. The
    values go when their log rows go (retention, "Clear log"). At most 20 such panels per request. A panel an agent
    made, or changed to another value, collects nothing until you confirm it.
  - *Agent activity:* every tool call of the AI chat and of MCP agents: when, who, which tool, on what, and whether it was
    done or refused and why; also calls refused because they named no open project. The calls of a chat turn stand together. "Undo turn" and, for changes of MCP agents, "Undo" work until the
    app is closed. An MCP agent is shown as "MCP agent (says: name)": the name is its own claim. "Clear log" keeps this list
    unless you tick "Also clear agent activity".
- **Approvals (Ctrl+Shift+M).** One list of what waits for you: captures to confirm, command line runs and schedules to
  approve, value panels of agents (these are counted in the header), and for your information hosts that were blocked, questions of agents nobody
  answered in time, a git repository to trust. "Review" opens the place of each; captures, hosts and approvals can be decided
  in the row. Allowing a host asks first and says who wanted to reach it. "Review all" lists every waiting capture (or value
  panel) with where it goes, what it takes and why it waits, and confirms the rows you ticked. Only what you confirmed in an older version and is still the same
  starts ticked; what an agent wrote, changed or moved never does. Space ticks, Up and Down move.
- **What agents may do without a question (Settings › Permissions).** Whether captures, hooks, variables of hooks, panels and checks, command line runs, new values of secrets and moved requests of agents take effect at once (Allow, at first) or
  wait for you (Ask). Presets: Relaxed and Strict. What was let through is listed in Approvals as "Allowed by setting" for a day, with "Revoke". Where this file says that something waits for your yes, it does so on Ask.
- **AI chat (Ctrl+L).** Your own OpenAI-compatible provider (Base URL + model + key). The model
  works with 40 tools: list / read / search / order / save / rename / delete requests, environments, scheduled checks, send a request, run a folder,
  write many requests in one call, import a collection from text, save an example response. One question shows a whole batch; it is done as a whole or not at all.
  Also a Postman environment, into a collection you have; every value becomes a secret.
  A chat works in the project of its first question, with the environment shown below the input. Its changes are applied at once, or wait for your review when that is on; its own later steps already use them. Deleting asks you first; "Stop" also ends a send or run on its way. Secret variables are never shown to the model.
- **Collection vault.** Environments belong to a collection (tree: right click > "Settings"): secret
  values, allowed hosts, who may send (you, the AI, MCP agents: allow / ask / deny) and a
  production switch. Environments of older versions are moved there at start-up.
- **Secrets from a command.** A variable can get its value from a command on your computer (`az account get-access-token`, `gcloud auth print-access-token`,
  a script of yours): settings of the collection > Environments, type "Command". It runs when a request needs the value; the value is kept in memory for the time you set, and a
  401 gets a new one, at most every 30 seconds, and sends once more. Without a working folder it runs in an empty folder of the app.
- **Hooks.** A small JavaScript before a request or after its response, on a request, a folder or a collection: sign it, set a header, print what came back,
  log in with another saved request (`send`), keep the session (`vars.set`), try once more after a 401 (`retry`). A script from a file runs only after you approved its text; one an agent wrote does too, once "Hook scripts" in Settings › Permissions is on Ask. Scripts of a Postman collection are kept as notes for you, never run, and no agent gets their text.
- **MCP client.** Settings › MCP connections: list external MCP servers (stdio or HTTP); their tools join the chat.
- **MCP server.** Settings › MCP server: switch on the app's own server (`http://127.0.0.1:47821/mcp`,
  bearer token) so Claude Code or another agent can drive the same tools. Read, Change, Send and Delete (Settings › Permissions) are each on Allow,
  Ask or Deny (at first all on Allow; a delete goes to the trash, but an environment has none, so you are always asked before one is deleted). With Settings › Permissions on Ask you are asked before a secret gets another value
  and before a saved request goes to another server, also with Change on Allow. With several projects open an agent has to name one (`project`; `list_projects` tells the names), and the
  `environment` when their panels show different ones; it cannot switch a panel.

- **Profiles.** Settings › Profiles: work and private things apart, each profile in a window of its own with its own collections, settings, secrets,
  request log, chats and MCP server (port, token). Several can be open at once.

## Profiles

A profile is a data folder of its own. Yours of before is "Default" and stays where it is; as long as it is the only one nothing looks different.

- **New:** command palette or Settings › Profiles › "New profile". The chip at the left of the header then names the profile of the window; its menu opens
  the others. "Switch to…" also closes this window.
- **Start:** without an argument the profile used last; `ReqStudio.exe --profile "Work"` or a desktop shortcut made in Settings › Profiles for a certain one. Opening
  one that is open brings its window to the front. An unknown name shows the list and creates nothing.
- **MCP:** each profile has its own port and token, and the client setup in Settings › MCP server calls its server `dntrequest-<profile>`. If the port is taken the server stays off
  and Settings › MCP server says who has it. Agents cannot see that there are profiles.
- **Updates:** the settings are shared, and the exe is replaced only when no other window of the app is open.
- **Deleting** removes the data folder after you typed the name. Collections are not deleted.

Profiles keep your work apart. They are not a security boundary: all profiles of this Windows user are protected by the same Windows account.

## Runs from the command line

```powershell
ReqStudio.exe run "Shop API/Orders" --env dev --report junit results.xml
```

Runs only what you approved: open the folder in the app, choose the environment, press "Approve for command line" in
its Run tab. The approval covers the folders inside; any change to a request, its folder settings or its
destination needs a new one. Without it nothing is sent and the exit code is 2.

Opens no window. Options: `--profile <name or id>` (whose secrets, approvals and settings; without it Default, not the one used last), `--workspace <folder>` (without it: the project open in the app; needed when several are open),
`--iterations <n>`, `--delay <ms>`, `--stop-on-failure`, `--use-environment-cookies`,
`--allow-overwrite-secrets`, `--report <junit|json> <file>` (`--help` lists them). A capture that would replace a
secret that already has a value is skipped with a warning, unless `--allow-overwrite-secrets` is given. Exit code: 0 all passed,
1 a request or assertion failed, 2 it could not run or is not approved, 3 something waits for you: a capture or a variable of a hook was not
stored because you have not confirmed it, a request was not sent because a hook of it waits for your review, or a hook wanted to send or keep something that was left out
(also when something failed as well: this may be the cause). A line under the request names what and why. A hook can `send` only requests of the approved run, with the content you
approved: one outside the folder, marked "Skip in runs", or changed since is not sent.
All of it is listed under Approvals in the app; no option skips any. Approving a run approves no hook. Such a run has the rights of a schedule: an environment
that does not allow Schedule (production by default) refuses it. The output holds no secret values.

## Secrets: what is and is not protected

Protected:

- No AI or MCP tool returns a secret value; agents see variable names and fill-in happens in the app.
- Secret and cookie values are replaced by `{{name}}` in tool results, errors, exports, chat messages and
  the request log. Values of login headers such as `Set-Cookie` are hidden too.
- An agent's tool call that holds a secret's value is refused and shown to you.
- Which command gives a secret is stored encrypted on your computer only. A project you cloned or imported brings none, no file and no agent can add,
  change, test or read one, and it runs only after a send was allowed. It is started without a shell and gets nothing of a request. A script of it inside the
  project is not run any more once the file changed (the files beside it are not checked, see below). The values it printed are kept encrypted for 90 days, only to
  hide them in answers and logs, also after a restart; they are never sent again from there. What it says when it fails is shown to you alone.
- "Copy as code" quotes everything for its language, so a request an agent wrote cannot turn into a command when
  you paste it.
- With Settings › Permissions on Strict no agent moves a saved request to another server (scheme, host or port, with any environment) without your yes: not by
  editing the request, a folder or a variable, and not by moving it. At first it may; when the certificate is not checked or the address cannot be worked out you are asked all the same. Secrets go to allowed hosts only, either way.
- When an agent removes a secret, its value stays hidden until you close the app. A response field that filled it stays hidden longer: until you
  delete a variable of that name, or save it as a visible one, in the collection settings.
- On Strict a capture changes your environment's secrets only after you wrote or confirmed it, for exactly that address (without its query), place in the answer and variable.
  An agent may change the rest of the request, its body for example, without asking you again.
- No agent, import, file or hook can read or change the setting. A hook script of an agent runs without your review at first: it can transform a secret so that masking no longer recognises it in an answer. Choose Ask if agents you do not fully trust write hooks.
- What waits for your approval is listed in the app only. No agent, option or file can read that list, add a decision to it or
  take an entry away, and a yes counts for exactly what the row shows.
- The agent activity list holds names and counts, never values, and no tool, option or file can read or clear it. What an MCP agent
  calls itself changes nothing about what it may do.
- A secret always wins over a folder variable of the same name.
- On Strict panels and checks run by themselves only after you approved exactly what they send; any change
  (also in a parent folder, a file of the body, the proxy or the certificate) pauses them.
- A request carrying a secret only leaves for a host on the collection's allow-list, redirects and a
  proxy named by the request included; so does a cookie on every WebSocket, and in the sends of agents and schedules
  unless it goes back to the server that set it.
- Hidden files (`.env`, `.npmrc`, `.git/…`) are never sent by agents, schedules or the command line. You can send
  one after choosing it with the file button in this session, and are asked each time.
- Agents, schedules and the command line only send files inside the request's own collection folder.
- Your OAuth 2 sign-in: endpoints, client secret and tokens are out of reach of every tool and file.
- Showing git marks starts no program a repository names (hooks, content filters, file-system monitor) and
  follows no path of it out of the workspace. A repository outside the workspace folder is read only after you trusted
  exactly that one, for that workspace; one on a network path never is. No tool or file can switch this on.
- An allowed host stands for `https` and its default port. Name another port (`host:8443`) or put `http://` in front to
  allow more; servers on your own computer need no `http://`.
- An agent cannot send a file from outside the workspace that you did not choose yourself, nor use your
  client certificate without your leave, nor turn certificate checks off, name a proxy, or send a secret with the checks off. The last one you can allow for one exact host: settings of the collection > Access, "Agents need a valid certificate" off.
- Each environment says who may send with it; "ask" shows a prompt that denies itself after 60 s.
- Secrets, the allow-list and the policy are stored encrypted (Windows DPAPI) in the app data
  folder, not in the workspace, so a file in the workspace cannot widen them.

- A hook runs only with your yes to exactly its text; a changed or removed one stops the request until you looked at it. It reaches no file, program or server, and a request
  whose hooks read a secret goes to allowed hosts only. It can send saved requests of its own collection only, under the same rules, and what it stores is a secret that waits for your yes the first time. In a schedule or on the command line it can send only what you approved with the run.
- Signatures and hashes that a hook makes stay hidden for 90 days after they were last made, also after a restart: the encrypted store keeps the beginning of each. When there are more than
  100,000 in one collection, everything that looks like a signature is hidden instead.
- An agent that sends a request reads what its hooks printed and changed only up to the first one that may have read a secret or sent something. From there on it gets
  their names and nothing else, not even whether they failed. The switch "Show output to agents (secrets masked)" below an approved script lifts that for this script until it changes. It cannot approve, switch that on, skip or switch on a hook, also not by approving a run.

Not protected:

- A hook you approved can read every variable of its request. Parts of a secret it cuts out or turns around and prints are not recognised in its output; that output is for you only, unless you turned on "Show output to agents" for the script.
- What an approved hook does can still tell an agent something about a secret, when the script is written so: whether the request was sent at all, how long it took, which
  variables it stored, and what an allowed server answers to what the hook changed. Read a script that compares a secret with something an agent can write twice.
- Of a run of yours that stopped early an agent can see that requests are missing in the report, not that a hook was the reason.
- A token a hook stored and replaced later is hidden until you close the app, at most the newest 2,000 values, like one from a capture.
- Imported Postman scripts are text in the request files. The app's tools give agents only the number of lines, but whoever can read the files can read them. They may contain passwords or
  keys: look before you share the project. "Delete" is beside each.
- A program running as your Windows user can read the store.
- A command you set for a secret runs with your rights and environment variables, and may load settings or modules from its working folder. By default that
  is an empty one. If you name the project folder, or an interpreter runs a script of the project (`python token.py`), whoever can change the project can change
  what is loaded from beside it.
- The value of a command is not hidden any more once you delete the command or its variable and restart the app, or 90 days after it was last got.
- With a whole project as workspace, each of its top-level folders is a collection: an agent that may send can
  send the files in the folder of its request (hidden ones excepted). A folder of its own for the collections
  is the safer choice.
- A secret that a server hashes, encrypts or returns in pieces is not masked. An agent can pick such an
  endpoint on purpose if an allowed host has one.
- Tokens in response bodies (a login answer) are visible to agents, the AI provider and the log, unless a
  capture takes them: then they are hidden from the first answer on.
- Whoever can start `ReqStudio.exe run` as your Windows user can send what you approved for the command line, and
  its captures replace secrets with `--allow-overwrite-secrets`.
- A guessable secret (PIN, short password): an agent can find it by trying; you see an alert for each
  hit, and its tools are locked after five. Failed comparisons of an assertion count as well.
- Captures from before this version wait as well, once per request, because an agent may have written them. Until you
  confirm them, the request is sent but the secret keeps its old value. A run with such a capture is not a success: its
  report, the Run tab and the exit code say "capture not stored (needs confirmation)".
- A visible variable is not protected: an agent can change it, also one an approved request is built from; you are asked
  only when a request goes to another server with it. The allow-list still decides where secrets go. Values under 4 characters are not accepted as secrets.
- An agent that may write can rename a saved request and put a new one with another address in its place. Look at the
  address before you type a password into a request an agent has worked on.
- A value typed straight into a request (header, body, saved auth field) is part of the request file.
  Put it into a secret variable instead.
- A proxy set in Windows or through `HTTP_PROXY` is your choice and is not checked: it sees `http://`
  requests in the clear.
- A secret inside a body file is found before sending only in files up to 256 KB, and not in compressed ones.
- An update comes from the GitHub repository named in Settings > About, at first `dungnt1312/DntRequest` (a debug build has none). A release build asks
  it at start, at most every 6 hours; clear the field and it never asks. The checksum is in the same release and nothing is signed, so
  whoever controls that repository controls the app.
- Images attached to the chat are sent as they are.
- Renaming or moving a collection folder (or the workspace) outside the app loses its secrets,
  hosts and policy.

## Shortcuts

Ctrl+Enter send · Ctrl+S save · Ctrl+Alt+S save as · Ctrl+T new request · Ctrl+W close tab · Ctrl+B tree · Ctrl+L AI chat ·
Ctrl+Shift+R run folder · Ctrl+Shift+C copy as code · Ctrl+K quick open · Ctrl+Shift+P all commands ·
Ctrl+M Monitor · Ctrl+Shift+M Approvals · Esc close the top layer. Ctrl+/ lists all.

Panels: Ctrl+\ split right · Ctrl+1 / 2 / 3 focus panel 1 / 2 / 3 · Alt+L request and response stacked or side by side.
Without keys, in the command palette (Ctrl+Shift+P): split down, move tab to the next panel, close panel, go to tab 1 to 8. Ctrl+Tab, Ctrl+9
(last tab) and Ctrl+P (quick open) reach tabs.

Right-click a request tab, or drag it, to move it: onto the tabs or the middle of another panel of the same project, or onto the edge of
any panel to make a new one there. Its response goes along only when the new panel uses the environment it was sent with.

## Build

```powershell
cargo run -p req-app
```

```powershell
cargo test
```

## Release

`scripts\publish-source.ps1` puts the tracked files of HEAD on top of the public repository as one commit, by the no-reply address of the account; the
history here is not pushed. `release.ps1` does that before it makes the release, so the tag there names the source of the release.

```powershell
.\scripts\package-release.ps1 0.3.0 -Rehearsal   # version as in Cargo.toml; debug compile, tries the packaging
.\scripts\release.ps1 0.3.0 -DryRun              # changes nothing, prints what would run
.\scripts\release.ps1 0.3.0                      # tests, compiles, packages, publishes
```

Texts for the public are in `docs/public-release`; each version needs its `release-notes-vX.Y.Z.md`. After a change of dependencies run
`scripts\make-third-party-notices.ps1`.

## Layout

| Path | What |
| --- | --- |
| `crates/req-core` | Files, HTTP sending, importers, tool registry, MCP client + server (tested, no UI) |
| `crates/req-app` | GPUI desktop app (binary `ReqStudio`) |
| `docs/` | Architecture, code standards, changelog and roadmap |

Settings, chat history and request history live in `%APPDATA%\ReqStudio`, those of other profiles in `%APPDATA%\ReqStudio-profiles\<id>`; the collections of a new
profile in `Documents\ReqStudio-profiles\<name>`. `--data-dir <folder>` or `REQ_STUDIO_DATA_DIR` names any other data folder; it belongs to no profile. Errors and crashes of the app are in `logs\app.log` there, without values or addresses of yours
(Settings > About > "Error log").
