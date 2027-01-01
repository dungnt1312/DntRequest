DntRequest is a desktop API client for Windows for you and your AI agents. This is its first public version, a **pre-release for testing**.
How to install it, check the download and connect an MCP client is in the [README](https://github.com/dungnt1312/DntRequest#readme).

## What is in it

**Requests**
- Collections as plain files; HTTP requests with raw, form, multipart, binary and GraphQL bodies; WebSockets and server-sent events
- Bearer, Basic, API key and OAuth 2; client certificates; cookies per environment; settings shared by folders
- Responses as Pretty, Raw, Tree and Preview, with filter, history, diff and saved examples
- Captures, assertions, dynamic values, runs of a folder in the app, on a schedule or from the command line (JSON and JUnit reports)
- Import from OpenAPI 3 / Swagger 2, Postman, Insomnia, HAR, Bruno, `.http` and cURL; export for Postman; copy as code
- Saving asks for a name and a collection or folder; "Save as" makes a copy
- Toolbars with few buttons: the rest is in a "..." menu, and tabs without room are behind ">>"

**Panels**
- Split the window to the right or downwards with the two buttons at the right of the tabs, with Ctrl+\ or from the menu of a tab
- Each panel has its own project and environment, in the bar under its tabs; the project can also be chosen above the collection tree
- Drag tabs between panels of one project. A response stays behind when the other panel uses another environment
- Ctrl+1, Ctrl+2 and Ctrl+3 go to a panel, Alt+L puts request and response below each other or side by side

**Secrets and agents**
- Secret values are encrypted outside the collection folder and shown to agents, logs and exports as `{{name}}` only
- A list of allowed hosts per collection, and for each environment who may send with it
- Questions that show what an agent wants to change or send, and where it goes; "Approvals" lists what waits for you
- The app as an MCP server, external MCP servers in the app, and an AI chat with your own provider
- With several projects open an agent has to name the `project` of each call, and the `environment` when panels show different ones

**Monitor**
- A log of every request with sender, status and time; latency percentiles; dashboards; scheduled checks; reports
- Agent activity: every tool call, with undo until the app is closed

**Updates**
- The app looks for new versions here at start and asks before it installs one. Settings > About switches this off

## Known issues

- The exe is not signed: Windows SmartScreen warns at the first start
- Windows x64 only
- No scripts before or after a request, no gRPC, no mock server
- A panel needs 400 x 260 pixels. In a smaller window only the focused panel is shown
- Schedules run only while the app is open and shows their project
- After an update the exe keeps the file name it had, so a `-v0.3.0-` in the name can be out of date. Settings > About shows the real version
- What is not protected is listed under "Known limitations" in the README

## What to try

1. Import a collection you have (OpenAPI, Postman, cURL). Is anything missing that the import did not mention?
2. Add an environment with a secret, allow its host, and send. Look for the secret's value in Monitor, exports and answers of agents: it should appear nowhere.
3. Connect an MCP client and let it read, change and send a request. Are the questions clear, and is any missing or too many?
4. Split the window, open a second project in the new panel, or the same one with another environment. Close the app and start it again. Is everything where you left it?
5. Run a folder with captures and assertions, in the app and from the command line.
6. Leave it running for a day with a scheduled check. Watch memory and speed.

Please report what you find as an [issue](https://github.com/dungnt1312/DntRequest/issues), without tokens, passwords or internal addresses.
