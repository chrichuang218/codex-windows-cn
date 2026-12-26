# Codex Windows 中文助手 v1 Smoke 验收

本记录用于发布前重复验证 v1 的 **五条主路径**。v1 边界是中文安装更新助手，不包含诊断报告、一键修复、网络检测、代理配置或镜像分发。

## 自动验证

每次发布前运行：

```powershell
cargo test --all-targets
npm --prefix frontend test
npm --prefix frontend run build
cargo tauri build --no-bundle
cargo build
```

## 主路径验收

| 主路径 | 可重复验证方式 |
| --- | --- |
| 安装 | `tests/install_bridge.rs` 覆盖安装默认值、安装请求到 `InstallOptions` 的桥接，以及安装 worker 事件中文化；React 测试覆盖开始安装与进度展示。 |
| 代理启动 | `tests/proxy_bridge.rs` 覆盖可启动路径和无 `Codex.exe` 的中文失败状态；React 测试覆盖启动按钮和启动结果。 |
| 检查更新/更新 | `tests/update_bridge.rs` 覆盖更新状态、延后/跳过动作和更新事件中文化；React 测试覆盖立即更新、稍后、跳过、关闭提醒和完成事件。 |
| 卸载 | `tests/uninstall_bridge.rs` 覆盖卸载确认、安装签名安全阻断和卸载事件中文化；React 测试覆盖删除/保留清单、确认卸载和完成事件。 |
| 自更新 | `tests/launcher_update_bridge.rs` 覆盖 `chrichuang218/codex-windows-cn` release 源、自更新状态、提醒动作和下载/校验/替换事件中文化；React 测试覆盖发布页入口、应用更新和完成事件。 |

## 发布产物

Release workflow 应产出：

- `codex-launcher.exe`
- `codex-launcher.exe.sha256`

发布说明必须包含：

- 不是 OpenAI 官方项目
- 不修改、不重新分发 Codex 本体
- SHA256 校验方式
- GitHub Actions 构建来源验证

## 官方安装与便携版验收

自动测试只使用临时目录和模拟版本，不写注册表、快捷方式，也不调用包管理或商店安装。

