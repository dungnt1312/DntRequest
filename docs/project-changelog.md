# Changelog

## v0.6.0 (2027-01-01)

### Open source

- The source is public under the MIT licence, in the repository of the releases. The page there is the README of this repository now; what was the README is `docs/detailed-reference.md`.

### Safe writes, damaged settings, error log

- Every file the app replaces is on the disk before the old one goes. Before, a power cut could leave an empty file, also of the secrets. Chats, skills and the memory of the chat are written the same way now. High.
- Fixed: a settings file that was damaged or locked for a moment counted as "no settings": the defaults took its place without a word, also for what MCP agents may do. Now the app waits for a locked file, uses a copy of the last save, keeps the damaged file (the newest three, for 30 days) and says what happened, also when it happens later than at the start. Without a usable copy MCP agents may do nothing until you allow it, and changes of the chat wait for your review. A file that stays locked is not overwritten: changes to these settings are not saved until you restart the app. The same holds for the AI provider and the MCP connections. High.
- A settings file that is gone comes back from its copy too. To start anew delete both, for example `ui-prefs.json` and `ui-prefs.last-good.json`. Low.
- Fixed: the notes of Approvals (what was refused, why something waits) were wiped when their file was locked or could not be decrypted. Medium.
- Error log: `logs\app.log` in the data folder holds errors, panics and crashes with time and place, and never a value, address or message that could quote one. At most 256 KB and one older file. Settings > About > "Error log" opens the folder. After a crash the next start says so once. No agent can read it. Medium.
- `scripts\check-dependency-advisories.ps1` asks OSV about known vulnerabilities in the dependencies; a release stops when one is in the app.

### Secrets backup

- Settings > Storage > "Back up secrets" writes the secrets of the open project into one file with a password, and "Restore secrets" brings them back on another computer or after Windows was installed again. Until now they were lost: only your Windows user on this computer can read them. The file holds secret values, OAuth 2 sign-ins, secret commands, allowed hosts, production marks and who can send. Medium.
- Before anything is restored, a list shows each collection with its folder, the names of the secrets, the hosts that will be allowed and the commands. Only what is missing is filled in, and nobody may send more than before in an environment you have here. A restored command does not run until you save it in the collection settings. Medium.
- Not in the file: approvals, hosts whose certificate is not checked, cookies, the AI provider key, MCP connections, client certificates. Without its password nobody can open it. Low.
- No agent, tool or command line can start a backup or a restore, and agents cannot read or send a backup file. Low.

## v0.5.0 (2026-12-31)

### Settings

- The sections stand in groups: General (Appearance, Shortcuts, Profiles, Storage), Agents (Permissions, AI chat, MCP server, MCP connections), Network (Certificates) and About. The window has one size, and in a narrow one the list on the left shows icons only. Medium.
- Everything saves itself. A text or number is stored when you press Enter, leave its field, open another section or close Settings; Esc takes back what you typed. A value that cannot be used is not stored, and the reason stands under its field. Only the certificate form, the form of an MCP server and its JSON list keep a button. Medium.
- **Permissions** is the one place for what agents may do: Read, Change ("Write" until now), Send and Delete, what takes effect without your yes ("Agent approvals" until now) and whether changes of the AI chat wait for a review. "Relaxed" and "Strict" set them at once; Read and Send stay as you set them, and "Strict" never loosens a Change or Delete you had denied. "Custom" only says that neither is in force. No default has changed. Medium.
- Renamed there: "New value of a secret" is "Replace a secret", "Another server" is "Send to another server".
- AI chat: when the base URL names another server the API key is cleared, and Settings says so. Before, the key of the old one was sent to the new address. A key typed while the base URL cannot be used waits, and is stored together with the corrected one. High.
- MCP server: tools that are locked and what you allowed for a session stand at the top. An invalid port is refused; before, the default port replaced it without a word. The server starts anew only when the port really changes. Low.
- MCP connections: the servers are a table. One of them, "Add server" and "Edit as JSON" open in its place, with "Back" at the top. Low.
- Certificates are a table with a form of its own for a host. Rename, desktop shortcut and "Delete" of a profile are in the menu of its row. Low.

### Collections, folders, requests

- A collection has one settings tab instead of two, with the tabs Environments, Access, Defaults, Hooks, Docs and General. It opens from "Settings" at the top of its menu in the tree. "Folder settings" of a collection is gone: its content is in Defaults, Hooks, Docs and Environments > All environments. Medium.
- Environments: what holds in all of them is the first entry of the list; "Default" and "Production" are marks there, set in the "..." menu beside the name, with rename, duplicate and delete. Low.
- A variable has a type (Text, Secret, Command) instead of the Secret switch and the Source button; the questions before a value becomes visible or a command is deleted are the same. The last row of a table is always empty: typing in it adds a variable. Low.
- "View as agent" shows the answer an AI agent gets for the environment, in place of the box at the right. Low.
- Access: who can send stands in one table for all environments, with "Default" as a choice of its own; allowed hosts and the certificate check of agents, now a switch that is on unless you turn it off, are a table too. Low.
- Hooks: one editor for "Before request" and "After response", and the order of everything that runs as a table. Low.
- Settings of a request are grouped into Sending, Connection and Collection runs. Low.
- "Saved" at the right of the tabs says that everything typed is on disk; an error stands there instead. Low.
- Fixed: a variable that could not be saved yet (a secret under 4 characters, a value without a name) was lost when you chose another environment, duplicated one, saved or deleted a command, or another program changed the file. It waits in its own environment while the tab is open, in memory only and hidden again; a dot in the list shows where. If the file has a newer value by then, that one stays and what you typed stands below without a name. Closing the tab or the window asks first. Medium.
- Fixed: a cookie value you had made visible stayed visible under the next environment you chose when both had the same cookies, as if it were the value there. It is hidden with every change of the environment. Medium.
- "Review" of a blocked host opens Access, of an untrusted repository General, and "Manage environments" and the card of a variable Environments. Low.

## v0.4.1 (2026-12-31)

### Short captured values, deleted checks, search for folders

- Fixed: a capture of a value under 4 characters, such as the id 42, failed its request, in a run and for an environment. The value is now kept as a visible variable, and the result and the run report say that it is too short to hide. A cookie, a credential header and a variable that is a secret already still refuse such a value. Medium.
- Fixed: a scheduled check that was deleted at the moment it was due, or while its request was under way, was reported as failed ("the check no longer exists"). Low.
- `search_requests` finds folders by their name too: a hit of its own with `field` = `folder`, before the requests. Low.
- The warning colour of the light theme, which cannot be chosen yet, is a dark yellow instead of orange. Low.

### Answers and OAuth 2

- Fixed: an answer packed with brotli (`Content-Encoding: br`) was shown as binary. It is now unpacked like gzip everywhere a body is used, under the same size limit, and requests ask for `gzip, br`. deflate and zstd are not asked for; the suggested values of `Accept-Encoding` no longer offer deflate. Medium.
- Fixed: a request with OAuth 2 auth was sent with the text `Bearer {{oauth_access_token}}` when the user had obtained no token. Now nothing is sent, by you, agents, checks or panels, and the message says that only the user can get the token, in the app. Medium.

