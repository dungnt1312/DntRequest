DntRequest is a desktop API client for Windows for you and your AI agents. This is a **pre-release for testing**.
How to install it, check the download and connect an MCP client is in the [README](https://github.com/dungnt1312/DntRequest#readme).
If you run an older version, the app offers this one at its next start.

This version is about settings: every place where you set something was drawn anew, with fewer places to look and one kind of row everywhere.

**Read this first if you use the AI chat:** when you change its base URL to another server, the API key is now cleared and you enter the one for that server. Before, the key of the old server was sent to the new address. If you ever switched providers this way, consider replacing the old key.

## New

**One settings tab for a collection**
- It had two with the same name. Now "Settings" at the top of the menu of a collection opens one, with Environments, Access, Defaults, Hooks, Docs and General
- Environments: a variable has a type, Text, Secret or Command. The last row is always empty: type in it to add a variable
- "View as agent" shows what an AI agent can read of an environment
- Access: who can send, you, the AI chat, MCP agents and schedules, stands in one table with a column for each environment. Allowed hosts are below it
- Folders have the same tabs where they apply, and the settings of a request are in groups

**Settings of the app in groups**
- General, Agents, Network and About, in a window of one size
- Settings > Permissions is the one place for what agents may do in general: the permissions of MCP agents, what happens without asking you, and whether changes of the AI chat wait for "Apply"
- MCP is split into "MCP server" (agents that use this app) and "MCP connections" (servers the AI chat uses)

**Settings save themselves**
- "Saved" stands at the top when it is on disk, and an error when it is not. A value that cannot be used is not stored, and the reason is below its field
- Hooks and the forms for a certificate, an MCP server and its JSON list keep a button

## Changes you may notice

- Settings > Agent approvals is now part of Settings > Permissions, and Settings > MCP is "MCP server". "Write" is called "Change", "New value of a secret" is "Replace a secret", "Another server" is "Send to another server"
- "Folder settings" of a collection is gone: look under Defaults, Hooks, Docs, and Environments > All environments
- "Strict" keeps a Change or Delete you had set to Deny. Before, it could turn Deny into Ask
- No default and none of your settings has changed

## Fixed

- AI chat: a key typed while the base URL cannot be used is no longer stored for the old server. It waits for the corrected address
- A variable that could not be saved yet, such as a secret under 4 characters, was lost when you chose another environment. It now waits there while the tab is open, a dot shows where, and closing asks first
- A cookie value you had made visible could stay visible under another environment, as if it were the value there
- MCP server: an invalid port was replaced by the default without a word. It is now refused

## Known issues

- The exe is not signed: Windows SmartScreen warns at the first start
- Windows x64 only
- No gRPC, no mock server
- Do not keep a short value, such as a PIN of 4 digits, as a secret an agent works with: it can be found with a few guesses
- After an agent removes a secret, its value stays hidden until you close the app
- Undoing a delete in a folder with an order puts the item last
- The export for Postman does not write examples
- After an update the exe keeps the file name it had, so a `-v0.4.1-` in the name can be out of date. Settings > About shows the real version
- What is not protected is listed under "Known limitations" in the README

## What to try

1. Open the settings of a collection you know. Do you find everything you used before?
2. Add a variable of each type, and look at the environment with "View as agent".
3. Set who can send with each environment under Access. Is it clear what the table says?
4. Go through Settings > Permissions once. Is anything there not clear?
5. Make the window small, or split it. Is anything cut off?

Please report what you find as an [issue](https://github.com/dungnt1312/DntRequest/issues), without tokens, passwords or internal addresses.
