# DntRequest — system architecture

Two crates. `req-core` has every rule and is tested without a window; `req-app` is the GPUI shell.

```
crates/req-core
  request_model, item_path            request file shape; the one gate for paths inside the workspace
  workspace_store, environment_store  folders / *.req.json / environments/*.env.json; change_counter()
  variable_substitution               {{name}} → value, unknown names reported, token positions
  key_value_text, json_body_text      bulk edit / paste parsing; JSON check and format with variables
  resolved_url_preview                URL preview filled from non-secret variables only
  draft_store (+ draft_auth_seal), sample_collection   unsaved tabs on disk; the welcome screen's example
  save_destination                    folders to save in, first choice, suggested and taken names, the copy of "Save as"
  fuzzy_match, request_search_index   quick-open ranking and index; workspace_search = find in files
  folder_settings                     folder.json / shared part of collection.json; what a request inherits, and `docs`
  workspace_order                     order.json: the manual order of a folder, new items last
  url_path_variables                  `/:name` segments of a URL, their rows and their values in the URL
  request_settings                    timeout, redirects, TLS, proxy, HTTP version, cookies of one request
  http_request_sender (+ resolve, response_data, url_query_codec)   RequestDoc + variables → HTTP → ResponseData
  http_client_cache, http_transfer, http_redirect_rules   one client per connection setting; deadline and cancel
  request_payload, request_file_access   bytes / file / multipart bodies, streamed; which files may be sent
  host_certificates                   client certificates and private authorities per host
  cookie_jar_store, cookie_jar_rules, cookie_session, cookie_date   encrypted jar per environment, RFC 6265 rules
  response_body_reader, content_encoding   large bodies on disk; gzip and brotli, the only encodings asked for
  sent_echo, set_cookie_header   the owner's "Sent" view
  response_charset, response_body_analysis, response_filter, json_tree_rows, response_text_lines, hex_dump,
  html_text_preview, response_history_diff, response_markdown_snippet   models of the response views
  response_examples_store             `<name>.examples/<label>.json` with note; list, rename, delete
  response_example_masking            what an example may keep: declared secrets, and credentials known by the name of their field or header
  postman_example_import              saved responses of a Postman collection as examples, written last, when the vault has its secrets
  curl_command*, postman_collection_*, postman_environment_import, postman_variables_import   importers; cURL and Postman export
  openapi_*                           OpenAPI / Swagger → plan (added / changed / removed) → collection; state for the next import
  insomnia_import, har_import, bruno_*, http_file_import   other importers, each with a list of what it skipped
  code_snippet*, curl_arguments       "Copy as code": seven languages from the masked request, one quoting function each
  api_tool_save_requests, action_summary_batch   many requests in one call; one question with all of them
  api_tool_import_collection, import_text_plan, action_summary_import   an agent's import: tried in an empty workspace, then the same changes as any write
  import_source, openapi_update_plan, action_summary_openapi_update   an import from a file of a collection folder; a collection brought up to date from a newer OpenAPI file
  api_tool_save_environment, api_tool_delete_entry, api_tool_scheduled_checks   environments, checks, and deleting what is no item of the tree, for agents
  workspace_trash_entries             examples, panels and checks an agent deleted, in the same `.trash` as requests and folders
  environment_{change,rename,use,moves}   an environment gets another name, becomes the default or goes, with what uses it; open panels follow
  graphql_body, graphql_schema        GraphQL as a JSON POST; introspection and the field outline
  sse_parser, event_stream_log        event streams read live; what is kept and what is logged
  websocket_{request,session,messages}   `<name>.ws.json`; a connection opened by the send gateway
  oauth2_{settings,flow,redirect_listener}   endpoints and tokens in the vault; PKCE, loopback redirect
  oauth2_run_token, oauth2_token_log  no send without a token, renewing an expired one inside a run; the log row of every token request
  git_status_markers                  modified / new marks from `git status`, read only, no program of the repository runs
  git_repository_check                which repositories git is run in at all
  git_repository_location             where the repository of a workspace is, found without following links or network paths
  git_repository_trust                the user's "Trust this repository" for one outside the workspace folder
  git_hint_dismissal                  the "Git marks are off" row put away, per workspace folder and repository
  folder_colors                       colours of folders in the tree (`folder-colors.json` in the data folder), following renames and moves; the names of the colours, for the app and the tools
  import_size_limits                  how much a file to import may stand for
  dashboard_panel_{store,extract}, scheduled_check_store   panel and check files in <collection>/dashboards
  response_value_{rule,reading,store,series}   value panels: which number, reading it at logging, tables, buckets
  value_panel_approvals               which value panels the user said yes to
  request_destination                 where a request goes with each environment; the part of a yes that covers the address
  schedule_runner, schedule_worker, schedule_job   one thread that runs due panels and checks through the gateway
  schedule_approvals, schedule_fingerprint   what the user said yes to; anything else stays paused
  dynamic_values                      {{$uuid}} and friends, made once per send
  request_captures, response_values, captured_values   rules that keep a value of an answer; remembering what to hide
  readable_captured_value             which captured value is no secret, since agents can read it already
  capture_approvals                   which captures the user said yes to
  approvals_inbox (+ _captures, _runs)   everything that waits for the user as one list; confirm, dismiss
  agent_approval_settings, agent_approval_defaults   Settings > Permissions (DPAPI file of the profile); whether it lets a place through that has no yes
  approvals_let_through               the rows "Allowed by setting", their notes in the activity log, "Revoke"
  approvals_batch_review              "Review all": the rows, which start ticked, the yes to the ticked ones
  waiting_records, waiting_reason     what agents did to a capture or panel since the user's yes; why it waits, from that alone
  approvals_inbox_hosts               what the user reads about a blocked host, and the yes to it
  approvals_inbox_records             refused runs, blocked hosts, unanswered questions: what the list would forget
  one_time_pass, question_fingerprint a question nobody answered, "Allow next time", and what that yes is bound to
  request_assertions                  checks of an answer on what may be shown
  send_gateway_automation             captures before the record is masked, assertions after
  collection_run_{plan,approval}, collection_runner, run_scope   a folder sent in order, one question per run
  run_report, run_report_export       masked result in <app data>/runs, JSON and JUnit
  command_line_run                    `ReqStudio.exe run ...`
  name_match                          the one rule for comparing collection / environment names
  project_ref                         compares project folders; the project a question names
  agent_environment_choice            the one place that decides the environment of an agent's call
  monitor_report_{export,summary}     CSV / Markdown / HTML reports from the log
  request_log_project_migration       gives a log from before projects were recorded its `project` columns
  request_history_import, request_from_log   old history.jsonl into the log; a request from a log row
  api_tool_registry, api_tool_*       the 40 tools, one source for the chat and the MCP server
  api_tool_row_lists, api_tool_request_copy, api_tool_order_items   rows an agent rewrites (what it leaves out stays), `copy_from`, `order_items`
  api_tool_example_source             where a response example of an agent comes from: a row of the log, or an example with another name
  dashboard_panel_rename              another name for a panel: the user's yes and its points go along
  api_tool_refresh_panel              `refresh_panel`: a panel now, as a send of the agent
  workspace_search_for_agents, api_tool_list_projects   `search_requests` over masked requests; the open projects by the names MCP takes
  send_gateway                        the one way to send; send_gateway_attempt runs its steps: send_gateway_policy (may this
                                      caller send, the prompt), send_gateway_guard (variables, what travels along, allowed
                                      hosts), send_gateway_commands (values of command secrets), send_gateway_transfer (`exchange`:
                                      the wire; `receive`: cookies, captures, record, assertions)
  command_secret, command_secret_*    a variable whose value a command prints: definition and errors, `_program` (which file runs, pinned
                                      files), `_runner` (one run), `_cache` (values in memory, one run for all who wait), `_store` (vault)
  request_hooks, hook_chain, hook_approvals   scripts in request and folder files, which of them run around a request, and the user's yes to their text (vault)
  send_gateway_hooks, hook_gateway_host, hook_run_note, hook_request_record   run them in a send, check the result again, note what they did
  hook_engine*, hook_api_*, hook_secret_reads   one script in QuickJS on a thread of its own: limits, API, which secrets it got at
  hook_inner_send, hook_send_choice, hook_variable_writes, hook_send_budget   `send` and `vars.set` of a script, which request it means, and what all hooks of one send may do together
  approved_run_request   one request of an approved job, read and hashed together, and compared again before a hook sends it
  hook_made_values, secret_mask_digests   what hooks made, kept in the vault to hide it; how a signature is found in a text by its first 8 bytes
   hook_write_approvals, secret_variable_store   which variables a script may write (vault, inbox); the one way a capture or a hook stores a secret
   hook_output_for_agents, request_log_for_agents, run_report_for_agents, api_tool_hooks   what an agent reads of hooks after a send, in the log and in a run; how it reads and writes them in files
   postman_script_notes   scripts of a Postman collection as text that never runs (`Hooks::imported`)
   hook_review, hook_editor_state, script_review_text   what waits, what a save approves, script text with invisible letters shown
  send_target, send_log, send_record*, secret_mask*, egress_guard, caller_policy   parts of those steps
  send_question_details               what the prompt shows: real destination, names of secrets and cookies, files, proxy
  agent_tool_gate, secret_guess_guard the one way in and out of every agent tool call; secret_guess_hits counts the hits and what time forgives; secret_argument_place names the argument of a refused one
  agent_response_store                the last 20 answers per project for `read_response_body`, masked, in memory
  mcp_session_allow                   "Allow for this session", in memory
  variable_edit                       one row of `set_environment_variable` or `set_variables`, by the same rules
  response_credential_headers         hides Set-Cookie and similar values
  collection_settings, collection_environment_store, collection_variable_write
  trusted_collection_store, trusted_collection_binding, secret_vault   what the workspace may not decide
  vault_process_lock                  one writer at a time, also between the app and the command line
  environment_migration               old workspace environments -> per collection
  request_log_*                       SQLite request log and statistics (`request_log_latency`: percentiles). `blocked`, `denied`
                                      and `cancelled` (stopped by the user) count neither as errors nor in any duration
  mcp_client*, mcp_client_hub, mcp_hub_tools   external MCP servers (stdio, Streamable HTTP) → tools mcp__<server>__<tool>
  mcp_server_config_store, mcp_server_list_import, mcp_stderr_log, mcp_tool_form   per-server switches, pasted configs, stderr tail, "Try tool" form
  mcp_server, mcp_server_http, mcp_http_connection   the app's own tools over MCP on 127.0.0.1
  mcp_call_target                     the open project a call works in, and what its panels say about environments
  mcp_client_sessions                 what each client calls itself in `initialize`, kept per session
  agent_call_trail                    who says to call, the user's answers and the log rows of one tool call
  agent_call_recorder, agent_activity_text   runs a tool call and writes its activity row; names and counts only
  action_summary, action_summary_*    what a write or delete changes, in masked words: request, rows, folder, panel, variable, delete
  address_change, action_summary_addresses   which requests a change sends to another server: whether to ask, and the words
  agent_written_addresses             hosts an agent wrote or tried, for "Allow secrets to go to this host?"
  shown_text                          the one cleaning of text for questions, rows and the activity log; look-alike hosts
  action_plan                         the same for a call that has not run yet; variable_address_use, request_address help it
  agent_activity_log                  the table `agent_activity`: insert, filter, count, clear
  mcp_tool_permissions, mcp_action_question, mcp_call_log   Read / Write / Send / Delete groups, "Ask" questions, last 50 calls
  llm_chat_protocol, llm_chat_agent_loop, llm_provider_settings   OpenAI-compatible chat with tool calls
  llm_chat_stream, llm_chat_transport   SSE assembly; one cancellable call with non-streaming fallback
  chat_write_session, chat_staging_workspace, chat_change*   journal, review, apply / discard / undo
  chat_outbound_redaction, chat_context_attach   masking of everything sent; @ mentions
  chat_history_library, chat_preferences   rename / search / export; review switch
  app_update_{source,state,http,check}   allowed addresses; whether to ask; HTTP clients with limits; the newest release
  app_update_{download,exe_file,exe_version,install}   checksum and exe; `.new` held open; version resource; swap, roll-back
  app_update_turn                     one process at a time replaces the exe
  data_root                           the data folder of the process, decided once; the only file that knows the app's folders
  start_arguments                     `--profile`, `--data-dir`, `run`: which data folder a start gets
  profile_{registry,store}            the list in profiles.json: checked as untrusted input; changed under a named mutex
  profile_{name,removal,instance}     cleaning and comparing names, slugs; deleting; names of locks, "is it open"
  named_mutex                         taking turns, and being there, between processes
  vault_readability                   whether the secrets of a folder can be decrypted here
  secret_backup, secret_backup_{contents,file,plan,row,restore}   Settings > Storage: what goes into a backup; its format; what a restore fills in; the restore
  chat_history_store, agent_*_store, windows_dpapi_secret   kept from the base

crates/req-app
  app_root*, app_header*, app_shortcuts  window layout: header · tree | editor + response | chat
  command_line                           `run` arguments, before the single-instance lock and any window
  profiles/                              profile_start (first thing in `main`), profile_windows (finding windows, to the front), profile_taskbar,
                                         profile_chooser (window for an unknown name), profiles_state (global: list, open ones; looks every 2 s),
                                         profile_menu (header chip), dialogs, profile_actions, profile_shortcut, mcp_port_holder
  app_update_other_windows               no update while other windows run the same exe
  send_question_{queue,wait,rows,run_rows,keys,key_guard,prompt}   the one question prompt: sends, schedules, agent actions
  action_summary_view                    draws an agent's change: prompt, chat cards, activity drawer
  request_log_global                     the request log handed to every send
  app_commands/                          the one command table (id, title, category, default keys);
                                         bindings, tooltips, menu hints, palette, cheat sheet read it
  quick_open/, cheat_sheet/              overlays: fuzzy requests / commands / environments; shortcuts
  app_root_editor_panels, editor_panels  one `Workbench` per panel; following it, switching its project (a new Workbench each time)
  saved_editor_panels, app_root_workspaces   panels in the prefs, the focused one repeated in the old fields; recent projects
  app_root_panel_tree_view, app_root_panel_split_and_close   draws the splits and dividers, or chips with one panel; making and closing a panel
  panel_area_fit                         what has room: all panels or one, one more panel, the tree, the parts of the context bar
  app_root_tree_drawer                   the collection tree beside the editor, or over it in a small window
  app_root_tab_moves, panel_drop_areas   moving a tab to a panel or a new one: rules, order of the steps; where a dragged tab would go
  project_picker_menu                    project picker of sidebar and panel
  open_projects                          one spelling per project folder in a run; which projects are open, and `sync`, which starts and stops what runs per project
  app_root_agent_alerts                  toasts about agents, once for the app: a secret's value in a call ("Unlock" for that project), a yes that no longer counted
  workbench/                             tabs, editor, response, modals, change watcher
    tab_strip, tab_menu, tab_lifecycle   reorder, menu, preview tab; draft_persistence keeps edits
    tab_transfer                         a tab taken out of one panel and built again in another; which response goes along
    save_request_dialog/                 "Save request" / "Save as": name and folder; rows and keys are those of tree_panel
    request_line, split_layout           URL bar + preview (request_more_menu in a narrow panel); request | response divider (Alt+L) and the
                                         width of both parts, which toolbars fit themselves to; request_choice_row = kinds of auth and body
    key_value_table/, variables/         tables (keys, bulk edit, path variables); chips, hover card, autocomplete
    response_state, response_panel/      one entity per tab: status_bar, tab_row with its view_controls, filter,
                                         history diff, examples (work runs in the background)
    collection_settings_tab/             environments, variables, agent preview, policy, hosts
    folder_settings_tab/                 what a folder hands down; inherited_view shows it in a request
    websocket_tab/, graphql_section, oauth2_panel/   WebSocket tab; GraphQL body; OAuth 2 in the Auth section
    file_bodies_section, multipart_rows, request_settings_section   file bodies, Settings section
    rule_rows, rules_sections            Captures and Assertions sections, "skip" / "only if" in runs
    wrapped_row                          a row of captures, assertions or multipart in several lines, for a narrow panel
    run_tab/, run_tabs                   Run tab: plan, options, live results, stored answers, export
    panel_context_bar                    under the tabs: project, place of the tab, environment
    environment_picker, settings_tabs    selection per collection; startup_migration moves old files
    tree_panel/                          own entity (filter, keys, rename, menu, drag-and-drop);
                                         reports `TreeEvent`, loads the tree off the UI thread
  monitor_view/, app_root_monitor        Monitor (Ctrl+M): Overview (tiles, chart, checks, table,
                                         drawer, export) and dashboard/ (panel grid and editor)
  approvals_view/, app_root_approvals    Approvals (Ctrl+Shift+M): the list, its rows, the captures to read first, "Review all" (batch_review, batch_keys); one `ProjectInbox` per open project
  schedule_service                       one `ScheduleRunner` per open project (`schedule_project_runners`); check toasts and the header dot
  request_log_service                    the one `RequestLog` (GPUI global), retention
  chat_sidebar/                          chat panel; chat_tool_runner = registry + MCP hub
  mcp_runtime                            GPUI global: MCP hub, the app's MCP server, the open projects (told by app_root_agent_projects)
  settings_view/                         one file per section; settings_section (names, groups), settings_frame (window), self_saving_field
  mcp_manager_view/                      Settings > MCP server (own server, locked tools, recent calls) and > MCP connections (external servers)
  ui/, design_tokens, shell/             primitives from the base, Lucide icons, toasts, menus (ui_context_menu), quiet toolbars (ui_toolbar, ui_tab_overflow), lists that stay in the window (ui_popup)
```