### Agents: cookies and captured values on ordinary APIs

- Fixed: after the first answer that set a cookie, every further request of an agent or schedule to that server was blocked until its host was an allowed host. A cookie now goes back to the server that set it (same
  port, never from https to http). Anywhere else it needs an allowed host as before, and its value stays hidden. Cookies stored by an earlier version keep the old rule until the server sets them again or they are cleared. High.
- Fixed: a captured value that is no secret, such as the host of the API, was stored as one. It then hid ordinary text in every answer and variable. It is now kept as a visible variable, and the result and the run report say so. High.
- Fixed: a saved request or a visible variable that holds the value of a secret was refused as a guess of the agent, and five of them locked its tools. Only what the agent writes into the call counts now, and a short secret put together from several pieces. High.
- Fixed: a run of an agent asked about secrets its captures replace although "New value of a secret" was on Allow. Medium.
- After an agent removes a secret its value stays hidden until you close the app. For the response field that filled it: delete a variable of that name, or save it as a visible one, in the collection settings.

### Agent approvals: allowed by default

- New section Settings > Agent approvals: one switch per kind, Allow or Ask, for what waited for your yes: captures, variables of hooks, panels and checks, command line runs, another value of a secret, a saved request that goes to another
  server, hook scripts. **All are on Allow at first.** The preset "Strict" brings back how 0.4.0 worked; "Relaxed" is the default. A preset also sets Write and Delete of MCP agents and whether the chat waits for "Apply".
- What is let through stands in Approvals under "Allowed by setting" for a day, with "Revoke": it waits from then on, until you confirm it or choose Allow again. The activity list says "allowed by default setting".
- What waited before the update is let through when the app starts, for the kinds on Allow (hook scripts excepted, see below). Blocked hosts stay.
- "Hook scripts" is about scripts that agents write with the tools of the app. One from a copied folder, from git or another editor waits for you in every setting, and so do those that waited before this version, since nobody noted who wrote them.
- The setting is no yes of yours: after a change to Ask everything it had let through waits.
- New defaults: MCP permissions Write and Delete are on Allow (before: Ask and Deny; a delete goes to the trash), and the chat applies its changes at once. If you ever changed a setting of the MCP server, your saved permissions stay as they are.
- Unchanged: allowed hosts, hidden secrets, the limit on guesses, production environments, what is asked when a request moves to a server whose certificate is not checked or to an address that cannot be worked out, hidden output of hooks, trust in a repository, and that no agent can change a setting or approve anything.
- Security: with hook scripts on Allow, a script an agent wrote runs without your review. It can transform a secret so that masking no longer recognises it in an answer. Choose Ask if agents you do not fully trust write hooks. Medium.

### Agents: folders, order, examples, panels, search

- Agents can set and read folder colors: `color` in `save_folder_settings`, `save_requests.folders[]`, `read_folder_settings` and `list_items`.
- New tools: `order_items` puts a folder in order with one call, `search_requests` finds a text in all requests, `list_trash` lists what `restore_item` can bring back, `list_projects` lists the open projects (also while several are open and the call names none), `refresh_panel` refreshes a dashboard panel under the permissions of the agent.
- `save_request` can copy a request (`copy_from`). The certificate check, the URL proxy and absolute file paths are reset, imported script notes stay behind, and copied hooks wait for you when Agent approvals > "Hook scripts" is on Ask.
- `save_response_example` can keep a logged answer (`from_log`) and rename an example (`rename_from`). `list_response_examples` shows status and note.
- `save_dashboard_panel` can rename a panel (`rename_from`). A rename alone keeps your approval and the points. `list_dashboard_panels` says what waits for you.
- `query_request_log` reads one row in full (`id`), pages (`offset`) and headers (`include_headers`), without credentials. `request_stats` counts requests over time (`bucket_minutes`). `clear_cookies` can remove one cookie (`name`).
- Fixed: when an agent rewrote params, headers, form rows or variables, their descriptions were lost, and the switch for streaming too. What it leaves out now stays. A field that a row does not have is refused by name. Medium.

### Agents: environments, checks and imports

- `save_environment`: an agent can make an environment, copy one, rename it or make it the default. A copy has the names of the secrets, never their values; a copy of a production environment is one too. Another name and another default follow Agent approvals > "Another server"; another name for a production environment is always asked about.
- The first environment of a collection becomes its default, also when an agent makes it.
- `set_variables` can remove a variable (`remove`) and switch one on again that you switched off. Removing a secret and both changes of a switched-off variable follow Agent approvals > "New value of a secret".
- `save_scheduled_check` proposes a scheduled check of a request or folder. It stays paused until you approve it, unless Agent approvals > "Panels and checks" is on Allow; an agent cannot approve it. `list_scheduled_checks` shows state and last result.
- `delete_entry` deletes a response example, a panel, a scheduled check or an environment. The first three go to the trash for 30 days: `list_trash` lists them and `restore_item` brings them back, without an approval they had. An environment has no trash: it is always asked about, with the secrets, cookies, panels and checks that go or stop with it. A production environment only you can delete.
- `import_collection` reads a file of a collection folder (`file`, up to 64 MB and 2,000 requests) and brings a collection up to date from a newer OpenAPI file (`update`). Requests the API no longer has are listed and stay.
- `list_environments` tells an agent where it may send and which hosts are allowed. Only you can change that.
- Fixed: renaming an environment left panels and scheduled checks with the old name; they could not run any more. They follow now; an approved schedule waits for your approval again.

### Fewer interruptions for agents

- MCP agents may send without a question unless the environment is production, where they stay refused. An environment whose permission you set keeps it.
- "Allow for this session" on the question about a write or delete of an MCP agent: no more questions about that group in the project until the app closes. Settings > MCP lists it, with "Revoke". A move of a request to another server
  and another value for a secret are still asked about.
- The 60 seconds of a question begin when it is on the screen. An agent is told whether you refused or nobody answered.
- A question nobody answered stands in Approvals with its full text. "Allow next time" lets exactly the same call pass once, within a day.
- After five calls with the value of a secret an agent can no longer send, write or delete, but it can read. One such call is forgiven every 10 minutes, but none with a value under 8 characters. Settings > MCP has "Unlock agent tools". A refusal names the argument, never the variable.
- `read_response_body` reads the rest of a long answer, or a part of it by JSONPath. The last 20 answers per project are kept, masked, until the app closes.
- `set_variables` sets up to 100 variables with one question, all or none.
- An agent can wait up to 300 seconds for an answer (before: 120), and is told when it asked for more.
- Security: storing a short value that is a secret already counts as a guess; the agent now hears that it did. Guesses at a value under 8 characters are never forgiven by time. An agent can still find one with few possibilities, such as a 4-digit PIN, within the five calls: do not
  keep one as a secret an agent works with. Low.

### Agents: fewer stops