| 场景 | 覆盖位置 |
| --- | --- |
| 旧配置无 `runtime` 字段保持便携；未知值报错而不猜测 | `src/config.rs` 单元测试 |
| 便携方式从不启动官方包，官方检测失败也能启动便携；官方方式只激活已注册包，无需 `versions` | `src/proxy.rs` 单元测试 |
| 同版本号的官方和便携进程按来源区分，切换需确认；确认框和等待框写明目标是便携版还是官方版，官方目标的确认和重试不带版本号 | `src/proxy.rs`、React 切换测试 |
| 官方设置只写助手文件和配置，不建 `versions`/`downloads`，不接管便携目录，不覆盖已被占用的入口，只报告实际写入的入口 | `tests/official_setup.rs` |
| 官方更新比较注册版本与商店版本；较低的接口结果不冒充更新；商店未完成、后台已更新、部分更新、包被移除 | `src/updater.rs` 单元测试、React 官方更新测试 |
| 官方与便携卸载项分开；只删除 `InstallLocation` 指向本目录的卸载项；官方卸载保留 Windows 包 | `src/registry.rs` 单元测试、`tests/uninstall_bridge.rs` |
| 未提权卸载：运行中的 exe 通过继承句柄交给 `%TEMP%` 中的临时副本（不经过命令行解释器，不传路径），窗口关闭后只按句柄删除这个 exe，文件夹为空时才删除；临时副本只用本次新建的唯一文件名，不扫描 `%TEMP%`，结束后留在 `%TEMP%`（Windows 不能删除运行中的程序）；结果页显示“已卸载，助手程序尚未删除”并附 exe 与临时副本的完整路径，明确要求手动删除副本，未删除的文件列为残留。提权卸载不使用临时副本，改名后登记重启删除 | `src/cleanup.rs` 单元测试、`src/main.rs` 参数测试、`tests/uninstall_bridge.rs` |
| 官方设置页把另一套安装占用的桌面入口显示为“另一套安装在用”，不提供“创建”；便携设置页不变 | React 设置页测试 |
| 启动器检查更新时，本机版本始终作为“当前”，GitHub 上较旧的标签不会被显示成当前版本 | `tests/launcher_update_bridge.rs` |
| 便携安装选“本地 MSIX”时需要选文件，未选文件不能开始；文件缺失、扩展名不对、文件名无法识别版本有中文提示 | `tests/install_bridge.rs`、React 安装向导测试 |
| 本地 MSIX 只读取原文件：复制到 `downloads` 下新建的唯一文件名（`local-<进程号>-<时间>-<序号>.msix`），所选文件本身就在 `downloads` 中或已有同名文件时都不截断、不覆盖，安装后只清理这个副本；版本号必须是 2 到 4 段纯数字，空值、非数字或 `..` 在复制前就以中文拒绝；复制阶段显示“正在复制本地安装包”；便携安装拒绝已有官方方式助手的目录；完成页按目标目录识别应用，同时有 ChatGPT.exe 和 Codex.exe 时显示 ChatGPT | `src/store/local_file.rs` 单元测试、`tests/extract_paths.rs`、`tests/install_bridge.rs`、React 安装向导测试 |
| 首屏二选一、官方已装/未装、入口占用、官方页无便携页面、便携与旧配置界面不变 | `frontend/src/App.test.tsx` |
| 官方安装包（模拟）：首次安装下载并校验但不安装；更新只接受高于注册版本的答复（4371/5372 交替时重试，三次都不高则不下载）；已校验文件复用不重下；缓存文件被改动后重新下载；错产品、错发布者、错架构、非主包、坏版本号、未签名、签名无效（有 p7x 但 Windows 拒绝）、签名者不符、非微软根全部拒绝且不留文件；商店在下载期间后台更新时报告无需安装；取消下载不留文件；重新校验已下载的安装包时取消，不会报告已就绪，安装包保留；IT 本地包按内容判断（改名成高版本的旧包被拒绝），原文件不变；捆绑包取本机架构的内层版本 | `tests/official_install.rs` |
| 官方安装交付（模拟）：App Installer 拿到的是重新校验过的文件且不视为成功；首次安装无基线；安装前商店已更新则不打开安装程序；校验后被改动的文件不交付并删除；App Installer 取消/策略阻止/不可用（含 `0x80270254`、`0x80070483`，提示带错误码）时保留文件；管理员安装遇到旧版仍在使用时显示提权进程给出的具体程序，取消等待按“已取消”处理并保留文件，旧版提权进程的结果仍能读取；非同一账户不提供管理员安装；管理员安装的取消、应用占用、策略阻止、成功；提权副本必须与已校验文件一致；复核到 Windows 注册新版后才删除安装包，读取状态从不删除文件；内容被改动的文件不交付也不删除，只是不再使用；签名后来不通过但内容未变的文件删除 | `tests/official_install.rs` |
| 安装包文件夹归属（临时目录）：与助手同名的用户/IT 安装包不覆盖、不删除，助手改用 `… (2)` 名字；从文件夹内直接选择的原件保留；无归属标记、无法解析或指向非安装包名的 `.verified.json` 忽略并保留；只清理名字格式正确且带标记的临时文件夹，相似前缀、含子文件夹的保留；文件夹被链接重定向时不读不写，文件夹内的链接不跟随不删除 | `tests/official_install.rs`（链接用例仅在 Unix 运行） |
| 产品发布者 ID 与注册包族一致（`2p2nqsd0c76g0`）；版本号严格四段；`file:///` 路径转义；安装错误码分类；占用提示不再一律说“ChatGPT 正在运行”；打开 App Installer 只用其注册的默认 verb（限 `open`/`Install`） | `src/official_package.rs` 单元测试 |
| 切换新版（模拟时钟）：先暂存再切换；没有占用时不停止任何东西；服务和浏览器连接在切换前释放、切换后恢复；归属不明的程序先等待，然后才请助手窗口退出 ChatGPT，之前不停止任何东西；取消和切换同时发生时只有一个生效，切换失败再次等待时取消重新可用；浏览器约 5 秒重连，抢先重连时最多自动重试 3 次，之后恢复服务并请用户停用扩展，消失超过 8 秒才继续；连接程序不响应时不强制；服务正在运行命令时等待；部署失败也恢复；服务没有恢复时不报“已恢复”；ChatGPT 自己已更新时不再切换；策略或磁盘空间在暂存时拒绝则什么都不动；等待 30 分钟、部署 6 次为上限 | `src/package_in_use.rs` 单元测试 |
| 自动退出 ChatGPT（模拟时钟）：自己会退出的只请求一次；空闲 5 秒后仍在后台的，先结束主进程、再结束剩余部分；关窗后和一开始就在托盘时等待相同，进程陆续退出不重新计时；任务进行中不请求也不结束；这 5 秒内开始任务或出现窗口时停止计时，之后重新计满 5 秒；窗口在询问时一直等用户；对话框没有回答时，无论所属窗口是否隐藏都一直等待，也不请求关闭那个窗口，回答后重新计满 5 秒；只有用户选择后才提前结束；Windows 拒绝时不报已退出；中途重新打开时从头请求。T3 Code 启动的包内程序、便携版、浏览器及其连接程序、同名程序、进程号被复用、创建时间未知的都不结束 | `src/app_exit.rs` 单元测试 |
| 识别对话框（测试自己的窗口，显示在屏幕外，不取得焦点）：附属于隐藏窗口并停用了它的对话框能认出，且不在会收到关闭请求的窗口里；没有显示的、属于其他程序的，以及提示、工具窗口、不能激活的窗口和没有停用所属窗口的浮层都不算。另有一项用真实的 Windows 消息框验证，会短暂显示，默认跳过 | `src/official_exit.rs` 单元测试（仅在 Windows 运行） |
| 正在生成的回答：按会话文件的开始和结束标记判断，正文里出现同样的字样不算，未写完的行不算；文件归属按实际打开它的进程判断；没有会话和读不出会话能分开，读不出的不当作已结束 | `src/active_turns.rs` 单元测试 |
| 常驻的工具（MCP 服务器）：没有任务时不妨碍退出，也从不被请求或结束；正在回答、或会话记录读不出时仍等待；旁边有真正的命令、或工具后来又启动了程序时仍等待；T3 Code 的同名工具不会被检查；只有名字相同、没有启动依据的仍算命令 | `src/app_exit.rs` 单元测试 |
| 工具的识别：程序和参数都与 `config.toml` 一致，或 `mcp` 是子命令；`mcp list`、`git commit -m mcp`、经 shell 执行的命令不算；`.cmd` 程序按 Windows 实际的启动方式识别；配置损坏时不认任何工具；进程号被复用时不读取；用真实进程核对启动命令 | `src/tool_servers.rs` 单元测试（后两项仅 Windows） |
| 取消的边界：取消在前则一定不切换，切换在前则取消返回失败，同时进行 20 次每次只有一个成功；取消后不能再选择“立即结束” | `src/switch_permit.rs`、`src/main.rs` 单元测试 |
| 安装包正在被读取时，无论通过成品名还是第一个名字，成品、硬链接和校验记录都完整保留，释放后全部清理 | `tests/official_install.rs` |
| 占用识别：从 Windows 错误文本取被点名的本包应用；只认带本包身份的进程，包目录里无身份的 `node_repl.exe`、便携版、同名程序都不算；连接程序经 `cmd.exe` 找到浏览器，进程号复用时不认；控制台请求只针对进程号和创建时间都相符的连接程序，浏览器和其他工具一律拒绝；服务的子进程不计 `conhost.exe` 和旧进程号的遗留；`WindowsApps` 之外的同名目录不算官方包 | `src/package_in_use.rs` 单元测试 |
| 一次点击：下载、校验后自动安装，退出 ChatGPT 时不要求用户操作，切换中不能取消也不能启动，完成后按注册版本报告并列出已恢复的项目；失败时没有恢复的项目单独列出；有任务或窗口在询问时才出现“立即结束并更新”；取消太晚时说明会继续完成，不显示已取消；等待其他程序时列出并可取消；提权进程没有结果时不报成功 | `frontend/src/App.test.tsx` |
| 与 ChatGPT 自带更新同步：外部更新后自动刷新并清理；下载途中外部已更新则停止下载，不显示成用户取消；检查结果过期时不提供已安装的版本 | `frontend/src/App.test.tsx` |
| 官方根目录允许预先下载的 `official-packages`；卸载只删其中有助手校验记录且内容未变的安装包、记录和带标记的临时文件夹，同名但无记录的安装包等其他文件保留 | `tests/official_setup.rs`、`src/uninstall.rs` 单元测试 |
| 官方卡片只有一个主按钮和“其他方式”；下载进度和取消；没有管理员权限时走 Windows 安装窗口，版本变化后自动确认；两者都不可用时交给 IT；取消或失败后可重试；准备阶段点取消后，即使安装包恰好已就绪也不自动安装；商店只在“其他方式”里；便携界面不出现官方卡片，不查询官方安装包 | `frontend/src/App.test.tsx` |
| 本地安装包不依赖更新检查：无法联网、只查到当前版本、已延后时都能在“其他方式”里选择；选择文件只校验，安装需再点主按钮；关闭文件选择窗口无变化、不能重复打开、选择失败有说明、同版本被拒绝、取消时先显示“正在取消”直到后台确认 | `frontend/src/App.test.tsx` |
| 提权辅助进程参数 `--deploy-official-package` 只接受两个路径参数；提权进程没有写出结果就退出时按退出码报告（`0xC0000005，内存访问冲突`），不报“找不到文件” | `src/main.rs` 参数测试 |
| 同一进程反复使用部署用的 `Uri`/`PackageManager` 和注册读取（主线程、工作线程交替各 4 轮）不崩溃，结果一致；只读，不部署 | `tests/winrt_lifetime.rs`（仅 Windows，单独的测试进程） |
| 保存成品时不删除临时文件夹中的第一个名字，它与成品是同一个文件（硬链接），不是第二份拷贝；安装包还可能被安装时一直保留，换成新的包、更新完成或卸载时一起清理；安装包仍被其他程序读取时全部保留，下次再清理；下载途中触发的清理不碰正在使用的临时文件夹；取消、拒绝和无需安装时不留文件 | `tests/official_install.rs`、`src/uninstall.rs` 单元测试（仍被读取的用例仅在 Windows 运行） |
| 停过的项目是否恢复，随成功或失败的安装结果一起返回；提权进程的旧结果格式仍能读取 | `tests/official_install.rs` |
| `--ask-browser-host-exit` 只接受进程号和创建时间两个数字；安装进度只在切换前可取消，切换中不写取消标记 | `src/main.rs` 参数测试 |
| 助手安装位置的路径规则：盘符绝对路径，中文、空格、`%` 原样保留且不展开，引号和多余分隔符去掉；拒绝相对路径、网络/设备路径、磁盘根目录、`.`/`..`、非法字符、空格或句点结尾、设备名、超长路径、含已定义环境变量的 `%名称%`；系统/临时文件夹及其子文件夹、用户文件夹本身、保留文件夹、链接后的文件夹；管理员运行时只接受默认位置；可写检查只报告本次新建的文件夹，失败不留空文件夹 | `src/official_location.rs` 单元测试 |
| 自选助手位置：检查不创建文件夹；含中文、空格、`%` 的文件夹完成设置后再次检查沿用已有设置；另一套助手目录内、装有其他文件的文件夹、目录联接后的文件夹被拒绝；浏览选择时追加 `CodexWindowsCN`（已是该名或已有官方设置时不追加）；没有官方 `updater.json` 时已有 `codex-launcher.exe`（任意大小写）、`codex-launcher.new.exe` 或 `codex-launcher.old.exe` 的文件夹被拒绝，文件内容不变、不写配置（已有向导下载的安装包也一样）；仅前缀相同的文件（如 `codex-launcher-notes.txt`、`codex-launcher.exe.bak`）按其他文件拒绝；助手自己的写入探测和待重启删除文件不妨碍设置；已有官方设置时替换自己的 `codex-launcher.exe`；`official-packages` 是目录联接、`updater.json` 或 `codex-launcher.exe` 是文件链接（需开发者模式，否则跳过）时拒绝，链接目标不变；安装包只在所选文件夹中，另一文件夹看不到；换位置后只清理助手自己的安装包和为它新建的空文件夹，已有 `updater.json` 的文件夹不清理 | `tests/official_setup.rs`、`tests/official_install.rs` |
| 官方助手文件夹只按确切文件名认定助手自己的文件（大小写不敏感），探测文件和待重启删除文件名须完全符合助手的命名格式；位置提示中的本机路径不带 `\\?\` 前缀 | `src/installer.rs`、`src/official_location.rs` 单元测试 |
| 提权安装只读取 `official-packages` 中按助手命名规则命名的普通文件；向导中官方命令没有所选文件夹时拒绝，不退回默认目录，真实规则拒绝临时文件夹 | `src/official_package.rs` 单元测试、`src/main.rs` 测试 |
| 官方向导的助手安装位置：未注册时在下载/本地导入前可改写或浏览；下载、导入、状态、打开文件位置、交给 Windows、清理、入口检查、完成设置和完成页“启动”都使用所选文件夹；处理安装包期间不能更换；换文件夹后不显示、不安装上一个文件夹的安装包，恢复默认后重新出现；被拒绝的位置显示原因并禁用下载、导入和完成设置；关闭浏览窗口不改变；已安装的官方助手只用自己的文件夹，不出现位置输入 | `frontend/src/App.test.tsx` |

### 在隔离目录验证官方选择的持久化

在已注册官方包的 Windows 用户下运行：

```powershell
cargo test --test official_setup -- --include-ignored --nocapture
```

`registered_package_choice_persists_in_an_isolated_folder` 读取当前用户真实注册的版本，在系统临时目录中完成官方设置并重新读取配置，确认 `runtime` 为 `official`、版本与注册版本一致且没有 `versions` 目录。测试使用 `OfficialSetupOptions::files_only`，不写开始菜单、桌面快捷方式或卸载项，也不触碰 `%LOCALAPPDATA%\Programs\CodexWindowsCN`。输出的临时目录可手动检查后删除。

### 只校验真实微软安装包（不安装）

对已下载的原始 MSIX 运行（可一次传多个）：

```powershell
cargo run --example verify_official_msix -- "D:\pkgs\OpenAI.Codex_26.1215.4371.0_x64__2p2nqsd0c76g0.msix" "D:\pkgs\OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.msix"
```

它和助手用同一套代码：读取清单身份，用 Windows `WinVerifyTrust` 校验签名，核对签名者和微软根证书，计算 SHA-256，并显示相对当前注册版本是否会作为更新提供（4371 不会，5372 会）。接着在 `%TEMP%` 的新文件夹里复制一份，改动 1 个字节后再校验，这份副本必须被拒绝，用完即删。程序只读取注册信息，不调用 App Installer、包管理器或商店，不写注册表，也不改动原文件。预期输出“全部检查通过，没有安装或修改任何内容”。篡改副本这一步会逐行打印 `[篡改检查 +秒数]`：开始写入、开始校验、校验结束及用时、临时副本是否删除。Windows 对改动过的 400 MB 包可能要几分钟才返回 `0x80096010`，属于已知延迟，等到“校验结束”即可。

需要看清慢在哪一步时，先设置环境变量再运行，每一步的开始、结束和用时会输出到 stderr（读取清单、WinVerifyTrust VERIFY 及返回码、WinVerifyTrust CLOSE、SHA-256），不改变任何检查：

```powershell
$env:CODEX_VERIFY_TRACE = "1"
cargo run --locked --example verify_official_msix -- "<篡改测试用的包>"
Remove-Item Env:CODEX_VERIFY_TRACE
```另外还会显示 App Installer 是否可用，以及“管理员安装（同一账户提权）”是否会提供，这两项只是查询。

同样的检查也可以用测试方式运行：

```powershell
$env:CODEX_OFFICIAL_MSIX = "D:\pkgs\OpenAI.Codex_26.1215.4371.0_x64__2p2nqsd0c76g0.msix;D:\pkgs\OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.msix"
cargo test --test official_install real_package_files_verify_only -- --ignored --nocapture
```

建议再验证两种反例：把一个非 OpenAI 的商店 MSIX（或自签名 MSIX）传给 example，应分别报“不是 ChatGPT 官方应用”或签名/发布者不符；把 4371 改名成 `OpenAI.Codex_99.0.0.0_x64__2p2nqsd0c76g0.msix`，显示的版本仍是 4371。

### 真机核对 App Installer 打开方式和占用识别（不部署）

```powershell
# 只读：校验文件，显示 .msix 的 App Installer ProgID 和 verb，列出当前会话中带官方安装身份的进程
cargo run --example open_app_installer -- "D:\pkgs\OpenAI.Codex_26.1215.8310.0_x64__2p2nqsd0c76g0.msix"
# 再加 --open：用“用 Windows 安装窗口打开”同一段代码打开 Windows 的确认页；不想安装就直接关闭那个窗口
cargo run --example open_app_installer -- "D:\pkgs\OpenAI.Codex_26.1215.8310.0_x64__2p2nqsd0c76g0.msix" --open
```

预期：显示的 ProgID 与 `HKCR\.msix\OpenWithProgids` 中 App Installer 的一致，verb 为 `open`；`--open` 弹出“更新 ChatGPT？”确认页（与 `Invoke-Item` 相同），不再出现 TWinUI 5961 / `0x80270254`。进程列表与 `tasklist /apps` 中 OpenAI.Codex 的进程一致：浏览器扩展连接程序显示由哪个浏览器启动；其他工具从包目录启动、但没有包身份的进程（如 `node_repl.exe`）不出现。

同一进程多次使用 WinRT（v0.1.25 提权进程第二次部署时 0xC0000005 崩溃的原因，只读，不部署）：

```powershell
cargo test --test winrt_lifetime                 # 助手的代码：应通过
cargo run --example winrt_lifetime               # 同上，逐轮打印 URI、本账户注册版本和 App Installer 检查结果，最后显示“通过”
cargo run --example winrt_lifetime -- --old      # 对照：v0.1.25 的进出公寓方式，只创建 Uri；受影响的机器在第 2 轮以 0xC0000005 退出
```

### 保存等待的复测与定位

真实下载，注册信息用模拟值，不安装。会输出“保存用时”，超过 10 秒即失败；最后的“已删除临时文件夹，用时”显示这次 Windows 是否让删除等待：

```powershell
$env:CODEX_OFFICIAL_ACCEPTANCE_NETWORK = "1"
$env:CODEX_VERIFY_TRACE = "1"
cargo test --release --locked --test official_acceptance microsoft_download_against -- --ignored --nocapture --test-threads=1
Remove-Item Env:CODEX_VERIFY_TRACE, Env:CODEX_OFFICIAL_ACCEPTANCE_NETWORK
```

删除用了几分钟而保存不到 1 秒，才算证明修复有效。两者都很快，只说明这次没有遇到等待：同一个包第二次下载时出现过这种情况，需要用下一个新版本再测。

打包后的 exe 没有控制台，要看每一步用时，可把 stderr 写到文件：

```powershell
$env:CODEX_VERIFY_TRACE = "1"
Start-Process .\dist\codex-launcher.exe -RedirectStandardError "$env:TEMP\codex-trace.log"
Remove-Item Env:CODEX_VERIFY_TRACE
```

要确认是谁让 Windows 等待，在复测期间另开管理员 PowerShell 记录 Defender 的扫描（只记录，不改设置；其他杀毒软件不适用）。用时最长的扫描若正是这个 `.msix`，且时长与删除等待相符，才能归因于 Defender：

```powershell
New-MpPerformanceRecording -RecordTo "$env:TEMP\codex-defender.etl"   # 复测结束后按 Enter
Get-MpPerformanceReport -Path "$env:TEMP\codex-defender.etl" -TopFiles 5 -TopScansPerFile 3
```

### 一键更新真机验收

按顺序执行，前一步不符合预期就停下，不进入下一步。第 1 到 4 步不安装任何东西，已是最新版本时也能执行；第 5、6 步需要有更高的版本，不要为了验收而降级或重装。

**1. 只读查看占用**（普通权限）

```powershell
cargo run --example official_update_blockers
```

应列出当前会话中带官方身份的程序、浏览器连接程序及启动它的浏览器、服务 `CodexSandboxService.OpenAI.Codex` 的状态。T3 Code 的 `node_repl.exe` 不应出现。“更新时会自动退出的程序”只应有 `WindowsApps` 中官方包目录里的 ChatGPT、Skydive 及其附带程序；出现 T3 Code、Ego 或便携版的进程就停下反馈。空闲时服务应显示“已确认属于官方安装”和“正在运行的命令：无”。如果没有任务时也长期列出命令，助手会一直等待，请记录进程名反馈。

再确认“正在进行的任务”能识别，不会关闭任何东西：

- 在 ChatGPT 里开始一个需要几十秒的任务，期间再运行一次：“现在的状态”应为 `Busy([…])`，包含“正在生成回答或执行任务”。任务结束后再运行，不应再出现这一项。
- 只有 T3 Code 中的 Codex 会话在运行时，不应出现这一项。
- “由 ChatGPT 的 codex.exe 启动的工具”应列出常驻的 MCP 服务器和识别依据，父进程必须是官方 `codex.exe`。T3 Code 启动的同名程序不应出现。
- 任务结束、只剩这些工具时，状态应为 `Asking`（有窗口）或 `Finishing`（只在托盘），不再是 `Busy`。若仍为 `Busy(["正在运行 …"])`，说明有程序没有认出来，请反馈程序名和它的启动参数（隐去密钥）。
- 让 ChatGPT 调用一次其中的工具，执行期间状态应为 `Busy`，包含“正在生成回答或执行任务”。
- 若第一项没有识别出来，不要在有任务时执行第 4、5 步，并反馈。

**2. 浏览器连接程序**（普通权限，会短暂断开浏览器扩展，先确认没有任务在控制浏览器）

```powershell
cargo run --example official_update_blockers -- --browser
```

预期几秒内全部退出，约 5 秒后重新出现，“没有重新连接”为空，浏览器保持打开。记录“退出”和“重新出现”的时间，两者之差就是切换可用的时间。若显示没有退出，说明连接程序不响应 Ctrl+C，更新时会改为提示手动停用扩展。

**3. 沙箱服务**（管理员 PowerShell，会停止并重新启动服务，先确认没有沙箱任务）

```powershell
cargo run --example official_update_blockers -- --service
```

预期显示 `Paused`，随后“重新启动：Ok(())”，`running: true`。再用 `Get-Service CodexSandboxService.OpenAI.Codex` 核对。

**4. 退出并重新打开 ChatGPT**（普通权限，不更新；先保存内容，确认没有任务）

记录 Ego 和 T3 Code 的进程号，然后执行：

```powershell
cargo run --example official_update_blockers -- --quit
Get-Process ego, "T3 Code" | Select-Object Name, Id         # 进程号不变
```

预期先“请求关闭 … 个进程的窗口”，进入 `Finishing` 约 5 秒后“结束进程”，随后“已全部退出”（6710 上合计约 7 秒），ChatGPT 自动重新打开，结果为 `restored: ["ChatGPT"]`。记录各行时间。没有出现“结束进程”，说明 ChatGPT 在 5 秒内自己退出了，也正常。

有常驻工具时，“原来的工具 … 仍在运行”应为空：它们应随 ChatGPT 自行结束，助手不结束它们。仍有剩余时记录进程名和是否“带官方身份”；带官方身份的会让更新继续等待，请反馈。T3 Code 的同名工具进程号应不变。

再各做一次：

- ChatGPT 只留在系统托盘时执行：同样约 5 秒后出现“结束进程”，不需要手动操作托盘。
- ChatGPT 没有运行时执行：不请求、不结束，也不打开它，`restored` 为空。
- ChatGPT 正在执行任务时执行：应停在 `Busy`，任务不受影响；结束后自动继续。不想继续就按 Ctrl+C，此时还没有关闭任何东西。
- 对话框识别：先用测试自己的消息框验证。它会短暂显示并自己关闭，不涉及 ChatGPT：

  ```powershell
  cargo test --lib official_exit -- --include-ignored
  ```

  再在 ChatGPT 中打开“添加文件”之类的 Windows 文件选择窗口，不选文件，执行不带参数的 `official_update_blockers`（只读）。“现在的状态”应为 `Window`，文件选择窗口保持打开；取消它之后再执行，应恢复为 `Asking`。若打开时仍为 `Asking`，说明 ChatGPT 的对话框没有停用所属窗口，请停下反馈。
- 鼠标停在 ChatGPT 的托盘图标上显示提示，或打开它的托盘菜单时执行不带参数的命令：状态不应为 `Window`（主窗口已隐藏时应为 `Finishing`）。

**5. 一键更新**（有更高版本时，使用 `package-release.ps1` 生成的 exe）

保持 Ego、T3 Code 和 ChatGPT 运行，扩展保持启用。先记录 Ego 和 T3 Code 的进程号、服务状态和目标版本。

- 概览应只有“更新并重启 ChatGPT”和“其他方式”两个按钮。
- 点主按钮，依次应看到：下载进度、校验、一次 UAC、“正在准备新版”（此时 ChatGPT 仍可使用）、“正在退出 ChatGPT”（不需要任何操作）、“正在切换到新版”、“正在恢复”。
- 完成后应显示“已更新到 …”和“已恢复：…”，其中包括 ChatGPT，它的窗口自动打开。
- 核对：

```powershell
(Get-AppxPackage OpenAI.Codex).Version                      # 目标版本
Get-Service CodexSandboxService.OpenAI.Codex                # 与更新前相同
Get-Process ego, "T3 Code" | Select-Object Name, Id         # 进程号不变
```

- 扩展应自动重新连接，不需要手动停用或启用。若中途改为请你停用扩展，记录切换用时（事件日志 `Microsoft-Windows-AppXDeploymentServer/Operational`）和第 2 步的时间差。

**6. 取消、失败和外部更新**（需要有更高版本时进行）

- 在“正在退出 ChatGPT”时点“取消”。只允许两种结果：显示“已取消，没有更新”，版本不变，ChatGPT 重新打开；或显示“点取消时已经开始切换…”，更新完成。记录点击时间和版本，两者混在一起就是缺陷。
- 在“正在准备新版”或“等待 …”时点“取消”：版本不变，服务状态不变，已校验的安装包仍在；再点主按钮不重新下载。
- UAC 选“否”：提示没有获得管理员权限，可直接重试。
- “正在准备新版”时关闭助手窗口：助手直接关闭，提权进程自行结束，没有安装。“正在退出 ChatGPT”时关闭：窗口先最小化，重新打开 ChatGPT 后助手退出。
- 更新前没有运行 ChatGPT：更新后不应打开它。
- 在 ChatGPT 左下角更新，助手窗口保持可见：几秒内应显示“已更新到 …，这里已同步”，主按钮消失。
- 非管理员账户：主按钮应打开 Windows 安装窗口；确认后回到助手，状态自动更新。

### Windows 人工验收

1. 运行 `cargo test --lib installed_windows_package -- --ignored --nocapture`，核对真实包名、主入口和 Skydive 组件。官方应用运行时执行 `cargo test --lib detect_real_official_window -- --ignored --nocapture`。
2. 在没有助手配置的测试账户中运行助手：首屏应只出现“官方安装（推荐）”和“便携版”。选官方后不应出现便携位置、保留策略页面，也不应下载。已有另一套助手占用的快捷方式和卸载项应标“已存在”且不可勾选，列表下方只出现一条“…已由另一套安装使用，本次保持原样”。
3. 使用已有便携配置（含旧版无 `runtime` 字段的配置）运行助手：界面应与 v0.1.24 相同，不出现官方卡片或选择框，启动的是便携副本。
4. 官方方式概览只有一个“启动/回到”按钮和一张更新卡片。有更新时卡片上只有主按钮和“其他方式”。不想更新时**不要点主按钮**，它会在校验后直接安装；只验证下载时，可在下载进行中点“取消”，应提示“已取消，没有保留未完成的文件”，`official-packages` 中没有残留。
5. 断网（或让更新检查失败）后打开官方概览：卡片显示检查失败和“检查更新”，“其他方式”中只有“使用本地安装包”。直接关闭文件选择窗口，界面不应变化；选择不高于当前版本的安装包应被拒绝并可再次选择；选择更高版本应显示“新版 … 已准备好”，此时还没有安装，“其他方式”中的“打开安装包位置”应打开含安装包和同名 `.verified.json` 的文件夹。校验进行中点“取消”，应显示“正在取消…”直到后台结束，然后才显示“已取消”。重启助手后，已校验的安装包应直接可用，不重新下载。
   文件保护：先删除上一轮开发版留下的 `official-packages` 内容（旧版校验记录没有归属标记，新版本不会再使用或删除它们）。在 `official-packages` 中放一份 5372 的拷贝并命名为 `OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.msix`，另放一个 `.staging-old` 文件夹，再用“使用本地安装包”选择 5372：助手的副本应命名为 `… (2).msix`，你的文件和文件夹大小、修改时间不变。在测试副本里执行卸载后，它们仍应保留，结果页列出该文件夹。
6. 便携方式从版本页切换版本：先取消，再确认。若关闭后应用仍在托盘，确认取消等待不会启动目标；再次确认后从托盘退出，核对助手自动继续启动。助手不应强制结束其他进程。
7. 卸载使用测试副本：官方方式核对 Windows 官方包仍注册、另一套助手的快捷方式和卸载项仍在。不卸载真实商店包。未提权卸载后结果页应为“已卸载，助手程序尚未删除”，并显示 exe 完整路径；关闭窗口约数秒后，核对测试目录中的 `codex-launcher.exe` 已删除，且目录只在为空时被删除，结果页列出的临时副本（`%TEMP%` 中的 `codex-windows-cn-uninstall-<进程号>-<时间>-<序号>.exe`）预期仍在，结果页应写明需要手动删除；半分钟后它应已不再运行，可以手动删除。系统方式卸载时结果页应为“已卸载，重启后删除助手程序”，`%TEMP%` 中不应出现新的临时副本。另在 `%TEMP%` 放一个 `codex-windows-cn-uninstall-1-1-0.exe` 测试文件，卸载后它必须原样保留。若测试目录中放有其他文件，目录和这些文件应保留。另用含空格、中文和 `%` 的目录各测一次。
8. 设置页左下角和“启动器更新”显示的当前版本应等于本机 exe 版本（本地构建比 GitHub 最新版高时也一样）。
9. 官方安装的助手安装位置（使用测试账户，**不要点“安装 ChatGPT”或“立即更新”**，不改真实安装）：
   - 官方设置页应显示“助手安装位置”（默认 `%LOCALAPPDATA%\Programs\CodexWindowsCN`）和“浏览…”。点“浏览…”应打开 Windows 文件夹选择窗口；直接关闭不改变路径；选择 `D:\测试 目录` 后路径应变为 `D:\测试 目录\CodexWindowsCN`。
   - 依次输入并确认提示：`C:\Program Files\X`、`%LOCALAPPDATA%\X`（应提示填写以盘符开头的完整路径）、`D:\%TEMP%\X`（应提示会被当作环境变量展开）、桌面本身、一个装有其他文件的文件夹、某个便携版目录及其子文件夹、网络驱动器、一个目录联接后的文件夹；新建测试文件夹并放入一个改名为 `codex-launcher.exe` 的无关文件（应提示“已有同名程序 codex-launcher.exe，但没有中文助手的设置…”），以及只放一个 `codex-launcher-备份.txt` 的文件夹（应提示“已有其他文件”）。每次都应显示中文原因，提示中的路径不带 `\\?\` 前缀（如“不能直接使用‘桌面’文件夹（C:\Users\…\Desktop）”），“安装 ChatGPT”“使用本地安装包”和“完成设置”不可点，“恢复默认位置”可恢复。放有 `codex-launcher.exe` 的测试文件夹在操作后大小和修改时间不变，也没有出现 `updater.json`。
   - 输入 `D:\测试 目录\100% 中文助手`（文件夹尚不存在）后，“使用本地安装包”选择测试包 5372：校验通过后文件夹才被创建，`official-packages` 中有安装包和 `.verified.json`；“打开安装包位置”打开的是这个文件夹中的 `official-packages`；默认目录 `%LOCALAPPDATA%\Programs\CodexWindowsCN` 中不应新增任何文件。校验进行中输入框和“浏览…”不可用。
   - 换成另一个文件夹，安装包卡片应回到初始状态；换回原文件夹，已校验的包应重新出现。
   - 已注册官方应用的测试账户：在自选文件夹完成设置（勾选开始菜单、两个桌面快捷方式和卸载入口）。完成页显示所选文件夹；点“启动 ChatGPT”正常启动。之前选过的、只放过安装包的文件夹应只剩别人放的文件（若有），为它新建的空文件夹被删除。核对开始菜单和桌面快捷方式指向所选文件夹的 `codex-launcher.exe`，“设置 → 应用”中的“Codex Windows 中文助手（官方安装）”卸载项 `InstallLocation` 为所选文件夹。
   - 从开始菜单重新打开助手。官方概览和设置页不显示安装位置，用任务管理器“详细信息”中 `codex-launcher.exe` 的“打开文件所在的位置”核对，应为所选文件夹；“使用本地安装包”后“打开安装包位置”应打开该文件夹的 `official-packages`；检查更新、更新提醒设置写入该文件夹的 `updater.json`；助手自更新替换的是该文件夹中的 exe，重启后仍从该文件夹运行。
   - 从“设置 → 应用”卸载：只删除所选文件夹中的助手文件和助手生成的安装包，Windows 中的官方应用保留，默认目录不受影响。
   - 以管理员身份运行未安装的助手：官方设置页选择非默认位置应提示只能使用默认位置，且不弹出 UAC。
   - 已安装在默认位置的旧用户升级到本版后：按上面的方法核对，助手仍从默认目录运行，没有迁移或新建其他目录。
10. 便携安装选“高级选项 → 下载方式 → 本地 MSIX”：应出现文件路径和“选择文件”，未选文件时“安装”不可点。125% 缩放下“保留版本”“下载方式”标签不应折行。用测试目录中的官方包（如 26.1215.4371.0）安装到另一个测试目录：复制阶段标题为“正在复制本地安装包”，完成页为“ChatGPT 便携版已安装 / 启动 ChatGPT”，所选 MSIX 的大小和修改时间不变；把 MSIX 放到目标的 `downloads` 中再装一次，原文件仍在且未被截断。
