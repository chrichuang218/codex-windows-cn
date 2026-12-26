# Codex Windows 中文助手

[![Release](https://img.shields.io/github/v/release/chrichuang218/codex-windows-cn?display_name=tag&style=flat-square)](https://github.com/chrichuang218/codex-windows-cn/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/chrichuang218/codex-windows-cn/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/chrichuang218/codex-windows-cn/actions/workflows/ci.yml)
[![License](https://img.shields.io/github/license/chrichuang218/codex-windows-cn?style=flat-square)](LICENSE)
[![Windows](https://img.shields.io/badge/Windows-10%20%2F%2011-0078D4?style=flat-square)](https://www.microsoft.com/windows)

面向中文 Windows 用户的 **中文安装更新助手**，用于安装、启动和维护官方 Microsoft Store 桌面应用，并在本机管理保留下来的 Codex / ChatGPT 历史版本。

首次运行时选择一次安装方式：**官方安装**（推荐，由 Windows 管理；助手从微软官方服务器下载、校验后交给 Windows 安装和更新，不需要打开商店）或 **便携版**（放在自选文件夹，由助手下载更新并保留历史版本）。之后日常只显示和操作所选的那一套。便携版默认启动最新版本、保留最近 5 个版本，也可以全部保留。

> 本项目不是 OpenAI 官方项目，也不是 Codex 或 ChatGPT 应用本体。Codex、ChatGPT、OpenAI 及相关标识归其权利方所有。

## 产品界面

![Codex Windows 中文助手概览](docs/screenshots/1.png)

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/2.png" alt="已安装版本管理" /></td>
    <td width="50%"><img src="docs/screenshots/3.png" alt="版本保留与维护设置" /></td>
  </tr>
  <tr>
    <td align="center">版本管理</td>
    <td align="center">保留与维护</td>
  </tr>
</table>

## 核心能力

| 能力 | 行为 |
| --- | --- |
| 安装方式 | 安装向导首屏二选一：官方安装直接使用 Windows 中已注册的应用，未安装时由助手下载并校验微软原始安装包，交给 Windows 安装，从不解压副本；便携版从官方 Microsoft Store MSIX 解压到自选目录。选择保存在助手配置中，不会自动改选。 |
| 产品识别 | 根据安装包实际入口识别新版 `ChatGPT.exe` 或旧版 `Codex.exe`，不依赖写死的版本号。 |
| 本地历史版本 | 只管理本机已经下载并保留的版本，不从第三方来源下载历史安装包。 |
| 启动 | 官方安装：一个“启动/回到”按钮激活 Windows 中的应用。便携版：默认启动本机最新版本，版本页可启动任意保留版本。 |
| 安全版本切换 | 便携版切换版本时先确认再请求关闭已有窗口。如果应用仍驻留托盘，90 秒内从托盘退出后会自动继续，也可随时取消等待。助手不会强制结束其他进程。 |
| 保留策略 | 仅便携版。默认保留最近 5 个版本，支持自定义数量或全部保留。运行中的版本和最后一个有效版本不会被删除。 |
| 更新策略 | 支持每次启动、每天、每周或从不自动检查更新。便携版由助手下载新版。官方安装比较 Windows 注册版本与微软官方版本，点一次“立即更新”即完成下载、校验、安装和复核，不需要打开商店；在 ChatGPT 左下角更新也可以，助手会自动同步。 |
| 桌面入口 | 可创建、修复或移除 ChatGPT 与中文助手桌面快捷方式，兼容此前未创建快捷方式的安装。 |
| 中文桌面界面 | 便携版提供概览、版本、设置三个紧凑视图，官方安装只有概览和设置，适配 `880×600` 默认窗口和 `720×520` 最小窗口。 |
| 启动器自更新 | 从本仓库 GitHub Release 下载新版启动器，校验 SHA256 并通过自检后替换。 |

## 快速开始

1. 从 [最新 Release](https://github.com/chrichuang218/codex-windows-cn/releases/latest) 下载 `codex-launcher.exe` 和 `codex-launcher.exe.sha256`。
2. 按下方方式校验 SHA256。
3. 运行 `codex-launcher.exe`，在首屏选择“官方安装”或“便携版”。
   - 官方安装：“助手安装位置”默认是 `%LOCALAPPDATA%\Programs\CodexWindowsCN`，可以直接改写或点“浏览…”选择其他文件夹（需在下载或选择安装包之前选好）。已安装官方应用时直接完成设置。未安装时点“安装 ChatGPT”，按 Windows 提示确认，装好后完成设置；IT 提供的安装包在“其他方式”里选择。
   - 便携版：选择存放位置（自选文件夹、当前用户或所有用户）和保留策略，助手下载并解压。
4. 日常使用点概览的“启动”或“回到”。便携版需要指定版本时，从版本页打开。

无需预装 Node.js、Rust 或开发环境。

## 官方安装与便携版

| | 官方安装 | 便携版 |
| --- | --- | --- |
| 应用位置 | Windows 管理的程序包目录，助手不改动 | 助手管理的 `versions/` 目录 |
| 助手位置 | 默认 `%LOCALAPPDATA%\Programs\CodexWindowsCN`，可改选 | 所选的存放位置 |
| 更新 ChatGPT | 助手下载并校验微软原始安装包，由 Windows 原地更新 | 助手下载并解压新版本 |
| 历史版本 | 无 | 按保留策略保留 |
| Skydive | 需要 Windows 应用身份，只有官方安装可能使用 | 不可用 |
| 卸载助手 | 保留 Windows 中的官方应用及数据 | 删除受管版本，保留登录和用户数据 |

- “官方安装”指当前用户已注册、状态正常且带商店签名的 `OpenAI.Codex`。助手通过 Windows 激活主入口，不直接运行 `WindowsApps` 里的文件。能否使用 Skydive 还取决于账号、权限和初始化状态，可参阅 [OpenAI 使用说明](https://help.openai.com/en/articles/20001745-using-skydive-on-mac-and-windows)。
- 便携版的“自选文件夹、当前用户、所有用户”只决定存放位置和快捷方式范围，三者都是同一种便携版。
- 已有的旧版配置保持便携版，即使系统中已安装官方应用，助手也不会自动切换。想换方式时，先卸载当前助手，再重新运行安装向导选择另一种。
- 官方方式下，如果 Windows 中的官方应用被移除，概览会提示重新下载安装，不会改用便携版。
- 官方方式的“助手安装位置”只放中文助手、`updater.json` 和下载的安装包，ChatGPT 与 Skydive 仍由 Windows 管理。可选当前用户可写的本机文件夹（其他盘符、中文、空格、`%` 都可以；`%` 不会展开为环境变量），不能选系统、Program Files、ProgramData、临时文件夹，桌面、文档等用户文件夹本身，便携版或另一套助手的目录、装有其他文件的文件夹（包括已有同名 `codex-launcher.exe` 但没有助手设置的文件夹，助手不会覆盖它），以及链接、重定向或网络位置。助手不会为自定义位置申请管理员权限；以管理员身份运行时只能用默认位置。浏览选择的文件夹不叫 `CodexWindowsCN` 时，会在其中新建 `CodexWindowsCN`。已安装的助手始终使用自己所在的文件夹，旧安装不会迁移。
- 设计细节见 [ADR 0005](docs/adr/0005-official-package-direct-download-and-windows-install.md) 和 [ADR 0006](docs/adr/0006-one-click-official-update-with-safe-release-and-restore.md)。

### 官方安装包：下载、校验、安装

公司电脑常常不能使用 Microsoft Store，因此官方方式不依赖商店客户端。

1. **下载或选择**：助手从微软官方投递服务器直连下载当前平台的原始 `OpenAI.Codex` MSIX，也可以选择 IT 提供的安装包。微软接口给出的版本不高于 Windows 中已安装的版本时，不会下载。已经下载并校验过的文件直接复用。选择本地安装包不需要联网：已安装官方版时，即使无法联网、更新检查失败或只查到当前版本，“其他方式”里也有“使用本地安装包”。
2. **校验**：检查产品、发布者、架构、版本，并用 Windows 签名校验确认签名证书属于该发布者、证书链为微软根证书。文件名和 `AppxSignature.p7x` 是否存在都不作为可信依据。校验通过的文件保存在助手安装位置下的 `official-packages\`（默认 `%LOCALAPPDATA%\Programs\CodexWindowsCN\official-packages\`），旁边有同名的 `.verified.json` 校验记录（含 SHA-256）。这个文件夹里你或 IT 放的文件不会被覆盖或删除：助手只清理自己留有校验记录且内容未变的安装包。
3. **安装**：下载更新时，校验通过后自动继续。当前账户是管理员时经一次 UAC 确认，由 Windows 包管理器安装到当前账户；否则打开 Windows 应用安装程序，由你核对发布者和版本后确认。
4. **旧版正在使用**：助手先让 Windows 准备好新版，期间 ChatGPT 可继续使用。ChatGPT 正在运行时按钮为“更新并重启 ChatGPT”，点击后不用你手动退出，留在系统托盘里也一样：助手先请求关闭窗口，空闲 5 秒后仍留在后台才结束它，更新成功、失败或取消后都重新打开。它正在执行任务，或窗口在询问是否保存时，助手会等待，你也可以选“立即结束并更新”。官方沙箱服务和浏览器扩展的连接只在切换的几秒内暂停，然后恢复。助手不关闭浏览器和其他程序，也不改浏览器设置。
5. **确认**：是否更新成功以 Windows 实际注册的版本为准。取消、被策略阻止、某项没有恢复，都会如实说明。

公司策略不允许安装时，点“打开安装包位置”，把安装包和校验记录交给 IT。“打开 Microsoft Store”是可选的备用方式。助手不修改系统策略、证书或权限，不打开开发者模式，不静默提权，也不为更新而卸载或降级。
- 设置官方方式时，已被另一套助手使用的开始菜单、桌面快捷方式和卸载入口会保持原样。

## 本地版本管理规则

- Microsoft Store 接口通常只提供当前最新包，因此本项目不承诺在线下载任意历史版本。
- 更新完成后，本机未被清理的旧版本会继续显示在版本页，可独立启动。
- 默认保留最新 5 个有效版本；选择“全部保留”后只由用户手动删除。
- 便携版默认启动版本号最高的本机版本。
- 版本目录中存在 `ChatGPT.exe` 时按 ChatGPT 启动，否则使用旧版 `Codex.exe`。
- 启动指定便携版不会改变下次的默认目标。助手不会清除登录、项目或用户数据。
- 正在运行的版本不可删除；本机只剩一个有效版本时也不可删除。

## 五条主路径

v1 只稳定交付以下五条主路径，不扩展为诊断平台、代理配置器或第三方镜像工具。

| 主路径 | v1 行为 |
| --- | --- |
| 安装 | 选择官方安装或便携版。官方安装使用 Windows 中已注册的应用，未安装时下载并校验微软原始安装包，交给 Windows 安装；便携版选择存放位置，下载官方 Microsoft Store MSIX 并解压到独立版本目录。两者都写入启动器配置。 |
| 代理启动 | 按配置中保存的安装方式启动：官方安装激活 Windows 应用；便携版解析最新或指定的本地版本，并维护 `versions/current` 稳定入口。 |
| 检查更新/更新 | 从 Microsoft Store 接口检查新版本，支持立即更新、稍后提醒、跳过版本和关闭提醒。便携版由助手下载；官方安装由助手下载并校验后交给 Windows 原地更新，并以 Windows 注册版本确认结果。 |
| 卸载 | 明确展示删除与保留内容，只删除启动器管理的版本、缓存、配置，以及指向本目录的快捷方式和卸载入口。官方安装模式保留 Windows 中的官方应用，只删除助手生成的安装包和校验记录。 |
| 自更新 | 检查 `chrichuang218/codex-windows-cn` 的 GitHub Release，下载、校验、自检并替换启动器。 |

## 下载与验证

固定下载地址：

- `codex-launcher.exe`：<https://github.com/chrichuang218/codex-windows-cn/releases/latest/download/codex-launcher.exe>
- `codex-launcher.exe.sha256`：<https://github.com/chrichuang218/codex-windows-cn/releases/latest/download/codex-launcher.exe.sha256>

SHA256 完整性校验：

```powershell
(Get-FileHash .\codex-launcher.exe -Algorithm SHA256).Hash
Get-Content .\codex-launcher.exe.sha256
```

构建来源验证：

```powershell
gh attestation verify codex-launcher.exe --owner chrichuang218
```

Release 产物由 GitHub Actions 构建，并同时发布 SHA256 文件。校验通过只能证明文件来自本仓库对应构建，不能表示它是 OpenAI 官方发布物。

## 官方来源与项目边界

- 不修改、不重新分发 Codex 本体。
- 不打包第三方镜像源，不替换官方 Microsoft Store 分发链路。
- 默认通过 Microsoft Store 接口直连下载；临时网络或传输错误最多尝试 3 次，间隔 1 秒、2 秒，每次从头下载。仍失败时显示错误，不自动切换下载方式或弹出微软登录窗口。
- 高级选项可手动选择 `winget`；它仅以免交互方式下载，需要交互认证时会报错。
- 本地 MSIX 仅作为手动兜底，文件仍应来自可信官方渠道。官方方式下，本地安装包必须通过与直连下载相同的发布者和微软签名校验。
- 启动器只解压并管理用户选择的本机目录，不修改官方应用包内容。
- 不提供任意历史版本的在线下载，不从非官方来源补齐旧包。
- 不在 v1 增加诊断报告、网络加速、代理配置、一键修复或镜像分发能力。

## 安装布局

```text
<root>/
|-- codex-launcher.exe
|-- updater.json
|-- versions/
|   |-- 26.623.13972.0/    # legacy Codex.exe
|   |-- 26.707.3748.0/     # ChatGPT.exe
|   `-- current/           # 指向最新版本的稳定入口
`-- downloads/
```

`updater.json` 保存安装模式、下载方式、当前版本、更新策略、版本保留数量、自更新提醒等运行时配置。

## 卸载说明

卸载前会校验目标目录确实属于本工具管理，避免误删桌面、下载目录、用户目录、`Program Files` 根目录或磁盘根目录。

卸载会删除：

- 已安装的桌面应用版本
- 下载缓存和启动器配置
- 开始菜单快捷方式
- Windows 卸载入口

卸载会保留：

- Codex / ChatGPT 登录和项目数据
- 日志和诊断信息
- 安装目录中非本工具创建的其他文件

正在运行的 `codex-launcher.exe` 无法立刻删除自己。未使用管理员权限卸载时，结果页显示“已卸载，助手程序尚未删除”，并给出这个 exe 的完整路径：中文助手会在 `%TEMP%` 里放一个临时副本，把这个 exe 和安装目录的已打开句柄交给它（不经过命令行解释器，也不传路径）。窗口关闭后，副本只按句柄删除这一个文件；安装目录为空时才删除目录，不会递归删除。如果关闭窗口后文件仍在，请按结果页的路径手动删除。临时副本使用本次新建的唯一文件名（约 5 MB）。Windows 不能删除正在运行的程序，副本结束后也没有别的程序能删除它，所以它会留在 `%TEMP%` 中；结果页会列出它的完整路径，请在关闭窗口半分钟后手动删除。中文助手不会在 `%TEMP%` 里搜索或删除其他文件。使用管理员权限卸载时（例如系统方式安装），助手窗口和提权进程运行的是同一个 exe，所以不使用临时副本：exe 会先在原目录改成唯一名称，再登记为重启后删除，不会误删之后装到同一路径的新文件。任何文件没删掉，结果页都会显示“卸载未完全完成”并列出需要手动删除的路径。

## 从源码构建

需要 Windows、Rust/MSVC 工具链和 Node.js。正式发布包必须使用：

```powershell
.\scripts\package-release.ps1
```

生成产物：

```text
dist/codex-launcher.exe
dist/codex-launcher.exe.sha256
```

发布前验证：

```powershell
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
npm --prefix frontend test
npm --prefix frontend run build
.\scripts\package-release.ps1
```

不要用裸 `cargo build --release` 作为发布包；它可能生成仍指向 Vite 开发服务的 exe。

## 致谢

感谢 [LINUX DO](https://linux.do/) 社区的支持与讨论，以及 [vaportail/codex-windows-updater](https://github.com/vaportail/codex-windows-updater) 项目的启发。

## 许可证

本仓库代码使用 [MIT License](LICENSE)。第三方依赖遵循其各自许可证。

再次强调：本项目是社区开源的 Codex Windows 中文助手，不是 OpenAI 官方项目；它不修改、不重新分发 Codex 本体。