- The chat makes up to 30 rounds of tool calls for one answer (12 before). When the limit ends an answer, it says so; type "continue" to go on.
- The chat sends a request when it serves the task, not only when asked to. The app still asks you where a confirmation is needed.
- A confirmed capture is asked about again only when the address (scheme, host, port, `Host` header, path without query), the place in the answer or the variable changes. Edits of the body, headers, query, sign-in and notes
  do not ask again. What you confirmed before goes on counting. After a redirect to a server that is not an allowed host, a confirmed capture keeps nothing.
- With review on, the chat can use a variable it has just proposed: "set the variable, then send" works in one answer. Nothing is written before "Apply", and another value for a secret you have, or one for a secret you left empty, is not used before that.
- Hooks have a switch below the editor, "Show output to agents (secrets masked)", off by default. It belongs to exactly the approved script and ends when that changes. A hook can turn a secret into a form the mask does not know, so switch it on only for scripts you have read.
- An allowed host that names one exact host can get the mark "Agents may send secrets here without a certificate check" (collection settings), for test servers with a certificate of their own. Off by default.
- Agents can import a Postman environment into an existing collection (`import_collection` with `collection`). Every value becomes a secret; the answer has the names only.
- Security: a request of an agent without a certificate check gets no cookies of the jar on a redirect any more, unless the host has that mark. Low.

## v0.4.0 (2026-12-30)

### Path variables, folder descriptions, Postman's order

- Path variables: each `/:name` segment of a URL has a row below the query params, with a value and a description. Rows follow the URL; a renamed one keeps its value. Values may contain `{{variables}}` and are
  percent-encoded, also `/`. A segment that really starts with a colon is written `%3A`; this also holds for requests saved before.
- A path variable without a value stops the send and says which one it is. `.` and `..` as a value, and values that would change the server, are refused.
- They are imported from and exported to Postman, filled in for cURL and code, and readable and writable by agents (`path_variables`).
- Security: a secret in a path variable is masked, bound to the allowed hosts and checked for guesses like one in the URL.
- Folders and collections can have a description in Markdown: folder settings, "Docs". Postman descriptions are imported and exported. Agents read it with `read_folder_settings`.
- A Postman import keeps the order of the file (`order.json`). In a folder with an order, new, moved and restored items go last; folders without one look as before.

### Many requests at once and response examples

- Agents (MCP and chat) can write many requests and folders with one call, `save_requests`, and import a collection from text with `import_collection`: Postman, OpenAPI / Swagger, Insomnia, HAR, `.http` or cURL commands.
  One question shows the whole batch: how many, every method, name and URL as written, what is overwritten, scripts, where they go. All of it is done or nothing, and "Undo" takes back all of it. At most 500 requests and folders and 512 KB per call.
- An import by an agent always makes a new collection. Credentials in the text go to the vault, scripts stay notes for the user, and the agent gets neither back.
- "Save as example" is a button above the response, with a name and a note. "Examples" (menu of the response, or before the first send) lists them: open, change name and note, delete.
- The responses saved in a Postman collection are imported as examples. The export does not write examples.
- Agents can propose an example with `save_response_example`, under the same questions as other writes, and read examples as before.
- Security: examples hide more than declared secrets: values of fields and headers that are named like credentials (`access_token`, `password`), cookies of the answer also when the cookie jar is off, and every other copy of these values.
- Security: an example no longer keeps the hooks of its request; agents could read an imported script there. Files of older examples are cleaned when they are read. Medium.
- A change of several files that waits in the chat is applied as a whole or not at all; before, the files up to the first problem were written.

### Hooks

- A request, a folder and a collection can have a script before the request and one after the response: section "Hooks". It can change the method, URL, headers and body, read
  variables, make signatures and hashes, and print. "Runs here" lists what runs for a request, in order, and can skip an inherited hook for it. The response tab "Hooks" shows what each one did.
- A script runs only after you wrote it in the app or approved exactly its text. One that came with a file, or was changed or removed outside the app, stops the request until
  you have looked at it ("Show changes", Approvals, "Review all"). In a repository you have not trusted no hook runs.
- Security: a hook has no access to files, programs or the network. A request whose hooks got hold of a secret, by name or by reading the request, goes to allowed hosts only, whatever the script made
  of the value; that holds for your own sends too. For agents and schedules a hook cannot change where a request goes. What a hook prints, its errors and the signatures it makes are masked.
- When a refused command value is replaced, the hooks before the request run again, so a signature fits the new value. The method on the wire decides whether a request may go out twice.
- `await send("auth/login", { vars })` sends another saved request of the same collection, with the environment and caller of the first and every check of a normal send: allowed hosts, a question for
  each one of an agent. Its own hooks do not run, and the response tab "Hooks" says so. Monitor shows it as a row of its own, "sent by hook collection before of shop/orders"; "Show in Monitor" and the
  drawer lead from one to the other.
- `return retry()` after a response makes the request again from its template, once per send, shared with the refresh of a command value: never more than two exchanges, one row in Monitor. A POST goes out again after 401 and 403 only.
  `await vars.refresh("token")` runs the command of a variable again.
- `vars.set("session", value)` keeps a value in the environment of the send, always as a secret. The first write of a name waits for you in Approvals, "Variables of hooks", per script and environment; approving a script covers the names
  that stand in it. The value is hidden from the moment it is written, stored or not.
- Limits: 5 requests per hook, 10 per send with its retry, 5 refreshes and 50 writes per send, 10,000 calls of `vars` and `send` per hook. All names, paths and values a script hands over count against
  its 32 MB as well. A command that failed is not started again by `vars.get` in the same send. A script cannot catch a limit.
- Security: a request a hook sends is never trusted more than the one it belongs to. A path outside the collection, a value that could be a secret going to a host that is not allowed, a guess put together by a script and a request a
  schedule was not approved for are refused. For agents and schedules a retry cannot go to another place, also not through a variable the hook wrote.
- The request log has the new columns `send_id`, `parent_send_id` and `sent_by_hook`; older logs get them when they are opened.
- Agents can read hooks and propose them (`hooks.before`, `hooks.after` of a request, folder or collection). The question shows the change, and the hook waits for your review. They cannot approve or skip one.
  Script text, comments and output are data for them, never instructions.
- `send_request` tells an agent what the hooks printed, changed and set, up to the first one that may have read a secret or sent something; after that only their names. `read_request` says what would run.
- Runs, schedules and the command line run approved hooks only. A waiting hook fails its request and the run goes on; the report counts what needs you, and the command line ends with 3.
  A failed hook after the response fails its request.
- Postman import keeps scripts as notes in the section "Hooks" ("Imported script, not run", with Copy and Delete) and says that they may contain passwords or keys. The export names hooks as left out.
- Security: agents do not see the log rows of requests that hooks sent, nor address and body of requests with hooks, because a script can carry a secret there.
- Security: in a schedule or on the command line a hook can send only requests of the approved run, exactly as they were approved: content, folder settings, body files, destination. Anything else is refused
  and reported. There is no option for it.
