DntRequest is a desktop API client for Windows for you and your AI agents. This is a **pre-release for testing**.
How to install it, check the download and connect an MCP client is in the [README](https://github.com/dungnt1312/DntRequest#readme).
If you run an older version, the app offers this one at its next start.

This version is about not losing anything: your secrets can be backed up, saved files survive a power cut, and a crash leaves a trace. DntRequest is also **open source** now, under the MIT licence.

## New

**Back up your secrets**
- Until now your secrets could only be read by your Windows user on this computer. Windows installed again or a new computer meant that they were gone
- Settings > Storage > "Back up secrets" writes the secrets of the open project into one file with a password. "Restore secrets" brings them back
- In the file: secret values, OAuth 2 sign-ins, secret commands, allowed hosts, which environments are production, and who can send
- Not in the file: what you approved, hosts whose certificate is not checked, cookies, the key of the AI provider, MCP connections and client certificates. The collections are files of their own: copy their folders too
- Before anything is restored you see what comes back and into which folder. Only what is missing is filled in, and nobody may send more than before in an environment you already have
- A restored command does not run until you look at it in the collection settings and save it
- **Nobody can open the file without its password, and it is not stored anywhere**
- No agent can make, open or send a backup

**Error log**
- Errors and crashes of the app are written to `logs\app.log` in the data folder, with time and place and without your data: no value, address or message that could quote one
- Settings > About > "Error log" opens the folder. After a crash the next start says so once
- It stays on your computer. Please attach it when you report a crash

**Open source**
- The source is in this repository, with each version as one commit. How to compile it is in the README

## Fixed

- A power cut while the app was saving could leave an empty file, also of the secrets. What is saved is now on the disk before the old file goes
- A settings file that was damaged, or locked by another program for a moment, counted as "no settings": the defaults took its place without a word, also for what MCP agents may do. Now the app goes on with the last good copy, keeps the damaged file for 30 days and tells you. Without a copy MCP agents may do nothing until you allow it
- What Approvals had noted was lost when its file could not be read for a moment

## Changes you may notice

- A settings file you delete comes back from its copy. To start anew delete both, for example `ui-prefs.json` and `ui-prefs.last-good.json`
- None of your settings has changed

## Known issues

- The exe is not signed: Windows SmartScreen warns at the first start
- Updates are not signed either: they are as trustworthy as the GitHub account they come from
- Windows x64 only
- No gRPC, no mock server
- A backup holds the secrets of one project. With several projects make one for each
- A backup does not fit a collection whose folder you moved or renamed outside the app on the same computer
- A crash that Windows ends at once, for example because of damaged memory, leaves no line in the error log
- Do not keep a short value, such as a PIN of 4 digits, as a secret an agent works with: it can be found with a few guesses
- After an update the exe keeps the file name it had, so a `-v0.5.0-` in the name can be out of date. Settings > About shows the real version
- What is not protected is listed under "Known limitations" in the README

## What to try

1. Make a backup of your secrets and keep it somewhere else. Is it clear what is in it and what is not?
2. If you have a second computer: copy a collection folder there and restore the backup. This has not been tried on a real second computer yet.
3. Look into the error log after a few days. Is there anything in it you would not want to send to somebody?

Please report what you find as an [issue](https://github.com/dungnt1312/DntRequest/issues), without tokens, passwords or internal addresses.
