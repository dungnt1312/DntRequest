DntRequest is a desktop API client for Windows for you and your AI agents. This is a **pre-release for testing**.
How to install it, check the download and connect an MCP client is in the [README](https://github.com/dungnt1312/DntRequest#readme).
If you run 0.3.0, the app offers this version at its next start.

## New

**Hooks: scripts before and after a request**
- The tab "Hooks" of a request, a folder or a collection holds two scripts in JavaScript: "Before request" and "After response"
- A script can read variables, set headers, print with `console.log`, send another saved request of its collection (`send`), keep a value as a secret (`vars.set`), fetch a secret again (`vars.refresh`) and send the request once more (`retry`)
- A script that came with a file or was written by an agent waits under "Approvals" until you approved exactly its text; the first value a script wants to keep waits too
- The tab "Hooks" of a response shows what each script did; Monitor lists the requests a script sent
- Runs on a schedule or from the command line work with hooks. Exit code 3 means that something waits for you

**Secrets from a command**
- A secret variable can come from a program of yours that prints the value, for example a script that fetches a token: Collection settings, source "Command"

**Profiles**
- Keep work and private projects apart: each profile has its own collections, settings, secrets, log and MCP server, and a window of its own. Settings > Profiles

**Requests and collections**
- Path variables: `/users/:id` has a row below the query params
- "Save as example" keeps a response with its request; secrets are saved as names
- Folders and collections can have a description in Markdown: folder settings, "Docs"
- A Postman import keeps the order of the file, descriptions, path variables and saved responses. Its scripts are kept as notes and never run

**Agents**
- An agent can write many requests in one call or import a collection from text. One question shows the whole batch; it is written as a whole or not at all
- An agent can read hooks and propose one, which then waits for you. It cannot approve one
- An agent can no longer find out a short secret by sending it in pieces: such a request is refused and counted, and after five the agent's tools are locked until you unlock them

## Changes you may notice

- A saved request whose URL has a segment that really starts with a colon (`/:name`) now needs a value for it, or the colon written as `%3A`
- An agent that sends a request with hooks sees what they did only up to the first hook that may have read a secret or sent something
- The menu entry of a collection is now "Shared settings and docs"

## Known issues

- The exe is not signed: Windows SmartScreen warns at the first start
- Windows x64 only
- No gRPC, no mock server
- A hook you approved can read every variable of its request. Read a script that compares a secret with something an agent can write twice
- Undoing a delete in a folder with an order puts the item last
- The export for Postman does not write examples
- After an update the exe keeps the file name it had, so a `-v0.3.0-` in the name can be out of date. Settings > About shows the real version
- What is not protected is listed under "Known limitations" in the README

## What to try

1. Write a "Before request" hook that sets a header, and an "After response" hook that prints a field. Is the tab "Hooks" of the response clear?
2. Let a hook log in with another request (`send`) and keep the session (`vars.set`). Is it clear what waits under "Approvals", and why?
3. Make a secret that comes from a command, and send with it.
4. Import a Postman collection with folders, descriptions, path variables and saved responses. Is anything missing that the import did not mention?
5. Let an agent write ten requests in one call. Is the question readable?
6. Make a second profile and open both windows.

Please report what you find as an [issue](https://github.com/dungnt1312/DntRequest/issues), without tokens, passwords or internal addresses.