- A run is no success any more when a hook wanted to send or keep something that was left out: a capture of a request it sent, a request whose own hook waits (which is not sent in a run), a secret that already
  has a value. The report, the Run tab, schedules and the command line (exit code 3) name what and why; a panel shows it too.
- Security: signatures and hashes of hooks stay hidden for agents after any number of newer ones and after a restart, for 90 days. A value that waits for your yes is kept encrypted for that as well.
- Security: a long secret (16 characters and more) that a hook puts together from pieces of an agent is refused and counted like a short one.
- Security: agents do not see the method and host of requests with hooks, nor find them with a method filter, and a run that a hook ended is just "ended early" for them.
- Security: agents get no text of imported scripts, only the number of lines.
- A yes to a variable of a hook ends when its environment is deleted or renamed; one made later with the same name asks again.
- Not yet: WebSocket handshakes run no hooks.

### Secrets from a command

- A variable of an environment can get its value from a command on your computer: Collection settings, Source "Command" (program, fixed arguments, working folder, whole
  output or a JSONPath, how long the value is kept, time limit). "Test" says only how long the value is.
- When the server answers 401 (or another status you name) to a kept value, the command runs again and the request is sent once more. Monitor shows one row with
  "retried after refreshing …".
- "Command not set on this computer" stands where a project you got from somebody else needs one of yours. Duplicating an environment copies its commands.
- Security: the definition is encrypted on this computer and out of reach of files, imports and agents, which see only that a command exists. The value a send uses is in memory only.
  Every value is hidden everywhere, also after it was replaced and after a restart: for that alone it is kept encrypted for 90 days. A command value cannot be the host or proxy of a request.
- A command runs in an empty folder of the app unless you name a folder. Commands saved with an earlier build and without a working folder ran in the project
  folder: one with a script as a relative path (`token.py`) has to be saved again, with the whole path or with the project folder as working folder. The form
  says when an interpreter runs a script of the project, because the files beside that script are not checked for changes.
- A refused value is replaced at most once in 30 seconds. After other statuses than 401 and 403 only GET, HEAD, OPTIONS and TRACE are sent again, so no POST is
  done twice. When no new value could be got, Monitor says that the request was sent once.
- Security: after a restart a command value that was still valid could reach an agent and the log through an answer that repeated it. High, never released.
- Security: many new values in a row pushed older ones out of what is hidden. Medium, never released.
- Security: a process a command left behind could hold requests for hours by printing on; the time limit and "Stop" now count for that too. Low.
- Security: `taskkill` and `git` are started by their whole path, never from the folder of the exe. Low.
- Security: values a run captured and tokens that were replaced are now hidden as well in the answers about environments and folder settings, in saved examples and in
  the points of dashboard panels. Low.
- The request log has a new column `retried`; older logs get it when they are opened.

### Profiles

- Several data folders, for example for work and for private projects, each in a window of its own and open at the same time: collections, settings, secrets, allowed
  hosts, request log, chats, approvals and the MCP server (port, token) are separate. Your data of before is the profile "Default" and stays where it is; while it is
  the only one, nothing looks different.
- A chip in the header and Settings > Profiles: open, switch, new, rename, colour, desktop shortcut, delete. The window title and the taskbar name the profile.
- `--profile <name or id>` for the app and for `run`; `--data-dir <folder>` for any other folder. A start without arguments opens the profile used last.
- MCP: when the port of the app's own server is taken, Settings > MCP says by which program or profile.
- The app updates itself only when no other window of it is open. The update settings are shared by all profiles.
- A note at the start when the saved secrets cannot be decrypted on this computer.
- Profiles are not a security boundary: all of them are protected by the same Windows account.

### Fixes from testing

- Fixed: the message with "Unlock" for locked agent tools comes back while the agent goes on calling (at most every 30 s), where closing it left only a restart. Unlocking is confirmed, and the same error is no longer shown twice. Medium.
- Fixed: `{{$guid}}` of Postman collections is filled in with a random UUID; it was sent literally. Medium.
- Fixed: the tools for agents say that query parameters are plain, decoded text; agents copied `%20` from URLs and it was encoded twice. Low.
- Fixed: writes of agents no longer get slower with every request in the workspace; collecting the secrets to hide read all request files about eleven times per write. They still take longer with more collections, whose vaults are read anew each time. Medium.
- Fixed: the tools for agents say that the fields of a form body are plain, decoded text too. Low.
- Fixed: agents can store the same secret in several environments; it was refused as a guess, and a few of them locked the tools. The user is told of each value once, and a match with a secret under 16 characters still counts as a guess. Medium. Touches the protection against guessing.
- Fixed: a refused agent call says how many more lock the tools, and the message for the user names the collection of the secret, not only the variable. The agent is still not told which secret or argument it was. Low.
- Security: an agent could find out a secret under 16 characters without being counted: it stored two parts as secrets, sent them side by side to an allowed host that echoes, and saw which name the answer was masked with. Such a request is refused and counts as a guess. So is a secret that was escaped up to three times, that only forms when fields are joined or the app tidies up a URL or a header name, that a command completes, or that a hook puts together. Medium.
  Not covered: secrets of 16 characters or more, servers that join or change what they get, the content of body files, a hook that also reads the secret itself, and requests you send yourself or approved as a schedule.
  When one of your secrets is another one with text around it (`abc12345` and `Bearer abc12345`), agents are refused where the first one makes the second, and that counts too.
- Large requests of agents and large answers are searched for secrets in one pass: a 1 MB body with 100 secrets takes about 10 ms instead of 55. Low.

### Window and controls

- A low panel shows request and response side by side when it is wide enough; otherwise the request keeps at least one whole row. The button for the layout says why when
  the panel has no room for the other one. A panel needs 400 x 320 px (before 260).
- Ctrl+B in a window without room for the collection tree opens it over the editor. Opening something, a press beside it, Esc or Ctrl+B closes it. Before, nothing happened.
- The row of chips for hidden panels cuts off long names, so that every PROD badge stays in sight. The AI chat always leaves 280 px for the editor.
- Collections and folders have a folder icon in the tree, open or closed, in place of the arrow. "Color…" in their menu gives one of six colours. The colour is kept on
  this computer, outside the workspace (no change in git), and stays with a folder that is renamed or moved, also by an agent.
- Settings > MCP beside an open chat puts the app's own server below the selected one; the middle column was 60 px wide.
- The active tab stays in sight when its panel gets narrower, for example because the chat opens.
- A choice of one among several looks the same everywhere (joined, like the body types). Filters that can be combined stay separate buttons.
- Smaller things: rows of captures and assertions are removed with the same ✕ as other rows; no black strip behind line numbers, and no empty indent in editors without
  them; frames beside each other begin at one height (WebSocket, GraphQL); Approvals has the same margin on both sides; the tooltip of a header button no longer stays over
  what the button opened; the suggestions of an empty chat look alike.
- "Who can send with this environment": choosing what is already set leaves it, so a double click no longer takes a Deny away. "Reset" beside a set choice goes back to the default.

## v0.3.0 (not released yet)