## Data flow

```
tree click ─► TreeEvent ─► Workbench::open_request ─► RequestTab (inputs) ─ Ctrl+S ─► workspace_store
                                              │ Ctrl+Enter
                                              ▼
     send_gateway::send_saved (background, Caller::User) ─► Sent | Blocked | Denied | Failed ─► response view
AI chat turn ─► run_chat_turn ─► ChatToolRunner ─► api_tool_registry ─► workspace_store / send_gateway
                                               └─► McpHub ─► external MCP servers
outside agent ─► POST 127.0.0.1:<port>/mcp ─► mcp_call_target (project) ─► api_tool_registry (same tools)
any write in req-core ─► change_counter() ─► Workbench timer (500 ms) reloads tree and clean tabs
```

## Chat changes

- Every request to the provider is masked with all secrets of the open projects (`chat_outbound_redaction`, `chat_composer_projects`),
  before old tool results are shortened; if a vault cannot be read, nothing is sent. The saved chat is masked the same way
  (`masked_for_disk`; those of earlier versions once at start-up, with the secrets of every vault: `chat_history_cleaning`), and the saved chat names its project.
- A conversation belongs to a project from its first question on (`chat_project`); before that it follows the focused panel, and what was
  attached is dropped when that is another project. Typed text stays in the composer.
- **Whose secrets are hidden** (`chat_composer_projects`): those of the chat's project, of every project a panel shows, and of every project that was open while the
  composer held text or an attachment, also if it was closed since. This holds for all a turn sends: question, attachments, history, tool results and system prompt. The question is kept masked.
  If the secrets of one of them cannot be read, nothing is sent. Pictures are not text and are not masked.
- Names from files (collection, environment, variables, open request) stand in the system prompt as quoted strings on one line (`chat_prompt_notes`).
  Each turn takes environment and open request once from one panel: the focused one if it shows the project, else the first that does. Without such
  a panel nothing is sent, applied, undone, opened or exported. A response of another project is refused (`response_text`), since its secrets would not be hidden.
