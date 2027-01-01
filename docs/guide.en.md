# ResolveWheel for Windows · 0.4.9

[简体中文](guide.zh-CN.md) · [Project home](../README.md)

ResolveWheel is a Rust desktop companion for DaVinci Resolve. Use a right-button drag or a keyboard shortcut to open a radial menu under the pointer. The inner ring has eight slots and the outer ring has sixteen. The center shows the selected action and shortcut. The wheel closes before it sends the command.

## DaVinci Resolve version used for development and testing

ResolveWheel was developed and tested with **DaVinci Resolve Studio 21.2.2.9** on Windows x64. **Earlier versions of Resolve may support only some features or may not run ResolveWheel at all.** The minimum compatible version has not been established.

For example, older versions may lack the scripting APIs required to refresh the effects library or apply transitions directly.

## Get started

Testing used Resolve’s default installation folder, `%ProgramFiles%\Blackmagic Design\DaVinci Resolve`. The bridge uses Resolve's bundled ResolvePython and fuscript. Custom installation paths and external scripting permissions can affect compatibility. Chinese labels appear alongside their English meanings in this guide.

1. If you cloned the repository or downloaded a source archive, [build the executable](#build-and-test) first. A complete Windows package already contains `target\release\ResolveWheel.exe`. Extract the entire package before installation.
2. Double-click **安装轮盘.cmd** (Install wheel) in the project or package root. This installs for the current Windows user. Installing a built package requires no administrator privileges, Rust toolchain or PowerShell 7.
3. Open Resolve and enter a project. If the wheel does not start, choose **Workspace → Scripts → ResolveWheel Start** (look under **Utility** if scripts are grouped), or run **启动达芬奇与轮盘.cmd**. Repeating this step keeps one wheel instance.
4. Click the small wheel next to the DaVinci Resolve name at the bottom left. To practice, enable **触发设置 → 试运行** (Trigger settings → Dry run) and click **保存设置** (Save settings). The wheel displays and logs the selection without dispatching an action. Turn dry run off and save again when ready.

### Open, select and cancel

| Gesture | Behavior |
| --- | --- |
| Hold the right mouse button and drag | The wheel opens after 12 logical pixels by default. Move a short distance for the inner ring or farther for the outer ring. Release on a highlighted slot to select it. |
| Ordinary right-click | Release below the threshold and Resolve receives a right-click at the release point. Hold Shift before pressing the right button to pass the gesture through. |
| Tap F2 | Click a slot to confirm. Press Esc or F2 again, or click the center, to cancel. |
| Enable **按住松开执行** (Hold and release) | Hold the trigger key, point at a slot, then release the main key. Release any modifiers within 0.8 seconds or the selection is canceled. |
| Cancel a drag or hold | Return to the center before releasing, press Esc or move outside Resolve. A change of application, window or detected Resolve page also cancels the selection. |

The wheel checks the Resolve process path, foreground window and pointer position. Input handling pauses when you switch away. The main process exits with Resolve. The settings process runs separately. Installation adds no Windows service, scheduled task or sign-in startup entry.

## Customize the wheel

Open settings from the small wheel icon, **打开轮盘设置.cmd** or **Workspace → Scripts → ResolveWheel Settings**. The icon responds when Resolve is in front and the menu is closed. It follows the bottom bar, so custom scaling or a hidden page bar may shift it. Settings open in your default browser on a local connection. The service exits after 30 minutes of inactivity. Reopen settings to resume. Closing the browser leaves the wheel running.

1. Pick a page at the top. Edit and Color have independent layouts. Media, Photo, Cut, Fusion, Fairlight and Deliver initially inherit Common. Editing an inherited page creates its own layout. Choose **跟随通用** (Follow Common) to resume inheritance.
2. Select a slot and search **动作库** (Action library) by name, shortcut, command ID or script. Click or drag an action into the slot. Drag one occupied slot onto another to swap them. Empty, unbound, incompatible and untrusted actions are disabled.
3. Select **重命名** (Rename) below the wheel to give an occupied slot a name of up to 32 characters. Click **应用** (Apply). A blank name restores the default. Names move with swapped actions, disappear when replaced and never change the underlying command or search term.
4. Under **轮盘外观** (Appearance), pick amber, mint, ice blue or violet and a radius of 160–300 logical pixels. The default is amber at 200. All pages share the appearance. The menu shrinks automatically in tight spaces.
5. Under **触发设置** (Trigger settings), record a key or chord and set the drag threshold to 5–50 logical pixels. Enable mouse and keyboard independently. Disable right-drag on individual pages to preserve native gestures in viewers or node editors.
6. Click **保存设置**. The running wheel usually reloads settings within a second.

**备份 → 导出 JSON** (Backup → Export JSON) includes unsaved edits, excludes script files and trust grants, and stores text snippets in plain text. Importing clears script trust. Review the layout before saving. If another editor saved first, export your pending changes, reopen settings and reapply them to the current layout. Refreshing the action or effect library keeps edits in progress and does not reload the layout.

### Default layout

Read clockwise from the top. Each row pairs one inner slot with two neighboring outer slots on Edit and Color. For example, moving right selects the next edit point on the inner ring and steps forward one frame on the Edit outer ring. The wheel uses C, S and A for Ctrl, Shift and Alt.

| Direction | Inner ring | Edit outer ring | Color outer ring |
| --- | --- | --- | --- |
| Up | Play or pause | Loop, play selection | Grab still, play still |
| Upper right | Add marker | Modify marker, next marker | Highlight, split screen |
| Right | Next edit point | Step forward, match frame | Next node, add serial node |
| Lower right | Mark out | Go to out, mark clip | Add parallel node, add layer node |
| Down | Save project | Split clip, paste attributes | Toggle current node, toggle all nodes |
| Lower left | Mark in | Go to in, clear in and out | Add outside node, label node |
| Left | Previous edit point | Step back, previous marker | Previous node, add node before |
| Upper left | Undo | Snapping, redo | Video scopes, redo |

### Shortcuts, commands and scripts

- **Shortcuts** follow Resolve command IDs. Save or switch your keyboard preset in Resolve, return to the workspace, then click **刷新动作** (Refresh actions) in an open editor. If Add Marker changes from M to Ctrl+M, its slot follows the new binding. Multiple bindings follow their preset order. Choose **固定按键** (Fixed keys) to keep a specific chord. Panel focus, selection and page affect what Resolve does with it.
- **Keyboard presets** are read from Resolve without changing its preferences. Multi-step sequences and distinct keys such as numpad Enter or equals may be unavailable. For a manual override, place an exported Resolve keymap at `%LOCALAPPDATA%\ResolveWheel\keyboard.txt`. Move the file out to resume automatic synchronization.
- **API commands** can change pages, save a project or add a colored marker at the playhead. If the connection fails, the wheel falls back to Common and disables API commands. It never retries a failed or timed-out command automatically.
- **Scripts** come from the user and shared Fusion Scripts folders. Discovery and assignment do not run Python or Lua files. Review the script and verify that it supports external execution before choosing **信任脚本** (Trust script) and saving. Reassign and trust it again after a path or content change. Scripts that depend on menu globals, composition or render context may only work inside Resolve.

### Insert text or paths

Under **常用内容 → 添加内容** (Snippets → Add), enter a name and a single line of text or a path. Choose **添加并分配** (Add and assign) and save. Focus a writable field in Resolve, then use right-drag, F2 or a chord with Ctrl or Alt to select the snippet. The wheel types Unicode into the same field, preserving the clipboard and adding no Enter key. A path is entered literally. Selected text may be replaced.

When the wheel detects text editing, only snippets are available. Password fields, read-only fields, separate dialogs, system file pickers and some custom controls are unsupported. You can store up to 128 snippets of 1,024 UTF-16 code units each. Editing a snippet affects every slot that uses it. **Keep passwords and sensitive data out of snippets. Settings and exports store them in plain text.**

## Effects and transitions

### Apply an effect

1. In settings, choose Edit and open **效果库** (Effect library). Filter by type or source, or search with space-separated terms. Click **刷新效果** (Refresh effects) after installing plug-ins or changing Resolve's language or version. An offline cache supports browsing and assignment only.
2. Export your current layout if needed. Drag Gaussian Blur to a slot and save. In Resolve, select one test video clip, turn off dry run and choose the slot.
3. Check the status message and the Inspector. Each selection requests one application. If the outcome is uncertain, check the clip before trying again.

| Page | Target |
| --- | --- |
| Edit or Cut | Exactly one matching selected timeline clip. When audio and video are selected together, OFX and Fusion effects target video and audio effects target audio. |
| Fairlight | One selected audio clip. Apply whole-timeline presets manually in Fairlight. |
| Photo | The photo currently in view, for supported effects only. |
| Other pages | Effect slots are disabled. Common can hold assignments for compatible inheriting pages. |

The wheel cancels if the matching selection is missing or ambiguous, the track is locked, or the foreground window or target changes. It never substitutes the clip under the playhead. If an effect identifier changes, refresh the library and reassign the slot.

### Titles, generators and transitions on Edit

Try assigning `Text+` on Edit, save, position the playhead where the title should begin and select the slot. No clip selection is required. Resolve controls track placement, duration and the resulting playhead position. Check that **Search in Effects** has a shortcut in your current keyboard preset. If video in and out points block automatic insertion, clear them yourself before trying again.

- **标题** (Title) and **生成器** (Generator) entries open Resolve's effect search. The wheel confirms once only after finding a unique exact match in the visible results and verifying the selection, search term and timeline. If verification fails, select manually or press Esc. Changing projects, timelines, pages, focus, the playhead or search text may cancel confirmation.
- **搜索** (Search) entries fill the search field and leave selection and confirmation to you, even with a single match. For example, a scrolling title searches for `Scroll`. Native search may omit some presets.
- **转场** (Transition) entries require one selected clip of the matching type. Select an assigned slot in settings and open **转场设置** (Transition settings). Choose start or end, left, center or right alignment, and 0–1,000 frames. Defaults are centered at the end and 0 for Resolve's default duration. Use multiple slots for different options. An existing transition cancels the operation. Insufficient handles can prevent application.

Assign these entries to Edit or to Common if Edit inherits it. They run on Edit only. After a preset change, a previous assignment may fall back to manual search. Reassign the current transition entry to restore direct application. Third-party discovery reads file names and archive listings for Fusion Edit templates, including `.setting` and `.drfx` files. Ordinary ZIPs are searchable only. Use trusted templates. The third-party filter overlaps the category counts.

## Experimental MCP

ResolveWheel includes a local Model Context Protocol (MCP) server for configuring the current Windows user's wheel layouts and slot names. It runs as a separate process over standard input and output (`stdio`). It opens no network port, makes no connection to Resolve and never executes wheel actions. You can use it with Resolve closed. Opening the wheel or its settings does not start the server. Tool descriptions and local confirmation prompts are in Chinese.

### Connect a trusted client

Configure a server named `resolve-wheel` with the expanded absolute path to `%LOCALAPPDATA%\ResolveWheel\ResolveWheel.exe` and one argument, `--mcp`. Check `install.manifest.json` beside the installed executable for version 0.4.7 or later. Alternatively, point to `target\release\ResolveWheel.exe` inside a complete extracted package or a built source tree. Keep that directory in place.

For clients that use `mcpServers`, merge this entry with existing settings and replace `YOUR_NAME` with the actual user directory. Keep other servers, including any separate Resolve integration.

```json
{
  "mcpServers": {
    "resolve-wheel": {
      "command": "C:\\Users\\YOUR_NAME\\AppData\\Local\\ResolveWheel\\ResolveWheel.exe",
      "args": ["--mcp"]
    }
  }
}
```

Reconnect the client. Verify that it discovers nine tools and call `wheel_get_summary` with `{}` to list page titles. This check requires no writes. Seeing only four tools may indicate a 0.4.6 executable. The server supports protocol versions `2025-11-25` and `2025-06-18`.

### Tools and examples

| Tool | Example arguments | Purpose |
| --- | --- | --- |
| `wheel_get_summary` | `{}` | List pages, inheritance and assigned counts. |
| `wheel_list_actions` | `{"page":"edit","query":"markMarkerAdd","limit":10}` | Search the local action catalog by name, ID or source. |
| `wheel_get_layout` | `{"page":"edit"}` | Inspect all 24 effective slots, including inherited assignments. |
| `wheel_preview_assignment` | `{"page":"edit","slot":3,"actionId":"key:markMarkerAdd"}` | Preview a single replacement. Use an empty action ID to clear the slot. |
| `wheel_preview_changes` | `{"changes":[{"page":"edit","slot":3,"actionId":"key:markMarkerAdd","alias":"Marker"}]}` | Preview 1–24 edits, including alias-only changes. |
| `wheel_apply_changes` | `{"previewId":"<edit-preview-id>","confirm":true}` | Request local confirmation, back up settings and save. |
| `wheel_list_backups` | `{}` | List up to 50 recent MCP backups and their restore eligibility. |
| `wheel_preview_restore` | `{"backupId":"<backup-id>"}` | Preview undoing a matching operation. |
| `wheel_restore_backup` | `{"previewId":"<restore-preview-id>","confirm":true}` | Request local confirmation, back up current settings and restore. |

Page IDs are `common`, `media`, `photo`, `cut`, `edit`, `fusion`, `color`, `fairlight` and `deliver`. Slots 1–8 form the inner ring and 9–24 the outer ring. The action catalog uses local key bindings, built-in commands and cached effects and templates. Results may differ from a running Resolve instance. A `bound` value of `false` means a required shortcut is missing. The query defaults to 25 results from offset 0. When `hasMore` is true, advance `offset` by the number of results received.

### Preview, approve and undo

1. Ask the assistant to preview assigning Add Marker to Edit slot 3 with the alias “Marker” and show the affected pages. Use an ID returned by the catalog. Each page and slot pair can occur only once per batch. Common changes are applied first. Editing an inherited page creates an independent layout. Use an empty alias to restore the default name.
2. Review the differences. Only after you agree should the client submit the latest `previewId` from the same connection with `confirm` set to `true`. Replace all example ID placeholders with returned values. Only the apply and restore tools write settings. Both require confirmation in a Windows dialog. In a multi-page prompt, Yes advances until the last page. No cancels at any point. Check for `saved: true` and keep the returned `backupId`.
3. To undo, find a backup with `canRestore: true`, preview the restore, review the changes and approve it using the new restore preview ID. Confirm locally again. Restore only undoes a matching operation on layouts, inheritance and slot names. Later settings changes may make an older backup ineligible.

Previews always start from saved settings or the defaults. They do not accumulate. Only the latest preview on the connection is valid, for one submission within five minutes. A null `previewId` means there is nothing to submit. Preview again after cancellation, expiration, a reconnection or changes to the configuration.

**Privacy.** The client can see public action labels and IDs, assigned fixed keys and whether a slot has an alias. Responses hide alias text, snippets, scripts and trust records. The server does not scan scripts. A slot marked `redacted: true` is occupied. Inspect it locally before replacing or clearing it.

Each save or restore first backs up the previous settings and verification data to `%LOCALAPPDATA%\ResolveWheel\backups\mcp-<id>\`. If that fails, settings remain unchanged. Undoing the first save can remove `settings.json` and return to defaults. Protect backups because they may include plain-text snippets and script trust records. MCP backups exclude `keyboard.txt`, scripts and Resolve projects. Installer backups and manual JSON exports use separate recovery paths.

## Updates, removal and troubleshooting

- **Upgrade or repair.** Save your work and close old settings and effects tabs before running **安装轮盘.cmd** from the new package. Resolve can stay open. The installer checks existing files, repairs missing files and restarts a previously running wheel after a successful replacement or full rollback. Reopen settings from the new version and reconnect any interrupted MCP clients.
- **Installer backups.** Before replacing files, the installer copies and verifies existing `settings.json` and manually imported `keyboard.txt` under `%LOCALAPPDATA%\ResolveWheel\backups\<time>-<version>-<id>\`. Unsaved browser edits are excluded. For manual recovery, exit the wheel, close settings and disconnect MCP. Save a separate copy of the current files before copying the selected backup into `%LOCALAPPDATA%\ResolveWheel\`.
- **Downgrade.** Drag an original supported older ZIP onto the **0.4.9** copy of **安装轮盘.cmd** and confirm with Y. The installer checks the archive hash. Supported versions are 0.1.0, 0.2.0, 0.2.1, 0.3.0 and 0.4.0 through 0.4.8. The current installer adapts settings for older versions and may temporarily hide unsupported features. Run the 0.4.9 installer again to return. Automatic restoration of the full layout requires the compatibility settings and original backup to remain unchanged. Disable this MCP server before downgrading to 0.4.5 or earlier.
- **Unavailable actions.** Check the current page, selected object and saved keyboard preset. Refresh actions in settings. If API commands are unavailable, check whether Resolve allows local external scripting. The wheel leaves this preference unchanged.
- **Diagnostics.** Under `%LOCALAPPDATA%\ResolveWheel\`, `wheel.log` records startup, connection, synchronization, dry runs and errors. The first save creates `settings.json`. Local caches include `active-preset.txt`, `effects.json`, `templates.json` and `template-origins.json`.
- **Uninstall.** Save settings, close the editor and run **卸载轮盘.cmd** from 0.4.9. Confirm removal. The uninstaller removes only unchanged program and startup files listed in its manifest. Settings, logs, caches, backups and other user files remain.

## Build and test

Use a Windows x64 Rust toolchain from the repository root. The project includes a GNU target configuration for `rust-lld`. The release build produces `target\release\ResolveWheel.exe`. Keep the bridge and installer files in the project tree.

```powershell
cargo build --locked --release
```

Run Rust checks and Python bridge tests from the same directory. Build the debug executable before running the settings UI test, which requires Python Playwright and Chromium.

```powershell
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
python -B -m unittest discover -s bridge
cargo build --locked
python -B ui/test_settings.py .\target\debug\ResolveWheel.exe
```

The MCP checks use temporary copies and simulated settings without client registration or a running Resolve instance. The first uses the Python standard library. The second needs the Python MCP SDK, `jsonschema` and `referencing`. Neither submits a valid, locally approved write.

```powershell
python -I -B -S verification/test_mcp.py .\target\release\ResolveWheel.exe
python -I -B -X utf8 verification/mcp_client_smoke.py .\target\release\ResolveWheel.exe
```

After a release build, use `.\bridge\test_install.ps1` for installer transactions and `python -B bridge/test_running_upgrade.py .` for running-process upgrades. To create a local package, run `.\package.ps1` in PowerShell 7. It preserves an existing ZIP of the same name. The full upgrade matrix also requires historical archives.

With Resolve open, `python -B ui/test_live_effects.py .\target\release\ResolveWheel.exe` exercises catalog discovery, temporary assignments and transition settings without adding effects to a project. See the [Chinese guide](guide.zh-CN.md) for additional live checks and benchmarks.