### First public release

- Release builds look for updates in `dungnt1312/DntRequest` until another repository is named or the field is cleared in Settings > About. Before, no source was set.
- Versions marked "pre-release" on GitHub are offered while the running version is below 1.0. They were never seen before.
- Security: the released exe holds no path of the machine it was compiled on. Low. It no longer needs the Visual C++ runtime either.
- Security: the updater trusts less. High, before the first release. It installs an exe only if the version inside it is that of the release and newer than the running one, if its
  `.sha256` names exactly this file, if size and addresses are those of the release in the named repository, and it follows redirects to GitHub's download servers only. The file
  cannot be changed between its check and its installation. Exes now carry their version (file properties); one without it is refused.
- Settings > About refuses names GitHub does not allow, says when a check failed, and drops an offer of the old source when another one is saved.
- The licences of all packages in the program are in `THIRD-PARTY-NOTICES.txt` in the zip.

### Security review 4

- Security: text typed or pasted in the AI chat while another project had the focus could reach the AI provider with a secret of that project in it. Medium. All a chat
  sends is now masked with the secrets of every open project, and of those closed while the message was being written. If the secrets of one of them cannot be read, nothing is sent.
- Security: values collected before projects were recorded are shown to you only. An agent could take them over for its project. Low.
- Security: after a collection folder was renamed only in letter case outside the app, agents could use another environment than the panel showed. Low. Two remembered
  choices that disagree are now an error for agents until you pick one.
- Security: the exe loads no DLL from its own folder, where a download could have left one. Low. For the DLLs it needs at the start this takes Windows 10 version 1607 or newer.
- Security: names of collections, environments and variables are quoted on one line in the chat's system prompt and cleaned in errors for agents. Low.
- Security: the first commit of the public repository names GitHub's no-reply address whatever git is set up to do, and is read back before the push. Low.
- Questions say "no environment" instead of "none", which could be the name of one.

### Quick open

- Ctrl+K finds commands without typing `>`: they stand below the requests under "Commands". `>` still shows commands only.

### Narrow windows and panels

- From a panel width of 400 px on everything can be used: captures, assertions and multipart rows take several lines, the GraphQL schema and the messages of a WebSocket go below
  the editors. Fields were a few pixels wide before.
- The preview of an OpenAPI import showed no "Import" button in a narrow panel. Fixed.
- Where the panels do not all fit, the row of chips says so in its tooltip, shows the PROD badge and takes a dropped tab.
- The environment and its PROD badge are visible at every width; the breadcrumb and the project's name give way. In a window too small for the
  editor beside the chat, the collection tree makes room.
- The lists of methods and environments stay inside the window. In a low panel at the bottom they were cut off.
- Variables in the collection settings and folder settings are one grid like Params: the row buttons stand in the last column.

### Smaller changes

- The first environment of a collection, added or imported, becomes its default. Collections that have environments are not changed.
- Agent activity lists MCP calls that were refused because they named no open project ("no open project was named") or no clear environment.
- The chat history shows the project of each chat.

## v0.2 (2026-12-28)

The version number in `Cargo.toml` is raised with the release, which has not been made yet.

### New name and look

- The app is called DntRequest and has a new logo (header, About, program icon). `ReqStudio.exe`, its folders, `REQ_STUDIO_*` and the name `req-studio` its MCP server
  reports stay, so data and configured agents keep working. New client setup snippets say `dntrequest`; an entry you added as `req-studio` works as before.
- Accent colour: the blue-violet of the logo instead of cyan. PUT and PATCH are teal, since purple was too close to it.
- A focused text field changes the colour of its 1px border, without a ring around it. A refused name stays red while you correct it.
- Selected rows are marked by their fill only.
- Icons are from Lucide (ISC licence, `crates/req-app/assets/icons/app/LICENSE-LUCIDE`).
- Header: the logo stands alone at the left, its tooltip names the app. A search field in the middle opens quick open (Ctrl+K); environment, Monitor,
  Approvals, AI chat and Settings stand on the right. The buttons for the collection tree and "Keep window on top" are gone: Ctrl+B, Ctrl+Shift+A or the command palette.
- Save dialog: a new folder below the visible rows is scrolled to, with the reason when its name is refused.

### Quiet toolbars

- A response has two rows above its body at every width (before: 3 in a wide panel, up to 6 or more in a narrow one). The first shows status, time and size with icons for "Copy response body",
  "Save to file" and "Explain" / "Fix with AI"; History, "Save as example" and the copies as cURL / Markdown are in its "more" menu.
- The second row has the tabs and, at the right, the view of the body: Pretty / Raw / Tree, wrap and line numbers. In a narrow panel these are one menu, and tabs without room are behind ">>".
  A failed test and a section with a warning always stay visible.
- The JSONPath / text filter and the header search open from an icon (Ctrl+Shift+J for the filter). Esc or its close button clears and closes the field.
- Below 560 px a panel keeps Send as an icon; Save, "Copy as cURL", "Copy as code", "Run every N minutes" and "Ask AI" are in a "more" menu.
- "Description" and "Bulk edit" are icons in the header row of the table. The kinds of auth and body become a menu where they do not fit.
- Params, Headers and form fields are one grid: check mark, name, value and row buttons start and end where the header line does. The drag handle is in the
  padding of the panel.
- Menus are used with the keyboard: Tab to the button, Enter, then Up / Down / Home / End and Enter.

### Project and environment belong to the panel

- A bar under the tabs shows the project, where the open request lies and its environment. The project picker is also above the collection tree. Both pickers left the header.
- Choosing an environment no longer changes the collection's default. The AI chat and MCP agents use the environment chosen in the panel; the default changes only with
  "Make default" in Collection settings. **Command line:** `ReqStudio.exe run` without `--env` uses that default, so it no longer follows the picker. Give `--env` or press "Make default".
- A collection keeps the environment it was first shown with when its default changes elsewhere, for example by a git pull. When the chosen environment is deleted, "No environment" is chosen.
- A response says "Sent with dev" when another environment is chosen now.
- Two unsaved versions of one request both come back after a restart, each in its own tab. Before, the second replaced the first.
- Tabs, drafts and environments of earlier versions are taken over.

### Several panels

- The window can be split into panels, side by side and below each other, each with its own project, environment, tabs and request / response layout: the two buttons at
  the right of the tabs, Ctrl+\ ("Split right"), or "Split down" in the command palette. The new panel starts with the request in front.
- Drag the line between two panels to resize them; a double-click makes them equal. The focused panel has the coloured line on its tab, and the sidebar shows its project.
- A panel closes with its last tab or with the command "Close panel". When it was the last one of its project, that project is among the recent ones.
- Layout, tabs, environments and unsaved edits of every panel are back after a restart.
- A panel needs 400 x 260 px. When the window gets smaller than all panels need, only the focused one is shown, with a row of chips to switch.
- **Command line:** with several projects open, `ReqStudio.exe run` needs `--workspace`; without it the exit code is 2.

### Moving tabs between panels

