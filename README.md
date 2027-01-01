# ResolveWheel · 达芬奇轮盘

**DaVinci Resolve · Windows x64 · Rust · 0.4.9 · [MIT](LICENSE)**

> [!IMPORTANT]
> ResolveWheel 在 Windows x64 上使用 **DaVinci Resolve Studio 21.2.2.9** 开发和测试。**低版本的达芬奇可能无法使用本插件，或仅能使用部分功能。** 目前尚未确认最低兼容版本。
>
> ResolveWheel was developed and tested with **DaVinci Resolve Studio 21.2.2.9** on Windows x64. **Earlier versions of Resolve may support only some features or may not run ResolveWheel at all.** The minimum compatible version has not been established.

**[下载安装包 · Download for Windows x64](https://github.com/HeQiRuanRuan/ResolveWheel/releases/download/v0.4.9/ResolveWheel-0.4.9-Windows-x64.zip)** · [SHA-256](https://github.com/HeQiRuanRuan/ResolveWheel/releases/download/v0.4.9/SHA256SUMS.txt) · [版本说明 · Release notes](https://github.com/HeQiRuanRuan/ResolveWheel/releases/tag/v0.4.9)

[中文快速上手](#中文快速上手) · [English quick start](#english-quick-start) · [中文手册](docs/guide.zh-CN.md) · [English manual](docs/guide.en.md)

在达芬奇里按住右键拖动，就能在鼠标旁选择命令。向右短拖跳到下一剪辑点，再拖远一点，在剪辑页可以前进一帧，在调色页可以选中下一节点。

Hold the right mouse button and drag to open a radial menu in DaVinci Resolve. A short drag to the right jumps to the next edit point. Drag farther in the same direction to step forward one frame on Edit or select the next node on Color.

![调色页的 24 格布局与外观设置 · Color page layout and appearance settings](docs/images/settings.png)

## 中文快速上手

内圈 8 格，外圈 16 格。剪辑和调色各有一套默认布局，其他页面可以共用通用布局，也可以单独设置。轮盘能跟随达芬奇的键盘预设，还能分配效果、转场、标题、可信脚本和常用文本。

### 下载与安装

1. 下载 [ResolveWheel 0.4.9 Windows x64 安装包](https://github.com/HeQiRuanRuan/ResolveWheel/releases/download/v0.4.9/ResolveWheel-0.4.9-Windows-x64.zip)，完整解压 ZIP。使用安装包无需安装 Rust。
2. 双击根目录的 **安装轮盘.cmd**，按提示完成当前用户安装。升级前请先保存设置并关闭旧设置页。
3. 打开达芬奇并进入项目。若轮盘未启动，在 **工作区 → 脚本** 中选择 **ResolveWheel Start**。按目录分组时可在 **Utility** 下找到它。

**从源码构建**　GitHub 的 Source code 压缩包不含可执行程序。安装 Windows x64 Rust 工具链后，在项目根目录运行 `cargo build --release --locked`，生成 `target\release\ResolveWheel.exe` 后从第 2 步继续。[构建和测试说明](docs/guide.zh-CN.md#从源码构建)

测试时使用达芬奇的默认安装路径。自定义安装路径和外部脚本权限可能影响兼容性。轮盘界面目前为中文。

### 第一次使用

| 操作 | 方法 |
| --- | --- |
| 先练习 | 单击达芬奇左下角的小轮盘，开启 **触发设置 → 试运行** 并保存。此时只预览选择。熟悉后关闭试运行并再次保存。 |
| 用鼠标选择 | 按住右键拖动约 12 个逻辑像素，移到高亮格后松开。按住 Shift 再右击可保留原生右键操作。 |
| 用键盘唤起 | 点按 **F2**，左键单击格子确认。按 **Esc** 取消，右拖时也可以回到圆心松开。 |
| 自定义 | 双击 **打开轮盘设置.cmd**，选择页面，把动作或效果拖到格子上，点击 **保存设置**。 |
| 卸载 | 双击 **卸载轮盘.cmd** 并确认。已保存的设置和备份会保留。 |

### 实验性 MCP 接口

可信的 AI 客户端可以通过标准输入输出（`stdio`）启动 `ResolveWheel.exe --mcp`，查询动作、预览布局修改或撤销一次保存。这个独立进程不连接达芬奇、不执行轮盘动作，也不开网络端口。

先用 `wheel_get_summary` 和参数 `{}` 查看页面。修改前请核对差异。保存和恢复都需要同一连接的最新预览编号及 Windows 本机确认。详见[客户端配置、九个工具和备份说明](docs/guide.zh-CN.md#实验性-mcp-接口)。

**实现与许可**　Rust 负责手势、Win32 浮层、配置和 MCP。Python 与 Lua 对接达芬奇，设置页由内嵌 HTML 和 JavaScript 提供。项目采用 [MIT 许可证](LICENSE)，依赖许可见[第三方声明](THIRD_PARTY_NOTICES.txt)。[完整中文手册](docs/guide.zh-CN.md) 包含效果目标、脚本信任、升级、排错和测试方法。

## English quick start

The wheel has 8 inner slots and 16 outer slots. Edit and Color have distinct defaults. Other pages can share the Common layout or use their own. Slots can follow Resolve’s keyboard preset or hold effects, transitions, titles, trusted scripts and text snippets.

### Download and install

1. Download [ResolveWheel 0.4.9 for Windows x64](https://github.com/HeQiRuanRuan/ResolveWheel/releases/download/v0.4.9/ResolveWheel-0.4.9-Windows-x64.zip) and extract the entire ZIP. The package includes the executable, so you can install it without Rust.
2. Double-click **安装轮盘.cmd** (Install) in the root folder. Installation applies to the current user only. Before upgrading, save your settings and close old settings tabs.
3. Open a project in Resolve. If the wheel does not start automatically, choose **Workspace → Scripts → ResolveWheel Start**. Look under **Utility** if scripts are grouped.

**Building from source**

GitHub’s source archives contain no executable. Install a Windows x64 Rust toolchain, run `cargo build --release --locked` from the repository root and continue at step 2 once `target\release\ResolveWheel.exe` exists. See [build and test instructions](docs/guide.en.md#build-and-test).

Testing used Resolve’s default installation folder. Custom installation paths and external scripting permissions may affect compatibility. The UI is currently in Chinese.

### Try the wheel

| Task | How |
| --- | --- |
| Practice | Click the small wheel at the bottom left of Resolve. Enable **触发设置 → 试运行** (Trigger settings → Dry run) and save. Selections are previewed without running commands. Turn dry run off and save again when ready. |
| Select with the mouse | Hold the right button, drag about 12 logical pixels and release over a highlighted slot. Hold Shift before right-clicking to pass the gesture to Resolve. |
| Open with the keyboard | Tap **F2** and left-click a slot. Press **Esc** to cancel. During a drag, you can also release at the center. |
| Customize | Open **打开轮盘设置.cmd** (Settings), pick a page, drag an action or effect onto a slot and click **保存设置** (Save settings). |
| Uninstall | Run **卸载轮盘.cmd** (Uninstall) and confirm. Your settings and backups remain in place. |

### Experimental MCP interface

A trusted AI client can launch `ResolveWheel.exe --mcp` over standard input and output (`stdio`) to browse actions, preview layout changes and undo a save. This separate Model Context Protocol process opens no network port, connects to no Resolve instance and never runs wheel actions.

Start with `wheel_get_summary` and `{}` to list the pages. Review the diff before approving a change. Saving and restoring both require the latest preview ID from the same connection and confirmation in a local Windows dialog. See [client setup, all nine tools and backups](docs/guide.en.md#experimental-mcp).

**Implementation and license**

Rust handles gestures, the Win32 overlay, configuration and MCP. Python and Lua integrate with Resolve. The settings editor uses embedded HTML and JavaScript. See the [MIT license](LICENSE) and [third-party notices](THIRD_PARTY_NOTICES.txt). The [English manual](docs/guide.en.md) covers effect targets, script trust, upgrades, troubleshooting and tests.