- Tool cards draw the `ActionSummary` kept in the journal entry, the same as the question of an MCP agent.
- Write tools are journalled per tool call. With review on (off by default) they run on a throw-away copy
  of the workspace's files under `<app data>/chat-staging`, so later tools of the turn see them;
  the real files change on "Apply". Environment variables are staged as an operation in memory (`staged_environments`), and the later calls
  of the chat see them on top of the stored environment (loosened on the owner's request, 2026-12-30): "set variable, then send" works in one turn. The send goes through
  the gateway with the real policy, allowed hosts and masking; a secret that is stored already, with a value or empty, gets no other one before "Apply". `set_variables` follows the same rules, each call as a whole. No cookie is kept for an environment that is only staged.
  A collection that is only staged can be sent from, one request at a time, but has no rights: no allowed host, no approval, no file. Delete asks the user and is then done at once; restore is done at once.
- The user's decision is written into that tool result (`"review"`), which is how the model learns
  that a change was applied, discarded or undone.
- Undo / apply refuse to overwrite a file changed since. The journal lives in memory only (it holds
  environment snapshots): no undo after a restart or in a reopened chat.
- Writes of MCP agents go into a second journal of the same kind (`McpRuntime::journal`), each call as a turn of its own, the
  newest 50. It serves "Undo" in Monitor > Agent activity.

## Request log

`request_log_service` opens `monitor.sqlite` once, flushes it on quit and prunes it at start-up and
hourly (Settings > Storage). `send_gateway` writes one row per send of every caller; WebSockets and OAuth 2 token
requests write their own. A token request's row holds caller, host and status, nothing of what was sent or
answered, not even its size or path. Monitor reads in the background
every 2 s; while the table is scrolled down its rows are not re-read. Tiles, charts and "By request" use the
range and the table's filters; "Top failing requests" the range only, as it is a way into the table.

Value panels (`response_value_*`) use two more tables, made in an existing file when it is opened:

- `value_metric (id, project, request, environment, source, path, backfilled)`: what is collected. Panels that differ in
  title, aggregation, bucket or unit share one; another path or environment is another metric.
- `value_reading (metric, log_id, at_ms, y, hidden)`: one row per metric and log row; `y` is NULL when the
  answer had no number or it was hidden. Never a text.

`send_gateway_transfer` reads the values right after the answer was masked, when the `SecretSet` of the send is
complete; they travel in the record (never serialized) and `request_log_writer` writes them in the transaction of the log
row. A trigger on `request_log` deletes them with the row, so age, size and "Clear log" need no code of their own.
The first look at a panel (card, tool or report) reads up to 2000 stored bodies of its project once (`backfill`).

### Project of a row

Rows of `request_log`, `agent_activity`, `metric_sample` and `value_metric` have a `project` (`ProjectKey`, the folder in lower case),
since two projects may have equal names inside. It comes from the workspace of the send or tool call.

- **Old rows** have none: `NULL` in the first two tables, `''` in the others. `request_log_project_migration` adds the columns when the file is opened, in one transaction
  that looks again once it has the lock (the command line may open the same file). `value_metric` is made anew, since what is unique changes; its ids are copied.
- **The user** sees rows without a project under every project, marked "from before projects were recorded" (`LogFilter::of_user`). Old points become
  those of the first project whose dashboard or schedule asks for them, so its chart goes on. Values of old metrics are shown to the user in every project with that panel and stay without one. Rows of `history.jsonl` have no project either.
- **Agents** never see them: `query_request_log` and `request_stats` always filter by the project of the call (`project` and `with_unassigned` are not read from
  arguments, and the path is not in the answer), `read_panel_data` takes over no old points and leaves the values of old metrics out (`panel_series`; the user's is `panel_series_of_user`), and `backfill` leaves rows without a project out.
- **Speed:** `project` lies behind the bodies in a row, so a filter by it always reads the index `request_log_stats_by_project` (`INDEXED BY` in `where_clause`), and
  `query` picks the ids there first. Tests check the query plans.
- **Monitor** starts with the project of the panel it was opened from and stays on what its picker says; "All projects" shows the whole log. What is done from a row
  (send again, open, undo) happens in the row's project and only while that is open.

## Agent activity

A tool call goes through `agent_call_recorder::recorded`: from `mcp_server::call_tool` (also when the permissions refuse
it) and from `ChatWriteSession` (the app's tools and those of external servers). It writes one row to `agent_activity` in `monitor.sqlite`;
the table is made in an existing file when it is opened.

- **Row:** time, duration, `chat` / `mcp`, client name, short session id, change journal and turn, tool, group, target, item path,
  outcome (`done`, `proposed`, `refused`, `failed`), reason of a refusal, the user's answer if asked, summary, request log id, run id.
- **What it holds:** the summary of a write or delete is the one the user was or would be shown (`action_summary`), without its
  details: names of headers, params and fields, addresses, old and new value of visible variables, at most 1200 characters. It stays when
  the user said no or the target had changed. The target is made from the arguments that are names, at most 200 characters.
  Values of headers, bodies and fields and arguments of external tools are never kept. All is masked with the secrets as they were before and after the call. Error texts
  are not kept. A call that held a secret's value, or was made while the secrets could not be read, has no target.
- **Calls without a project:** an MCP call that names no open project, or not which of several, is refused before there is a project to work in.
  `record_without_project` writes a row with `project` NULL, outcome `refused`, reason `project` and the tool's name from the registry. Nothing in it comes
  from the agent, also not the client's name: without a project there are no secrets to look for in it. A missing or unknown `environment` has reason
  `environment` and keeps its project. The user sees rows without a project under every project and under "All projects".
- **Links:** the writer thread puts the id of each logged send into the `SentRows` of the call; the activity row is queued
  behind them on the same thread and stores the first. A run is found by its run id.
- **Asked, no answer:** the question functions return yes or no only; `note_timed_out` tells the recorder, on the thread that waits,
  that a no was a time-out.
- **Retention** is that of the request log; above the size limit both tables give the same share of their rows. "Clear log"
  leaves it alone unless the user ticks the box.
- **Undo** reuses the journals: a chat turn while its conversation is open and idle, an MCP write during this run of the app.
  No undo for sends, `clear_cookies`, tools of external servers, and anything from before a restart.
- For the user only: no tool, option or workspace file reads, writes or clears it; a test names the files that may. For the same
  reason `query_request_log` leaves out the client name of MCP rows.

## Editor panels

`AppRoot` holds `EditorPanels`: the panels, which one has the focus, and `EditorPanelLayout` (req-core), a tree of splits with the share of each part. One
panel = one `Workbench`: project, environments, tabs, tree, drafts, request / response split. A `Workbench` never changes its project; choosing another one in a
panel makes a new `Workbench` there.

**Focus never decides for someone who isn't looking.** It decides what the user sees and where the user's own next action goes. What runs unattended carries its
project and environment itself:

| What | Goes by |
| --- | --- |
| Send, captures, cookies, OAuth 2, WebSocket, Run tab | the panel they were started in, frozen at the start |
| Environment of a request | the panel's choice per collection; the collection's default only where no panel has shown it, and on the command line |
| Sidebar, quick open, search, save dialog, window title | the focused panel |
| Questions | project and environment inside the question; leaving a project denies its own only |
| Schedules, approvals, change watcher | every open project, one runner / inbox each |
| Request log, history, activity, value panels | column `project`; Monitor has a picker of its own |
| AI chat | the project of its first question; environment and open request from one panel that shows that project |
| MCP call | argument `project`, needed with several open; argument `environment`, needed when their panels disagree. Else refused, before anybody is asked; only `list_projects` does without `project` |
| Command line without `--workspace` | the one open project, else exit code 2 |
| Settings, AI provider, external MCP servers, theme, shortcuts | the app |

- **Room** (`panel_area_fit`, decided once per frame from the window size): a panel needs 400 x 320 px (`EDITOR_PANEL_MIN_W/H`), a single one may be smaller. A split that
  would not fit is refused. When the window gets too small for the layout, only the focused panel is drawn, under chips for all of them; the layout is kept and comes
  back with the room. The sidebar and the chat are never closed for the sake of panels. Only where less than 280 px would be left for the editor (440 for Monitor and
  Approvals) the tree is not drawn beside it: Ctrl+B, or a command that needs the tree, opens it over the editor (`app_root_tree_drawer`).
- **Request and response** (`workbench/split_layout`): stacked or side by side as chosen, as far as the panel allows. One too narrow for side by side shows them stacked,
  one lower than 420 px side by side; where neither fits, the request keeps its tabs and one row.
- **Context bar:** the breadcrumb gives way first, then the project's name. The environment and its PROD badge always have their room; a cut name is in the tooltip.
- **Moving a tab:** `AppRoot::move_tab`, within one project only. Its response goes along only when the new panel uses the environment it was sent with.
- **Limits:** a request may be open in several panels, a settings, Run or WebSocket tab in one per project, and only request tabs move. No tool opens, switches or lists panels.

## Profiles

One profile = one data folder = one process = one window. Nothing of two profiles is ever in one process.

```
%APPDATA%\ReqStudio\                      Default, as before profiles
%APPDATA%\ReqStudio\profiles.json         the list; made with the first other profile, removed with the last
%APPDATA%\ReqStudio\update-state.json     settings of the updater, shared by all profiles
%APPDATA%\ReqStudio-profiles\<id>\        every other profile
Documents\ReqStudio-profiles\<slug>\      its collections, unless its user opens another folder
```

- **Data folder:** `profile_start::decide` runs before anything is read; `DataRoot::fix` can be called once. Every store asks `app_paths::app_data_dir`. A test
  (`one_data_root`) fails when another file names the folders or the variables. Order: `--profile` / `--data-dir`, `REQ_STUDIO_DATA_DIR`, the profile used last
  (a window) or Default (`run`).
- **Collections** of other profiles are beside `Documents\ReqStudio`, not in it: a folder in a project is a collection, so Default and its agents would have seen them.
- **The list is untrusted.** Ids are `[a-z0-9]{12}`; the folder follows from the id, a path in the file means nothing; names are cleaned (no control or
  bidirectional characters, 40 characters). An invalid entry is not offered and not thrown away. A list that cannot be read is left alone: Default only, with a note.
- **Deleting** takes the lock of the profile (so it is closed and cannot open), refuses links on the way, renames the folder first and deletes then, so nothing is half deleted.
- **Locks** (`profile_instance`): names are made from the `%APPDATA%` in use, so tests with another one never meet the user's window. Default on the real folder keeps
  `Local\ReqStudio.SingleInstance`, so versions before profiles and this one exclude each other.
- **Windows** are found by window properties, not titles. A title counts only for versions that set none.
- **Names** reach titles, the taskbar and dialogs only cleaned; files, server names and arguments get the slug or the id.
- **Agents** have no tool, argument or answer about profiles (`one_data_root`, and the e2e check of `tools/list`).
- **Not a security boundary:** DPAPI protects all profiles for the same Windows user.
- **Updater:** no download and no swap while another window runs the same exe; `UpdateTurn` keeps two processes from doing it at once. Its other checks are unchanged.

## Files of the data folder

- **Writing:** `app_paths::write_file_atomic` flushes the temp file, then renames. Measured on an NVMe disk: 1.2 ms (median) for 5 KB and 1.5 ms for 200 KB, 0.7 ms of it for the
  flush, so drafts and window layout use it on the UI thread too. `write_file_atomic_unflushed` is for the second copy below and nothing else.
- **Settings that hold rights or work** (`ui-prefs`, `chat-preferences`, `mcp-servers`, `llm-settings`) go through `settings_file_recovery`. Each save also writes `<name>.last-good.json`; a good file that
  differs from its copy (edited by hand, power cut) renews it at the next load. Damaged: the copy takes its place and the file is kept as `<name>.damaged-<time>.json`, three at most and for 30 days, since it may hold
  an old token (`damaged_file_keeper`). Missing: the copy takes its place too, so **to reset settings delete both files**; the defaults count only when neither is there. No usable copy: the caller's `if_lost`, where
  every right is the most restrictive choice. Locked: five tries, then the copy if it is not older than the file, else `if_lost`; from then until a restart the file is neither saved nor read again, so what is in
  use cannot replace the real settings. One lock covers it all, so the first load repairs for every thread. `error_reports` looks for notices every two seconds and shows each as a toast. The command line only
  peeks: it repairs nothing and leaves telling the user to the app.
- **Error log** (`error_log`, `crash_record`, `crash_record_native`): `<data dir>/logs/app.log`, rotated once at 256 KB. Only `&'static str` contexts get in; of an error the I/O kind, the Windows or SQLite
  code or the place in the JSON, of a panic the text only when it is a literal. The whole error still goes to stderr. Places are `module+0xoffset`, because a stripped build without its PDB
  has no names: keep the PDB of a release to read them. The filter for crashes outside Rust allocates nothing and takes no lock. Not recorded: `abort` without a panic, a corrupted heap, failed security checks and a killed process, since Windows asks nobody
  then. `logs/closed-unexpectedly` is the mark for the one toast at the next start. The log starts after the single-instance lock, so the command line and `--self-check` never write it.

## Rules worth knowing

- **Paths:** every tool and store call goes through `ItemPath::parse` (no `..`, no absolute paths,
  no drive letters); `environments/` is reserved.
- **URL and params:** the file's `url` has no query string; a query typed in the URL box moves to
  the params table on send / save, so nothing is sent twice.
- **Panels in the prefs:** `SavedEditorPanels`: layout, focused panel, and per panel its `EditorPanelId`, project, tabs and environments; an id is never used again.
  Prefs of an older version become one panel; the flat fields go on naming the focused panel for the command line and older versions.
- **Drafts:** each entry names its panel, and a panel replaces only its own (`draft_panel_entries`). Entries of no open panel, such as those
  of an older version, go to the first panel that opens the project. Dirty tabs are written to `<app data>/drafts/<workspace hash>.json` shortly after
  each change and on quit, so quitting does not ask. They hold the typed text only; the auth fields
  are encrypted (DPAPI). When they cannot be decrypted they come back empty and a toast says so.
- **Variables on screen:** `VarView` keeps no secret values; a value is read only when the owner
  clicks "Reveal" on the hover card and is dropped with the card.
- **Settings tabs:** a collection has one settings tab (Environments, Access, Defaults, Hooks, Docs, General), which shows the settings view of its root folder inside; a folder has one with Defaults, Variables, Hooks and Docs. `open_settings` turns it to a `SettingsPart`. Settings tabs are not restored after a restart; revealed
  secret values live only in their inputs.
- **Dirty tabs:** a tab is dirty when its inputs differ from the file. A file changed on disk
  reloads a clean tab and flags a dirty one ("changed on disk"); a deleted file turns its tab into a draft.
- **Deleting:** the UI moves to `.trash` at once and shows an "Undo" toast (entries older than 30
  days are pruned at start-up); the chat asks in the panel (no answer in 120 s = no); over
  MCP the Delete permission group decides (Deny by default). Over MCP, writes (including overwrite and
  rename) ask by default; in the chat they are not gated. A change that moves a saved request to another server asks in both, see "Moved requests".
- **Secrets:** environments belong to a collection. No tool returns a secret value; results,
  errors and log rows show `{{name}}`. A request carrying a secret only goes to the collection's
  allowed hosts. The editor's Send goes through the same gateway as the tools. Only the user's own
  screen shows real values: the response view, and the Sent tab after "Reveal"
  (`sent_echo::send_for_user`, never called by tools). "Copy as cURL" / "as Markdown" and saved
  examples use `{{name}}`. A response body over 2 MB is held in a temporary file that Windows deletes
  with the response or when the app ends in any way; start-up removes older leftovers. `environment_migration` moves environments of
  the old workspace-level layout at start-up.
- **Command secrets:** `EnvVar.source` in the environment file says only that a variable gets its value from a command. The definition is in the vault
  (`TrustedEnvironment.commands`), changed by `command_secret_store` from the collection settings alone (a test names the calling files). A definition in the vault wins over
  the file, and a file that says "command" does not hide a value of the vault. `CollectionEnvironments::load` returns such a variable with an empty value; only `load_target`
  puts in the kept value or a random stand-in, so policy, guard and question know the variable while nothing has run. After the yes `fetch_commands` runs the
  command, and everything is filled in and guarded once more: destination, proxy and hidden files must be those that were allowed. A stand-in in the final request stops
  the send. Values belong to project + collection id + environment + variable (`CommandKey`), so panels share them and environments do not; every value also goes to the
  kept values (`Keeper::Command`: nothing younger than a day is dropped) and, before anybody gets it, into the vault (`command_secret_seen_values`,
  `TrustedEnvironment.command_values_to_hide`). That copy is for masks only, so that a value a server repeats is hidden after a restart too; it goes after 90 days, or with
  the variable, command or environment, and is never sent, shown or exported. A kept value that gets a status of "Refresh on" is dropped, at most once in 30 s
  (`forget_stale`), and the request goes out once more, after other statuses than 401 and 403 only when its method changes nothing; the
  first answer is not recorded and its cookies are not stored. `retried` says "sent once, ..." when no second request went out. A failure is reused for 10 s for everybody but the user. Program names are looked up in absolute PATH entries outside the
  project when the command is saved; that file is started from then on, without a shell, without the app's own `REQ_STUDIO_*` variables. Files inside the project
  that it names are pinned by SHA-256; those beside them are not, which the form says for interpreters. Without a working folder of the user each run gets a new
  empty folder below `<app data>/command-folders` (`command_secret_folder`), removed afterwards. `Stop::NoValue` keeps apart what the user reads (with the masked stderr) and what log and agents get. A command secret is not part
  of `schedule_fingerprint`, like any other secret value.
- **Hooks:** `plan_hooks` reads the chain once per send, right after `load_target`: collection, folders, request before; the reverse after. One that waits (`hook_approvals`: SHA-256 over
  collection id, place and exact text, in the vault) or an untrusted repository refuses the send before any policy question or command. `run_before` stands between `ready_with`
  and `exchange` and runs again after a refresh of a command value; its result passes `load_of` and `guard` again. Every secret in `HookOutcome::read` counts as carried by the
  request, so it needs an allowed host for the user as well: names asked for with `vars.get`, and `HookOutcome::secrets`, found by value in what the script read of the request (`HookInput.secrets`:
  the mask of the send, for agents with all secrets of the workspace). `may_repeat` looks at the method on the wire. Output is held raw and masked once in
  `receive`, with signatures and hashes the hooks made; those also go to the kept values (`Keeper::Hook`) and, before anything is sent, the first 8 bytes of each into the vault (`HookMadeValues`, 90 days, 100,000 per collection). `SecretSet::mask` finds them in hexadecimal and Base64, also encoded once more; they count neither as a read nor as a guess. Once some had to be dropped, `mask` hides everything of their shape until the dropped ones would have expired. `tests/hook_callers.rs` names the files that may approve.
  - *`send`* (`hook_inner_send`): only a path that `request_paths_in(collection)` lists. It goes through `dispatch` with a derived `SendContext` whose `from_hook` switches the hooks of the inner request off and brings what the outer
    hooks have read, which counts as carried there. One-off `vars` are masked in it once a secret was read, but explain no guess. Policy and question are asked again. For `Caller::Schedule` `hook_send_choice` takes the request from the plan (`RunScope::requests`, only those this run selects) and compares its fingerprint with the files once more; anything else is `Denied`. In any run it is refused while one of its own hooks waits. Rows of
    inner sends have `parent_send_id` and `sent_by_hook`, are masked with everything known at the end and are written before the row of the outer send, whose `send_id` they name.
  - *`retry()` and `vars.refresh`*: `attempt` holds the one second try, whoever asks for it; `may_repeat` decides about the method. It starts at the fetching of commands, runs the hooks before the request and all checks again
    and, but for the user, must go where the first one went. `SendBudget` lives as long as the outer send, so a retry refills nothing. A limit ends the script; it cannot be caught.
  - *`vars.set`*: the value joins the mask and the kept values first. Stored as a secret only when (place, hash of the script, environment, name) is confirmed in the vault or the user typed the script in the tab that sends;
    otherwise a `HookWrite` without the value goes to the inbox, the value itself into the vault for masking (at most 1,000 wait, then a write is refused), and a run counts it like a capture that waits. The key of a yes counts how often an environment of that name ended (`ended_environments`). An agent's send asks before it replaces a secret.
  - *Agents write hooks as proposals:* `before` and `after` in the request and folder tools, through the plain file write, so the text waits and its request stops. `skipInherited` is refused; of `imported` they get
    the number of lines (`hide_imported`). `read_request` and the folder tool give the state of each hook and "2 hooks and 1 command would run" (`would_run`), without running anything.
  - *What an agent reads after a send* (`hook_output_for_agents`): masking is not enough, since the agent shapes the request and a script that compares a secret with it could say "yes" in any words, by one line more or by
    failing. So output is shown only until the first hook that may know a secret: one that read or found one, holds one in its text, saw a visible variable that equals one, sent a request or refreshed a command. From there
    on each planned hook is a name with one fixed `withheld` text, whatever happened. A hidden hook after the response hides all of that stage, and so does an answer the agent does not see as it was (masked, cut, binary, retried).
    What is shown passes the mask and the guess check of the send. A failure is "A hook failed, so nothing was sent" then.
  - *The user's switch "Show output to agents (secrets masked)"* (loosened on the owner's request, 2026-12-30; `ApprovedHook::show_to_agents`, `hook_switched_output`): per approved script, below its editor, off by default, kept with the approval in the vault. It ends
    when the text or the place changes; no tool, file or import reaches it (`show_output_to_agents`, callers in `tests/hook_callers.rs`). With it an agent gets the console, the error and the names the hook wrote also when it read a secret: masked, without what went out or came back with `send`,
    and each line that still has 16 or more characters in a row of a Base64, hexadecimal or URL-safe alphabet is replaced. Still withheld: what a hook says about an answer nobody but the user sees, and output that is a guess. Log and run reports for agents are as before. Known limit: a script can turn a secret into
    a form that passes both, and can answer questions about one; the label says so.
  - *Elsewhere for agents:* `query_request_log` leaves out rows of requests that hooks sent, and method, host, URL and body of requests with hooks, in filters and statistics too; the run report leaves out failures, writes and left-out steps of hooks (`run_report_for_agents`), says so, and gives no reason for an end that only a hook explains.
  - *Runs:* `RunSummary.needs_the_user` = captures, hook writes, waiting hooks, `left_out_by_hooks` (`HookRunNote::left_out`: what a script wanted to send or keep and did not get, also when it caught the error). Any of them makes exit code 3 of the command line; 2 still comes first. A waiting hook fails its request and the run goes on. A failed hook after the
    response fails the request, for the user, schedules and the command line. The question of a run lists its hooks; the yes to it approves none.
  - *Left open:* whether a request went out at all, the time, the names of variables a hook stored, the size of the answer and what an allowed server does with what a hook changed can depend on a secret, if the user approved such a script.
- **Inheritance:** a request takes base URL, auth, headers and variables from its folders. The merged
  request is made before the gateway's checks, so inherited auth is guarded and masked like its own.
  The nearest folder wins, the request wins over all; a folder variable takes the place of a visible one of the
  environment. Folder variables are never secret and never stand in for one: a secret of the environment wins,
  whichever was there first, and both settings tabs warn about the folder variable that has no effect.
  `save_folder_settings` refuses such a name. Names starting with `oauth_` or `$` belong to the app: no folder
  variable, tool, capture or new row can use them. Only new requests start with "Inherit from
  parent": files without an `auth` keep sending none. The base URL is used when the URL is empty or
  starts with `/`.
- **Path variables:** a whole path segment that starts with `:`; never in the host, query or fragment, nor from the value of
  a variable, nor in a WebSocket address. `RequestDoc.path_variables` holds their rows. Reading a file makes the rows match the
  URL, so a file written by hand may leave them out. `http_request_resolve` fills them in for the real request and for the one with
  names, so log, code, fingerprints and hooks see the final URL. Their texts are among the templates the egress and guess checks read.
  Empty values, `.`, `..` and a value that changes the origin are errors before anything is sent. A `:name` in the base URL of a
  folder has no row and so stops the send: use `{{name}}` there.
- **Folder descriptions:** `docs` in `folder.json` / `collection.json`. Not inherited, not sent, and no part of approvals.
- **Order of the tree:** `order.json` in a folder lists child names; what it does not name follows, folders first, then by name. The
  Postman import writes it. `first_new_part` / `place_last` put an item that arrives in a folder with an order at its end. A folder without one never gets one that way.
- **File bodies:** files are opened at send time and streamed. An outside file must have been chosen by the
  user in the file picker (`<app data>/picked-files.json`), and an agent may send it only to an allowed host.
  Everybody but the user (chat, MCP, schedules, command line) only gets files of the request's own collection
  folder, since a whole project can be the workspace; without a collection, none. Hidden files (a name in
  the path starts with a dot) are for the user alone, only when picked with the file button since the app
  started, and every such send asks with a warning, whatever the policy says. Only small text files are
  scanned for secrets, a binary or large file is not.
- **Request settings:** saved only when they differ from the defaults. A tool cannot turn TLS
  verification off or name a proxy (`import_curl` ignores `-k` and says so; the user's own paste honours it), and an agent cannot send a secret with a request that has it off, but to a host the user marked (below); the response shows "TLS not verified" when the user did. A proxy named by the
  request must be an allowed host when the request carries a secret or cookie, and the prompt names it.
  No SOCKS. The mark is "Agents may send secrets here without a certificate check" at an allowed host that names one exact host (loosened on the owner's request, 2026-12-30; `hosts_without_certificate_check` in the
  vault, set in the collection settings only, gone when the host is removed). It counts for that host and port, for secrets, cookies and picked files; a redirect anywhere else is refused, and without a mark cookies are not added on a later hop either. An agent's
  timeout is at most 300 s; the answer says when more was asked for (`timeout_note`). "Cancel" drops the connection.
- **Cookies:** one jar per collection and environment in `<app data>/vault/<collection id>.cookies`
  (DPAPI), never in the workspace. Values show as `{{cookie:NAME}}` everywhere outside the user's own
  view, and as `<redacted>` in recorded `Set-Cookie` headers. The user's own sends return a
  cookie to its domain by these rules alone, like a browser. For chat, MCP and schedules a cookie
  goes back to the server that set it without an allowed host (loosened on the owner's request, 2026-12-31). The jar notes the origin of
  that answer (`set_by`), and `StoredCookie::returns_to` wants the same port and no step from https to http, on top of the domain, path and
  secure rules: another program on the same machine must not collect it. Everything else needs an allowed host like a secret: another port, a `Host` header that names another
  host, a request with the certificate check off, a WebSocket, and a cookie an older version stored, which has no `set_by` (`clear_cookies` or a new
  `Set-Cookie` ends that). Such a request is blocked
  (its setting "Cookies" sends without them), and a redirect to such a host goes on without
  cookies. The jar is only ever filled from answers; a `Cookie` header somebody wrote is no part of it, and a secret in one, a captured cookie too, needs an allowed host as before.
  For everybody a proxy named by the request must be an allowed host when cookies travel. Domains shared
  by many owners (`co.uk`) are recognised by a rule of thumb, not by the full public suffix list. An agent
  that writes a cookie value under 16 characters is not counted as guessing: servers set words like `dark`.
- **Certificates:** Settings > Certificates. `<app data>/certificates.json` holds hosts and paths of PEM
  files; key passwords and the leave for agents are in `certificates.secrets` (DPAPI). Looked up for every
  hop, so a certificate is never offered to another host. The user's sends always use it. Chat, MCP and
  schedules may only with "Allow agents to use this certificate" (off by default, a stand-in until the
  owner decides): without it their request to that host is denied, and a redirect there shows no
  certificate. A private authority applies to every caller.
- **Postman import:** auth and plain variables of a collection or folder go to `collection.json` /
  `folder.json`; whatever may be a secret (by type, name or look) goes to an environment and so to
  the vault. An environment file is imported with every value secret. File paths are not taken over.
  Scripts (`event` of the collection, a folder or an item) are kept as `hooks.imported`, 64 KB each, shown under the editors as "Imported script, not run". `hook_chain`, approvals and fingerprints do not
  know the field. The summary counts them and warns that they may contain passwords. The export names hooks and imported scripts as left out.
- **Other imports:** same rule for credentials. Names from a file become items only through `ItemPath`;
  scripts in them are never run or stored, and everything left out is listed. An OpenAPI import keeps
  `<collection>/openapi-import.json`, so a later import tells the user's edits from changes of the spec.
- **Import limits:** a file is walked once before it is read: at most 3 million values and 64 MB of text with YAML
  anchors written out, and 20,000 items per import. Imports and git marks run off the UI thread.
- **Export and code:** made from the request with its `{{names}}`; a secret variable is exported by name
  with an empty value. An agent may have written the request and the user pastes the result into a terminal, so
  text never becomes code: a name is `[A-Za-z0-9_.$-]{1,64}` (anything else is plain text everywhere), all
  other text goes through the one quoting function of the language, comments are fixed text or a checked name, cURL
  gets text parts with `--form-string`, and what cannot be written safely (NUL, a line break in raw HTTP) is
  refused.
- **Streams:** in a collection run an event stream is read until the server ends it, the request's time limit or
  1 MB; captures and assertions then see the complete events as text (use a regex, not JSONPath), and the row
  says that the stream was still open. Other sends of agents wait for the end of the answer. Only the user's sends are read live. The view keeps the newest events up to a count and
  a size; the log row gets a summary with the first and last events, masked.
- **WebSocket:** user only, no tool exists. The handshake is a send: same policy, allow-list, proxy, TLS
  and cookies, except that the user's cookies need an allowed host here too. It is no part of runs and cannot be
  scheduled. Messages may hold variables; the log has them masked. Closing the tab closes it.
- **OAuth 2:** `AuthConfig::Oauth2` in a file says only "use the token"; it is sent as
  `Bearer {{oauth_access_token}}`, a secret of the environment, so allow-list and masking apply. Endpoints,
  client and refresh token are in the vault. Endpoints must be `https` (or loopback), redirects of
  the token endpoint are not followed, and changing the token URL drops the refresh token. Only a
  click opens the browser. The listener takes 127.0.0.1, a random port, `/callback` and the right `state`.
  A token is renewed by the "Refresh" button, and by a run that needs an expired one and has a refresh token; it
  goes to the stored token URL only. Without one, that request is an error and the run goes on. A single send uses
  the token as it is, expired or not. Where the environment has no token at all (or the request no collection), nothing
  is sent, for any caller: `oauth2_run_token` refuses before the policy asks and before hooks run. The old token stays masked until the app ends.
- **Workspaces:** switching saves drafts, then replaces the `Workbench`; open tabs and environment choices
  are kept per folder in `ui-prefs.json`. It is refused while a send or a chat turn runs. The vault is bound
  to the folder, so a foreign folder starts without secrets, hosts or approvals. `.git` is never an item.
- **Git marks:** `git status --porcelain` with optional locks off, after a tree load and when the window gets the
  focus. Without asking, git runs only when `.git` is a real folder directly in the workspace. Nothing may lead out of
  it: no link, shared or borrowed objects, included config, work tree elsewhere, path starting with `//`, or repository
  further down. Such a path could be on a foreign server, where Windows signs in with the user's account.
  A workspace inside a larger repository, or in a git worktree (`.git` is a file), has marks after the user switched on
  "Trust this repository" (collection settings; a row under the tree says when marks are off). The decision is in
  `vault/repository-trust.dat` (DPAPI): workspace folder -> git folder that was shown. Another git folder needs a new
  yes. No tool, command line option or workspace file reads or sets it. The place is found by reading `.git` and
  `commondir` as text and walking the path from the drive down. Network paths (`\\`, `//`, `\\?\UNC\`, mapped drives),
  device paths, ways through a link and a worktree folder outside its repository are refused before anything is opened,
  whatever the store says. The rules above hold for a trusted repository too. A submodule has no marks: its config
  names a work tree. The file-system monitor, hooks, every content filter
  the config defines, transports and lazy fetching are switched off on the command line, so nothing a repository
  names is run; a filter that cannot be named there means no marks. Git refuses a repository of another Windows
  user. A file kept through a filter (Git LFS) may show as modified.
- **Updates:** a release build starts with `DEFAULT_UPDATE_SOURCE` (`app_update_state`); a debug build has no source. `owner/repo` is set in Settings > About. A stored empty
  source is the user's "off", and a state file that cannot be read counts as off. The check reads the release list, not `releases/latest`, which leaves out
  pre-releases: releases marked so are offered while the running version is below 1.0, tags with a suffix (`-rc.1`) and older versions never.
  - *Asking:* `fetch_releases` takes a `CheckRequest`, which only `UpdateState::check_request` makes: with the automatic check off or no source
    there is none, so no request. It runs in the background, 10 s to connect and 15 s in all; a failure is a note in Settings > About. The answer
    may have 2 MB and is not followed elsewhere. Sent are `Accept`, `User-Agent: ReqStudio-updater` and GitHub's own ETag. The text of a release is never read or shown.
- **DLLs** never come from the folder of the exe. Imports: linker flag `/DEPENDENTLOADFLAG:0x800` (`build.rs`, Windows 10 1607+, checked by `package-release.ps1` and `tests/planted_dlls.rs`);
  what is loaded by name later: `system_dll_search`, first in `main`.
- **The public repository** gets the source of each release as one commit from `scripts/publish-source.ps1`, without the history here and with git cut off from the user's settings; `check-publish-source.ps1` tests it.
  - *Addresses* (`app_update_source`): the exe and its `.sha256` must be at `https://github.com/<owner>/<repo>/releases/download/<tag>/<asset>` of the source and
    the release; at most 3 redirects, only to `release-assets.` and `objects.githubusercontent.com`. The browser opens a release page built from source and tag, not the link in the answer.
  - *Before the swap:* one `*-portable.exe` with an announced size of up to 300 MB, which is what must arrive; a `.sha256` of up to 1 KB that is exactly
    `<64 hex>  <asset name>\n`; the hash; the file version in the exe (`FILEVERSION`, set by `crates/req-app/build.rs`) equal to the tag and above
    the running version. The version is read from the resource, the file is not run for it. After these checks `--self-check` runs it once.
  - *The file:* `<exe>.new` is created exclusively, after a regular file left there was deleted (anything else is an error). After the download it is opened so that
    nobody else can write, rename or delete it, hashed, hashed again before the swap, and that open file is renamed into place. `<exe>.old` goes when the new exe has opened its window.
  - *Not checked:* who made the release. Nothing is signed and the checksum comes from the same release, so whoever controls the GitHub account controls the updates.
    Nor who else may write to the folder of the exe. Local servers of the tests (`UpdateServers::for_tests`) do not exist in release builds.
- **Selected environment:** the picker in the context bar lists the environments of the active tab's collection (drafts and
  requests outside a folder have none). A choice counts for this panel and is remembered per collection in `ui-prefs.json`. The
  first time a panel shows a collection its default is written down as the choice (`first_choice`), so a default changed elsewhere moves no
  panel. `default_environment` changes only in the settings of the collection, or when a collection gets its first environment (added by the user or by an import); the command line and collections no panel has shown use it.
- **Environment of an agent's call:** `environment_of_call` decides it for the tool, the question and the check after the yes: the
  `environment` argument, else what the panel shows (`ToolContext.environments`; "No environment" means none), else the collection's default. A
  panel environment that is gone, or panels that disagree, is an error and nothing is sent. Panels and agents compare collection names without letter case (`panel_environment_choices`);
  two remembered spellings with different environments count as panels that disagree. A chat turn gets the choices of its
  panel (`Workbench::agent_environments`), an MCP call those of all panels of its project (`merged_environments`): when they differ, a panel that never
  showed the collection counting with its default, the call must name `environment`, and nobody is asked before it does. A deleted environment stays in them until another is chosen, so calls fail instead of moving.
- **Action questions:** "Allow this action?" (MCP permission "Ask", flagged external tools) and the chat's question about
  deleting show an `ActionSummary`: `action_plan` works out the change with the functions the tool itself uses, without
  writing. Lines say what changes, "Show details" has old and new values (a body diff of at most 12 lines). Every text passes
  `SecretSet::mask` and `one_line` in `SummaryWriter`, the only way to make one. A credential written out in a header, an auth field
  or a URL is no known secret, so only its `{{names}}` show. A new value for a secret is never shown. Warnings: another scheme, host or port,
  TLS verification off, a proxy, a capture into an existing secret, a secret overwritten, a visible variable in the address of
  confirmed captures, value panels, approved runs or schedules, more than 10 requests deleted, a panel that sends by itself. A warning is never cut for length.
  A change of a folder variable, base URL, visible variable, the request, or its folder (a move) is compared for every request and every environment, before
  and after: "12 requests would go to X instead of Y (environment prod): …", and "Approvals" names what will wait again. A request that had no address before is
  not "moved". A diff compares the first 1000 lines or 64 KB; if the rest differs as well, "Not compared" is a warning. Calls made of raw arguments
  (external tools, sends) have every argument in full under "Show details"; more than 400 lines is a warning too. The prompt shows the project, then risks, "Goes to" and "Environment".
  Single addresses use the environment the call would use. A call that would fail is asked about all the same, with the reason: an agent
  without the Read permission is not to learn it for free.
- **A yes counts for what was shown:** the summary carries a hash of the project, the environment, the arguments and of what the change is based on (file text,
  names, sizes and times of a folder, the variable). After the yes it is made again; if it differs, nothing is done, the agent reads "changed
  since you were asked", the user gets a toast and the activity row says so. Writes and deletes of MCP agents then run one
  at a time (`CHANGING`). Not covered: a file changed by the chat or another program in the milliseconds between that check and the write.
- **Many at once:** `save_requests` plans each item with the code of `save_request`; `import_collection` runs the app's importers in an empty throw-away workspace (`import_text_plan`) and takes its files and
  environments as changes. Both are then a list of `Change`, so permission group, question, review, undo and the note about new hosts are those of a single write. `apply_together` checks every file first and takes back what was done
  when a later one fails. The question counts, names what is overwritten, and lists every request with method, path and URL template in its details, which are open from the start (`lists_items`); warnings of a single request (hook, other server, TLS) stay warnings, with its path. What does
  not fit into the details is named under "Not shown". Limits: 500 requests and folders, 512 KB of text. What the importer makes of the text is searched for secrets as well as the text (`run_gated`), since it undoes escapes and joins pieces.
  An import never overwrites; its literal credentials go to the vault, and the answer has only their names.
  A Postman environment (`postman_environment_plan`; loosened on the owner's request, 2026-12-30) becomes a new environment of the existing collection in the argument `collection`, every value a secret. Its values are left out of the guess check, since the answer is the same whether one was
  known; the rest of the text is checked as ever. A known value is noted in the user's list of agent activity. Values under 4 characters and names the app fills in are left out and named.
- **What agents read of a workspace:** `search_requests` finds text in requests and folders by their name (a hit of its own, `field` = `folder`). It masks each request as a whole before it searches, so neither a hit nor none tells that a text is part
  of a secret; it has no regular expressions. In a reviewed chat it masks with the secrets of the real workspace. Headers in `query_request_log` go through the credential
  rules for records, and also lose the value of `Cookie` and of every name that sounds like a credential; those of a request with hooks are left out.
  Row numbers and offsets of the log are not searched for secrets: the app gave them out, and no answer or error repeats them.
- **Folder colours of agents:** kept in the data folder like those of the user, never in `folder.json`. The review copy of the chat gets a copy of them;
  "Apply" writes a `Change::Color`, and only while the colour is still the one the agent saw.
- **Response examples:** written and read through `masked_example`: the secrets of all collections (with captured and command values, cookies and signatures of hooks), then values of fields and headers whose name says credential, then every other
  copy of those. Hooks and imported scripts are left out of the request in an example. `save_response_example` of an agent is a normal write; in a reviewed chat it is masked with the secrets of the real workspace, since the review copy has none.
  Not recognised: a token that no variable, capture, cookie or telling field name points to.
- **Moved requests:** a write that gives an existing request another scheme, host, port or proxy with any environment of its collection asks, unless "Agent approvals" lets "Send to another server" through (then it is listed as "Allowed by setting"):
  with "Write" on Allow, and in the chat with review off (`ActionQuestion::of_moved_requests`, the same prompt with its "Goes to" warning). With review on, "Apply" is
  the question. Found by `address_change::moves`, for HTTP requests and WebSockets, whatever caused it: the request itself, `import_curl` over it, folder variables and base URLs,
  variables of an environment, a move to another folder or collection. Losing the address counts as a move, or two small steps would get around the question
  (`{{new}}` first, its value later). Not asked about: a new request, an address for an environment that gave the request none, another path on the same server. When the
  addresses cannot be worked out, or the certificate of the new one is not checked, it asks in every setting. Another name for an environment and another default one belong to the same switch. A move that also replaces a secret is one question.
- **Leaving a project:** once no panel shows it, its open questions are answered with "no" (`open_projects::sync`, `deny_project`); those of other projects stay, and so
  do those about tools of external servers, which belong to none. Closing the window denies all.
- **Project of a question:** every question names its project (`ProjectRef`), first in the prompt. One about a send that nobody answers is noted
  there, whichever project is open. A yes to replace a secret counts for one project, collection, environment and name; one to a blocked host for its project.
- **Send questions:** `confirm_send` blocks the sending thread until the prompt is answered; no
  answer in 60 s, a cancelled send, a stopped chat turn or closing the window means "no". The 60 s begin when the question is on the screen
  (`Countdown`), so one that waits behind others loses none. The agent is told which "no" it was: "refused by the user, do not retry" or "nobody answered in time". MCP and
  chat questions flash the taskbar. The prompt shows scheme, host and port after filling in the
  variables (`{{name}}` when the host is itself a secret), path with `{{names}}`, names of the secrets,
  cookies ("for <domain>: sid") and headers sent, inherited ones included, body size, files, the request's own
  proxy, client certificate, unverified TLS, caller, environment and, for schedules, the interval. While it is open
  every key goes to it (`send_question_keys`), and none counts (`send_question_key_guard`) before the keyboard was quiet for a second with the question on screen, since
  it can open in the middle of a word; each question starts this anew. Enter on "Allow" counts 0.4 s after "Allow" was chosen. "Deny" has the focus, Tab goes on to "Allow" and to "Show details" (when there
  are any; Enter or Space toggles them), Up and Down scroll, Esc denies, only moving to "Allow" and pressing Enter approves by keyboard.
- **Allow next time:** a question of an agent that ran out of time stands in Approvals with all it said (at most 400 lines; a longer one cannot be allowed later). "Allow next time" there does nothing now;
  it stores a pass in the inbox records (`one_time_pass`). The same call then passes once without a question. The pass is bound to the kind of caller, the project, the tool with its arguments
  (the order of their keys counts), and what the question was about: the request as it is, its visible variables, folder settings, hooks and files, where it goes and the names of what it carries, or the state the change is based on.
  When any of that is different the user is asked again; another value of a secret that is sent is no difference. It ends when it is used, after 24 h, or with "Take back". It answers a question only: what is denied stays denied.
  Not for questions of external MCP tools and the delete panel of the chat. Only the button of the list calls `allow_next_time`; a test looks for other callers.
- **Names:** collections and environments are compared by `name_match`: the spelling on disk, ASCII
  letters without case, everything else exact. No Unicode case folding and no normalisation: both
  turn look-alikes (the Kelvin sign and `K`) into the same name, which NTFS keeps apart.
- **Threat model:** protected are agents reading values (no tool returns one, masking), secrets
  leaving for unknown hosts (allow-list; a host an agent brought up is named as such before the user allows it), a yes used for another server than it
  was given for (captures, value panels, runs and schedules cover scheme, host and port), unwanted
  sends (caller policy), workspace files widening any of it (trusted store) and an environment changed between the check of an
  approval and the send (review finding N12, closed). Not protected: programs running as the same Windows user,
  values a server transforms or slices, tokens in response bodies that no capture takes, a proxy set in Windows or by
  `HTTP_PROXY`, what the user sends without secrets after saying yes to a moved address, a new request that an agent puts in the place of one it renamed (or deleted, where "Delete" is on
  Allow), another path or account on the same server set by a visible variable, guessable secrets, secrets inside body files that are compressed or over 256 KB, the other files of a
  collection folder (with a project as workspace: of a source folder), and the repository updates come from. Moving or renaming a collection
  folder outside the app loses its binding to the store.
- **Records:** log rows, results and errors are made from the request with `{{names}}` in place of
  secrets (`send_record_request`), never from the resolved one, so a host or URL that changes the
  case or encoding of a secret shows nothing. A file is logged by name and size, never by content. The
  logged size is that of the shown body plus its files. Responses are
  masked by value: as is, case-folded, URL-encoded, as Base64 at any offset, and behind JSON escapes, HTML
  entities or percent-encoding.
- **Agent tool gate:** chat and MCP calls pass `agent_tool_gate`: arguments holding a secret's value
  are refused with one fixed text before anything runs, results and errors are masked with all
  secrets of the workspace. A secret in an answer from a host off the allow-list withholds the answer.
  Each such hit is shown to the user; after 5 the caller's tools that send, write or delete are locked; those that read go on, until one more hit
  locks them too (else the guessing could go on there). A hit on a value of 8 characters or more is forgiven for every 10 minutes without a new hit, so in the long run at most 6 guesses an hour count
  there. One on a shorter value, or on one whose length is not known, stays until the user unlocks or the app restarts (`secret_guess_hits`). The user unlocks with the
  message or in Settings > MCP server ("Unlock agent tools"); a restart does it too. A locked caller that goes on brings the message with "Unlock" back, at most every 30 s. The refusal tells the agent how many more
  refused calls lock it, and names the argument as a JSON pointer made of fields of the tool's schema, up to the first list: naming an item would tell which of many guesses was right. It never names the variable or the value. The user is told the variable and, where known, its collection. Fail closed: no readable vault, no tool call.
- **Storing a known secret:** `set_environment_variable` and `set_variables` take a whole value that is stored as a secret although it is one
  already (the same token in two environments), with the answer any value gets. The variable is then stored as a secret whatever became of
  it before the user applied the change. Masking by value can still show the match afterwards (an echo of the new variable comes back under
  the name of the old one), so the user is told, once per value, the agent activity log names the secret each time, and a match under 16 characters counts as a hit, which the answer says (`secret_note`). A longer one does not
  count: a long value that is easy to guess (an address with a common password) can be tried without a lock. A value that holds a secret in any other way, a visible variable and all other arguments are refused as before.
- **What counts as a guess in a send** (`literal_request_secrets::guessed_secret`): text of the call itself, so an inline request, also once visible variables are filled in. A saved request is
  the user's text: a secret that stands as a whole in one of its texts or in the value of one visible variable is masked, but neither refused nor counted, and an answer that repeats it is not
  withheld for it (`secrets_in_saved_texts`). Nothing new can be learned from that: whoever wrote the text was checked in that call, and a tool that reads it shows the name as well. Inherited folder
  settings of an inline request count as saved text. Saved is only what equals the file at the path (`is_saved`; the timeout may differ). A value that a command or hook gives during the send was unknown when the
  request was saved, so there a saved text does count (`refuse_late_guess`): the echo would confirm a guess written down before. What forms from several texts is the next point.
- **Guessing in pieces:** a secret under 16 characters that forms where the value of a secret variable meets other text or another value
  (`{{a}}{{b}}`) refuses an agent's request and counts as a hit: its echo would come back under the name of that secret. Only the whole secret counts, in any
  spelling the mask knows (percent-encoded, Base64, hexadecimal, lower case); a beginning, an end or the length of one tells nothing. One inside the value of a
  single variable was sent by name and is fine. So an agent cannot send a request of the user whose variables make another short secret: with both
  `abc12345` and `Bearer abc12345` stored, `Bearer {{token}}` is refused, and counts.
  - *Template* (`literal_request_secrets`, called by `decide` and, once commands have given values, by `refuse_late_guess`): every field with its variables filled in, read
    through three layers of escapes (`nested_views`; `+` is a space too), without the line breaks a URL loses, and joined as the sender does (URL and query, form rows,
    `user:password`, `Bearer token`).
  - *On the wire* (`refuse_guess_on_the_wire` in `make_ready`, before the question and again after commands): the URL after its parser (`/a/./b`, `\`, host names), header
    names in lower case, `name: value`, and the Base64 of a Basic pair. A secret found there is by name when it is gone once the variables that hold it are taken out.
  - *After hooks* (`refuse_guess_of_hooks` in `run_before`): what hooks changed in method, URL, headers and body. A secret there is fine when a hook read it, by name or in the
    request, when it is part of a signature or of the script's own text, or when it stood there before; one of 16 characters or more also when any answer the hooks read had it.
  - All run for the chat and MCP agents, also in their collection runs, whatever the host. Not for the user, nor for schedules and the command line, whose requests the user approved. `send` of a hook
    goes through `send_gateway::dispatch` as the same caller, so it has all of them; what a script hands to `send` or `vars.set` is checked before (`guess_handed_over`), and a hit ends the script.
    What it printed or threw is checked before an agent reads it (`refuse_guess_in_output`).
  - *Not covered:* a secret of 16 characters or more that the template puts together from variables is sent, uncounted; one a hook puts together counts. Servers that join or change what they get in another way (redirects they build
    included). The content of body files. A hook that reads the secret itself and also joins the pieces. A cookie of the jar joined with a written one. A request with pieces that the user sends or approves as a schedule: agents can read its masked
    answer in the log, and a schedule stays approved when only the values of secrets change. A value made at send time (`{{$timestamp}}`) that happens to hold a secret of a few digits is a hit.
- **Guessing through assertions:** the expected text is checked like an argument once its visible variables are
  filled in; one that makes a secret refuses the request and counts as a hit. A comparison with a secret under 16 characters that
  fails counts once per value tried, and none is made after the lock. A result shows the template or a fixed text, not
  the value. Secrets compare by exact text. A value captured in the same answer is covered too: all assertions of
  that request then report one fixed error. An agent's request has at most 50 assertions, its run 1000; the `only_if`
  of a run cannot compare a secret. Patterns run in linear time (`regex`) with a size limit.
- **Guessing (residual risk):** a refusal still says "one of these is it". Misses cost nothing, so a
  value with few possibilities (a 4-digit PIN: about 32 calls) can be found within the 5 hits, each
  shown to the user. Hits on a value under 8 characters are not forgiven with time, so whoever needs more than those has to be unlocked by the user. A guessable
  value of 8 characters or more can still be tried patiently, 6 hits an hour, and a lock that ends by itself tells that the value was not a short one. Long random values cannot be found. Masked answers of allowed hosts are a second
  such signal. Do not keep a short or guessable value as a secret an agent works with.
- **Credentials a server makes:** the values of `Set-Cookie`, `Authorization`, `Proxy-Authorization`,
  `Authentication-Info`, `Proxy-Authentication-Info`, `X-Api-Key`, `X-Session-Id`, `X-*-Token` and the details of `Proxy-Authenticate`
  are `<redacted>` in records; `WWW-Authenticate` keeps Basic and Bearer details only. Tokens inside
  response bodies (login answers) are recognised only when a capture takes them.
- **Charsets:** `response_charset` is the only place that turns body bytes into text: the byte order mark, else the declared charset, else
  UTF-8. Masks, captures, assertions and the log work on that text. The gateway first compares it with the bytes read
  as UTF-8: each place where those show a secret must have the same text at the same place once decoded, else the charset is refused for this
  response, since the wrong characters could be turned back into the secret. Counting is not enough: one secret would make up for another. In UTF-16 and
  ISO-2022-JP one such place is enough. When the decoded text shows a secret the plain bytes would disguise, neither is given to anybody but the user, who then
  sees the bytes. UTF-7, HZ, ISO-2022-KR and -CN are not decoded.
- **Captured values that are no secrets** (`readable_captured_value`): one that equals the host, `host:port`, origin or URL of the request, or stands as a whole word in a visible variable the request sees, is
  kept as a visible variable, with a `note` in the tool result, the report and the Tests tab. As a secret it would hide ordinary text everywhere and turn the user's requests into guesses. A visible variable
  counts only when nothing hides the value yet: an agent could fill one with guesses and read from the note which was right. So never for a cookie, a credential header, a
  variable that is a secret already, a known secret, or a field that was captured before. A schedule keeps such a value for its run only, since a changed visible variable would ask for its approval again.
  A value under 4 characters, such as a short id, cannot be hidden and is kept visible in the same way, with a `note` of its own. Where it has to be hidden (a cookie, a credential header, a variable that is a
  secret already) the capture fails instead; a longer value that the same run captured before under that name is no such secret.
- **Captures:** every other captured value is a secret: 4 characters to 16 KB, no object, boolean or null. With
  scope `environment` it goes to the vault, with `run` it lives until the run ends. It is taken before the
  record is made, so the very answer it came from is already masked. Values that are not in the vault stay
  in memory until the app ends, in three rings that cannot push out each other's: agents (2000 values; a full one stops
  the agents' sends, nothing is dropped before 12 hours), the user and schedules (2000), and replaced OAuth tokens and secrets (500
  per collection). They and the
  place of each captured field (vault, by method and address) keep it hidden later, also when the same request is
  sent without the capture. A capture regex sees known secrets as `{{name}}`, and a credential header can only be
  captured whole: a pattern must not tell what a secret looks like. A request has at most 50 captures. An agent's capture that gives an existing
  secret another value asks the user as well.
- **Capture approvals:** a capture for the environment changes secrets whenever the request is sent, by whomever. It
  is applied only when the vault holds its hash (`capture_yes_key`): source and variable of the capture, and where the request goes (`request_destination`): environment, scheme, host and port of
  server and proxy as on the wire, a `Host` header of the request's own, the path without the query, and whether the certificate is checked. Edits of method, body, headers, query, sign-in, notes and assertions leave the yes
  alone (loosened on the owner's request, 2026-12-30; a yes of 0.4.0 to the whole request goes on counting and becomes one of these with the next send).
  When a redirect leads to another server that is no allowed host, nothing is kept: the query, which may have led there, is not part of the yes.
  Visible variables are filled in in the path; a secret there counts by its name, since one captured in a run is another value every time.
  There is one hash per environment, and the send looks for that of its own, with the variables of a run in it. So a moved address in `prod` stops
  the capture there and in no other environment, though the list shows the request as waiting; one yes covers all of them, and all their addresses are shown. An
  environment that gives the request no address is left out until it does. Secret values in scheme, host and port count as well. The user's own save of the request, the folder settings or an environment (`change_environments`) stores it, an imported
  Postman environment does not (its addresses are somebody else's); one that an agent wrote or a copied folder brought, or whose address, source or variable was
  changed, waits. Its value is hidden in the answer but not kept, and the Captures section shows "Needs confirmation". A yes to a schedule
  or command line approval covers the captures it lists. Captures from before this rule wait
  too, once per request: an agent may have written them. So do those confirmed before the address was part of the yes. The list has a field of its own in the vault, so a yes that
  earlier builds filled in for existing captures is not read. Captures for one run need no yes.
  "Save as" (`save_destination::save_copy`) stores none: the vault of another collection has no yes to the copy, so it waits there. In the same collection an
  unchanged copy has the hash of the original.
- **Agent approvals** (Settings > Permissions; on the owner's request, 2026-12-30): `AgentApprovals` has one switch per `ApprovalKind`, Allow or Ask; `RELAXED` (all Allow, the default of each kind is its line there) and `STRICT` (0.4.0). Kept in
  `<data>/vault/agent-approvals.dat` (DPAPI). No file = relaxed; one that cannot be read = strict. Only `settings_view/permissions` writes it (a test looks for other callers); the review copy of the chat gets a copy.
  - *No stored yes:* the setting is asked each time (`ApprovalDefaults::let_through`) after the vault had no yes. So the things that waited before are let through at once, and wait again with Ask. `pending_captures`, `HookApprovals::waiting` and
    `yes_needed` go on saying what has no yes, so that a save of the user never turns something of an agent into one; `stops`, `pause_reason`, `panel_waits` and `command_line_plan` say what stands still.
  - *Revoke:* a place (kind, item, detail) in `VaultData::revoked_defaults`. It follows a rename or move of the item, panel or environment and ends with a yes at the place, or when the user chooses Allow for the kind again (`allowed_since_ms`). For a moved request it counts for the collection.
  - *Limits:* a schedule, panel or command line run needs Schedule on Allow in its environment, so production stays refused. What the chat has only staged is not applied yet and is let through nowhere. A script too long to be shown waits. A redirect to a host
    that is not allowed keeps nothing. A move without a certificate check, or to an address that cannot be worked out (`unknown_move`), is asked about.
  - *Hook scripts of agents only* (`agent_written_scripts`): a tool that writes a script notes its hash in the vault (`VaultData::agent_scripts`; for a change the chat proposes, in the vault of the workspace, where it counts once the text is in the file). A script
    without such a note came with a copied folder, from git or another editor, and waits in every setting; so does a change of which hooks a request skips. Captures and panels have no such note: what a copied folder brings of them is let through as well.
  - *Shown:* rows with `PendingItem::allowed` for 24 hours from when the app first saw them (`Records::let_through_since`), never counted and never in "Review all"; a replaced secret, a moved request and a capture of an unsaved request have a record of their own (`AllowedAction`).
    `read_inbox` writes one activity row per kind (caller `by_setting`).
- **Approvals inbox:** all open projects, each under its name when there are several; a decision runs on the project of its row, and "Review all" is about one project.
  `approvals_inbox::pending_approvals` gathers and decides nothing: captures without a yes, command line
  approvals that are missing or out of date (`command_line_plan`), paused panels and checks (`approval_needed`), blocked hosts,
  unanswered questions of agents, value panels that wait, an untrusted repository. Texts are names, masked with all secrets of the workspace;
  when those cannot be read, nothing is listed. Every yes is the one of the original flow: `confirm_shown_captures` stores the
  same hashes as the banner, and only when address and captures are still those of the row;
  "Approve…" is `schedule_service::approve` with its question. "Dismiss" forgets a record, or a command line approval that no
  longer counts, and allows nothing. For the UI only: no tool, option or workspace file reads or changes the list, though what
  an agent sends and is refused does appear in it. The badge therefore counts only what stands still until the user
  decides (captures, command line runs, schedules, value panels); the other groups have their number in the list.
- **Review all:** `BatchReview` lists all waiting captures, or all value panels, with address per environment, what is taken and why it waits. "Confirm selected" calls
  `confirm_shown_captures` / `confirm_shown_value_panel` for each ticked row; a row whose content, address or reason is not what was shown is skipped and named. The reason
  (`WaitReason`) comes from records only: what an agent did since the yes (new, changed, moved from X to Y, by whom), noted by `noting_agent_hosts` around every agent write and
  every applied chat change; else how the item differs from what the user last confirmed (`note_confirmed`), without a name; else the yes of an older version to the same
  content, whose hash is still in the vault; else "Reason unknown". Only the older yes starts ticked, and not when an agent wrote the host. There is no "tick all". The notes are hashes
  and masked addresses in the inbox records, at most 3000; when they are full or cannot be read, nothing starts ticked. They follow a rename by content. Not covered: whether the address
  was moved before agents' writes were noted, so the row shows where it goes. In the list, keys count after the pause of the question prompt (`QuietKeys`).
- **Allowing a blocked host:** an agent can get itself blocked on purpose, so that its host stands in the list. The
  button of the row, of the blocked response and of a WebSocket all open one question (`host_allower`): scheme, host and port,
  the entry as it is stored, collection, who tried, request, names of the secrets, and a warning when an agent ever tried this
  host, also if the user did so last. "Address last written by" names the agent whose change (of the request, a folder setting or a variable, also one of the chat
  the user applied) first made a request go there: `agent_written_addresses` compares the addresses of the collection before and after every agent write. Up to 500 hosts are
  kept as hashes, without an end; beyond that every host is shown as "cannot be ruled out". Not covered: files written outside the app. "Deny" has the focus. The yes goes to `allow_shown_host`, the only way from a blocked send to
  the allowed hosts: it refuses when the record is gone or no longer says what was shown. A test names the two places that
  change the allowed hosts: this and the collection settings.
- **Inbox records:** `vault/approvals-inbox.dat` (DPAPI), per workspace folder, beside the notes of "Review all" at most 50 per kind and 14 days (blocked sends: 50 of agents and 50 of others, so nobody pushes out the other's): refused command
  line runs (folder, environment), blocked sends (collection, request, host pattern, masked reason, caller, names of the secrets), questions
  that timed out (caller, request, masked method and URL, destination), and the repository the user dismissed. No value of
  a secret. Written by the code that refused, never on an agent's word. A file that is damaged or cannot be decrypted is reported, kept beside the new one for 30 days and replaced
  by the next record; one that is locked is left alone and the record is not made. MCP permission questions ("may this tool run?") that timed out are recorded as well, with the masked text of the question.
- **Assertions** compare what may be shown, so "matches" or "less than" on a secret field tells nothing;
  "equals `{{token}}`" compares the real values. A failed one never fails the send.
- **Runs:** `run_collection` sends through the gateway as whoever started it. If the policy says ask, there is one
  question listing every destination, secret and overwritten variable; a send that then differs from it is
  asked about on its own, and refused for schedules and the command line. A run works on a copy of the cookies unless
  told otherwise. The run of a chat turn ends with "Stop": the request on its way is dropped, the next is not sent.
  A capture left out because it is unconfirmed gives the result a `note`, counts in
  `captures_not_stored` and makes `is_success` false, though the request itself may have passed. Log rows carry the run's id. Reports are masked and only the newest 200 are kept.
- **Command line:** `Caller::Schedule`, so `ask` and production's default refuse. It sends only a plan approved with "Approve for
  command line" in the Run tab, for this folder or one above it and this environment, with the fingerprint of a scheduled
  folder check; what was checked is what is sent. Otherwise: exit code 2 and how to approve, and an entry in Approvals. An unconfirmed capture: exit code 3, before 1, because
  the value that is missing may be why something failed; there is no option to turn that off. The workspace is `--workspace`, else the one last chosen in the app
  (`ui-prefs.json`). A capture that would replace a secret with a value from before the run is skipped with a
  warning, which fails nothing, unless `--allow-overwrite-secrets` is given. A variable of the run with the same name
  does not change that.
- **Two processes, one vault:** app and command line hold an exclusive lock on a file of `<app data>/vault-locks` around read, change
  and write: one per vault, per cookie file and per collection's environments (file and secrets together); after 10 s
  the write fails and says so. The app notices changes of the command line when it next reads the vault.
- **Agents writing variables:** a new variable is allowed; giving an existing secret another value asks
  the user by name, whatever the permissions say, unless "Agent approvals" lets "Replace a secret" through; so do removing a secret and switching on or removing what the user switched off (`edits_let_through`). A variable the user switched off stays off; `secret`
  is never turned off, and turning it on for an existing variable asks too. It is one question whatever the permission: with
  "Write" on Ask the yes to "Allow this action?" (which carries the warning) answers the tool's own question about exactly that
  variable and no other (`with_confirmed_replacement`); on Allow the tool asks "Replace this secret?". Both are void when the
  variable changed meanwhile. The replaced value joins the `Replaced` ring, so it stays hidden until the app ends.
- **Short secrets:** a value under 4 characters is refused as a secret (agents and settings UI). One
  stored by an older version stays, is not masked in responses, and never appears in error texts.
- **Migration** only adds: a collection whose vault knows the environment is left alone.
- **History:** the left panel's History list and "Send again" read the request log. The v0.1
  `history.jsonl` is imported once at start-up and removed.
- **Dashboards:** `<collection>/dashboards/` (`<name>.panel.json`, `checks.json`) is reserved:
  hidden from the tree and refused by the item tools. A panel names a request and an environment,
  never a value; its points come from the masked response and live in the log database.
- **Schedules:** only while the app is open and a panel shows the project. Each open project has its own runner; opening and closing projects starts and stops them, the focus
  never does, and a second panel on a project adds nothing. Every run is `Caller::Schedule` through the gateway;
  `ask` counts as `deny` because nobody may be there. Default: allow, in production deny (stand-in
  defaults; the owner may change them per environment).
- **Saving a check or a panel:** `schedule_saved_job::start_saved_job`. With an interval it asks and sends nothing; the first run
  is the runner's, after the yes. Without one it is one send of the user.
- **Schedule approvals:** panels and checks are workspace files, so having one is not enough. The
  vault keeps, per job, the environment, the interval and a SHA-256 (`schedule_fingerprint`) over all that
  shapes the request: the request file (settings included), the panel / check definition, inherited base
  URL, auth, headers and variables, the request with visible variables filled in, scheme, host and port,
  the proxy, body files (content up to 256 KB, else size and time of change) and which certificate files
  are used. For a folder check it covers every request of the folder in order, captures and assertions included. A GraphQL query,
  its variables and operation count, and for a request with OAuth 2 the grant, endpoints, client ID and scopes. Secrets count by name, so renewing a token needs no new yes. A job without a matching entry (new,
  copied, written by an agent, or changed in any of these) is paused and shown in the Monitor as "Needs
  approval"; only its "Approve" button (or saving the job in the app) asks the user and stores the yes.
  A run sends the folder settings and the environment that were checked, not a second reading
  (`SendContext::checked_environment`): a variable changed between check and send, or during a run, waits for the next
  one, which is then paused. The question of an approval is made from the same reading as the stored fingerprint. Read anew are
  what only the user tightens (policy, allowed hosts), and in a run the secrets it has captured itself and the OAuth 2
  token. The same holds for scheduled folders and the command line. Body files are read again when they are sent.
  "Refresh now" sends once as the user. An agent's `refresh_panel` does not use it: it is a send of that agent through the gateway, under the policy for
  agents, and is refused while the panel waits. `save_dashboard_panel` writes a paused panel (only `rename_from` alone keeps the yes), goes through chat
  review, and is refused when the calling agent may not send with that environment.
  Whatever else comes to shape a sent request must be added to the fingerprint.
- **Value panel approvals:** a value panel reads the user's own answers, so it collects, backfills and shows numbers only when the
  vault holds the user's yes (`value_panels_confirmed_by_user`: panel name -> hash of request, environment, source, path and all the
  request sends with its inherited settings and where: `capture_approvals::sent_part`, `request_destination`). A panel for any environment has one per environment.
  A change of the request or its folder settings by anybody else makes it wait; the user's own save keeps the yes (`KeptPanels`), but does not
  give one to a panel that waited. Description, captures, assertions and run rules do not count, nor do values of visible variables outside the address. Sends of others are compared with what they
  really send, so a version staged by the chat feeds nothing.
  Saving it in the app is the yes; one an agent wrote or changed, a copied one, and any from before this rule waits, in the
  dashboard and in Approvals. Title, unit, aggregation and bucket need no new yes; going back to the confirmed value needs none either.
  Applying a staged chat change is no yes. The row and the card name method and address.
- **Client names:** `clientInfo` of `initialize` becomes a label (ASCII letters, digits, space and `._-`, one line, 40 characters) kept
  in memory under a random `Mcp-Session-Id`. It is dropped when it holds a secret. It is shown as "MCP agent (says: …)" and takes part in no decision; an
  unknown or missing session id only means no name. The id is no login: every request still needs the token.
- **Value panels:** a panel with `response_value` sends nothing, so it has no schedule. What is stored is a finite `f64` or nothing. Nothing ("hidden") when the picked text or the number written
  plainly holds a value the send's `SecretSet` knows (secrets, captures of this and earlier answers, OAuth tokens, cookies),
  when the number equals one written differently (`000123456`, `1.23456e5`, a sign), when it has 15 or more digits (a
  float would round them) and a numeric secret stands anywhere in the answer, or when the answer was withheld.
  Credential headers (`Set-Cookie`, `Authorization`, `X-*-Token`, …) are refused as a source. A match that the masked
  answer does not show would confirm an agent's guess: it counts as a hit, once per candidate, and locks the tools
  like any other. An agent needs a policy other than "deny" for the panel's environment, or for all of them when it
  names none. At most 20 value panels per request, checked when saving and again when logging. Limits: secrets under 4
  characters are not recognised (as everywhere), nor values the server changed; a number that becomes a
  secret later stays; and a confirmed panel gives agents up to 20 numbers of each of the user's answers to that request,
  also where the log keeps no bodies.
- **Trusted store:** secret values and names, `production`, caller policy, allowed hosts and log
  capture mode live in `<app data>/vault/<collection id>.vault` (DPAPI), never in the workspace.
  The store is bound to the workspace folder and collection folder. A copied `collection.json`
  gets a new id and an empty store. Renaming a collection in the app (or through the tools) keeps
  the binding; renaming or moving it, or the whole workspace, outside the app loses the secrets
  by design. Deleting permanently removes the store; the trash keeps it until the entry is pruned.
- **Secrets backup** (`secret_backup*`, dialogs in `settings_view/secret_backup`): the user's way around DPAPI. One `.dntsecrets` file holds, per collection of the open
  project, id, name, allowed hosts and per environment secrets, OAuth with refresh token, `production`, policy and command definitions; no yes, no host without certificate
  check, no cookie. Format in `secret_backup_file`: 62 bytes header (magic, version, Argon2id parameters, salt, nonce), then JSON in XChaCha20-Poly1305 with the header as
  associated data. Parameters of a file are capped (256 MiB, 8 passes, 4 lanes) before the key is made, the file at 16 MB. Wrong password and damage are one message.
  - *Writing:* one unreadable vault or `collection.json` ends it with the name of the collection, and nothing is written. Collections whose vault belongs to another folder
    are named before and after (`BackupScope::skipped`). The file always gets its extension.
  - *Restoring:* matched by collection id; the row names the folder, and one with another name or a copied id starts unticked with a warning. What has a value, a policy or a
    sign-in stays, `production` is only added. The preview (`secret_backup_row`) is made anew before and under the locks; if it differs from what was shown, nothing of that
    collection is written and the user looks again. One vault write per collection. A folder whose id belongs to a vault of another folder gets a new id and a vault of its
    own, as opening always does. A vault or cookie file that cannot be decrypted (a data folder copied to a new Windows) is renamed to `.vault-unreadable-<ms>` when its row
    is ticked, the vault last, so that an interrupted restore can be done again.
  - *Who can send* (`secret_backup_plan::policy_plan`): in an environment the vault knows no caller gets more than `CallerPolicy::access` gives it there now ("no choice"
    is strict in production). In a new one what goes beyond the defaults is listed. Choices that are not taken over are named.
  - *Commands* come without the file to start (`command_secret_store::put_unconfirmed`), which a run reports as "not set on this computer" until the user saves them.
  - *Yeses are not carried along:* the restore is not wrapped in `change_environments`, so a request it sends elsewhere waits again.
  - *Agents:* a test names the files that call it; files with that ending or the first bytes of a backup are refused to everybody but the user (`request_file_access`).
  - *Limit:* a folder moved outside the app on the same computer has got a new id, so a backup from before does not match it.
- **Limits:** DPAPI does not protect against a program running as the same Windows user. Values
  a server hashes, encrypts or slices are not masked, nor are images attached to the chat. With `HTTP_PROXY`
  set, that proxy sees `http://` requests to allowed hosts in the clear. An allowed host without a port
  covers the default port only, and without `http://` in front only TLS (this computer excepted).
  A secret a server stores is masked only when read back through the same collection. An old
  environment file renamed outside the app loses its `production` / policy settings and secrets.
- **MCP server:** loopback only, bearer token (compared in constant time), foreign `Origin` → 403,
  off by default. The token is kept in `ui-prefs.json`. Headers are checked before any of the body is
  read; bodies over 1 MB get 413 unread; chunked bodies get 411. One request per connection.
- **Project of an MCP call:** with one open project the call goes there. With several it must name one in `project`, also for reads (but `list_projects`, `mcp_call_target::context_of_call`),
  else it fails with the list of names before anybody is asked. Which panel is focused never decides. The argument is taken out before tools, questions and logs see it.
  Equal folder names get parent folders ("shop (work)"), counted over all projects opened in this run, so a name never passes to another project.
  Questions, the chat, Approvals and Monitor show the same names (`open_projects::label_of`).
  The context of a call is made once: a panel that changes while the user is asked changes nothing. No tool opens, lists closed or switches projects.
- **MCP permissions:** every tool is in one group (`mcp_tool_permissions`; a test fails on an
  unclassified tool). Allow / Ask / Deny apply before the tool runs, on top of the environment's
  caller policy, so the stricter wins.

  | Group | Default | Asked about although it is on Allow |
  |---|---|---|
  | Read | Allow | – |
  | Write | Allow; on Ask "Allow for this session" | with "Agent approvals" on Ask: an existing request would go to another server; a secret gets another value or is removed; a variable the user switched off is switched on or removed; an environment gets another name; a collection gets another default environment; one question when it is several of them. Always: such a move without a certificate check or to an address that is not known; another name for a production environment |
  | Send | Allow | what the environment's policy says; an agent's capture that replaces a secret, in a run too (with "Replace a secret" on Ask) |
  | Delete | Allow (to the trash); on Ask "Allow for this session" | always: an environment is deleted, since it has no trash |

  Deny does nothing and asks nothing. "Allow for this session" (`mcp_session_allow`) stands in for Ask, for one group in one project, until the app closes. It is in memory only, given by the button of the
  question, shown and revoked in Settings > MCP server, and ends when the group's permission is changed. It covers neither Deny nor the third column, whose questions do not offer it. Pressing it also answers the questions of the same group and project that wait.
  Environments: without a choice of the user MCP agents may send where it is not production; in production they and schedules are refused. A saved choice stays as it is.
  `set_variables` writes up to 100 variables with one question, all or none. The chat has no groups: with review off its writes are treated like Write on Allow, and deleting always asks.
- **Environments and agents:** `save_environment` makes one (also a copy), renames it or makes it the default; `delete_entry` deletes it. What decides whether an agent may send (policy, production flag, allowed hosts) is
  only read (`list_environments`: `may_send`, `allowed_hosts`). A copy has the visible values and the names of the secrets, without values, sign-in, cookies or policy; of a production environment it is one too, with the policy such an
  environment has at first. The first environment of a collection becomes its default without a question. A rename goes through `environment_rename` for agents and the user alike: vault, panels, checks and default together or not at all.
  Approvals carry the name, so schedules wait again; after the user's own rename confirmed captures and value panels stay confirmed (`capture_approvals::rename_environment_of_user`), after an agent's they wait too.
  `delete_entry` moves an example, a panel or a check to the trash (`workspace_trash_entries`): `list_trash` and `restore_item` know them, without the yes they had; one that is back as it was, by an undo too, is not listed.
  An environment has no trash, so deleting one asks in every setting. It names the secrets, cookies, panels and checks that are lost. Refused are a production environment, and the default one while there are others and the call names none for its place. "Undo" brings back variables and policy (kept in memory), not cookies or
  sign-in. The values stay hidden afterwards, and a response field that filled a removed secret does so too (`keep_fields_of_removed`).
  That is meant: a visible address may hold the removed password. The values are in memory only and go when the app ends. The field stays marked in the vault (`after_removal`) until the user, not an agent, deletes a variable of that
  name or saves it as a visible one in the collection settings (`forget_fields_of_removed`). Hiding alone stops no saved request.
- **Checks and agents:** `save_scheduled_check` writes `checks.json` and is refused where the policy denies the agent or schedules. No tool approves one: every change waits for the user, unless "Panels and checks" is on Allow and the environment lets schedules send (`needs_approval` in the answer). `list_scheduled_checks` gives state and last scheduled result from the rows agents may read.
- **In a reviewed chat** a new name and another default wait like other changes. While a new name waits, no other change that names an environment of that collection is taken (requests, examples, folder colors, the order of items, and another name for a panel without an environment go on), and while any change of its environments waits, no update from an OpenAPI file.
  `delete_entry` is never staged: it asks and is done at once, unless something that waits is about the same (a color or an order of the folder around it is not).
- **Import from a file, and update:** `file` is read by the app: only inside a folder with a `collection.json`, by the rules for body files of an agent (no hidden file, no link that leads out), up to 64 MB and 2,000 requests. Its text is checked for secrets like an
  argument, and a yes counts only while it is the same. Answers list the first 100 rows. `update` takes the plan of the user's own import with what is ticked there at first, as `Change`s. What the API no longer has is listed, never deleted; a secret `base_url` keeps its value; where existing requests go is compared for
  settings, environments and requests together.
- **External MCP tools:** `mcp-servers.json` holds `allowed_tools` (absent = all) and
  `confirm_tools`. The hub offers the AI only allowed tools and asks before a flagged one.
  Env and header values are shown as dots and replaced in stderr lines and errors.
- **Long work off the UI thread:** sending, MCP connect / calls and chat turns run on the
  background executor; results of a cancelled or older send are dropped by generation number.

- **TLS tests** make their authority, server and client certificates at test time (`rcgen`); no key
  file belongs in the repository.

## Environment variables

Whoever starts the app sets these; no tool, workspace file or `.env` can. A program that can is the same Windows user (see the threat model).

- Every build: `REQ_STUDIO_DATA_DIR` (the whole data folder: vaults, preferences, MCP token) for tests; it belongs to no profile. `--data-dir` is the same and wins. Only a full path on a drive letter is
  taken; a share, device path, relative path or `..` ends the app instead of falling back to the real folder. A mapped drive is not recognised.
  `REQ_STUDIO_LLM_API_KEY` replaces the stored key of the AI provider; `REQ_STUDIO_MCP_CONNECT_TIMEOUT_MS` is the time to connect to an MCP server.
- Debug builds only: all others below.

## Dev aids (debug builds)

`scripts/capture-offscreen.ps1` screenshots the app off every monitor (`REQ_STUDIO_CAPTURE=1`).
`REQ_STUDIO_OPEN_SETTINGS=<section>`
opens Settings, `REQ_STUDIO_OPEN_MONITOR=1` starts on Monitor, `REQ_STUDIO_DEV_SEND=1` sends the active request at start,
`REQ_STUDIO_DEV_IMPORT=<file>` opens the import of that file without the file picker, `REQ_STUDIO_DEV_SAVE_DIR=<folder>`
takes exports of Monitor and runs, desktop shortcuts and secrets backups (also read from there) while capturing, `REQ_STUDIO_OFFER_UPDATE=1` shows the update banner, `REQ_STUDIO_DEV_PASTE_URL=<file>` gives its text to the paste hook of
the URL field.

`python scripts/e2e/check_flows.py <empty folder>` drives the off-screen app on a throw-away profile: a real MCP client, a scripted AI
provider, the command line, hooks and commands (`hooks_and_commands.py`), and a search for the secret in every file and answer. The other scripts there are its parts, for single steps.
`check_profiles.py` starts several windows on a throw-away `%APPDATA%` (`profile_apps.py`), so the profiles of whoever runs it are not touched.
