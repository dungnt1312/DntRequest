DntRequest is a desktop API client for Windows for you and your AI agents. This is a **pre-release for testing**.
How to install it, check the download and connect an MCP client is in the [README](https://github.com/dungnt1312/DntRequest#readme).
If you run 0.3.0 or 0.4.0, the app offers this version at its next start.

This version is about working with agents: they are stopped less often, and can do more of what you can do in the app.

**Read this first if you update:** what an agent does is now allowed by default where 0.4.0 waited for your yes. To get the old behaviour back, choose **Settings > Agent approvals > Strict**. See "Changes you may notice".

## New

**You decide where agents wait for you**
- Settings > Agent approvals has a switch, Allow or Ask, for each of these: captures, variables of hooks, panels and checks, command line runs, a new value of a secret, another server for a saved request, and hook scripts
- Two presets set all of them at once: "Relaxed" (the default) and "Strict"
- What was let through is listed under "Approvals" as "Allowed by setting" for a day. "Revoke" makes it wait for you from then on
- No agent can change these settings or approve anything

**Fewer interruptions**
- "Allow for this session" on a question about writing or deleting: no more questions of that kind in the project until you close the app
- The 60 seconds of a question start when you can see it. One you missed stands under "Approvals"; "Allow next time" lets exactly that call pass once, within a day
- An agent locked out after five guesses at a secret can still read, and is forgiven one guess every 10 minutes (none for a value under 8 characters). "Unlock agent tools" in Settings > MCP ends it at once
- A confirmed capture asks again only when its address, its place in the answer or its variable changes
- The AI chat works through up to 30 rounds of tool calls for one answer, 12 before

**40 tools for MCP agents and the AI chat, 29 before**
- Find and order: search a text in all requests and in the names of folders, put a folder in order, set folder colors, list the open projects
- Requests: copy one, read the rest of a long answer or a part of it
- Environments: make, copy and rename them, choose the default, set up to 100 variables with one call, remove variables. A copy has the names of the secrets, never their values
- Checks and dashboard: make a scheduled check and see its last result, rename and refresh a panel
- Examples: keep an answer from the log as an example, rename one
- Import: read a file from a collection folder, bring a collection up to date from a newer OpenAPI file, import a Postman environment with every value as a secret
- Log: one entry in full, page by page, with headers but without credentials, and requests counted over time

**Deleting is less final**
- Agents can delete response examples, panels and scheduled checks. These go to the trash for 30 days like requests, and an agent can list the trash and bring things back
- An environment has no trash, so you are always asked before an agent deletes one. A production environment only you can delete

**For test servers and hooks**
- An allowed host can get the mark "Agents may send secrets here without a certificate check", for a test server with a certificate of its own. Off by default
- "Show output to agents (secrets masked)" below a hook lets agents read what it printed. Off by default, and off again when the script changes

## Changes you may notice

- **Agent approvals are on Allow.** This also counts for what was waiting when you update, except hook scripts and blocked hosts. "Strict" makes everything wait again
- **MCP agents may write and delete.** Before, writing asked and deleting was refused. If you ever changed a setting of the MCP server, your permissions stay as they are
- **The AI chat applies its changes at once.** Before, they waited for "Apply". "Strict" brings that back
- **MCP agents may send without a question,** except to production environments, where they are refused as before. "Strict" does not change this: set "MCP agents" to Ask for an environment in the collection settings. An environment where you had chosen something keeps it
- **A hook script an agent wrote runs without your review.** Such a script can change a secret so that it is no longer recognised and hidden in an answer. Set "Hook scripts" to Ask if agents you do not fully trust write hooks. Scripts that came with a file always wait for you
- Not changed: secrets go only to hosts you allowed, agents never see their values, and guesses at a secret are counted

## Fixed

- Cookies: after a server had set a cookie, agents and schedules could not send to that server again until you allowed its host. A cookie now goes back to the server that set it; any other server still has to be an allowed host
- Captures: an ordinary value, such as the host of the API, was kept as a secret and then hidden everywhere. A value agents can read anyway is now kept as a visible variable, and the result says so
- Captures: a value under 4 characters, such as the id 42, made the request fail. It is now kept as a visible variable, with a note that it is too short to hide
- Saved requests that contain the value of a secret no longer count as a guess of the agent that sends them
- Answers packed with brotli were shown as binary
- A request with OAuth 2 was sent without a real token when you had not obtained one. Now nothing is sent, and the message says what to do
- A scheduled check deleted at the moment it was due was reported as failed
- When an agent rewrote params, headers or variables, their descriptions were lost
- Panels and scheduled checks kept the old name of a renamed environment and could not run any more

## Known issues

- The exe is not signed: Windows SmartScreen warns at the first start
- Windows x64 only
- No gRPC, no mock server
- Do not keep a short value, such as a PIN of 4 digits, as a secret an agent works with: it can be found with a few guesses
- A variable that is a secret already does not take a captured value under 4 characters: that capture fails, and the secret stays as it was
- After an agent removes a secret, its value stays hidden until you close the app
- Undoing a delete in a folder with an order puts the item last
- The export for Postman does not write examples
- After an update the exe keeps the file name it had, so a `-v0.4.0-` in the name can be out of date. Settings > About shows the real version
- What is not protected is listed under "Known limitations" in the README

## What to try

1. Let an agent build a small collection: requests in folders with colors, an environment, a scheduled check. Where did it still stop, and was that right?
2. Look at "Approvals" afterwards. Is it clear what was allowed by the setting? Revoke one and let the agent try again.
3. Choose "Strict" and repeat a step. Are the questions readable?
4. Run a folder where one request creates something and the next one uses its id.
5. Let an agent delete a panel or an example, and bring it back.
6. Let an agent update a collection from a newer OpenAPI file. Is the list of what changed right?

Please report what you find as an [issue](https://github.com/dungnt1312/DntRequest/issues), without tokens, passwords or internal addresses.