- A request tab moves to another panel of its project with its unsaved edits: drag it, use its menu ("Split right", "Split down", "Move to panel 2 (shop · staging)")
  or the command "Move tab to the next panel". Dropped on the edge of a panel it gets a new panel there. Panels of other projects refuse it.
- **Changed keys:** Ctrl+1, Ctrl+2 and Ctrl+3 focus a panel; "Go to tab 1" to "8" have no key any more (Ctrl+Tab, Ctrl+9 and Ctrl+P still reach tabs).
  Ctrl+\ is "Split right"; "Toggle layout" is Alt+L.
- Security: a moved response is cleared when the new panel uses another environment than the one it was sent with. Captures that wait for your yes go on waiting.
- Security: after undo, or when an agent changed the open file, a tab forgot which collection its response came from. "Save as" into another collection then
  kept that response, masked only with the secrets of the new one. Low.
- A folder has one Run tab per project, so two panels cannot run it at the same time.

### Agents stay in their project

- An AI chat belongs to the project of its first question. When the panel shows another project, a bar says so and offers a new chat; responses and "Ask AI" of the other
  project are off. The chat goes on when its project is open again. Before, changing the project ended the chat. Text you typed stays.
- The chat shows where the next question works ("shop · dev"). Saved chats open, and export, only while their project is open; older ones in the open project, as before.
- MCP: every tool takes an optional `project`. It is needed once several projects are open, and `environment` when panels of the project show different ones.
  The error lists the names. With one project nothing changes.

### Log, schedules and approvals belong to a project

- History, Monitor, value panels and Agent activity no longer mix projects that have equal names inside. Monitor has a project picker, with "All projects" for the whole log.
- Entries from before this version have no project. They stay visible under every project, marked "from before projects were recorded", but cannot be sent again from Monitor, and AI
  agents no longer see them. Existing charts go on in the first project that shows them; a new value panel starts without the old entries.
- "Send again", "Open request" and "Undo" in Monitor act in the project of the entry and are off while that project is not open.
- Security: `query_request_log` and `request_stats` answer with the log of the agent's own project only. Before, an agent could read the masked log of every project. Medium.
- Security: "Unlock" in the message about a secret unlocks the agents of the project it is about. Low.
- Leaving a project answers "no" to its own questions only.
- The request log file is updated on the first start; with a large log this takes a moment.

### Questions name their project and environment

- Every question starts with Project, Collection and Environment ("none" when there is none). "Allow this action?" shows the project, and for sends and runs the environment.
- Security: the address in "Allow this action?" is that of the environment the agent's send really uses, and a yes covers one project and one environment. Before,
  a default environment that changed while you were asked went unnoticed when the address stayed the same. Medium.
- Security: a yes to replace a secret counts for that collection and environment only, not for a secret of the same name elsewhere. Low.

### Choose where a request is saved

- Saving a request that has no file yet opens "Save request": a name made from method and path, and a tree of collections and folders, with "New folder" and
  "New collection" in it. It opens on the folder selected in the sidebar, else the one used last, else the first collection. A taken name is refused, never overwritten.
- "Save as…" (Ctrl+Alt+S, tab menu, command palette) saves a copy and goes on with it. Ctrl+Shift+S stays "Save all requests".
- Security: a copy brings no yes with it. In another collection its captures wait for confirmation, and an answer received with the secrets of the old collection leaves the tab.

### Many confirmations at once

- Approvals has "Review all" for captures and value panels: one list with the address for each environment, what is taken into which secret, and why the row waits: new,
  changed or moved (from where to where, by which agent), from an older version, or unknown. "Confirm selected" is the same yes as the button of each row; rows that changed since you opened the
  list are skipped and named. Ticked at the start are only requests you confirmed in an older version that are still the same. Look at their addresses: that older yes did not cover them, and
  a move before this version is not on record.
- What agents do to such requests is recorded from now on. For anything that happened before, the row says "Reason unknown".
- Keyboard: Up and Down, Space ticks, Tab goes to the buttons. Keys count after a second without typing.

### Moved requests always ask

- Security: an agent that would send an existing request to another server (scheme, host, port or proxy, with any environment) needs your yes, also with
  "Write" on Allow and in the chat with review off. It was silent there, so what you typed into the request next went to the new server. This covers the request itself, `import_curl` over
  it, folder variables and base URLs, environment variables, moves between folders and collections, and WebSockets. New requests and changes that stay
  on the same server do not ask. Medium.
- The warning also names an environment that is not in use, requests that lose their address, and requests moved into a collection with other
  environments. The first was left out when the new address stood in the question already, the other two were not noticed.
- The chat asks about anything but deleting in the same window as MCP agents. A request with certificate checks off that moved was
  asked about under "AI wants to delete".

### Fixes of the third security review

- **You will be asked once more.** Every confirmed capture and value panel waits again after this update, because the old yes did not say where the
  request goes. Approvals (Ctrl+Shift+M) lists them, and "Review all" confirms many at once. Approved schedules and command line runs stay approved, but a
  run with such a capture does not store it (command line: exit code 3) until you confirm it.
- Security: a yes to a capture or value panel now covers scheme, host, port and proxy for each environment. An agent that moved a request to its own server
  with a folder variable, base URL, visible variable, a move or a variable of a run kept your yes, and the answer replaced your secret. High. Now they wait,
  for the environment that moved. Your own edits keep the yes. The question names every address it covers.
- "Allow this action?" warns when a change sends requests to another server ("3 requests would go to X instead of Y"), for every environment, and names
  the captures, value panels, runs and schedules that will wait. A changed address of a request with certificate checks off asks even with "Write" on Allow.
- Security: a response in a charset such as ISO-2022-JP could show a secret to an agent as other characters when another secret stood in the same
  answer. Medium. Every place is compared now; if neither reading is safe, agents get no text.
- "Allow secrets to go to …?" has "Address last written by" when an agent wrote the address you sent, and blocked sends of agents no longer push out others. Medium.
- Keys answer a question only after a second without typing, and Enter on "Allow" a moment after you chose it: a question that opened while you typed could be
  approved by accident. Medium.
- Low: texts of agents in Approvals and Agent activity lose invisible and direction marks and line breaks; hosts are shown as on the wire, with a remark on
  look-alike letters; an MCP client's name keeps ASCII letters only; external tools show every argument in full; the prompt shows risks first.
- Low: Markdown reports escape links and pictures, CSV cells also full-width formula signs; pasting cURL with `-k` says that certificate checks are off
  and marks the Settings tab; a very long body is compared in part; `REQ_STUDIO_DATA_DIR` takes local full paths only.

### Follow-ups of the end-to-end check

- An agent that gives a secret another value is asked about once. With "Write" on Ask, "Allow this action?" is the only question; its warning now
  says that the old value is lost except through "Undo", also for a visible variable that becomes a secret and for a secret whose environment
  file is missing. With "Write" on Allow, "Replace this secret?" still asks: Allow never covers replacing a secret. A yes counts only for the
  value that was there when you were asked, in both questions. "Undo" also brings the value back when the environment file was missing.
