# Roadmap

## v0.2 — a safe API gateway for people and agents

| # | Phase | Status |
| --- | --- | --- |
| 01 | UX foundation: theme, English strings, layout, toasts, tree, tabs, quick open | done |
| 02 | Editing experience: tables, variable chips, URL preview, docs, drafts | done |
| 03 | Request power: multipart / binary, cookies, request settings, folder settings, certificates | done |
| 03a | Collection vault: environments per collection, secrets, caller policy, allow-list, send gateway | done |
| 04 | Response power: tree, JSONPath filter, previews, timing, examples, diff | done |
| 05 | Automation: captures, assertions, runs, reports, command line | done |
| 05a | Monitor: log, charts, dashboards, schedules, reports | done |
| 06 | AI chat: streaming, tool cards, review, undo, mentions | done |
| 07 | MCP: server manager, tool switches, permissions of the own server | done |
| 08 | Interop, protocols: OpenAPI, export, code, GraphQL, event streams, WebSocket, OAuth 2, updater | done, except the release |
| 09 | Panels: several projects and environments side by side, agents that name theirs, minimal toolbars, narrow windows | done |
| 10 | Profiles: several data folders, a window for each | done |
| 11 | Command secrets and hooks | done |

Releases and the source (MIT) are in the public repository `dungnt1312/DntRequest`; `scripts/release.ps1` makes them.

## Waiting for the owner's word

These work as described and are stand-ins until confirmed:

- The command line does not overwrite a secret that has a value without `--allow-overwrite-secrets`.
- "Stop" in the chat ends the run its turn started.
- Hidden files: never for agents; for the user after picking the file in this session, with a question each time.
- Agents, schedules and the command line send files of the request's own collection folder only.
- Git marks are on, with every program a repository could name switched off.
- OAuth 2 token requests appear in the request log.
- Agents may use a client certificate only when it is ticked in Settings > Certificates.
- Schedules are denied in production.

## Later

- Moving settings and Run tabs between panels; copying a request into another project.
- Light theme review, gRPC, a background service for schedules, a public suffix list for cookies.
