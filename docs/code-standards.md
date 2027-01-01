# Code standards

- Rust 2024. Logic in `req-core` with tests; `req-app` only draws and wires.
- File names: descriptive snake_case; each file starts with a `//!` comment saying what it is for.
  Aim for files under ~200 lines; split by responsibility.
- English only: UI labels, messages, errors, command line output, tool descriptions, comments, tests and docs. A
  test in `req-core` (`no_vietnamese_text_in_sources`) fails on Vietnamese letters. The AI answers in the
  user's language; that is a rule of its prompt, not of the UI.
- Tests use real temp folders, a real local HTTP server and the real MCP fixture process. No mocks.
  Tests that set environment variables share one `Mutex` per test binary.
- A new command or shortcut = one line in `app_commands/command_table.rs` plus its handler in
  `app_shortcuts`; never write a key string anywhere else.
- UI sizes come from `design_tokens` (`space`, `control`, `icon`, `radius`, `ROW_H`, …), never from new pixel numbers.
  One row uses one `ButtonSize`: `Sm` (24 px) in bars, side panels and cards, `Md` (28 px) in the request line, form
  tables, forms and dialogs. Text fields are `ui_text_field` / `ui_search_field` / `ui_text_area`; they show the focus and are as
  high as the buttons beside them (`Input::h` does nothing for a single line). The main button stands last.
- One of several is a joined control: `ui_toolbar::segment` in `segments`, or in `wrapping_segments` where it may need several lines. `ui_layout::toggle_button` is for filters that can be on together.
- Toolbars inside a panel come from `ui_toolbar` (icon button with tooltip, toggle, segments, "more" button) and never take a second row: fit them to
  `Workbench::pane_widths` / `ResponsePanel::width`, put tabs without room behind a menu (`ui_tab_overflow`) and the other actions into a menu opened with
  `ui_context_menu::open_menu`.
- "Panel" also means a panel of a Monitor dashboard (`JobId::Panel`). Types of the split window are called `EditorPanel…`; the UI says "panel" for both.
- There is no app-wide "current project" or "current environment". Code gets a `Workspace` or `ProjectKey` and, for a send, the environment; it does not ask
  which panel has the focus, unless it does what the user just asked for in that panel.
- The payload of a drag says where it comes from (panel, project, tab, kind of table): every drop area of the app gets every drag and has to refuse what is not its own.
- Whether something has room is decided in `panel_area_fit` or from the width the panel was told, never by measuring drawn elements. A list under a button opens with
  `ui_popup::popup_below`, a menu with `open_menu`: both stay inside the window.
- Tables: header and rows are one grid with one left and one right edge, the row's buttons in a last column of fixed width. A row that does not fit goes into several lines
  (`wrapped_row`), without a header.
- Icons are Lucide icons under the name of what they mean here: add a line to `scripts/import-lucide-icons.py` and run it. The logo sizes come from
  `scripts/make-app-icons.py`.
- Colours come from `design_tokens` only; `assets/lens-theme.json` repeats them for the widgets of gpui-component (a test compares the accent). Focus = the accent on
  the 1px border; selection = the `selected` fill, never a stripe at the side.
- Anything that can block (HTTP, MCP, file pickers' follow-up work) runs on the background executor.
- New capability for the AI = one `ApiTool` registered in `api_tool_registry::default_registry`;
  the chat and the MCP server pick it up from there.
- Whatever comes to shape a sent request goes through `send_gateway` and into `schedule_fingerprint`; whatever comes
  back goes through `SecretSet::mask` before it is recorded or given to a tool.
- What a script of the user did may depend on a secret, and masking does not hide that. Anything new that says something about hooks to an agent (text, a count, an error, a row) goes
  through `hook_output_for_agents` or is left out.
- A tool that writes or deletes gets its words in `action_summary_changes` (or `action_plan::describe_other`): the question, the chat card
  and the activity log take them from there. A text for the user about an agent's change is made with `SummaryWriter` only.
- Text of an agent, a server or a file that a question, a row of Approvals or the activity log shows goes through `shown_text::one_line`, an address through
  `request_address::named_origin`.
- A yes that is about a request covers where it goes (`request_destination`). A write of the user that may move requests is wrapped in
  `capture_approvals::change_environments` or `KeptConfirmations`; one of an agent never is. Code that stores such a yes also calls `waiting_records::note_confirmed`.
- Changing a file of the vault: only inside `update_vault` / `CollectionEnvironments::lock`, since the command line is a
  second process.
- An error nobody is shown goes to `error_log::note_error` with a fixed context, never to `eprintln!`. A settings file with rights in it is read with `load_settings`, never with `unwrap_or_default` over a failed read.
- Commits: conventional (`feat:`, `fix:`, ...), no secrets.