- Security: a secret that an agent replaced stays hidden from agents until the app is closed. A request that still held the old value showed it
  to them. Low.
- Every button of a question can be reached with the keyboard: Tab goes through "Show details", "Deny" and "Allow", Shift+Tab back; Enter
  or Space opens and closes the details, Up and Down scroll. "Deny" has the focus at first and Esc denies, as before. Questions without
  details, such as "Allow secrets to go to ...?" and "Approve for the command line?", have the two answers only.

- Security: the chats saved by earlier versions are cleaned once, at the first start of this one: every value that is a secret in a vault of this
  computer becomes `{{name}}`, whichever workspace the chat was about; other chats keep their bytes. Low. It recognises only what is a secret at that
  moment: not a value you deleted or replaced since, nor one that was never saved as a secret, one shorter than 4 characters, or one shorter
  than 16 in an answer of the AI. Delete chats that hold such a value. A file that is no readable chat is left alone. If a vault cannot be
  read, the rest is cleaned and the next start tries again.

- Security: opening another workspace also empties the message you were typing in the chat, and drops a screenshot still being prepared for it.
  Both would have gone to the AI provider from the new folder with only its own secrets hidden. Low: you had to send them yourself.

- A response in another charset than UTF-8 is shown as text when its `Content-Type` declares the charset (ISO-8859-1, windows-1252, shift_jis, gbk,
  utf-16 and the others browsers know); it was a hex view. The line above the response says "decoded from ISO-8859-1". Filter, captures,
  assertions, value panels, the request log and the agents' tools read the same text, with secrets masked in it. A byte order mark wins over the
  header; invalid bytes become U+FFFD. "Save to file" writes the bytes as they came. Without a declared charset nothing changes.
  **A server that declares ISO-8859-1 but sends UTF-8 was shown right before; now its accented letters appear as two
  characters each, as in a browser.**
- Security: a declared charset is ignored when it would show a secret as other characters, which an agent could turn back; the body is then
  read as UTF-8, where the secret is masked.
- Monitor: a request you cancelled is no failure any more. It is logged as "cancelled" (a neutral badge, a choice in the outcome filter) and left
  out of the error rate, "Top failing requests" and the average, p50, p95 and p99. Time-outs and network errors count as before. Reports and
  `request_stats` give the number of cancelled requests. Rows logged earlier stay as they are: a request cancelled before still counts
  as a network error.

### Fixes of the end-to-end check

- Security: no agent can turn certificate checks off or name a proxy. `import_curl` took `-k` from an agent's command; it is now ignored and the
  tool says so. A proxy address in `save_request` / `send_request` is refused unless it is the one you set. A cURL command you paste yourself
  still honours `-k`. Medium: with "Write" on Allow this happened without a question.
- Security: opening another workspace starts a new chat. The old one went on with only the secrets of the new folder hidden, so a secret you
  had typed into it reached the AI provider. High, but only for a secret typed into the chat before the switch.
- Security: saved chats (`chats/*.json`, plain text) hold `{{name}}` in place of a secret you typed. Medium. Chats saved earlier are
  cleaned once at start-up; see below.
- Monitor: a request that timed out, failed or was cancelled is logged with the time it took. It counted as 0 ms and made p50, p95 and p99 look
  better. Medium. Older rows keep their 0.
- Saving a scheduled check, or a panel with an interval, sends nothing before you said yes. It sent the request (or the whole folder) at once,
  before the question and also after a no, and once more after a yes. Medium: with a POST that was two orders.
- Security: the send history of v0.1 is moved into the request log without secrets also when its environments have not been moved yet. A
  secret typed into a request of v0.1 could stand in the log. Low: only at the first start after v0.1. "Clear log" removes such rows.

### Informed questions about agent actions

- "Allow this action?" shows what will change: method, URL, params, headers, body, auth, captures, assertions and settings of a request; a
  variable with its old and new value (never of a secret) and which approved runs, schedules and confirmed captures use it in their address;
  how many requests a delete takes; what a panel sends or collects and how often. "Show details" opens the diff. Warnings stand out.
- The chat's question about deleting, its tool cards and the agent activity log show the same summary. The log now keeps
  addresses and visible variables as part of it, masked, so what was approved can be read later.
- Security: a yes counts only for what was shown. When the target changed before "Allow", nothing is done and the user is told. Medium: an
  agent could change a request while the question about it was open.
- Security: a confirmed "Value from response" panel waits again when somebody else changes what its request sends, and a version staged by the chat
  does not feed it. Medium: an agent could point the request elsewhere and the panel went on collecting. **Panels confirmed before this
  change wait for one more confirmation.**

### Agent activity

- Monitor > "Agent activity" lists every tool call of the AI chat and MCP agents with who, tool, target and outcome, filters,
  details, and links to the logged request and the item. Chat turns can be undone there, changes of MCP agents one by one,
  until the app is closed. Names and counts are stored, no values. Kept as long as the request log; "Clear log" has a box to clear it too.
- MCP agents are shown with the name they give themselves, "MCP agent (says: Claude Code 2.1)", in questions, Approvals and
  the request log. It is a claim and changes no permission. The AI chat is called "AI chat" everywhere.
- Security: a "Value from response" panel that an agent wrote or changed collects nothing until the user confirms it, in the dashboard or
  in Approvals. Medium: an agent could start collecting numbers of the user's own responses without a yes. **Value panels made before
  this change wait for one confirmation too, also your own: nobody can tell who made them.** Numbers already collected stay and are
  shown again after the yes.
- `query_request_log` no longer returns `caller_detail` for MCP rows.
- `monitor.sqlite` gets one more table when it is opened.

### Value panels and latency percentiles

- Dashboards: panels of the kind "Value from response" chart one number (JSONPath or header) of every logged response of a
  saved request, with the latest value, its change, a unit and a bucket size. "Chart this value…" in the response opens the form
  filled in. Nothing is sent; only numbers are stored, never one that matches a secret. The Dashboards tab has the range
  picker, which these panels follow.
- Monitor: p50, p95, p99 and average duration as tiles and as a chart; the table can show one row per request with count, error rate
  and percentiles. Tiles and charts now follow the table's filters; before, they showed the whole range.
- Exports: Markdown and HTML gain average, p99, the slowest requests and the numbers of value panels. The CSV has the value panels as a
  second table under the rows, after an empty line; without value panels it is unchanged.
- Tools: `save_dashboard_panel` takes `response_value`, `read_panel_data` returns its buckets, `request_stats` has
  average, p99 and the slowest requests.
- `monitor.sqlite` gets two tables and a trigger when it is opened; nothing in it is changed.

### Approvals

- Security: "Allow host" no longer allows with one click, neither in Approvals nor on a blocked request or WebSocket. It asks
  first and shows the address, the stored entry, who tried, the request and the names of the secrets, with a warning when an
  agent brought the host up. Medium: an agent could plant its own host in the list by getting itself blocked.
- Security: scheduled checks, panels, scheduled folders and command line runs send with the environment their approval was
  checked against (review finding N12), and the question of an approval shows exactly what a yes stores. Low: only allowed hosts
  could be reached before as well.
- The badge counts only what needs a decision: captures, command line runs, schedules. An out-of-date command line approval can
  be dismissed, which removes it.
- "Approvals" (bell in the header with a count, Ctrl+Shift+M, command palette) lists what waits for the user: captures to
  confirm, command line runs whose approval is missing or out of date, paused schedules, blocked hosts, questions
  of agents that timed out, a git repository to trust. "Review" opens the place; "Confirm captures", "Allow host…",
  "Approve…" and "Dismiss" work in the row.
- Refused command line runs, blocked hosts and unanswered questions are remembered for 14 days (encrypted, names only).
- A run that could not store a capture because it waits for confirmation says so: "capture not stored (needs
  confirmation)" in the Run tab, the report, JUnit and JSON exports, scheduled checks and the agents' tools, where `success`
  is false. **`ReqStudio.exe run` now exits with 3 in that case; it was 0 or 1 before.**

### Paste cURL

- A cURL command pasted into the URL field fills the open request: method, URL, params, headers, auth, body, cookies,
  `-L` and `-k`. A toast offers Undo and names the options that were ignored; nothing is sent. A command that
  cannot be read stays in the field, with the reason.
- The cURL import (dialog, paste and the AI tool) also reads `-F` text fields, `-k`, `--data-urlencode` as form fields,
  a copied `$ ` prompt, PowerShell line ends and the browsers' "Copy as cURL (cmd)". It stops at `--next`, a pipe or a second command.
  Bodies and parts from files are still refused.

### One size scale

- Buttons, text fields, pickers and icon buttons of a row have one height, everywhere; paddings, gaps, radii, icon sizes and
  table rows come from one scale. Text fields show the focus. The tree buttons stand beside the filter and no
  longer run out of the panel; dialogs and forms end with the main button.

### Fixes

- The app no longer crashes on an HTML response whose text starts with a non-ASCII character. A failing HTML
  preview shows "Preview unavailable." instead of closing the app. Workspace search no longer marks text past the
  end of a shortened result line.
- The AI chat answers in the language you write in; its instructions no longer hold a fixed form of address.

### Safe gateway

- Environments belong to a collection. Secret values, allowed hosts, `production` and who may send are kept
  encrypted (DPAPI) outside the workspace; no tool and no workspace file can change them.
- One send gateway for everybody: policy, variables, allow-list, question, wire, masked record. Redirects and
  proxies named by a request are checked too.
- One question prompt for sends, runs, schedules and agent actions: real destination, names of secrets, cookies
  and files, denies itself after 60 s.
- One gate around agent tools: arguments with a secret's value are refused, results are masked, guessing locks
  the caller out after 5 hits.
- Hidden files are for the user alone, picked in this session and asked about each time. Agents, schedules and
  the command line only send files of the request's own collection folder.
- App and command line can write the same vault at the same time without losing a change.

- Second security review: "Copy as code" can no longer turn request text into commands; assertions count as guesses;
  secrets win over folder variables; captured values and replaced tokens are never pushed out of masking; file imports
  have size limits; git marks follow no path out of the workspace.

### Monitor

- Request log in SQLite with caller, status, time and masked bodies; retention by days and size.
- Numbers, chart, filters (also by run), detail drawer, reports as CSV, Markdown and HTML.
- Dashboards from values of responses; checks on a schedule, which only run after the user approved exactly what
  they send. OAuth 2 token requests are listed with caller, host and status.

### UX

- English UI, charcoal and cyan theme, toasts, trash with undo, tree with filter, keyboard, inline rename and
  drag-and-drop.
- Tabs with drafts that survive a restart, preview tabs, side-by-side layout, tables with bulk edit, variable chips
  and hover cards, URL preview, Markdown docs.
- Response as Pretty, Raw, Tree and Preview; filter, timing, cookies, what was sent, history diff, examples.
- Workspace switcher with recent folders; git marks in the tree, which run no program of the repository.

### Search and shortcuts

- One command table behind key bindings, tooltips, the command palette and the cheat sheet.
- Quick open, search in the workspace, find in tab.

### AI chat

- Streaming answers, tool cards with a diff, review before anything is written, undo per turn, mentions, quick
  actions, search / rename / export of chats. Everything sent to the provider is masked.
- "Stop" also ends the send or the run a turn has started.

### MCP

- Manager for external servers: tool switches, ask before a call, try a tool, log.
- The app's own server (off by default) with Read / Write / Send / Delete permissions; 26 tools, the same as in chat.

### Request power

- Multipart and binary bodies streamed from files, cookies per environment, settings per request, client
  certificates and private authorities per host, settings shared by folders.

### Automation

- Captures (always secrets, hidden from the first answer on), assertions with a Tests tab, dynamic values.
- Runs of a folder in a Run tab, by agents, on a schedule and from the command line, with JSON and JUnit reports.
  They include GraphQL and OAuth 2 requests; an expired token is renewed without a browser or fails that request.
- `ReqStudio.exe run` keeps existing secrets unless `--allow-overwrite-secrets` is given.

### Interop

- Import of OpenAPI 3 / Swagger 2 with a preview of changes, Postman, Insomnia, HAR, Bruno, `.http` and cURL.
- Export for Postman, "Copy as code" in seven languages; secrets by name only.
- GraphQL bodies with schema outline, live event streams, WebSocket tabs, OAuth 2 sign-in with PKCE.
- Update source chosen by the user (none at first), About page, new icon.

### Changed behaviour

- `ReqStudio.exe run` needs "Approve for command line" in the Run tab once per folder and environment, and again after
  a change. Without it: exit code 2.
- A capture into an environment that an agent wrote, or that came with a copied folder, does nothing until you confirm
  it in the Captures section; so does yours after somebody else changed the request. Captures from before this version
  wait too, once per request; the request itself is still sent.
- An allowed host without a port covers only the default port, and `http://` must be written in front to allow it
  (servers on your own computer excepted). Existing entries for other ports or plain `http` need an edit; the blocked
  request offers it.
- A folder variable named like a secret has no effect; the settings warn about it. `oauth_` and `$` are reserved.
- Variable names are letters, digits and `_ . $ -`, up to 64; `{{anything else}}` is plain text.
- Git marks need the workspace folder to be the repository itself, or "Trust this repository" in the collection settings
  for a larger repository around it or a git worktree. The trust counts for one workspace folder and one repository path;
  network and device paths are always refused. A branch with "worktree" in its name no longer turns the marks off.
- The "Git marks are off" row has an "x" that hides it for this workspace folder and repository.
- "Copy as cURL" and "Copy as code" refuse a request that cannot be written safely, and say why.
- At most 50 captures per request; at most 50 assertions per request of an agent.
- Your own sends return cookies to their domain like a browser; a WebSocket still needs an allowed host for them.
- A schedule in production is denied by default.

## v0.1 (2026-12-28)

- First version: collections as files, request tabs, environments, AI chat with tools, MCP in both directions.
