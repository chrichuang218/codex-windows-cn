import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, test, vi } from "vitest";
import { App } from "./App";
import { LoadingSplash } from "./components/Shell";
import type {
  AppBridge,
  AppStatus,
  InstallEvent,
  InstallRequest,
  InstallerDefaults,
  LaunchInstalledRequest,
  LaunchRequest,
  LauncherUpdateEvent,
  OfficialInstallMethod,
  OfficialInstallProgress,
  OfficialInstallResult,
  OfficialPackageEvent,
  OfficialPackageSource,
  OfficialSetupRequest,
  ProxyLaunchResult,
  ProxyLaunchStatus,
  RuntimeStatus,
  UninstallEvent,
  UpdateEvent,
  VersionInventory
} from "./bridge";

const installerDefaults: InstallerDefaults = {
  officialRoot: "C:\\Users\\tester\\AppData\\Local\\Programs\\CodexWindowsCN",
  recommendedMode: "user",
  recommendedFetcher: "direct",
  modes: [
    {
      mode: "portable",
      label: "自选文件夹",
      defaultRoot: "D:\\Tools\\CodexPortable",
      createShortcut: false,
      createDesktopShortcut: false,
      createAssistantDesktopShortcut: false,
      registerUninstall: false,
      keepVersions: 5,
      keepAllVersions: false,
      useCurrentJunction: true
    },
    {
      mode: "user",
      label: "当前用户",
      defaultRoot: "C:\\Users\\tester\\AppData\\Local\\Codex",
      createShortcut: true,
      createDesktopShortcut: true,
      createAssistantDesktopShortcut: false,
      registerUninstall: true,
      keepVersions: 5,
      keepAllVersions: false,
      useCurrentJunction: true
    },
    {
      mode: "system",
      label: "所有用户",
      defaultRoot: "C:\\Program Files\\Codex",
      createShortcut: true,
      createDesktopShortcut: true,
      createAssistantDesktopShortcut: false,
      registerUninstall: true,
      keepVersions: 5,
      keepAllVersions: false,
      useCurrentJunction: true
    }
  ],
  fetchers: ["direct", "winget", "localFile"]
};

const appStatus: AppStatus = {
  productName: "Codex Windows 中文助手",
  v1Boundary: "中文安装更新助手",
  mainPaths: ["install", "proxyLaunch", "checkAndUpdate", "uninstall", "launcherSelfUpdate"]
};

const updateStatus = {
  kind: "available" as const,
  title: "发现 ChatGPT 新版本",
  message: "当前版本 1.0.0，可更新到 1.2.0",
  currentVersion: "1.0.0",
  latestVersion: "1.2.0",
  productName: "ChatGPT",
  actions: [
    "updateNow" as const,
    "notNow" as const,
    "skipThisVersion" as const,
    "snoozeOneDay" as const,
    "snoozeSevenDays" as const,
    "never" as const
  ]
};

const launchedResult: ProxyLaunchResult = {
  launched: true,
  switchRequired: false,
  version: "1.2.0",
  productName: "ChatGPT",
  runningVersions: [],
  message: "已启动 ChatGPT 1.2.0"
};

const versionInventory: VersionInventory = {
  productName: "ChatGPT",
  root: "C:\\Users\\tester\\AppData\\Local\\Codex",
  defaultVersion: "1.2.0",
  runningVersions: [],
  keepVersions: 5,
  keepAllVersions: false,
  updatePolicy: "daily",
  desktopShortcutExists: false,
  assistantDesktopShortcutExists: false,
  takenEntries: [],
  fetcher: "direct",
  useCurrentJunction: true,
  versions: [
    {
      version: "1.2.0",
      appKind: "chatGpt",
      productName: "ChatGPT",
      executable: "C:\\Users\\tester\\AppData\\Local\\Codex\\versions\\1.2.0\\ChatGPT.exe",
      sizeBytes: 1_820_000_000,
      installedAtUnix: 1_783_650_000,
      isDefault: true,
      isRunning: false,
      canDelete: true
    },
    {
      version: "1.0.0",
      appKind: "codex",
      productName: "Codex",
      executable: "C:\\Users\\tester\\AppData\\Local\\Codex\\versions\\1.0.0\\Codex.exe",
      sizeBytes: 1_640_000_000,
      installedAtUnix: 1_783_000_000,
      isDefault: false,
      isRunning: false,
      canDelete: true
    }
  ]
};

const uninstallConfirmation = {
  title: "确认卸载 Codex Windows 中文助手",
  root: "C:\\Users\\tester\\AppData\\Local\\Codex",
  deleteItems: ["已安装的桌面应用版本", "下载缓存", "启动器配置"],
  preserveItems: ["Codex/ChatGPT 登录数据", "日志和诊断信息"]
};

const uninstallStatus = {
  kind: "ready" as const,
  title: "可以卸载",
  message: "将只删除启动器管理的文件"
};

const launcherUpdateStatus = {
  kind: "available" as const,
  title: "发现启动器新版本",
  message: "当前版本 0.1.2，可更新到 0.2.0",
  currentVersion: "0.1.2",
  latestVersion: "0.2.0",
  releaseUrl: "https://github.com/chrichuang218/codex-windows-cn/releases/tag/v0.2.0",
  actions: [
    "updateNow" as const,
    "viewRelease" as const,
    "notNow" as const,
    "skipThisVersion" as const,
    "snoozeOneDay" as const,
    "snoozeSevenDays" as const,
    "never" as const
  ]
};

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("Codex Windows 中文助手 shell", () => {
  test("an older check finishing cannot release a newer pending check", async () => {
    let resolveOld!: (value: typeof updateStatus) => void;
    let resolveNew!: (value: typeof updateStatus) => void;
    const checkUpdateStatus = vi.fn()
      .mockResolvedValueOnce(updateStatus)
      .mockImplementationOnce(() => new Promise(resolve => { resolveOld = resolve; }))
      .mockImplementationOnce(() => new Promise(resolve => { resolveNew = resolve; }))
      .mockResolvedValue(updateStatus);
    render(<App bridge={makeBridge({ installed: true, checkUpdateStatus })} />);
    const remind = await screen.findByRole("button", { name: "稍后提醒" });
    fireEvent.click(remind);
    await waitFor(() => expect(checkUpdateStatus).toHaveBeenCalledTimes(2));
    fireEvent.click(remind);
    await waitFor(() => expect(checkUpdateStatus).toHaveBeenCalledTimes(3));
    await act(async () => { resolveOld(updateStatus); });
    fireEvent.click(screen.getByRole("button", { name: "检查更新" }));
    expect(checkUpdateStatus).toHaveBeenCalledTimes(3);
    await act(async () => { resolveNew(updateStatus); });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "检查更新" })); });
    expect(checkUpdateStatus).toHaveBeenCalledTimes(4);
  });

  test("an unavailable known update displays its reason without offering installation", async () => {
    render(<App bridge={makeBridge({ installed: true, checkUpdateStatus: async () => ({
      ...updateStatus, kind: "error", title: "暂未获取到此前发现的新版",
      message: "此前发现版本 1.3.0，本次仅获取到 1.2.0，请稍后重新检查。", actions: []
    }) })} />);
    await screen.findByRole("button", { name: "检查更新" });
    expect(screen.getByText("此前发现版本 1.3.0，本次仅获取到 1.2.0，请稍后重新检查。")).toBeVisible();
    expect(screen.queryByRole("button", { name: "立即更新" })).toBeNull();
    expect(screen.queryByText("已同步")).toBeNull();
  });

  test("manual check after an overlapping update agrees with restart", async () => {
    let resolveOldCheck!: (status: typeof updateStatus) => void;
    let emitUpdate!: (event: UpdateEvent) => void;
    const newer = { ...updateStatus, currentVersion: "1.2.0", latestVersion: "1.3.0", message: "可更新到 1.3.0" };
    const checkUpdateStatus = vi.fn()
      .mockResolvedValueOnce(updateStatus)
      .mockImplementationOnce(() => new Promise((resolve) => { resolveOldCheck = resolve; }))
      .mockResolvedValue(newer);
    const bridge = makeBridge({ installed: true, checkUpdateStatus,
      onUpdateEvent: (handler) => { emitUpdate = handler; return () => {}; }
    });
    const app = render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "稍后提醒" }));
    await waitFor(() => expect(checkUpdateStatus).toHaveBeenCalledTimes(2));
    fireEvent.click(screen.getByRole("button", { name: "立即更新" }));
    act(() => emitUpdate({ kind: "done", title: "更新完成", detail: "安装成功", progress: 1, version: "1.2.0", message: null }));
    await act(async () => { resolveOldCheck(updateStatus); });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "检查更新" })); });
    const manualRequests = checkUpdateStatus.mock.calls.length;
    const manualShowsUpdate = screen.queryByRole("button", { name: "立即更新" }) !== null;
    app.unmount();
    render(<App bridge={bridge} />);
    await screen.findByRole("button", { name: "立即更新" });
    expect(manualRequests).toBe(3);
    expect(manualShowsUpdate).toBe(true);
  });

  test("manual app check bypasses policy, shows local progress and allows retry after failure", async () => {
    let rejectCheck: (cause: Error) => void = () => {};
    const checkUpdateStatus = vi.fn((manual?: boolean) => manual
      ? new Promise<typeof updateStatus>((_resolve, reject) => { rejectCheck = reject; })
      : Promise.resolve(updateStatus));
    const startUpdate = vi.fn(async () => ({ accepted: true }));
    render(<App bridge={makeBridge({ installed: true, checkUpdateStatus, startUpdate })} />);
    const button = await screen.findByRole("button", { name: "检查更新" });
    fireEvent.click(button);
    expect(checkUpdateStatus).toHaveBeenLastCalledWith(true);
    expect(screen.getByRole("progressbar", { name: "正在检查更新" })).toBeVisible();
    expect(button).toBeDisabled();
    fireEvent.click(button);
    expect(checkUpdateStatus).toHaveBeenCalledTimes(2);
    expect(screen.getByRole("button", { name: "启动 ChatGPT" })).toBeVisible();
    await act(async () => { rejectCheck(new Error("网络不可用")); });
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(screen.getByText("网络不可用")).toBeVisible();
    expect(screen.queryByText("已同步")).toBeNull();
    expect(button).toBeEnabled();
    expect(startUpdate).not.toHaveBeenCalled();
    fireEvent.click(button);
    expect(checkUpdateStatus).toHaveBeenCalledTimes(3);
    await act(async () => { rejectCheck(new Error("网络不可用")); });
  });

  test("manual launcher check bypasses policy without starting self update", async () => {
    let resolveCheck: (value: typeof launcherUpdateStatus) => void = () => {};
    const checkLauncherUpdateStatus = vi.fn((manual?: boolean) => manual
      ? new Promise<typeof launcherUpdateStatus>((resolve) => { resolveCheck = resolve; })
      : Promise.resolve(launcherUpdateStatus));
    const startLauncherUpdate = vi.fn(async () => ({ accepted: true }));
    render(<App bridge={makeBridge({ installed: true, checkLauncherUpdateStatus, startLauncherUpdate })} />);
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    expect(screen.getByText("启动时检查更新")).toBeVisible();
    expect(screen.getByText("检查 ChatGPT 和中文助手是否有新版本")).toBeVisible();
    await waitFor(() => expect(screen.getByRole("button", { name: "每天" })).toHaveAttribute("aria-pressed", "true"));
    fireEvent.click(screen.getByRole("button", { name: /启动器更新/ }));
    const button = screen.getByRole("button", { name: "检查更新" });
    fireEvent.click(button);
    expect(checkLauncherUpdateStatus).toHaveBeenLastCalledWith(true);
    expect(button).toBeDisabled();
    expect(screen.getByRole("progressbar", { name: "正在检查更新" })).toBeVisible();
    await act(async () => { resolveCheck(launcherUpdateStatus); });
    expect(button).toBeEnabled();
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(startLauncherUpdate).not.toHaveBeenCalled();
  });

  test("navigation and window activation do not recheck updates", async () => {
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
    const checkUpdateStatus = vi.fn(async () => updateStatus);
    const checkLauncherUpdateStatus = vi.fn(async () => launcherUpdateStatus);
    const getVersionInventory = vi.fn(async () => versionInventory);
    const getRunningVersions = vi.fn(async () => []);
    render(<App bridge={makeBridge({
      installed: true, checkUpdateStatus, checkLauncherUpdateStatus, getVersionInventory, getRunningVersions
    })} />);
    await screen.findByRole("heading", { name: "1.2.0" });
    checkUpdateStatus.mockClear();
    checkLauncherUpdateStatus.mockClear();
    getVersionInventory.mockClear();
    for (const name of ["版本", "设置", "概览"]) {
      fireEvent.click(screen.getByRole("button", { name }));
      expect(screen.getByRole("button", { name })).toHaveAttribute("aria-current", "page");
    }
    expect(getVersionInventory).not.toHaveBeenCalled();
    getRunningVersions.mockClear();
    await act(async () => {
      fireEvent.focus(window);
      fireEvent(document, new Event("visibilitychange"));
    });
    expect(getRunningVersions).toHaveBeenCalledOnce();
    expect(getVersionInventory).not.toHaveBeenCalled();
    expect(checkUpdateStatus).not.toHaveBeenCalled();
    expect(checkLauncherUpdateStatus).not.toHaveBeenCalled();
  });

  test("a delayed update check cannot overwrite a completed update", async () => {
    let checks = 0;
    let resolveCheck!: (status: typeof updateStatus) => void;
    let emitUpdate!: (event: UpdateEvent) => void;
    render(<App bridge={makeBridge({
      installed: true,
      checkUpdateStatus: () => ++checks === 1
        ? Promise.resolve(updateStatus)
        : new Promise((resolve) => { resolveCheck = resolve; }),
      onUpdateEvent: (handler) => { emitUpdate = handler; return () => {}; }
    })} />);
    await screen.findByRole("button", { name: "立即更新" });
    fireEvent.click(screen.getByRole("button", { name: "稍后提醒" }));
    await waitFor(() => expect(checks).toBe(2));
    fireEvent.click(screen.getByRole("button", { name: "立即更新" }));
    act(() => emitUpdate({ kind: "done", title: "更新完成", detail: "安装成功",
      progress: 1, version: "1.2.0", message: null }));
    await act(async () => { resolveCheck(updateStatus); });
    expect(screen.queryByRole("button", { name: "立即更新" })).toBeNull();
    expect(screen.getByText("当前版本 1.2.0")).toBeVisible();
  });

  test("first launch presents a single-window Chinese assistant shell", async () => {
    render(<App bridge={makeBridge({ installed: false })} />);

    expect(await screen.findByRole("heading", { name: "选择安装方式" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Codex Windows 中文助手" })).toBeVisible();
    expect(screen.queryByRole("heading", { name: "Codex Updater" })).toBeNull();
    expect(screen.getByLabelText("当前页面")).toHaveTextContent("欢迎");
    expect(screen.queryByText("安装 · 更新 · 启动")).toBeNull();
    expect(screen.queryByText("五条主路径")).toBeNull();
  });

  test("shows the React loading progress while local app state is pending", async () => {
    let resolveStatus: ((status: AppStatus) => void) | null = null;
    const bridge = makeBridge({
      installed: false,
      getAppStatus: () =>
        new Promise((resolve) => {
          resolveStatus = resolve;
        })
    });

    render(<App bridge={bridge} />);

    expect(
      await screen.findByRole("heading", { name: "正在启动 Codex Windows 中文助手" })
    ).toBeVisible();
    expect(
      screen.getByRole("progressbar", { name: "正在启动 Codex Windows 中文助手" })
    ).toBeVisible();

    act(() => {
      resolveStatus?.(appStatus);
    });

    expect(await screen.findByRole("heading", { name: "选择安装方式" })).toBeVisible();
  });

  test("React loading preserves the preboot presentation without a visual jump", () => {
    render(<LoadingSplash />);

    expect(screen.getByRole("heading", { name: "Codex Windows 中文助手" })).toBeVisible();
    expect(screen.getByText("中文安装更新助手")).toBeVisible();
    expect(screen.queryByText("安装向导")).toBeNull();
    expect(screen.getByLabelText("当前页面")).toHaveTextContent("正在加载");
    expect(screen.getByRole("img", { name: "ChatGPT 标志" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "正在启动 Codex Windows 中文助手" })).toBeVisible();
    expect(screen.getByText("正在读取安装、版本和更新状态。")).toBeVisible();
    expect(screen.getByText("官方 Microsoft Store 分发")).toBeVisible();
  });

  test("first launch is a focused installer window, not a sidebar workspace", async () => {
    render(<App bridge={makeBridge({ installed: false })} />);

    expect(await screen.findByRole("heading", { name: "选择安装方式" })).toBeVisible();
    expect(screen.getByText("中文安装更新助手")).toBeVisible();
    expect(screen.queryByLabelText("产品信息")).toBeNull();
    expect(screen.queryByRole("heading", { name: "Codex 已就绪" })).toBeNull();
    expect(screen.queryByText("确认卸载 Codex Windows 中文助手")).toBeNull();
    expect(screen.queryByText("发现启动器新版本")).toBeNull();
  });

  test("first launch offers one clear installation entry point", async () => {
    render(<App bridge={makeBridge({ installed: false })} />);

    expect(await screen.findByRole("heading", { name: "选择安装方式" })).toBeVisible();

    // Two methods, official recommended and preselected; nothing else to do here.
    expect(screen.getByRole("button", { name: /^官方安装\s*推荐/ })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: /^便携版/ })).toHaveAttribute("aria-pressed", "false");
    expect(screen.getAllByRole("button", { name: /官方安装|便携版/ })).toHaveLength(2);
    expect(screen.getByRole("button", { name: "下一步" })).toBeEnabled();
    expect(screen.queryByRole("button", { name: "更新" })).toBeNull();
    expect(screen.queryByRole("button", { name: "启动" })).toBeNull();
  });

  test("walks the installer screens and starts installation with selected options", async () => {
    let submittedRoot = "";
    let submittedDesktopShortcut = false;
    let submittedAssistantDesktopShortcut = false;
    const bridge = makeBridge({
      installed: false,
      startInstall: async (request) => {
        submittedRoot = request.root;
        submittedDesktopShortcut = request.createDesktopShortcut;
        submittedAssistantDesktopShortcut = request.createAssistantDesktopShortcut;
        return { accepted: true, cancellable: true };
      }
    });

    render(<App bridge={bridge} />);

    await choosePortableInstall();
    expect(await screen.findByRole("heading", { name: "便携版放在哪里" })).toBeVisible();
    expect(screen.getByLabelText("当前页面")).toHaveTextContent("步骤 1 / 3");
    expect(screen.getByRole("button", { name: /当前用户/ })).toHaveAttribute(
      "aria-pressed",
      "true"
    );

    fireEvent.click(screen.getByRole("button", { name: /自选文件夹/ }));
    fireEvent.click(screen.getByRole("button", { name: "下一步" }));
    expect(await screen.findByRole("heading", { name: "安装位置" })).toBeVisible();
    expect(screen.getByDisplayValue("D:\\Tools\\CodexPortable")).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "下一步" }));
    expect(await screen.findByRole("heading", { name: "安装选项" })).toBeVisible();
    const desktopShortcut = screen.getByRole("checkbox", {
      name: "创建 ChatGPT 桌面快捷方式"
    });
    expect(desktopShortcut).not.toBeChecked();
    fireEvent.click(desktopShortcut);
    const assistantDesktopShortcut = screen.getByRole("checkbox", {
      name: "创建中文助手桌面快捷方式"
    });
    expect(assistantDesktopShortcut).not.toBeChecked();
    fireEvent.click(assistantDesktopShortcut);

    fireEvent.click(screen.getByRole("button", { name: "安装" }));

    expect(await screen.findByRole("heading", { name: "正在连接 Microsoft Store" })).toBeVisible();
    expect(
      screen.getByText("正在解析官方桌面应用下载地址，首次安装可能需要几分钟。")
    ).toBeVisible();
    expect(submittedRoot).toBe("D:\\Tools\\CodexPortable");
    expect(submittedDesktopShortcut).toBe(true);
    expect(submittedAssistantDesktopShortcut).toBe(true);
  });

  test("shows installation progress and completion as exclusive wizard states", async () => {
    let emitInstallEvent: ((event: InstallEvent) => void) | null = null;
    const bridge = makeBridge({
      installed: false,
      onInstallEvent: (handler) => {
        emitInstallEvent = handler;
        return () => {};
      }
    });

    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "安装" }));

    act(() => {
      emitInstallEvent?.({
        kind: "phase",
        title: "正在下载",
        detail: "通过直连 Microsoft Store",
        progress: null,
        version: null,
        message: null
      });
      emitInstallEvent?.({
        kind: "progress",
        title: "安装进度",
        detail: "",
        progress: 0.35,
        version: null,
        message: null
      });
    });

    expect(await screen.findByRole("heading", { name: "正在下载" })).toBeVisible();
    expect(screen.getByText("通过直连 Microsoft Store")).toBeVisible();
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "35");

    act(() => {
      emitInstallEvent?.({
        kind: "done",
        title: "安装完成",
        detail: "",
        progress: 1,
        version: "1.2.0",
        message: null
      });
    });

    expect(await screen.findByText("ChatGPT 便携版已安装")).toBeVisible();
    expect(screen.getByText("版本 1.2.0")).toBeVisible();
    expect(screen.queryByRole("heading", { name: "安装进度" })).toBeNull();
  });

  test("completion names the app in the target folder, not the installer folder", async () => {
    let emitInstallEvent: ((event: InstallEvent) => void) | null = null;
    const bridge = makeBridge({
      installed: false,
      // A fresh installer has no config next to it.
      getVersionInventory: async () => {
        throw new Error("读取已安装版本失败");
      },
      onInstallEvent: (handler) => {
        emitInstallEvent = handler;
        return () => {};
      }
    });

    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "安装" }));

    act(() => {
      emitInstallEvent?.({
        kind: "progress",
        title: "正在复制本地安装包",
        detail: "120 / 600 MB",
        progress: 0.2,
        version: null,
        message: null
      });
    });
    expect(await screen.findByRole("heading", { name: "正在复制本地安装包" })).toBeVisible();
    expect(screen.queryByRole("heading", { name: "正在下载" })).toBeNull();

    act(() => {
      emitInstallEvent?.({
        kind: "done",
        title: "安装完成",
        detail: "已安装 ChatGPT 便携版 26.1215.4371.0",
        progress: 1,
        version: "26.1215.4371.0",
        message: null,
        productName: "ChatGPT"
      });
    });

    expect(await screen.findByText("ChatGPT 便携版已安装")).toBeVisible();
    expect(screen.queryByText("Codex 便携版已安装")).toBeNull();
    expect(screen.getByRole("button", { name: "启动 ChatGPT" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "启动 Codex" })).toBeNull();
  });

  test("launches from the just-installed root after installation completes", async () => {
    let launchedFrom: LaunchInstalledRequest | null = null;
    let emitInstallEvent: ((event: InstallEvent) => void) | null = null;
    const bridge = makeBridge({
      installed: false,
      launchInstalledCodex: async (request) => {
        launchedFrom = request;
        return launchedResult;
      },
      launchCodex: async () => {
        throw new Error("should launch from the installed root");
      },
      onInstallEvent: (handler) => {
        emitInstallEvent = handler;
        return () => {};
      }
    });

    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: /自选文件夹/ }));
    fireEvent.click(screen.getByRole("button", { name: "下一步" }));
    expect(await screen.findByRole("heading", { name: "安装位置" })).toBeVisible();
    fireEvent.change(screen.getByDisplayValue("D:\\Tools\\CodexPortable"), {
      target: { value: "D:\\Apps\\CodexPortable" }
    });
    fireEvent.click(screen.getByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "安装" }));

    act(() => {
      emitInstallEvent?.({
        kind: "done",
        title: "安装完成",
        detail: "",
        progress: 1,
        version: "1.2.0",
        message: null
      });
    });

    fireEvent.click(await screen.findByRole("button", { name: "启动 ChatGPT" }));

    expect(await screen.findByText("已启动 ChatGPT 1.2.0")).toBeVisible();
    expect(launchedFrom).toEqual({
      root: "D:\\Apps\\CodexPortable",
      useCurrentJunction: true
    });
  });

  test("polls install status when install events are not delivered", async () => {
    const bridge = makeBridge({
      installed: false,
      getInstallStatus: async () => ({
        kind: "phase",
        title: "正在下载",
        detail: "通过直连 Microsoft Store",
        progress: null,
        version: null,
        message: null
      }),
      onInstallEvent: () => () => {}
    });

    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "安装" }));

    expect(await screen.findByRole("heading", { name: "正在下载" })).toBeVisible();
    expect(screen.getByText("通过直连 Microsoft Store")).toBeVisible();
  });

  test("polled download progress shows size detail instead of stale store connection text", async () => {
    const bridge = makeBridge({
      installed: false,
      getInstallStatus: async () => ({
        kind: "progress",
        title: "正在下载",
        detail: "538 / 639 MB",
        progress: 0.842,
        version: null,
        message: null
      }),
      onInstallEvent: () => () => {}
    });

    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "安装" }));

    expect(await screen.findByRole("heading", { name: "正在下载" })).toBeVisible();
    expect(screen.getByText("538 / 639 MB")).toBeVisible();
    expect(screen.getByText("84%")).toBeVisible();
    expect(screen.queryByRole("heading", { name: "正在连接 Microsoft Store" })).toBeNull();
  });

  test("polled extract progress shows file count detail", async () => {
    const bridge = makeBridge({
      installed: false,
      getInstallStatus: async () => ({
        kind: "progress",
        title: "正在解压",
        detail: "318 / 900 files",
        progress: 0.353,
        version: null,
        message: null
      }),
      onInstallEvent: () => () => {}
    });

    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "安装" }));

    expect(await screen.findByRole("heading", { name: "正在解压" })).toBeVisible();
    expect(screen.getByText("318 / 900 files")).toBeVisible();
    expect(screen.getByText("35%")).toBeVisible();
  });

  test("legacy blank progress does not keep the store connection title after bytes start", async () => {
    const bridge = makeBridge({
      installed: false,
      getInstallStatus: async () => ({
        kind: "progress",
        title: "安装进度",
        detail: "",
        progress: 0.23,
        version: null,
        message: null
      }),
      onInstallEvent: () => () => {}
    });

    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "安装" }));

    expect(await screen.findByRole("heading", { name: "正在下载" })).toBeVisible();
    expect(screen.getByText("正在下载官方桌面应用安装包。")).toBeVisible();
    expect(screen.getByText("23%")).toBeVisible();
  });

  test("cancels a running installation from the progress screen", async () => {
    let cancelled = false;
    let emitInstallEvent: ((event: InstallEvent) => void) | null = null;
    const bridge = makeBridge({
      installed: false,
      cancelInstall: async () => {
        cancelled = true;
        return { accepted: true, cancellable: true };
      },
      onInstallEvent: (handler) => {
        emitInstallEvent = handler;
        return () => {};
      }
    });

    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "安装" }));

    fireEvent.click(await screen.findByRole("button", { name: "取消安装" }));

    expect(cancelled).toBe(true);
    expect(await screen.findByRole("button", { name: "取消中" })).toBeDisabled();

    act(() => {
      emitInstallEvent?.({
        kind: "error",
        title: "安装已取消",
        detail: "",
        progress: null,
        version: null,
        message: "安装已取消"
      });
    });

    expect(await screen.findByText("安装已取消")).toBeVisible();
  });

  test("system helper hides the unavailable cancel action", async () => {
    let helperProgress: InstallEvent | null = null;
    const bridge = makeBridge({
      installed: false,
      startInstall: async () => ({ accepted: true, cancellable: false }),
      onInstallEvent: () => () => {},
      getInstallStatus: async () => helperProgress
    });

    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: /所有用户/ }));
    fireEvent.click(screen.getByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "安装" }));

    expect(await screen.findByText("管理员安装进行中，完成前请勿关闭窗口")).toBeVisible();
    expect(screen.queryByRole("button", { name: "取消安装" })).toBeNull();
    helperProgress = {
      kind: "progress", title: "正在下载", detail: "正在获取官方下载地址（第 2/3 次尝试）。",
      progress: 0, version: null, message: null
    };
    expect(await screen.findByText("正在获取官方下载地址（第 2/3 次尝试）。")).toBeVisible();
    expect(screen.getByText("0%")).toBeVisible();
  });

  test("installed mode opens the ChatGPT overview and launches the default version", async () => {
    const launchRequests: (LaunchRequest | undefined)[] = [];
    const bridge = makeBridge({
      installed: true,
      launchCodex: async (request) => {
        launchRequests.push(request);
        return launchedResult;
      }
    });

    render(<App bridge={bridge} />);

    expect(await screen.findByRole("button", { name: "概览" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Codex Windows 中文助手" })).toBeVisible();
    expect(screen.getByRole("img", { name: "Codex Windows 中文助手" })).toBeVisible();
    expect(screen.getByRole("button", { name: "概览" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("button", { name: "版本" })).toBeVisible();
    expect(screen.getByRole("button", { name: "设置" })).toBeVisible();
    expect(screen.getByText("发现 ChatGPT 新版本")).toBeVisible();
    expect(screen.getByText("当前版本 1.0.0，可更新到 1.2.0")).toBeVisible();
    expect(screen.queryByRole("button", { name: /卸载助手/ })).toBeNull();
    expect(screen.getByRole("button", { name: "立即更新" })).toBeVisible();
    expect(screen.getByRole("button", { name: "稍后提醒" })).toBeVisible();
    expect(screen.queryByRole("menuitem", { name: "跳过此版本" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "其他提醒方式" }));
    expect(screen.getByRole("menuitem", { name: "跳过此版本" })).toBeVisible();
    expect(screen.getByRole("menuitem", { name: "1 天后提醒" })).toBeVisible();
    expect(screen.getByRole("menuitem", { name: "7 天后提醒" })).toBeVisible();
    expect(screen.getByRole("menuitem", { name: "关闭提醒" })).toBeVisible();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(screen.getByText("有可用更新")).toBeVisible();
    const installSummary = screen.getByLabelText("安装摘要");
    await waitFor(() => {
      expect(installSummary).toHaveTextContent(
        "安装位置C:\\Users\\tester\\AppData\\Local\\Codex"
      );
    });
    expect(installSummary).not.toHaveTextContent("下载方式");
    expect(installSummary).not.toHaveTextContent("稳定入口");

    fireEvent.click(screen.getByRole("button", { name: "启动 ChatGPT" }));

    expect(await screen.findByText("已启动 ChatGPT 1.2.0")).toBeVisible();
    expect(launchRequests).toEqual([{ version: null, switchRunning: false }]);
  });

  test("version page lists versions without install internals", async () => {
    render(<App bridge={makeBridge({ installed: true })} />);
    fireEvent.click(await screen.findByRole("button", { name: "版本" }));

    expect(await screen.findByRole("button", { name: "启动 Codex 1.0.0" })).toBeVisible();
    expect(screen.queryByText("下载方式")).toBeNull();
    expect(screen.queryByText("稳定入口")).toBeNull();
  });

  test("delete confirmation ignores repeated clicks while deletion is running", async () => {
    let finishDelete!: () => void;
    const deleteInstalledVersion = vi.fn(
      (version: string) =>
        new Promise<Awaited<ReturnType<AppBridge["deleteInstalledVersion"]>>>((resolve) => {
          finishDelete = () =>
            resolve({ applied: true, message: `已删除版本 ${version}`, inventory: versionInventory });
        })
    );
    render(<App bridge={makeBridge({ installed: true, deleteInstalledVersion })} />);
    fireEvent.click(await screen.findByRole("button", { name: "版本" }));
    fireEvent.click(await screen.findByRole("button", { name: "删除 ChatGPT 1.2.0" }));
    fireEvent.click(screen.getByRole("button", { name: "删除版本" }));

    const pending = await screen.findByRole("button", { name: "正在删除" });
    expect(pending).toBeDisabled();
    expect(screen.getByRole("button", { name: "取消" })).toBeDisabled();
    fireEvent.click(pending);
    fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
    expect(screen.getByRole("dialog")).toBeVisible();
    expect(deleteInstalledVersion).toHaveBeenCalledTimes(1);

    await act(async () => finishDelete());
    expect(await screen.findByText("已删除版本 1.2.0")).toBeVisible();
  });

  test("confirmation dialog focuses cancel and closes with Escape", async () => {
    render(<App bridge={makeBridge({ installed: true })} />);
    fireEvent.click(await screen.findByRole("button", { name: "版本" }));
    fireEvent.click(await screen.findByRole("button", { name: "删除 ChatGPT 1.2.0" }));

    const dialog = screen.getByRole("dialog", { name: "确认删除" });
    expect(dialog).toHaveAccessibleDescription(/登录和项目数据会保留/);
    expect(screen.getByRole("button", { name: "取消" })).toHaveFocus();
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  test("action feedback does not leak into another panel", async () => {
    render(<App bridge={makeBridge({ installed: true })} />);
    fireEvent.click(await screen.findByRole("button", { name: "版本" }));
    fireEvent.click(await screen.findByRole("button", { name: "启动 Codex 1.0.0" }));
    expect(await screen.findByRole("status")).toHaveTextContent(/已启动/);

    fireEvent.click(screen.getByRole("button", { name: "概览" }));
    expect(screen.queryByText(/已启动 ChatGPT/)).toBeNull();
  });

  test("installer keeps rarely changed options folded under advanced", async () => {
    let submittedFetcher = "";
    const bridge = makeBridge({
      installed: false,
      startInstall: async (request) => {
        submittedFetcher = request.fetcher;
        return { accepted: true, cancellable: true };
      }
    });
    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));

    expect(await screen.findByRole("heading", { name: "安装选项" })).toBeVisible();
    expect(screen.getByLabelText("当前页面")).toHaveTextContent("步骤 3 / 3");
    expect(screen.getByRole("checkbox", { name: "写入 Windows 卸载入口" })).toBeVisible();
    expect(screen.queryByRole("checkbox", { name: "维护 current 稳定入口" })).toBeNull();
    expect(screen.queryByRole("combobox", { name: "下载方式" })).toBeNull();

    const toggle = screen.getByRole("button", { name: "高级选项" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("checkbox", { name: "维护 current 稳定入口" })).toBeVisible();
    fireEvent.change(screen.getByRole("combobox", { name: "下载方式" }), {
      target: { value: "winget" }
    });
    fireEvent.click(screen.getByRole("button", { name: "安装" }));
    await waitFor(() => expect(submittedFetcher).toBe("winget"));
  });

  test("local MSIX install asks for the file and sends the chosen path", async () => {
    const requests: InstallRequest[] = [];
    const chosen = "D:\\Downloads\\OpenAI.Codex_26.1215.5372.0_x64__2p2nqsd0c76g0.msix";
    const pickLocalMsix = vi.fn(async () => chosen);
    const bridge = makeBridge({
      installed: false,
      pickLocalMsix,
      startInstall: async (request) => {
        requests.push(request);
        return { accepted: true, cancellable: true };
      }
    });
    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "高级选项" }));
    fireEvent.change(screen.getByRole("combobox", { name: "下载方式" }), {
      target: { value: "localFile" }
    });

    // Without a file the install cannot start, instead of failing at once.
    const field = screen.getByRole("textbox", { name: "本地 MSIX 文件" });
    expect(field).toHaveValue("");
    expect(screen.getByRole("button", { name: "安装" })).toBeDisabled();

    fireEvent.click(screen.getByRole("button", { name: "选择文件" }));
    await waitFor(() => expect(field).toHaveValue(chosen));
    expect(pickLocalMsix).toHaveBeenCalledOnce();
    fireEvent.click(screen.getByRole("button", { name: "安装" }));
    await waitFor(() => expect(requests).toHaveLength(1));
    expect(requests[0]).toMatchObject({ fetcher: "localFile", localMsix: chosen });
  });

  test("other download methods never send a stale local MSIX path", async () => {
    const requests: InstallRequest[] = [];
    const bridge = makeBridge({
      installed: false,
      startInstall: async (request) => {
        requests.push(request);
        return { accepted: true, cancellable: true };
      }
    });
    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "高级选项" }));
    const fetcher = screen.getByRole("combobox", { name: "下载方式" });
    fireEvent.change(fetcher, { target: { value: "localFile" } });
    fireEvent.change(screen.getByRole("textbox", { name: "本地 MSIX 文件" }), {
      target: { value: "D:\\pkg.msix" }
    });
    fireEvent.change(fetcher, { target: { value: "direct" } });
    expect(screen.queryByRole("textbox", { name: "本地 MSIX 文件" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "安装" }));
    await waitFor(() => expect(requests).toHaveLength(1));
    expect(requests[0]).toMatchObject({ fetcher: "direct", localMsix: null });
  });

  test("a rejected install start shows the backend's Chinese reason", async () => {
    const bridge = makeBridge({
      installed: false,
      // Tauri rejects commands with the error string, not an Error object.
      startInstall: () => Promise.reject("使用本地 MSIX 时需要选择文件")
    });
    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "安装" }));
    expect(await screen.findByText("使用本地 MSIX 时需要选择文件")).toBeVisible();
  });

  test("installer error screen copies the failure details", async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    const bridge = makeBridge({
      installed: false,
      startInstall: async () => {
        throw new Error("Store 返回 503");
      }
    });
    render(<App bridge={bridge} />);
    await choosePortableInstall();
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    fireEvent.click(await screen.findByRole("button", { name: "安装" }));

    fireEvent.click(await screen.findByRole("button", { name: "复制错误详情" }));
    expect(await screen.findByText("已复制，可粘贴到反馈中")).toBeVisible();
    expect(writeText).toHaveBeenCalledWith(expect.stringContaining("Store 返回 503"));
  });

  test.each([
    [
      "读取安装包失败（已下载 7 字节）: request or response body error: end of file before message length reached",
      "下载过程中网络连接中断，请检查网络后重试。"
    ],
    ["写入安装包失败：磁盘空间不足", "写入安装包失败：磁盘空间不足"]
  ])("official update failure shows its reason and copies the original error: %s", async (raw, message) => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    let emitUpdate: ((event: UpdateEvent) => void) | null = null;
    render(<App bridge={makeBridge({
      installed: true,
      onUpdateEvent: (handler) => { emitUpdate = handler; return () => {}; }
    })} />);
    fireEvent.click(await screen.findByRole("button", { name: "立即更新" }));
    act(() => {
      emitUpdate?.({
        kind: "progress", title: "正在下载更新", detail: "6 / 10 MB",
        progress: 0.6, version: null, message: null
      });
    });
    expect(await screen.findByText("60%")).toBeVisible();
    expect(screen.getByText("6 / 10 MB")).toBeVisible();
    act(() => {
      emitUpdate?.({
        kind: "progress", title: "正在下载更新", detail: "正在获取官方下载地址（第 2/3 次尝试）。",
        progress: 0, version: null, message: null
      });
    });
    expect(await screen.findByText("0%")).toBeVisible();
    expect(screen.getByText("正在获取官方下载地址（第 2/3 次尝试）。")).toBeVisible();
    expect(screen.queryByText("60%")).toBeNull();
    act(() => {
      emitUpdate?.({
        kind: "error",
        title: "更新失败",
        message,
        detail: raw,
        progress: null,
        version: null
      });
    });
    expect(await screen.findByText(message)).toBeVisible();
    if (raw !== message) expect(screen.queryByText(raw)).toBeNull();
    expect(screen.getByRole("button", { name: "立即更新" })).toBeEnabled();
    fireEvent.click(screen.getByRole("button", { name: "复制错误详情" }));
    expect(await screen.findByText("已复制，可粘贴到反馈中")).toBeVisible();
    expect(writeText).toHaveBeenCalledWith(raw);
  });

  test("installed shell marks available updates in amber and shows the assistant version", async () => {
    render(<App bridge={makeBridge({ installed: true })} />);

    const headerStatus = await screen.findByText("有可用更新");
    expect(headerStatus.querySelector(".status-dot")).toHaveClass("available");
    expect(await screen.findByTitle("中文助手版本")).toHaveTextContent("v0.1.2");
    expect(screen.queryByTitle("官方 Microsoft Store 分发")).toBeNull();
  });

  test("version rows explain why a version cannot be deleted", async () => {
    const bridge = makeBridge({
      installed: true,
      getVersionInventory: async () => ({
        ...versionInventory,
        runningVersions: ["1.0.0"],
        versions: versionInventory.versions.map((item) =>
          item.version === "1.0.0" ? { ...item, isRunning: true, canDelete: false } : item
        )
      })
    });
    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "版本" }));

    expect(await screen.findByText("运行中的版本不可删除")).toBeVisible();
    expect(screen.getAllByText(/不可删除/)).toHaveLength(1);
  });

  test("uninstall page shows a confirmation card with what is removed and kept", async () => {
    render(<App bridge={makeBridge({ installed: true })} />);
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    fireEvent.click(await screen.findByRole("button", { name: /卸载助手/ }));

    const card = await screen.findByLabelText("卸载确认");
    expect(card).toHaveTextContent("将删除");
    expect(card).toHaveTextContent("将保留");
    expect(card).toContainElement(screen.getByRole("button", { name: "确认卸载" }));
    expect(screen.queryByText("卸载", { selector: ".section-label" })).toBeNull();
  });

  test("version inventory launches a retained historical version without changing the default target", async () => {
    const launchRequests: LaunchRequest[] = [];
    const bridge = makeBridge({
      installed: true,
      launchCodex: async (request) => {
        if (request) {
          launchRequests.push(request);
        }
        return {
          launched: true,
          switchRequired: false,
          version: request?.version ?? "1.2.0",
          productName: request?.version === "1.0.0" ? "Codex" : "ChatGPT",
          runningVersions: [],
          message: request?.version === "1.0.0" ? "已启动 Codex 1.0.0" : "已启动 ChatGPT 1.2.0"
        };
      }
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "版本" }));
    fireEvent.click(await screen.findByRole("button", { name: "启动 Codex 1.0.0" }));

    expect(await screen.findByText("已启动 Codex 1.0.0")).toBeVisible();
    expect(launchRequests).toEqual([{ version: "1.0.0", switchRunning: false }]);
    expect(versionInventory.defaultVersion).toBe("1.2.0");
  });

  test("running version status refreshes after the managed main process exits", async () => {
    let running = true;
    const getRunningVersions = vi.fn(async () => running ? ["1.2.0"] : []);
    const getVersionInventory = vi.fn(async () => ({
      ...versionInventory,
      runningVersions: ["1.2.0"],
      versions: versionInventory.versions.map((item) =>
        item.version === "1.2.0" ? { ...item, isRunning: true, canDelete: false } : item
      )
    }));
    const launchCodex = vi.fn(async () => ({
      ...launchedResult,
      message: "已切到 ChatGPT 窗口"
    }));
    const bridge = makeBridge({
      installed: true,
      launchCodex,
      getVersionInventory,
      getRunningVersions
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "回到 ChatGPT" }));
    expect(await screen.findByText("已切到 ChatGPT 窗口")).toBeVisible();
    expect(launchCodex).toHaveBeenLastCalledWith({ version: null, switchRunning: false });

    fireEvent.click(await screen.findByRole("button", { name: "版本" }));
    expect(await screen.findByText("运行中")).toBeVisible();
    expect(screen.getByRole("button", { name: "删除 ChatGPT 1.2.0" })).toBeDisabled();
    const showWindow = await screen.findByRole("button", { name: "显示 ChatGPT 1.2.0 的窗口" });
    expect(showWindow).toHaveAttribute("title", "显示此版本的窗口");
    fireEvent.click(showWindow);
    expect(await screen.findByText("已切到 ChatGPT 窗口")).toBeVisible();
    expect(launchCodex).toHaveBeenLastCalledWith({ version: "1.2.0", switchRunning: false });

    running = false;
    await waitFor(() => expect(screen.queryByText("运行中")).toBeNull(), { timeout: 2500 });
    expect(screen.getByRole("button", { name: "启动 ChatGPT 1.2.0" })).toBeVisible();
    expect(screen.getByRole("button", { name: "删除 ChatGPT 1.2.0" })).toBeEnabled();
    fireEvent.click(screen.getByRole("button", { name: "概览" }));
    expect(screen.getByRole("button", { name: "启动 ChatGPT" })).toBeVisible();
    expect(getRunningVersions.mock.calls.length).toBeGreaterThanOrEqual(3);
    expect(getVersionInventory).toHaveBeenCalledOnce();
  });

  test("switching versions requires confirmation before closing the running version", async () => {
    const launchRequests: LaunchRequest[] = [];
    const bridge = makeBridge({
      installed: true,
      launchCodex: async (request) => {
        if (request) {
          launchRequests.push(request);
        }
        if (!request?.switchRunning) {
          return {
            launched: false,
            switchRequired: true,
            version: "1.0.0",
            productName: "Codex",
            runningVersions: ["1.2.0"],
            message: "需要先关闭正在运行的版本"
          };
        }
        return {
          launched: true,
          switchRequired: false,
          version: "1.0.0",
          productName: "Codex",
          runningVersions: [],
          message: "已切换到 Codex 1.0.0"
        };
      }
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "版本" }));
    fireEvent.click(await screen.findByRole("button", { name: "启动 Codex 1.0.0" }));

    expect(await screen.findByRole("heading", { name: "切换运行版本" })).toBeVisible();
    expect(screen.getByText(/当前正在运行 1.2.0。.*再启动便携版 1.0.0。/)).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "关闭并切换" }));

    expect(await screen.findByText("已切换到 Codex 1.0.0")).toBeVisible();
    expect(launchRequests).toEqual([
      { version: "1.0.0", switchRunning: false },
      { version: "1.0.0", switchRunning: true, confirmedRunning: ["1.2.0"] }
    ]);
  });

  test("a portable launch names its target when the official app with the same number is running", async () => {
    const launchRequests: LaunchRequest[] = [];
    const bridge = makeBridge({
      installed: true,
      launchCodex: async (request) => {
        if (request) launchRequests.push(request);
        return {
          launched: false,
          switchRequired: true,
          version: "26.1215.4371.0",
          productName: "ChatGPT",
          runningVersions: ["官方版 26.1215.4371.0"],
          message: "需要先关闭正在运行的应用"
        };
      }
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "启动 ChatGPT" }));
    expect(await screen.findByRole("heading", { name: "切换运行版本" })).toBeVisible();
    expect(
      screen.getByText(/当前正在运行 官方版 26.1215.4371.0。.*再启动便携版 26.1215.4371.0。/)
    ).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    expect(launchRequests).toHaveLength(1);
  });

  test("official switch confirmations and retries never send a portable version", async () => {
    const launchRequests: (LaunchRequest | undefined)[] = [];
    const bridge = makeBridge({
      installed: true,
      getProxyLaunchStatus: async () => officialProxyStatus("26.1215.4371.0"),
      getRuntimeStatus: async () => officialRuntime("26.1215.4371.0"),
      launchCodex: async (request) => {
        launchRequests.push(request);
        // First attempt and the confirmed close request still see the
        // portable app; the automatic retry after it exits succeeds.
        if (launchRequests.length <= 2) {
          return {
            launched: false,
            switchRequired: true,
            version: "26.1215.4371.0",
            productName: "ChatGPT",
            runningVersions: ["便携版 26.1215.4371.0"],
            message: "需要先关闭正在运行的应用"
          };
        }
        return { ...launchedResult, version: "26.1215.4371.0", message: "已启动 ChatGPT 26.1215.4371.0" };
      }
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "启动 ChatGPT" }));
    expect(await screen.findByRole("heading", { name: "切换运行版本" })).toBeVisible();
    expect(
      screen.getByText(/当前正在运行 便携版 26.1215.4371.0。.*再启动官方版 26.1215.4371.0。/)
    ).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "关闭并切换" }));

    expect(await screen.findByRole("heading", { name: "等待当前应用退出" })).toBeVisible();
    expect(screen.getByText(/助手会自动启动官方版 26.1215.4371.0。/)).toBeVisible();
    expect(await screen.findByText("已启动 ChatGPT 26.1215.4371.0", undefined, { timeout: 4000 })).toBeVisible();
    expect(launchRequests.length).toBeGreaterThanOrEqual(3);
    for (const request of launchRequests) {
      expect(request?.version ?? null).toBeNull();
    }
    expect(launchRequests[1]).toMatchObject({ switchRunning: true, confirmedRunning: ["便携版 26.1215.4371.0"] });
    expect(launchRequests.at(-1)).toMatchObject({ switchRunning: false });
  });

  test("version deletion uses an in-app confirmation and protects running versions", async () => {
    const inventory: VersionInventory = {
      ...versionInventory,
      runningVersions: ["1.0.0"],
      versions: versionInventory.versions.map((item) =>
        item.version === "1.0.0"
          ? { ...item, isRunning: true, canDelete: false }
          : item
      )
    };
    const deleted: string[] = [];
    const bridge = makeBridge({
      installed: true,
      getVersionInventory: async () => inventory,
      deleteInstalledVersion: async (version) => {
        deleted.push(version);
        return {
          applied: true,
          message: `已删除版本 ${version}`,
          inventory: {
            ...inventory,
            defaultVersion: "1.0.0",
            versions: [
              { ...inventory.versions[1], isDefault: true, isRunning: true, canDelete: false }
            ]
          }
        };
      }
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "版本" }));

    expect(await screen.findByRole("button", { name: "删除 Codex 1.0.0" })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "删除 ChatGPT 1.2.0" }));
    expect(await screen.findByRole("heading", { name: "确认删除" })).toBeVisible();
    expect(screen.getByText(/登录和项目数据会保留/)).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "删除版本" }));

    expect(await screen.findByText("已删除版本 1.2.0")).toBeVisible();
    expect(deleted).toEqual(["1.2.0"]);
  });

  test("settings persist both a recent-version count and keep-all mode", async () => {
    const requests: Array<{
      keepVersions: number;
      keepAllVersions: boolean;
      updatePolicy: "always" | "daily" | "weekly" | "never";
    }> = [];
    let savedInventory = versionInventory;
    const bridge = makeBridge({
      installed: true,
      getVersionInventory: async () => savedInventory,
      saveVersionSettings: async (request) => {
        requests.push(request);
        savedInventory = { ...versionInventory, ...request };
        return {
          applied: true,
          message: "版本策略已保存",
          inventory: savedInventory
        };
      }
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    expect(await screen.findByRole("heading", { name: "保留与维护" })).toBeVisible();
    expect(screen.getByLabelText("版本策略设置")).toBeVisible();
    expect(screen.getByRole("button", { name: "已保存" })).toBeDisabled();
    expect(screen.queryByText("安装位置")).toBeNull();
    expect(screen.queryByText("下载方式")).toBeNull();
    expect(screen.queryByText("稳定入口")).toBeNull();
    expect(screen.getByRole("group", { name: "启动时检查更新频率" })).toBeVisible();
    expect(screen.getByRole("button", { name: "每天" })).toHaveAttribute(
      "aria-pressed",
      "true"
    );
    fireEvent.click(screen.getByRole("button", { name: "最近版本" }));
    fireEvent.click(screen.getByRole("button", { name: "每天" }));
    expect(screen.getByRole("button", { name: "已保存" })).toBeDisabled();

    fireEvent.change(screen.getByRole("spinbutton", { name: "自动保留版本数量" }), {
      target: { value: "7" }
    });
    fireEvent.click(screen.getByRole("button", { name: "每次启动" }));
    expect(screen.getByRole("button", { name: "保存设置" })).toBeEnabled();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "保存设置" }));
    });
    await waitFor(() => expect(screen.getByRole("button", { name: "已保存" })).toBeDisabled());
    expect(screen.queryByText("版本策略已保存")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "全部保留" }));
    expect(screen.getByRole("spinbutton", { name: "自动保留版本数量" })).toBeDisabled();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "保存设置" }));
    });
    await waitFor(() => expect(requests).toHaveLength(2));
    expect(screen.queryByText("版本策略已保存")).toBeNull();
    expect(requests).toEqual([
      { keepVersions: 7, keepAllVersions: false, updatePolicy: "always" },
      { keepVersions: 7, keepAllVersions: true, updatePolicy: "always" }
    ]);
  });

  test("settings use an in-app update frequency control instead of a native dropdown", async () => {
    render(<App bridge={makeBridge({ installed: true })} />);
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));

    expect(screen.queryByRole("combobox", { name: "启动时检查更新频率" })).toBeNull();
    expect(screen.getByRole("group", { name: "启动时检查更新频率" })).toBeVisible();
  });

  test("settings offer a GitHub Star action and report when it cannot open", async () => {
    const openProjectRepository = vi.fn()
      .mockRejectedValueOnce(new Error("无法在浏览器中打开项目仓库"))
      .mockResolvedValue(undefined);
    render(<App bridge={makeBridge({ installed: true, openProjectRepository })} />);

    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    const support = await screen.findByRole("region", { name: "支持项目" });
    const action = within(support).getByRole("button", { name: "去 GitHub 点 Star" });
    expect(openProjectRepository).not.toHaveBeenCalled();
    fireEvent.click(action);
    expect(await screen.findByText("无法在浏览器中打开项目仓库")).toBeVisible();
    await act(async () => { fireEvent.click(action); });
    expect(openProjectRepository).toHaveBeenCalledTimes(2);
    expect(screen.queryByText("无法在浏览器中打开项目仓库")).toBeNull();
  });

  test("settings keep an unsaved keep-all selection while inventory refreshes", async () => {
    let inventoryReads = 0;
    let returnRefreshedInventory = false;
    let emitUpdate!: (event: UpdateEvent) => void;
    const bridge = makeBridge({
      installed: true,
      onUpdateEvent: (handler) => { emitUpdate = handler; return () => {}; },
      getVersionInventory: async () => {
        inventoryReads += 1;
        return {
          ...versionInventory,
          assistantDesktopShortcutExists: returnRefreshedInventory
        };
      }
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    expect(await screen.findByRole("heading", { name: "保留与维护" })).toBeVisible();

    const keepAllButton = screen.getByRole("button", { name: "全部保留" });
    fireEvent.click(keepAllButton);
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "全部保留" })).toHaveAttribute(
        "aria-pressed",
        "true"
      )
    );
    expect(screen.getByRole("spinbutton", { name: "自动保留版本数量" })).toBeDisabled();

    const readsBeforeRefresh = inventoryReads;
    returnRefreshedInventory = true;
    act(() => emitUpdate({
      kind: "done", title: "更新完成", detail: "安装成功", progress: 1, version: "1.2.0", message: null
    }));
    await waitFor(() => expect(inventoryReads).toBeGreaterThan(readsBeforeRefresh));
    expect(
      await screen.findByRole("button", { name: "修复中文助手桌面入口" })
    ).toBeVisible();

    expect(screen.getByRole("button", { name: "全部保留" })).toHaveAttribute(
      "aria-pressed",
      "true"
    );
    expect(screen.getByRole("spinbutton", { name: "自动保留版本数量" })).toBeDisabled();
  });

  test("settings ignore an inventory response started before a successful save", async () => {
    let inventoryReads = 0;
    let resolveStaleRefresh: ((inventory: VersionInventory) => void) | null = null;
    let emitUpdate!: (event: UpdateEvent) => void;
    const bridge = makeBridge({
      installed: true,
      onUpdateEvent: (handler) => { emitUpdate = handler; return () => {}; },
      getVersionInventory: async () => {
        inventoryReads += 1;
        if (inventoryReads === 1) {
          return versionInventory;
        }
        return new Promise<VersionInventory>((resolve) => {
          resolveStaleRefresh = resolve;
        });
      },
      saveVersionSettings: async (request) => ({
        applied: true,
        message: "版本策略已保存",
        inventory: { ...versionInventory, ...request }
      })
    });

    render(<App bridge={bridge} />);
    await screen.findByRole("heading", { name: "1.2.0" });
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    act(() => emitUpdate({
      kind: "done", title: "更新完成", detail: "安装成功", progress: 1, version: "1.2.0", message: null
    }));
    await waitFor(() => expect(resolveStaleRefresh).not.toBeNull());

    fireEvent.click(screen.getByRole("button", { name: "全部保留" }));
    fireEvent.click(screen.getByRole("button", { name: "保存设置" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "已保存" })).toBeDisabled());
    expect(screen.queryByText("版本策略已保存")).toBeNull();

    await act(async () => {
      resolveStaleRefresh?.({ ...versionInventory, root: "C:\\stale" });
      await Promise.resolve();
    });
    expect(screen.queryByText("C:\\stale")).toBeNull();

    expect(screen.getByRole("button", { name: "全部保留" })).toHaveAttribute(
      "aria-pressed",
      "true"
    );
  });

  test("settings create and remove the ChatGPT desktop shortcut", async () => {
    const requests: boolean[] = [];
    let inventory = { ...versionInventory, desktopShortcutExists: false };
    const bridge = makeBridge({
      installed: true,
      getVersionInventory: async () => inventory,
      setDesktopShortcut: async (enabled) => {
        requests.push(enabled);
        inventory = { ...inventory, desktopShortcutExists: enabled };
        return {
          applied: true,
          message: enabled ? "已创建 ChatGPT 桌面快捷方式" : "已移除 ChatGPT 桌面快捷方式",
          inventory
        };
      }
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));

    expect(await screen.findByText("旧安装也可补建，创建后直接启动最新 ChatGPT")).toBeVisible();
    fireEvent.click(await screen.findByRole("button", { name: "创建ChatGPT 桌面入口" }));
    const createdMessage = await screen.findByText("已创建 ChatGPT 桌面快捷方式");
    expect(createdMessage.closest(".shortcut-setting")).toHaveTextContent("ChatGPT 桌面入口");
    fireEvent.click(screen.getByRole("button", { name: "修复ChatGPT 桌面入口" }));
    await waitFor(() => expect(requests).toEqual([true, true]));
    expect(screen.getByRole("button", { name: "移除ChatGPT 桌面入口" })).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "移除ChatGPT 桌面入口" }));
    const removedMessage = await screen.findByText("已移除 ChatGPT 桌面快捷方式");
    expect(removedMessage.closest(".shortcut-setting")).toHaveTextContent("ChatGPT 桌面入口");
    expect(requests).toEqual([true, true, false]);
  });

  test("settings create and remove the Chinese assistant desktop shortcut", async () => {
    const requests: boolean[] = [];
    let inventory = { ...versionInventory, assistantDesktopShortcutExists: false };
    const bridge = makeBridge({
      installed: true,
      getVersionInventory: async () => inventory,
      setAssistantDesktopShortcut: async (enabled) => {
        requests.push(enabled);
        inventory = { ...inventory, assistantDesktopShortcutExists: enabled };
        return {
          applied: true,
          message: enabled
            ? "已创建中文助手桌面快捷方式"
            : "已移除中文助手桌面快捷方式",
          inventory
        };
      }
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));

    expect(await screen.findByText("需要时可补建独立的中文助手桌面入口")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "创建中文助手桌面入口" }));
    const createdMessage = await screen.findByText("已创建中文助手桌面快捷方式");
    expect(createdMessage.closest(".shortcut-setting")).toHaveTextContent("中文助手桌面入口");
    fireEvent.click(screen.getByRole("button", { name: "修复中文助手桌面入口" }));
    await waitFor(() => expect(requests).toEqual([true, true]));

    fireEvent.click(screen.getByRole("button", { name: "移除中文助手桌面入口" }));
    const removedMessage = await screen.findByText("已移除中文助手桌面快捷方式");
    expect(removedMessage.closest(".shortcut-setting")).toHaveTextContent("中文助手桌面入口");
    expect(requests).toEqual([true, true, false]);
  });

  test("installed mode keeps the loading progress visible while update checks are pending", async () => {
    render(
      <App
        bridge={makeBridge({
          installed: true,
          checkUpdateStatus: () => new Promise(() => {}),
          checkLauncherUpdateStatus: () => new Promise(() => {})
        })}
      />
    );

    expect(
      await screen.findByRole("heading", { name: "正在启动 Codex Windows 中文助手" })
    ).toBeVisible();
    expect(
      screen.getByRole("progressbar", { name: "正在启动 Codex Windows 中文助手" })
    ).toBeVisible();
    expect(screen.queryByText("发现 ChatGPT 新版本")).toBeNull();
    expect(screen.queryByRole("button", { name: "启动 ChatGPT" })).toBeNull();
  });

  test("installed mode goes from loading progress to final up-to-date screen", async () => {
    render(
      <App
        bridge={makeBridge({
          installed: true,
          getProxyLaunchStatus: async () => ({
            managedInstall: true,
            currentVersion: "1.2.0",
            knownLatest: "1.2.0",
            canLaunch: true,
            codexExe: "C:\\Users\\tester\\AppData\\Local\\Codex\\versions\\1.2.0\\Codex.exe",
            productName: "ChatGPT",
            runningVersions: [],
            message: "可以启动 Codex"
          }),
          checkUpdateStatus: async () => ({
            kind: "upToDate",
            title: "ChatGPT 已是最新版本",
            message: "当前版本 1.2.0",
            currentVersion: "1.2.0",
            latestVersion: "1.2.0",
            productName: "ChatGPT",
            actions: []
          }),
          checkLauncherUpdateStatus: () => new Promise(() => {})
        })}
      />
    );

    expect((await screen.findAllByText("ChatGPT 已是最新版本")).length).toBe(1);
    expect(screen.getByText("已同步")).toBeVisible();
    expect(screen.queryByRole("button", { name: "立即更新" })).toBeNull();
    expect(screen.getByRole("button", { name: "启动 ChatGPT" })).toBeVisible();
  });

  test("installed mode keeps the home screen visible when update checks fail", async () => {
    render(
      <App
        bridge={makeBridge({
          installed: true,
          checkUpdateStatus: async () => {
            throw new Error("Store timeout");
          },
          checkLauncherUpdateStatus: async () => {
            throw new Error("GitHub timeout");
          }
        })}
      />
    );

    expect((await screen.findAllByText("检查更新失败")).length).toBe(2);
    expect(screen.getByText("Store timeout")).toBeVisible();
    expect(screen.getByRole("button", { name: "启动 ChatGPT" })).toBeVisible();
  });

  test("managed install without launchable exe still opens the version screen", async () => {
    const emptyInventory: VersionInventory = {
      ...versionInventory,
      defaultVersion: null,
      versions: []
    };
    const bridge = makeBridge({
      installed: true,
      getProxyLaunchStatus: async () => ({
        managedInstall: true,
        currentVersion: "1.0.0",
        knownLatest: "1.2.0",
        canLaunch: false,
        codexExe: null,
        productName: "ChatGPT",
        runningVersions: [],
        message: "未找到可启动应用"
      }),
      getVersionInventory: async () => emptyInventory
    });

    render(<App bridge={bridge} />);

    expect(await screen.findByRole("button", { name: "概览" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Codex Windows 中文助手" })).toBeVisible();
    expect(screen.queryByRole("heading", { name: "选择安装方式" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "版本" }));
    expect(await screen.findByText("未找到可启动版本")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "概览" }));
    expect(screen.getByRole("button", { name: "启动 ChatGPT" })).toBeDisabled();
  });

  test("installed mode shows an up-to-date parity screen when no Codex update exists", async () => {
    render(
      <App
        bridge={makeBridge({
          installed: true,
          checkUpdateStatus: async () => ({
            kind: "upToDate",
            title: "ChatGPT 已是最新",
            message: "当前版本 1.2.3",
            currentVersion: "1.2.3",
            latestVersion: "1.2.3",
            productName: "ChatGPT",
            actions: []
          })
        })}
      />
    );

    expect((await screen.findAllByText("ChatGPT 已是最新")).length).toBeGreaterThan(0);
    expect(screen.getByText("已同步")).toBeVisible();
    expect(screen.queryByRole("button", { name: "立即更新" })).toBeNull();
  });

  test("starts update from installed mode and switches to an exclusive update progress screen", async () => {
    let startedUpdate = false;
    let emitUpdateEvent: ((event: UpdateEvent) => void) | null = null;
    let proxyStatusCalls = 0;
    const bridge = makeBridge({
      installed: true,
      getProxyLaunchStatus: async () => {
        proxyStatusCalls++;
        return proxyStatusCalls === 1
          ? {
              managedInstall: true,
              currentVersion: "1.0.0",
              knownLatest: "1.2.0",
              canLaunch: false,
              codexExe: null,
              productName: "ChatGPT",
              runningVersions: [],
              message: "未找到可启动应用"
            }
          : {
              managedInstall: true,
              currentVersion: "1.2.0",
              knownLatest: "1.2.0",
              canLaunch: true,
              codexExe: "C:\\Users\\tester\\AppData\\Local\\Codex\\versions\\1.2.0\\Codex.exe",
              productName: "ChatGPT",
              runningVersions: [],
              message: "可以启动 ChatGPT"
            };
      },
      startUpdate: async () => {
        startedUpdate = true;
        return { accepted: true };
      },
      onUpdateEvent: (handler) => {
        emitUpdateEvent = handler;
        return () => {};
      }
    });

    render(<App bridge={bridge} />);

    fireEvent.click(await screen.findByRole("button", { name: "立即更新" }));
    expect(startedUpdate).toBe(true);
    expect(await screen.findByRole("heading", { name: "正在下载更新" })).toBeVisible();
    expect(screen.getByText("正在使用已配置的下载方式获取 ChatGPT 更新包。")).toBeVisible();
    expect(screen.queryByText("发现 ChatGPT 新版本")).toBeNull();
    expect(screen.queryByRole("button", { name: "稍后提醒" })).toBeNull();
    expect(screen.queryByLabelText("安装摘要")).toBeNull();
    expect(screen.queryByRole("button", { name: "启动 ChatGPT" })).toBeNull();

    act(() => {
      emitUpdateEvent?.({
        kind: "done",
        title: "更新完成",
        detail: "已更新到 ChatGPT 1.2.0",
        progress: 1,
        version: "1.2.0",
        message: null
      });
    });

    expect(await screen.findByText("已更新到 ChatGPT 1.2.0")).toBeVisible();
    expect(screen.queryByRole("button", { name: "立即更新" })).toBeNull();
    expect(await screen.findByRole("button", { name: "启动 ChatGPT" })).toBeEnabled();
  });

  test("polls update status when update events are not delivered", async () => {
    let polls = 0;
    const bridge = makeBridge({
      installed: true,
      onUpdateEvent: () => () => {},
      getUpdateStatus: async () => {
        polls++;
        return polls < 2
          ? null
          : {
              kind: "progress",
              title: "正在解压更新",
              detail: "318 / 900 files",
              progress: 0.353,
              version: null,
              message: null
            };
      }
    });

    render(<App bridge={bridge} />);

    fireEvent.click(await screen.findByRole("button", { name: "立即更新" }));

    expect(await screen.findByRole("heading", { name: "正在解压更新" })).toBeVisible();
    expect(screen.getByText("318 / 900 files")).toBeVisible();
    expect(screen.getByText("35%")).toBeVisible();
  });

  test("uninstall is available as a secondary screen, not a permanent panel", async () => {
    let startedUninstall = false;
    let emitUninstallEvent: ((event: UninstallEvent) => void) | null = null;
    const bridge = makeBridge({
      installed: true,
      startUninstall: async () => {
        startedUninstall = true;
        return { accepted: true };
      },
      onUninstallEvent: (handler) => {
        emitUninstallEvent = handler;
        return () => {};
      }
    });

    render(<App bridge={bridge} />);

    expect(await screen.findByRole("button", { name: "概览" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Codex Windows 中文助手" })).toBeVisible();
    expect(screen.queryByText("已安装的 Codex 版本")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "设置" }));
    fireEvent.click(await screen.findByRole("button", { name: /卸载助手/ }));

    expect(await screen.findByText("确认卸载 Codex Windows 中文助手")).toBeVisible();
    expect(screen.getByText("已安装的桌面应用版本")).toBeVisible();
    expect(screen.getByText("Codex/ChatGPT 登录数据")).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "确认卸载" }));
    expect(startedUninstall).toBe(true);

    act(() => {
      emitUninstallEvent?.({
        kind: "done",
        title: "卸载完成",
        detail: "卸载日志：C:\\Temp\\codex-uninstall.log",
        progress: 1,
        logPath: "C:\\Temp\\codex-uninstall.log",
        message: null
      });
    });

    expect(await screen.findByText("卸载完成")).toBeVisible();
    expect(screen.getByText("卸载日志：C:\\Temp\\codex-uninstall.log")).toBeVisible();
  });

  test("polls uninstall progress when uninstall events are not delivered", async () => {
    let polls = 0;
    const bridge = makeBridge({
      installed: true,
      onUninstallEvent: () => () => {},
      getUninstallProgress: async () => {
        polls++;
        return polls < 2
          ? null
          : {
              kind: "done",
              title: "卸载完成",
              detail: "卸载日志：C:\\Temp\\codex-uninstall.log",
              progress: 1,
              logPath: "C:\\Temp\\codex-uninstall.log",
              message: null
            };
      }
    });

    render(<App bridge={bridge} />);

    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    fireEvent.click(await screen.findByRole("button", { name: /卸载助手/ }));
    fireEvent.click(await screen.findByRole("button", { name: "确认卸载" }));

    expect(await screen.findByText("卸载完成")).toBeVisible();
    expect(screen.getByText("卸载日志：C:\\Temp\\codex-uninstall.log")).toBeVisible();
  });

  test("shows launcher update availability before opening the secondary screen", async () => {
    const { container } = render(<App bridge={makeBridge({ installed: true })} />);

    expect(await screen.findByRole("button", { name: "概览" })).toBeVisible();
    const settingsButton = screen.getByRole("button", { name: "设置" });
    expect(settingsButton.querySelector(".nav-alert-dot")).not.toBeNull();

    fireEvent.click(settingsButton);
    const updateEntry = await screen.findByRole("button", { name: /启动器更新/ });
    expect(updateEntry).toHaveTextContent("发现 v0.2.0，点击更新");
    expect(updateEntry).toHaveClass("maintenance-update-available");
  });

  test.each([
    [
      "最新版本",
      {
        ...launcherUpdateStatus,
        kind: "upToDate" as const,
        title: "启动器已是最新",
        message: "当前启动器版本 0.1.8",
        currentVersion: "0.1.8",
        latestVersion: "0.1.8",
        actions: []
      },
      "已是最新版本 v0.1.8"
    ],
    [
      "检查失败",
      {
        ...launcherUpdateStatus,
        kind: "error" as const,
        title: "检查启动器更新失败",
        message: "网络错误",
        currentVersion: null,
        latestVersion: null,
        actions: []
      },
      "检查失败，点击查看"
    ],
    [
      "关闭检查",
      {
        ...launcherUpdateStatus,
        kind: "skipped" as const,
        title: "暂不检查启动器更新",
        message: "已关闭自动检查更新",
        currentVersion: null,
        latestVersion: null,
        actions: []
      },
      "已关闭自动检查更新"
    ]
  ])("shows launcher %s status on the settings card", async (_label, status, summary) => {
    render(
      <App
        bridge={makeBridge({
          installed: true,
          checkLauncherUpdateStatus: async () => status
        })}
      />
    );

    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    expect(await screen.findByRole("button", { name: /启动器更新/ })).toHaveTextContent(summary);
  });

  test("shows launcher update checking state without opening the secondary screen", async () => {
    render(
      <App
        bridge={makeBridge({
          installed: true,
          checkLauncherUpdateStatus: () => new Promise(() => {})
        })}
      />
    );

    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    expect(await screen.findByRole("button", { name: /启动器更新/ })).toHaveTextContent(
      "正在后台检查更新"
    );
  });

  test("launcher self-update is available as a secondary screen", async () => {
    let startedLauncherUpdate = false;
    let emitLauncherUpdateEvent: ((event: LauncherUpdateEvent) => void) | null = null;
    const bridge = makeBridge({
      installed: true,
      startLauncherUpdate: async () => {
        startedLauncherUpdate = true;
        return { accepted: true };
      },
      onLauncherUpdateEvent: (handler) => {
        emitLauncherUpdateEvent = handler;
        return () => {};
      }
    });

    render(<App bridge={bridge} />);

    expect(await screen.findByRole("button", { name: "概览" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Codex Windows 中文助手" })).toBeVisible();
    expect(screen.queryByText("发现启动器新版本")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "设置" }));
    fireEvent.click(await screen.findByRole("button", { name: /启动器更新/ }));

    expect(await screen.findByText("发现启动器新版本")).toBeVisible();
    expect(screen.getByRole("link", { name: "查看发布页" })).toHaveAttribute(
      "href",
      "https://github.com/chrichuang218/codex-windows-cn/releases/tag/v0.2.0"
    );

    fireEvent.click(screen.getByRole("button", { name: "应用更新" }));
    expect(startedLauncherUpdate).toBe(true);

    act(() => {
      emitLauncherUpdateEvent?.({
        kind: "done",
        title: "自更新完成",
        detail: "启动器已更新，重启后生效",
        progress: 1,
        message: null
      });
    });

    expect(await screen.findByText("自更新完成")).toBeVisible();
    expect(screen.getByText("启动器已更新，重启后生效")).toBeVisible();
    act(() => {
      emitLauncherUpdateEvent?.({
        kind: "progress",
        title: "正在下载启动器",
        detail: "迟到的进度",
        progress: 0.5,
        message: null
      });
    });
    expect(screen.getByText("自更新完成")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "返回设置" }));
    expect(await screen.findByRole("button", { name: /启动器更新/ })).toHaveTextContent("重启后生效");
    expect(screen.queryByTitle("有可用的启动器更新")).toBeNull();
  });

  test("launcher update page shows a status card with a version comparison", async () => {
    render(<App bridge={makeBridge({ installed: true })} />);
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    fireEvent.click(await screen.findByRole("button", { name: /启动器更新/ }));

    const card = await screen.findByLabelText("启动器版本状态");
    expect(card).toHaveTextContent("发现启动器新版本");
    expect(card).toHaveTextContent("当前 v0.1.2 → 最新 v0.2.0");
    expect(card).toContainElement(screen.getByRole("button", { name: "应用更新" }));
    expect(screen.queryByText("启动器自更新")).toBeNull();
    expect(screen.getByRole("button", { name: "稍后提醒" })).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "其他提醒方式" }));
    expect(screen.getByRole("menuitem", { name: "跳过此版本" })).toBeVisible();
  });

  test("launcher update page shows an up-to-date card without update actions", async () => {
    render(
      <App
        bridge={makeBridge({
          installed: true,
          checkLauncherUpdateStatus: async () => ({
            ...launcherUpdateStatus,
            kind: "upToDate",
            title: "启动器已是最新",
            message: "当前启动器版本 0.1.19",
            currentVersion: "0.1.19",
            latestVersion: "0.1.19",
            releaseUrl: null,
            actions: []
          })
        })}
      />
    );
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    fireEvent.click(await screen.findByRole("button", { name: /启动器更新/ }));

    const card = await screen.findByLabelText("启动器版本状态");
    expect(card).toHaveClass("upToDate");
    expect(card).toHaveTextContent("当前 v0.1.19");
    expect(screen.queryByRole("button", { name: "应用更新" })).toBeNull();
    expect(screen.queryByRole("button", { name: "稍后提醒" })).toBeNull();
    expect(screen.getByRole("button", { name: "检查更新" })).toBeVisible();
  });

  test("launcher update completion offers an immediate restart", async () => {
    let emitLauncherUpdateEvent: ((event: LauncherUpdateEvent) => void) | null = null;
    const restartLauncher = vi.fn(async () => {});
    render(
      <App
        bridge={makeBridge({
          installed: true,
          restartLauncher,
          onLauncherUpdateEvent: (handler) => {
            emitLauncherUpdateEvent = handler;
            return () => {};
          }
        })}
      />
    );
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    fireEvent.click(await screen.findByRole("button", { name: /启动器更新/ }));
    fireEvent.click(await screen.findByRole("button", { name: "应用更新" }));
    act(() => {
      emitLauncherUpdateEvent?.({
        kind: "done",
        title: "自更新完成",
        detail: "已更新到 v0.2.0，重启后生效",
        progress: 1,
        message: null
      });
    });

    const card = await screen.findByLabelText("启动器更新结果");
    expect(card).toHaveTextContent("已更新到 v0.2.0，重启后生效");
    fireEvent.click(screen.getByRole("button", { name: "立即重启" }));
    expect(await screen.findByRole("button", { name: "正在重启" })).toBeDisabled();
    expect(restartLauncher).toHaveBeenCalledTimes(1);
  });

  test("launcher restart failure stays on the result card with a reason", async () => {
    let emitLauncherUpdateEvent: ((event: LauncherUpdateEvent) => void) | null = null;
    render(
      <App
        bridge={makeBridge({
          installed: true,
          restartLauncher: async () => {
            throw new Error("启动新版启动器失败：拒绝访问");
          },
          onLauncherUpdateEvent: (handler) => {
            emitLauncherUpdateEvent = handler;
            return () => {};
          }
        })}
      />
    );
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    fireEvent.click(await screen.findByRole("button", { name: /启动器更新/ }));
    fireEvent.click(await screen.findByRole("button", { name: "应用更新" }));
    act(() => {
      emitLauncherUpdateEvent?.({
        kind: "done",
        title: "自更新完成",
        detail: "已更新到 v0.2.0，重启后生效",
        progress: 1,
        message: null
      });
    });

    fireEvent.click(await screen.findByRole("button", { name: "立即重启" }));
    expect(await screen.findByText("启动新版启动器失败：拒绝访问")).toBeVisible();
    expect(screen.getByRole("button", { name: "立即重启" })).toBeEnabled();
    fireEvent.click(screen.getByRole("button", { name: "稍后重启" }));
    expect(await screen.findByRole("heading", { name: "保留与维护" })).toBeVisible();
  });

  test("launcher update failure shows a Chinese summary and copies the raw error", async () => {
    const writeText = vi.fn(async () => {});
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    let emitLauncherUpdateEvent: ((event: LauncherUpdateEvent) => void) | null = null;
    render(
      <App
        bridge={makeBridge({
          installed: true,
          onLauncherUpdateEvent: (handler) => {
            emitLauncherUpdateEvent = handler;
            return () => {};
          }
        })}
      />
    );
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    fireEvent.click(await screen.findByRole("button", { name: /启动器更新/ }));
    fireEvent.click(await screen.findByRole("button", { name: "应用更新" }));
    act(() => {
      emitLauncherUpdateEvent?.({
        kind: "error",
        title: "自更新失败",
        detail: "SHA-256 mismatch: expected aa, got bb",
        progress: null,
        message: "下载的文件校验失败，当前版本未改动。"
      });
    });

    const card = await screen.findByLabelText("启动器更新结果");
    expect(card).toHaveTextContent("下载的文件校验失败，当前版本未改动。");
    expect(card).not.toHaveTextContent("SHA-256 mismatch");
    fireEvent.click(screen.getByRole("button", { name: "复制错误详情" }));
    expect(await screen.findByText("已复制，可粘贴到反馈中")).toBeVisible();
    expect(writeText).toHaveBeenCalledWith(expect.stringContaining("SHA-256 mismatch"));
  });

  test("polls launcher self-update progress when launcher events are not delivered", async () => {
    let polls = 0;
    const bridge = makeBridge({
      installed: true,
      onLauncherUpdateEvent: () => () => {},
      getLauncherUpdateProgress: async () => {
        polls++;
        return polls < 2
          ? null
          : {
              kind: "progress",
              title: "正在下载启动器",
              detail: "512 / 1024 KB",
              progress: 0.5,
              message: null
            };
      }
    });

    render(<App bridge={bridge} />);

    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    fireEvent.click(await screen.findByRole("button", { name: /启动器更新/ }));
    fireEvent.click(await screen.findByRole("button", { name: "应用更新" }));

    expect(await screen.findByRole("heading", { name: "正在下载启动器" })).toBeVisible();
    expect(screen.getByText("512 / 1024 KB")).toBeVisible();
    expect(screen.getByText("50%")).toBeVisible();
  });

  test("secondary maintenance screens return to the installed home without leaking content", async () => {
    render(<App bridge={makeBridge({ installed: true })} />);

    expect(await screen.findByRole("button", { name: "概览" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Codex Windows 中文助手" })).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "设置" }));
    expect(await screen.findByRole("heading", { name: "保留与维护" })).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: /卸载助手/ }));
    expect(await screen.findByText("确认卸载 Codex Windows 中文助手")).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "返回设置" }));
    expect(await screen.findByRole("heading", { name: "保留与维护" })).toBeVisible();
    expect(screen.queryByText("确认卸载 Codex Windows 中文助手")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /启动器更新/ }));
    expect(await screen.findByText("发现启动器新版本")).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "返回设置" }));
    expect(await screen.findByRole("heading", { name: "保留与维护" })).toBeVisible();
    expect(screen.queryByText("发现启动器新版本")).toBeNull();
  });

  test("official installer uses the registered package without downloading a portable copy", async () => {
    let emitInstallEvent: ((event: InstallEvent) => void) | null = null;
    const officialRequests: OfficialSetupRequest[] = [];
    const launchRequests: LaunchInstalledRequest[] = [];
    const startInstall = vi.fn(async () => ({ accepted: true, cancellable: true }));
    const bridge = makeBridge({
      installed: false,
      startInstall,
      getRuntimeStatus: async () => officialRuntime("26.1215.4371.0"),
      startOfficialSetup: async (request) => {
        officialRequests.push(request);
        return { accepted: true, cancellable: false };
      },
      onInstallEvent: (handler) => {
        emitInstallEvent = handler;
        return () => {};
      },
      launchInstalledCodex: async (request) => {
        launchRequests.push(request);
        return launchedResult;
      }
    });

    render(<App bridge={bridge} />);
    expect(await screen.findByText("已检测到 ChatGPT 26.1215.4371.0")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "下一步" }));

    expect(await screen.findByRole("heading", { name: "使用 Windows 中的 ChatGPT" })).toBeVisible();
    expect(screen.getByDisplayValue(installerDefaults.officialRoot)).toBeVisible();
    // No portable location, retention or comparison on the official path.
    expect(screen.queryByRole("heading", { name: "便携版放在哪里" })).toBeNull();
    expect(screen.queryByText(/保留/)).toBeNull();
    fireEvent.click(screen.getByRole("checkbox", { name: "创建中文助手桌面快捷方式" }));
    fireEvent.click(screen.getByRole("button", { name: "完成设置" }));

    await waitFor(() => expect(officialRequests).toHaveLength(1));
    expect(officialRequests[0]).toMatchObject({ createAssistantDesktopShortcut: true });
    expect(startInstall).not.toHaveBeenCalled();

    act(() => emitInstallEvent?.({
      kind: "done", title: "设置完成", detail: "已使用 Windows 中的官方安装 26.1215.4371.0", progress: 1, version: "26.1215.4371.0", message: null
    }));
    expect(await screen.findByText("已设置官方安装")).toBeVisible();
    expect(screen.getByText(/ChatGPT 26.1215.4371.0 由 Windows 管理/)).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "启动 ChatGPT" }));
    await waitFor(() => expect(launchRequests).toHaveLength(1));
    expect(launchRequests[0]).toEqual({ root: installerDefaults.officialRoot, useCurrentJunction: false });
  });

  test("official installer leaves entries another install already uses untouched", async () => {
    const officialRequests: OfficialSetupRequest[] = [];
    const bridge = makeBridge({
      installed: false,
      getRuntimeStatus: async () => officialRuntime("26.1215.4371.0"),
      getOfficialSetupConflicts: async () => ["startMenu", "desktop", "uninstall"],
      startOfficialSetup: async (request) => {
        officialRequests.push(request);
        return { accepted: true, cancellable: false };
      }
    });

    render(<App bridge={bridge} />);
    expect(await screen.findByText("已检测到 ChatGPT 26.1215.4371.0")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "下一步" }));
    expect(await screen.findByRole("heading", { name: "使用 Windows 中的 ChatGPT" })).toBeVisible();

    const startMenu = screen.getByRole("checkbox", { name: /创建开始菜单快捷方式/ });
    await waitFor(() => expect(startMenu).toBeDisabled());
    expect(startMenu).not.toBeChecked();
    expect(screen.getByRole("checkbox", { name: /写入 Windows 卸载入口/ })).toBeDisabled();
    // One note for all kept entries instead of a repeated line per checkbox.
    expect(screen.getAllByText("已存在")).toHaveLength(3);
    expect(
      screen.getByText("开始菜单快捷方式、ChatGPT 桌面快捷方式、Windows 卸载入口已由另一套安装使用，本次保持原样。")
    ).toBeVisible();
    const assistantDesktop = screen.getByRole("checkbox", { name: "创建中文助手桌面快捷方式" });
    expect(assistantDesktop).toBeEnabled();
    fireEvent.click(assistantDesktop);

    fireEvent.click(screen.getByRole("button", { name: "完成设置" }));
    await waitFor(() => expect(officialRequests).toHaveLength(1));
    expect(officialRequests[0]).toEqual({
      root: installerDefaults.officialRoot,
      createShortcut: false,
      createDesktopShortcut: false,
      createAssistantDesktopShortcut: true,
      registerUninstall: false
    });
  });

  test("official wizard downloads, installs and finishes in the folder the user chose", async () => {
    let registered = false;
    const custom = "D:\\工具 箱\\100% CodexCN";
    const checked: string[] = [];
    const statusRoots: (string | null)[] = [];
    const startRoots: (string | null)[] = [];
    const installRoots: (string | null)[] = [];
    const folderRoots: (string | null)[] = [];
    const forgetRoots: (string | null)[] = [];
    const setupRequests: OfficialSetupRequest[] = [];
    const launchRequests: LaunchInstalledRequest[] = [];
    let emitPackage: ((event: OfficialPackageEvent) => void) | null = null;
    let emitInstall: ((event: InstallEvent) => void) | null = null;
    let customStatus: OfficialPackageEvent | null = null;
    const bridge = makeBridge({
      installed: false,
      getRuntimeStatus: async () =>
        registered ? officialRuntime("26.1215.5372.0") : { ...officialRuntime(null), runtime: null },
      checkOfficialRoot: async (root) => {
        checked.push(root);
        return { root, isDefault: root === installerDefaults.officialRoot, existing: false };
      },
      onOfficialPackageEvent: (handler) => {
        emitPackage = handler;
        return () => {
          emitPackage = null;
        };
      },
      getOfficialPackageStatus: async (root) => {
        statusRoots.push(root);
        return root === custom ? customStatus : null;
      },
      startOfficialPackage: async (_source, root) => {
        startRoots.push(root);
        return true;
      },
      installOfficialPackage: async (method, root) => {
        installRoots.push(root);
        return { kind: "handedOver", method, baseline: null, target: "26.1215.5372.0", message: "请在 Windows 安装窗口中确认" };
      },
      openOfficialPackageFolder: async (root) => {
        folderRoots.push(root);
      },
      forgetInstalledOfficialPackages: async (root) => {
        forgetRoots.push(root);
      },
      startOfficialSetup: async (request) => {
        setupRequests.push(request);
        return { accepted: true, cancellable: false };
      },
      onInstallEvent: (handler) => {
        emitInstall = handler;
        return () => {};
      },
      launchInstalledCodex: async (request) => {
        launchRequests.push(request);
        return launchedResult;
      }
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    expect(await screen.findByRole("heading", { name: "先安装官方应用" })).toBeVisible();
    const field = screen.getByRole("textbox", { name: "助手安装位置" });
    expect(field).toHaveValue(installerDefaults.officialRoot);

    // The folder is chosen before anything is downloaded or picked.
    fireEvent.change(field, { target: { value: custom } });
    await waitFor(() => expect(checked).toContain(custom));
    await waitFor(() => expect(statusRoots).toContain(custom));
    const install = screen.getByRole("button", { name: "安装 ChatGPT" });
    await waitFor(() => expect(install).toBeEnabled());
    fireEvent.click(install);
    await waitFor(() => expect(startRoots).toEqual([custom]));

    // While the package is prepared the folder cannot change under it.
    act(() => emitPackage?.(packageEvent({ phase: "downloading", message: "正在下载", done: 1, total: 4 })));
    expect(field).toBeDisabled();
    expect(screen.getByRole("button", { name: "浏览…" })).toBeDisabled();
    expect(screen.getByText("正在处理安装包，完成或取消后才能更改位置。")).toBeVisible();

    customStatus = readyPackage("26.1215.5372.0", null);
    act(() => emitPackage?.(customStatus!));
    await waitFor(() => expect(installRoots).toEqual([custom]));
    expect(await screen.findByText("请在 Windows 安装窗口中确认")).toBeVisible();
    fireEvent.click(await otherWay("打开安装包位置"));
    await waitFor(() => expect(folderRoots).toEqual([custom]));

    registered = true;
    fireEvent.click(screen.getByRole("button", { name: "重新检测" }));
    expect(await screen.findByRole("heading", { name: "使用 Windows 中的 ChatGPT" })).toBeVisible();
    await waitFor(() => expect(forgetRoots).toEqual([custom]));
    expect(screen.getByRole("textbox", { name: "助手安装位置" })).toHaveValue(custom);
    const finish = screen.getByRole("button", { name: "完成设置" });
    await waitFor(() => expect(finish).toBeEnabled());
    fireEvent.click(finish);
    await waitFor(() => expect(setupRequests).toHaveLength(1));
    expect(setupRequests[0].root).toBe(custom);

    act(() => emitInstall?.({
      kind: "done", title: "设置完成", detail: "已使用 Windows 中的官方安装 26.1215.5372.0", progress: 1, version: "26.1215.5372.0", message: null
    }));
    expect(await screen.findByText("已设置官方安装")).toBeVisible();
    expect(screen.getByText(custom)).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "启动 ChatGPT" }));
    await waitFor(() => expect(launchRequests).toEqual([{ root: custom, useCurrentJunction: false }]));
    expect(statusRoots).not.toContain(null);
  });

  test("official wizard never shows or installs a package kept in a folder the user left", async () => {
    const other = "E:\\Apps\\CodexWindowsCN";
    const kept = "26.1215.5372.0 已下载并通过微软签名校验。";
    const statusRoots: (string | null)[] = [];
    const installOfficialPackage = vi.fn(async () => ({ kind: "rejected" as const, message: "" }));
    const bridge = makeBridge({
      installed: false,
      getRuntimeStatus: async () => ({ ...officialRuntime(null), runtime: null }),
      getOfficialPackageStatus: async (root) => {
        statusRoots.push(root);
        return root === installerDefaults.officialRoot ? readyPackage("26.1215.5372.0", null) : null;
      },
      installOfficialPackage
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    expect(await screen.findByText(kept)).toBeVisible();

    fireEvent.change(screen.getByRole("textbox", { name: "助手安装位置" }), { target: { value: other } });
    await waitFor(() => expect(screen.queryByText(kept)).toBeNull());
    await waitFor(() => expect(statusRoots).toContain(other));
    await waitFor(() => expect(screen.getByRole("button", { name: "安装 ChatGPT" })).toBeEnabled());
    expect(screen.queryByText(kept)).toBeNull();

    // Back in the default folder, its package is offered again.
    fireEvent.click(screen.getByRole("button", { name: "恢复默认位置" }));
    expect(await screen.findByText(kept)).toBeVisible();
    expect(installOfficialPackage).not.toHaveBeenCalled();
    expect(statusRoots).not.toContain(null);
  });

  test("official wizard explains a refused folder and blocks setup and downloads until it is fixed", async () => {
    const refused = "C:\\Program Files\\CodexCN";
    const startOfficialSetup = vi.fn(async () => ({ accepted: true, cancellable: false }));
    const startOfficialPackage = vi.fn(async () => true);
    const reason = "不能放在“Program Files”中（C:\\Program Files），请换一个当前用户可写的普通文件夹，例如 D:\\Apps\\CodexWindowsCN";
    const bridge = makeBridge({
      installed: false,
      getRuntimeStatus: async () => ({ ...officialRuntime(null), runtime: null }),
      checkOfficialRoot: async (root) => {
        // Tauri rejects with the backend's message as a plain string.
        if (root === refused) throw reason;
        return { root, isDefault: root === installerDefaults.officialRoot, existing: false };
      },
      startOfficialSetup,
      startOfficialPackage
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    const field = await screen.findByRole("textbox", { name: "助手安装位置" });
    fireEvent.change(field, { target: { value: refused } });
    expect(await screen.findByRole("alert")).toHaveTextContent(reason);
    expect(field).toHaveAttribute("aria-invalid", "true");
    const install = screen.getByRole("button", { name: "安装 ChatGPT" });
    expect(install).toBeDisabled();
    expect(await otherWay("使用本地安装包")).toBeDisabled();
    fireEvent.click(install);
    expect(startOfficialPackage).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "恢复默认位置" }));
    await waitFor(() => expect(install).toBeEnabled());
    expect(screen.queryByRole("alert")).toBeNull();
    expect(startOfficialSetup).not.toHaveBeenCalled();
  });

  test("official wizard browses with the Windows folder dialog and keeps existing settings there", async () => {
    const picked = "E:\\便携 工具\\CodexWindowsCN";
    const answers: (string | null)[] = [null, picked];
    const pickCalls: string[] = [];
    const conflictRoots: (string | null)[] = [];
    const setupRequests: OfficialSetupRequest[] = [];
    const bridge = makeBridge({
      installed: false,
      getRuntimeStatus: async () => officialRuntime("26.1215.4371.0"),
      pickOfficialRoot: async (current) => {
        pickCalls.push(current);
        return answers.shift() ?? null;
      },
      checkOfficialRoot: async (root) => ({
        root,
        isDefault: root === installerDefaults.officialRoot,
        existing: root === picked
      }),
      getOfficialSetupConflicts: async (root) => {
        conflictRoots.push(root);
        return [];
      },
      startOfficialSetup: async (request) => {
        setupRequests.push(request);
        return { accepted: true, cancellable: false };
      }
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    expect(await screen.findByRole("heading", { name: "使用 Windows 中的 ChatGPT" })).toBeVisible();
    const field = screen.getByRole("textbox", { name: "助手安装位置" });

    // Closing the dialog changes nothing.
    fireEvent.click(screen.getByRole("button", { name: "浏览…" }));
    await waitFor(() => expect(pickCalls).toHaveLength(1));
    await waitFor(() => expect(screen.getByRole("button", { name: "浏览…" })).toBeEnabled());
    expect(field).toHaveValue(installerDefaults.officialRoot);

    fireEvent.click(screen.getByRole("button", { name: "浏览…" }));
    await waitFor(() => expect(field).toHaveValue(picked));
    expect(pickCalls).toEqual([installerDefaults.officialRoot, installerDefaults.officialRoot]);
    expect(await screen.findByText("这里已有官方安装的助手设置，将沿用原来的更新设置。")).toBeVisible();
    await waitFor(() => expect(conflictRoots).toContain(picked));

    const finish = screen.getByRole("button", { name: "完成设置" });
    await waitFor(() => expect(finish).toBeEnabled());
    fireEvent.click(finish);
    await waitFor(() => expect(setupRequests).toHaveLength(1));
    expect(setupRequests[0].root).toBe(picked);
  });

  test("an installed official assistant always works in its own folder", async () => {
    const roots: (string | null)[] = [];
    const checkOfficialRoot = vi.fn(async (root: string) => ({ root, isDefault: true, existing: false }));
    const bridge = makeBridge({
      installed: true,
      getProxyLaunchStatus: async () => officialProxyStatus("26.1215.4371.0"),
      getRuntimeStatus: async () => officialRuntime("26.1215.4371.0"),
      checkUpdateStatus: async () => officialUpdate("26.1215.4371.0", "26.1215.5372.0"),
      checkOfficialRoot,
      getOfficialPackageStatus: async (root) => {
        roots.push(root);
        return null;
      },
      startOfficialPackage: async (_source, root) => {
        roots.push(root);
        return true;
      }
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "立即更新" }));
    await waitFor(() => expect(roots.length).toBeGreaterThan(1));
    expect(roots.every((root) => root === null)).toBe(true);
    expect(checkOfficialRoot).not.toHaveBeenCalled();
    expect(screen.queryByRole("textbox", { name: "助手安装位置" })).toBeNull();
  });

  test("official installer can still use the Store as a second choice and waits for Windows", async () => {
    let registered = false;
    const storeTargets: (string | null)[] = [];
    const startInstall = vi.fn(async () => ({ accepted: true, cancellable: true }));
    const bridge = makeBridge({
      installed: false,
      startInstall,
      getRuntimeStatus: async () =>
        registered ? officialRuntime("26.1215.5372.0") : { ...officialRuntime(null), runtime: null },
      openOfficialStore: async (target) => {
        storeTargets.push(target);
        return { opened: true, registeredVersion: null, message: "已打开 Microsoft Store。完成更新或安装后回到助手，会自动重新检测。" };
      }
    });

    render(<App bridge={bridge} />);
    expect(await screen.findByText("尚未安装，下一步可由助手下载安装")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "下一步" }));

    expect(await screen.findByRole("heading", { name: "先安装官方应用" })).toBeVisible();
    expect(screen.getByRole("button", { name: "完成设置" })).toBeDisabled();
    // The Store stays available, but only as an explicit second choice.
    expect(screen.getByRole("button", { name: "安装 ChatGPT" })).toBeVisible();
    expect(screen.queryByText(/打开 Microsoft Store/)).toBeNull();
    fireEvent.click(await otherWay("打开 Microsoft Store"));
    expect(await screen.findByText(/已打开 Microsoft Store/)).toBeVisible();
    expect(storeTargets).toEqual([null]);
    // Opening the Store is not an installation.
    expect(screen.getByRole("button", { name: "完成设置" })).toBeDisabled();

    registered = true;
    fireEvent.click(screen.getByRole("button", { name: "重新检测" }));
    expect(await screen.findByRole("heading", { name: "使用 Windows 中的 ChatGPT" })).toBeVisible();
    expect(screen.getByText("ChatGPT 26.1215.5372.0")).toBeVisible();
    expect(screen.getByRole("button", { name: "完成设置" })).toBeEnabled();
    expect(startInstall).not.toHaveBeenCalled();
  });

  test("official workspace has one launch button and a Store fallback without portable pages", async () => {
    let registeredVersion = "26.1215.4371.0";
    const storeTargets: (string | null)[] = [];
    const confirmations: [string, string][] = [];
    const startUpdate = vi.fn(async () => ({ accepted: true }));
    const launchRequests: (LaunchRequest | undefined)[] = [];
    const bridge = makeBridge({
      installed: true,
      getProxyLaunchStatus: async () => officialProxyStatus("26.1215.4371.0"),
      getRuntimeStatus: async () => officialRuntime(registeredVersion),
      checkUpdateStatus: async () => officialUpdate("26.1215.4371.0", "26.1215.5372.0"),
      startUpdate,
      launchCodex: async (request) => {
        launchRequests.push(request);
        return { ...launchedResult, version: registeredVersion, message: `已启动 ChatGPT ${registeredVersion}` };
      },
      openOfficialStore: async (target) => {
        storeTargets.push(target);
        return { opened: true, registeredVersion, message: "已打开 Microsoft Store。完成更新或安装后回到助手，会自动重新检测。" };
      },
      confirmOfficialUpdate: async (baseline, target) => {
        confirmations.push([baseline, target]);
        return registeredVersion === target
          ? { outcome: { kind: "updated", version: target }, finished: true, message: `ChatGPT 已更新到 ${target}` }
          : { outcome: { kind: "pending", version: baseline }, finished: false, message: `Windows 中仍是 ${baseline}，Microsoft Store 可能还在下载` };
      }
    });

    render(<App bridge={bridge} />);
    expect(await screen.findByRole("heading", { name: "26.1215.4371.0" })).toBeVisible();
    expect(screen.getByText("官方安装，由 Windows 管理")).toBeVisible();
    expect(screen.queryByRole("button", { name: "版本" })).toBeNull();
    expect(screen.getAllByRole("button", { name: /^(启动|回到) ChatGPT$/ })).toHaveLength(1);

    fireEvent.click(screen.getByRole("button", { name: "启动 ChatGPT" }));
    await waitFor(() => expect(launchRequests).toEqual([{ version: null, switchRunning: false }]));

    expect(await screen.findByRole("button", { name: "立即更新" })).toBeVisible();
    fireEvent.click(await otherWay("打开 Microsoft Store"));
    await waitFor(() => expect(storeTargets).toEqual(["26.1215.5372.0"]));
    expect(startUpdate).not.toHaveBeenCalled();
    expect(await screen.findByRole("button", { name: "重新检测" })).toBeVisible();

    // The Store has not finished yet: no success, keep the recheck action.
    fireEvent.focus(window);
    expect(await screen.findByText(/Windows 中仍是 26.1215.4371.0/)).toBeVisible();
    expect(confirmations).toContainEqual(["26.1215.4371.0", "26.1215.5372.0"]);
    expect(screen.queryByText(/已更新到/)).toBeNull();
    expect(screen.getByRole("button", { name: "重新检测" })).toBeVisible();

    registeredVersion = "26.1215.5372.0";
    fireEvent.click(screen.getByRole("button", { name: "重新检测" }));
    expect(await screen.findByText("ChatGPT 已更新到 26.1215.5372.0")).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("button", { name: "重新检测" })).toBeNull());
    expect(startUpdate).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "设置" }));
    expect(await screen.findByRole("heading", { name: "检查与维护" })).toBeVisible();
    expect(screen.queryByRole("spinbutton", { name: "自动保留版本数量" })).toBeNull();
    expect(screen.queryByRole("button", { name: "全部保留" })).toBeNull();
  });

  test("official settings show desktop entries another install owns instead of offering to create them", async () => {
    const setDesktopShortcut = vi.fn();
    const bridge = makeBridge({
      installed: true,
      getProxyLaunchStatus: async () => officialProxyStatus("26.1215.4371.0"),
      getRuntimeStatus: async () => officialRuntime("26.1215.4371.0"),
      getVersionInventory: async () => ({
        ...versionInventory,
        defaultVersion: null,
        versions: [],
        takenEntries: ["startMenu", "desktop", "assistantDesktop", "uninstall"]
      }),
      setDesktopShortcut
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    expect(await screen.findByRole("heading", { name: "检查与维护" })).toBeVisible();
    expect(await screen.findAllByText("另一套安装在用")).toHaveLength(2);
    expect(screen.getByText("桌面上的 ChatGPT 快捷方式属于另一套中文助手，这里不会改动它")).toBeVisible();
    expect(screen.queryByRole("button", { name: "创建ChatGPT 桌面入口" })).toBeNull();
    expect(screen.queryByRole("button", { name: "创建中文助手桌面入口" })).toBeNull();
    expect(setDesktopShortcut).not.toHaveBeenCalled();
  });

  test("portable settings keep the original shortcut actions", async () => {
    const bridge = makeBridge({
      installed: true,
      getVersionInventory: async () => ({ ...versionInventory, takenEntries: ["desktop"] })
    });
    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "设置" }));
    expect(await screen.findByRole("button", { name: "创建ChatGPT 桌面入口" })).toBeVisible();
    expect(screen.queryByText("另一套安装在用")).toBeNull();
  });

  test("official update offers one button and keeps the rest behind one menu", async () => {
    const applyUpdateAction = vi.fn(async () => ({ applied: true, message: "已保存更新提醒设置" }));
    const bridge = makeBridge({
      installed: true,
      applyUpdateAction,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(OLD),
      checkUpdateStatus: async () => officialUpdate(OLD, NEW)
    });

    render(<App bridge={bridge} />);
    const card = await screen.findByRole("region", { name: "ChatGPT 更新" });
    expect(within(card).getByText(`有新版 ${NEW}`)).toBeVisible();
    expect(within(card).getAllByRole("button").map((button) => button.textContent)).toEqual([
      "立即更新",
      "其他方式"
    ]);
    // ChatGPT's own update is pointed to instead of competed with.
    expect(within(card).getByText(/也可以在 ChatGPT 左下角更新/)).toBeVisible();

    fireEvent.click(within(card).getByRole("button", { name: "其他方式" }));
    expect(within(card).getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
      "检查更新",
      "使用本地安装包",
      "打开 Microsoft Store",
      "7 天后提醒",
      "跳过此版本"
    ]);
    fireEvent.click(within(card).getByRole("menuitem", { name: "7 天后提醒" }));
    await waitFor(() => expect(applyUpdateAction).toHaveBeenCalledWith("snoozeSevenDays", NEW));
    expect(screen.queryByRole("menu")).toBeNull();
  });

  test("one click updates the official app, closes and reopens it and confirms the version", async () => {
    let registeredVersion = OLD;
    let finish: ((result: OfficialInstallResult) => void) | null = null;
    let progress: OfficialInstallProgress | null = null;
    const startUpdate = vi.fn(async () => ({ accepted: true }));
    const interruptOfficialApp = vi.fn(async () => true);
    const launchCodex = vi.fn(async () => launchedResult);
    const backend = packageBackend(() => ({ kind: "rejected", message: "" }));
    const bridge = makeBridge({
      installed: true,
      startUpdate,
      interruptOfficialApp,
      launchCodex,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(registeredVersion, true),
      checkUpdateStatus: async () =>
        registeredVersion === NEW ? officialUpToDate(NEW) : officialUpdate(OLD, NEW),
      confirmOfficialUpdate: confirmFrom(() => registeredVersion),
      ...backend.overrides(),
      installOfficialPackage: (method) => {
        backend.installs.push(method);
        return new Promise((resolve) => {
          finish = resolve;
        });
      },
      getOfficialInstallProgress: async () => progress
    });

    render(<App bridge={bridge} />);
    const update = await screen.findByRole("button", { name: "更新并重启 ChatGPT" });
    // What the click does is said before it.
    expect(screen.getByText(/更新时会自动退出并重新打开 ChatGPT，浏览器扩展会断开几秒。有任务在进行时会等它完成/)).toBeVisible();
    fireEvent.click(update);
    await waitFor(() => expect(backend.sources).toEqual([{ kind: "download" }]));
    backend.emit(packageEvent({ phase: "downloading", done: 100 * 1024 * 1024, total: 400 * 1024 * 1024 }));
    expect(await screen.findByRole("progressbar", { name: "正在下载" })).toHaveAttribute("aria-valuenow", "25");
    expect(screen.getByText("100 MB / 400 MB")).toBeVisible();

    // Verified: installing follows without another click.
    backend.emit(readyPackage(NEW, OLD, { canElevate: true }));
    await waitFor(() => expect(backend.installs).toEqual(["elevated"]));
    expect(await screen.findByText("请在 Windows 提示中选择“是”")).toBeVisible();

    progress = installStep("preparing", { message: "正在准备新版，ChatGPT 仍可继续使用" });
    expect(await screen.findByText("正在准备新版，ChatGPT 仍可继续使用")).toBeVisible();
    expect(screen.getByRole("button", { name: "取消" })).toBeEnabled();

    // Quitting ChatGPT needs nothing from the user, also not in the tray.
    progress = installStep("closing", { message: "ChatGPT 的窗口已关闭，正在等它完成后台收尾" });
    expect(await screen.findByText("正在退出 ChatGPT")).toBeVisible();
    expect(screen.getByText("ChatGPT 的窗口已关闭，正在等它完成后台收尾")).toBeVisible();
    expect(screen.queryByRole("button", { name: "立即结束并更新" })).toBeNull();
    expect(within(screen.getByRole("region", { name: "ChatGPT 更新" })).queryByText(/请.*退出/)).toBeNull();

    progress = installStep("installing");
    expect(await screen.findByText("正在切换到新版")).toBeVisible();
    expect(screen.queryByRole("button", { name: "取消" })).toBeNull();
    // Starting the app now would block the switch.
    expect(screen.getByRole("button", { name: /^(启动|回到) ChatGPT$/ })).toBeDisabled();

    registeredVersion = NEW;
    progress = null;
    backend.setStatus(null);
    await act(async () =>
      finish?.({
        kind: "handedOver",
        method: "elevated",
        baseline: OLD,
        target: NEW,
        message: "",
        recovery: { restored: ["沙箱服务", "ChatGPT", "ego.exe 的扩展连接"], unrestored: [] }
      })
    );
    expect(
      await screen.findByText(`已更新到 ${NEW}。已恢复：沙箱服务、ChatGPT、ego.exe 的扩展连接`)
    ).toBeVisible();
    // The backend opened it again; the window does not do so a second time.
    expect(launchCodex).not.toHaveBeenCalled();
    expect(await screen.findByText("ChatGPT 已是最新版本")).toBeVisible();
    expect(interruptOfficialApp).not.toHaveBeenCalled();
    expect(startUpdate).not.toHaveBeenCalled();
  });

  test("a failed official update reopens the app and names what did not come back", async () => {
    let finish: ((result: OfficialInstallResult) => void) | null = null;
    let progress: OfficialInstallProgress | null = installStep("closing", { message: "正在退出 ChatGPT" });
    const confirmOfficialUpdate = vi.fn();
    const launchCodex = vi.fn(async () => launchedResult);
    const backend = packageBackend(() => ({ kind: "rejected", message: "" }));
    // Verified in an earlier session: installed without downloading again.
    backend.setStatus(readyPackage(NEW, OLD, { canElevate: true }));
    const bridge = makeBridge({
      installed: true,
      launchCodex,
      confirmOfficialUpdate,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(OLD, true),
      checkUpdateStatus: async () => officialUpdate(OLD, NEW),
      ...backend.overrides(),
      installOfficialPackage: () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
      getOfficialInstallProgress: async () => progress
    });

    render(<App bridge={bridge} />);
    expect(await screen.findByText(`新版 ${NEW} 已准备好`)).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "更新并重启 ChatGPT" }));
    expect(await screen.findByRole("progressbar", { name: "正在退出 ChatGPT" })).toBeVisible();
    expect(backend.sources).toEqual([]);

    progress = null;
    await act(async () =>
      finish?.({
        kind: "blocked",
        method: "elevated",
        block: "policy",
        message: "Windows 策略阻止了安装（0x80073CFF）。已校验的安装包仍保留，可交给 IT 安装",
        recovery: { restored: ["ChatGPT"], unrestored: ["沙箱服务还没有恢复运行（拒绝访问）。请重启电脑"] }
      })
    );
    expect(await screen.findByText(/Windows 策略阻止了安装.*已恢复：ChatGPT$/)).toBeVisible();
    expect(screen.getByText("沙箱服务还没有恢复运行（拒绝访问）。请重启电脑").closest("p")).toHaveAttribute(
      "role",
      "alert"
    );
    expect(launchCodex).not.toHaveBeenCalled();
    expect(confirmOfficialUpdate).not.toHaveBeenCalled();
    expect(screen.queryByText(/已更新到|沙箱服务已恢复|已恢复：.*沙箱服务/)).toBeNull();
    // The verified file stays: try again, or hand it to IT.
    expect(await screen.findByRole("button", { name: "更新并重启 ChatGPT" })).toBeEnabled();
    fireEvent.click(await otherWay("打开安装包位置"));
    await waitFor(() => expect(backend.openFolder).toHaveBeenCalled());
  });

  test("a busy or asking app is ended early only on the user's word", async () => {
    let progress: OfficialInstallProgress | null = null;
    let accept: ((accepted: boolean) => void) | null = null;
    const interruptOfficialApp = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          accept = resolve;
        })
    );
    const backend = packageBackend(() => ({ kind: "rejected", message: "" }));
    backend.setStatus(readyPackage(NEW, OLD, { canElevate: true }));
    const bridge = makeBridge({
      installed: true,
      interruptOfficialApp,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(OLD, true),
      checkUpdateStatus: async () => officialUpdate(OLD, NEW),
      ...backend.overrides(),
      installOfficialPackage: () => new Promise(() => {}),
      getOfficialInstallProgress: async () => progress
    });

    render(<App bridge={bridge} />);
    expect(await screen.findByText(`新版 ${NEW} 已准备好`)).toBeVisible();
    progress = installStep("closing", { hold: "busy", message: "· 正在运行 git.exe\n完成后会自动继续。" });
    fireEvent.click(screen.getByRole("button", { name: "更新并重启 ChatGPT" }));
    expect(await screen.findByText("等待 ChatGPT 完成任务")).toBeVisible();
    expect(screen.getByText("· 正在运行 git.exe")).toBeVisible();
    expect(screen.getByText("立即结束会中断正在进行的任务。")).toBeVisible();
    expect(screen.getByRole("button", { name: "取消" })).toBeEnabled();
    expect(interruptOfficialApp).not.toHaveBeenCalled();

    // Done by itself: nothing is left to decide.
    progress = installStep("closing", { message: "正在关闭 ChatGPT 的窗口，更新后会重新打开" });
    expect(await screen.findByText("正在退出 ChatGPT")).toBeVisible();
    expect(screen.queryByRole("button", { name: "立即结束并更新" })).toBeNull();

    // Then it asks about unsaved content.
    progress = installStep("closing", { hold: "window", message: "它可能在询问是否保存或退出。" });
    expect(await screen.findByText("ChatGPT 的窗口还开着")).toBeVisible();
    expect(screen.getByText("立即结束会丢失未保存的内容。")).toBeVisible();
    const end = screen.getByRole("button", { name: "立即结束并更新" });
    fireEvent.click(end);
    fireEvent.click(end);
    expect(end).toBeDisabled();
    expect(interruptOfficialApp).toHaveBeenCalledTimes(1);
    await act(async () => accept?.(true));

    // Windows does not let the assistant end it: only then the user has to.
    progress = installStep("closing", { hold: "stuck", message: "助手无法结束它：拒绝访问。" });
    expect(await screen.findByText("请手动退出 ChatGPT")).toBeVisible();
    expect(screen.queryByRole("button", { name: "立即结束并更新" })).toBeNull();
    expect(screen.getByRole("button", { name: "取消" })).toBeEnabled();
  });

  test("a cancel that comes too late is not shown as cancelled", async () => {
    let registeredVersion = OLD;
    let finish: ((result: OfficialInstallResult) => void) | null = null;
    // The window has not heard of the switch yet.
    let progress: OfficialInstallProgress | null = installStep("closing", { message: "正在结束留在后台的 ChatGPT" });
    const cancelOfficialInstall = vi.fn(async () => {
      progress = installStep("installing");
      return false;
    });
    const backend = packageBackend(() => ({ kind: "rejected", message: "" }));
    backend.setStatus(readyPackage(NEW, OLD, { canElevate: true }));
    const bridge = makeBridge({
      installed: true,
      cancelOfficialInstall,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(registeredVersion, true),
      checkUpdateStatus: async () =>
        registeredVersion === NEW ? officialUpToDate(NEW) : officialUpdate(OLD, NEW),
      confirmOfficialUpdate: confirmFrom(() => registeredVersion),
      ...backend.overrides(),
      installOfficialPackage: () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
      getOfficialInstallProgress: async () => progress
    });

    render(<App bridge={bridge} />);
    // Before the stored package is known, the same button downloads first,
    // and "取消" there belongs to the download, not to the install.
    expect(await screen.findByText(`新版 ${NEW} 已准备好`)).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "更新并重启 ChatGPT" }));
    expect(await screen.findByText("正在退出 ChatGPT")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    await waitFor(() => expect(cancelOfficialInstall).toHaveBeenCalledTimes(1));
    expect(await screen.findByText("正在切换到新版")).toBeVisible();
    expect(screen.getByText(/点取消时已经开始切换，这次更新会继续完成/)).toBeVisible();
    expect(screen.queryByRole("button", { name: /取消/ })).toBeNull();

    registeredVersion = NEW;
    progress = null;
    backend.setStatus(null);
    await act(async () =>
      finish?.({
        kind: "handedOver",
        method: "elevated",
        baseline: OLD,
        target: NEW,
        message: "",
        recovery: { restored: ["ChatGPT"], unrestored: [] }
      })
    );
    expect(await screen.findByText(`已更新到 ${NEW}。已恢复：ChatGPT`)).toBeVisible();
    expect(screen.queryByText(/已取消/)).toBeNull();
  });

  test("an official update waiting for other programs lists them and can be cancelled", async () => {
    let finish: ((result: OfficialInstallResult) => void) | null = null;
    let progress: OfficialInstallProgress | null = null;
    const interruptOfficialApp = vi.fn(async () => true);
    const launchCodex = vi.fn(async () => launchedResult);
    const cancelOfficialInstall = vi.fn(async () => {
      if (progress) progress = { ...progress, cancelling: true };
      return true;
    });
    const backend = packageBackend(() => ({ kind: "rejected", message: "" }));
    backend.setStatus(readyPackage(NEW, OLD, { canElevate: true }));
    const bridge = makeBridge({
      installed: true,
      interruptOfficialApp,
      launchCodex,
      cancelOfficialInstall,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(OLD),
      checkUpdateStatus: async () => officialUpdate(OLD, NEW),
      ...backend.overrides(),
      installOfficialPackage: () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
      getOfficialInstallProgress: async () => progress
    });

    render(<App bridge={bridge} />);
    expect(await screen.findByText(`新版 ${NEW} 已准备好`)).toBeVisible();
    progress = installStep("waiting", {
      message:
        "· 浏览器扩展的连接程序（extension-host.exe，由 ego.exe 启动）：请在该浏览器中暂时停用 ChatGPT 扩展，更新后再启用\n· 沙箱服务正在运行 git.exe：请等它完成，或在对应的任务中停止"
    });
    fireEvent.click(screen.getByRole("button", { name: "立即更新" }));
    expect(await screen.findByText("等待占用结束")).toBeVisible();
    expect(screen.getByText(/由 ego\.exe 启动/)).toBeVisible();
    expect(screen.getByText(/沙箱服务正在运行 git\.exe/)).toBeVisible();
    expect(screen.getByText(/助手不会结束这些程序/)).toBeVisible();

    expect(screen.queryByRole("button", { name: "立即结束并更新" })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "取消" }));
    await waitFor(() => expect(cancelOfficialInstall).toHaveBeenCalledTimes(1));
    expect(await screen.findByRole("button", { name: "正在取消…" })).toBeDisabled();
    progress = null;
    await act(async () =>
      finish?.({
        kind: "blocked",
        method: "elevated",
        block: "cancelled",
        message: "已取消，没有更新。已校验的安装包仍保留，可以再次更新。"
      })
    );
    expect(await screen.findByText(/已取消，没有更新/)).toBeVisible();
    expect(await screen.findByRole("button", { name: "立即更新" })).toBeEnabled();
    expect(interruptOfficialApp).not.toHaveBeenCalled();
    expect(launchCodex).not.toHaveBeenCalled();
  });

  test("a helper that ends without a result is reported and never as an update", async () => {
    const backend = packageBackend(() => ({
      kind: "rejected",
      message:
        "管理员安装进程异常退出（退出代码 0xC0000005，内存访问冲突），没有返回结果。已校验的安装包仍保留；是否已更新以 Windows 中的实际版本为准。"
    }));
    backend.setStatus(readyPackage(NEW, OLD, { canElevate: true }));
    render(
      <App
        bridge={makeBridge({
          installed: true,
          getProxyLaunchStatus: async () => officialProxyStatus(OLD),
          getRuntimeStatus: async () => officialRuntime(OLD),
          checkUpdateStatus: async () => officialUpdate(OLD, NEW),
          ...backend.overrides()
        })}
      />
    );
    expect(await screen.findByText(`新版 ${NEW} 已准备好`)).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "立即更新" }));
    expect(await screen.findByText(/退出代码 0xC0000005，内存访问冲突/)).toBeVisible();
    expect(screen.queryByText(/已更新到/)).toBeNull();
  });

  test("an update made in ChatGPT itself is followed without a click", async () => {
    let registeredVersion = OLD;
    const forgetInstalledOfficialPackages = vi.fn(async () => {});
    const confirmOfficialUpdate = vi.fn();
    const bridge = makeBridge({
      installed: true,
      confirmOfficialUpdate,
      forgetInstalledOfficialPackages,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(registeredVersion),
      checkUpdateStatus: async () =>
        registeredVersion === NEW ? officialUpToDate(NEW) : officialUpdate(OLD, NEW)
    });

    render(<App bridge={bridge} />);
    expect(await screen.findByText(`有新版 ${NEW}`)).toBeVisible();
    registeredVersion = NEW;
    fireEvent.focus(window);
    expect(await screen.findByText(`ChatGPT 已更新到 ${NEW}，这里已同步`)).toBeVisible();
    expect(await screen.findByText("ChatGPT 已是最新版本")).toBeVisible();
    expect(screen.getByRole("heading", { name: NEW })).toBeVisible();
    expect(screen.queryByRole("button", { name: "立即更新" })).toBeNull();
    await waitFor(() => expect(screen.queryByText("有可用更新")).toBeNull());
    await waitFor(() => expect(forgetInstalledOfficialPackages).toHaveBeenCalledOnce());
    expect(confirmOfficialUpdate).not.toHaveBeenCalled();
  });

  test("a download is stopped when the app updated itself meanwhile", async () => {
    let registeredVersion = OLD;
    const backend = packageBackend(() => ({ kind: "rejected", message: "" }));
    const bridge = makeBridge({
      installed: true,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(registeredVersion),
      checkUpdateStatus: async () =>
        registeredVersion === NEW ? officialUpToDate(NEW) : officialUpdate(OLD, NEW),
      ...backend.overrides()
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "立即更新" }));
    await waitFor(() => expect(backend.sources).toHaveLength(1));
    backend.emit(packageEvent({ phase: "downloading", done: 1, total: 4 }));
    registeredVersion = NEW;
    fireEvent.focus(window);
    await waitFor(() => expect(backend.cancel).toHaveBeenCalledOnce());
    backend.emit(packageEvent({ kind: "cancelled", message: "已取消，没有保留未完成的文件" }));
    expect(await screen.findByText(`ChatGPT 已更新到 ${NEW}，这里已同步`)).toBeVisible();
    // The user did not cancel anything.
    expect(screen.queryByText("已取消，没有保留未完成的文件")).toBeNull();
    expect(backend.installs).toEqual([]);
  });

  test("a stale check never offers a version Windows already has", async () => {
    const bridge = makeBridge({
      installed: true,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(NEW),
      checkUpdateStatus: async () => officialUpdate(OLD, NEW)
    });
    render(<App bridge={bridge} />);
    expect(await screen.findByText("ChatGPT 已是最新版本")).toBeVisible();
    expect(screen.queryByRole("button", { name: "立即更新" })).toBeNull();
    // The first version seen is no news.
    expect(screen.queryByText(/这里已同步/)).toBeNull();
  });

  test("official update reports a removed package instead of switching to portable", async () => {
    let registered = true;
    const startUpdate = vi.fn(async () => ({ accepted: true }));
    const launchCodex = vi.fn(async () => launchedResult);
    const bridge = makeBridge({
      installed: true,
      startUpdate,
      launchCodex,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(registered ? OLD : null),
      checkUpdateStatus: async () => officialUpdate(OLD, NEW),
      openOfficialStore: async () => ({
        opened: true,
        registeredVersion: OLD,
        message: "已打开 Microsoft Store。完成更新或安装后回到助手，会自动重新检测。"
      }),
      confirmOfficialUpdate: async () => ({
        outcome: { kind: "missing" },
        finished: false,
        message: "Windows 中已找不到 ChatGPT，可重新安装"
      })
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await otherWay("打开 Microsoft Store"));
    expect(await screen.findByRole("button", { name: "重新检测" })).toBeVisible();

    registered = false;
    fireEvent.click(screen.getByRole("button", { name: "重新检测" }));
    expect(await screen.findByText("Windows 中已找不到 ChatGPT，可重新安装")).toBeVisible();
    expect(await screen.findByRole("heading", { name: "未找到官方安装" })).toBeVisible();
    expect(screen.getByRole("button", { name: "安装 ChatGPT" })).toBeVisible();
    expect(screen.queryByRole("button", { name: /^(启动|回到) ChatGPT$/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "版本" })).toBeNull();
    expect(startUpdate).not.toHaveBeenCalled();
    expect(launchCodex).not.toHaveBeenCalled();
  });

  test("portable and legacy configs keep the portable workspace even with a registered package", async () => {
    for (const runtime of [undefined, "portable" as const]) {
      const openOfficialStore = vi.fn();
      const getOfficialPackageStatus = vi.fn(async () => null);
      const startOfficialPackage = vi.fn(async () => true);
      const pickLocalMsix = vi.fn(async () => "D:\\IT\\chatgpt.msix");
      const interruptOfficialApp = vi.fn(async () => true);
      const bridge = makeBridge({
        installed: true,
        openOfficialStore,
        getOfficialPackageStatus,
        startOfficialPackage,
        pickLocalMsix,
        interruptOfficialApp,
        getProxyLaunchStatus: async () => ({
          ...officialProxyStatus("1.0.0"),
          runtime,
          codexExe: "C:\\Users\\tester\\AppData\\Local\\Codex\\versions\\1.2.0\\Codex.exe",
          productName: "ChatGPT"
        }),
        // Even a misbehaving status that reports a package must not leak in.
        getRuntimeStatus: async () => ({ ...officialRuntime("26.1215.4371.0"), runtime: "portable" })
      });

      const view = render(<App bridge={bridge} />);
      expect(await screen.findByRole("button", { name: "版本" })).toBeVisible();
      expect(await screen.findByText("发现 ChatGPT 新版本")).toBeVisible();
      expect(screen.getByRole("button", { name: "立即更新" })).toBeVisible();
      expect(screen.queryByText(/Microsoft Store/)).toBeNull();
      expect(screen.queryByText(/官方安装/)).toBeNull();
      expect(screen.queryByText(/Skydive/)).toBeNull();
      expect(screen.queryByText("26.1215.4371.0")).toBeNull();
      // Nothing of the official update shows up in portable mode.
      expect(screen.queryByRole("region", { name: "ChatGPT 更新" })).toBeNull();
      expect(screen.queryByRole("button", { name: "其他方式" })).toBeNull();
      expect(openOfficialStore).not.toHaveBeenCalled();
      expect(getOfficialPackageStatus).not.toHaveBeenCalled();
      expect(startOfficialPackage).not.toHaveBeenCalled();
      expect(pickLocalMsix).not.toHaveBeenCalled();
      expect(interruptOfficialApp).not.toHaveBeenCalled();
      view.unmount();
    }
  });

  test("official first install takes one click and waits for Windows without the Store", async () => {
    let registered = false;
    const openOfficialStore = vi.fn();
    const backend = packageBackend(() => ({
      kind: "handedOver",
      method: "appInstaller",
      baseline: null,
      target: NEW,
      message: "请在 Windows 安装窗口中核对发布者和版本后确认"
    }));
    const bridge = makeBridge({
      installed: false,
      openOfficialStore,
      getRuntimeStatus: async () =>
        registered ? officialRuntime(NEW) : { ...officialRuntime(null), runtime: null },
      ...backend.overrides()
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "下一步" }));
    // Enabled once the wizard's folder passed its check.
    const install = await screen.findByRole("button", { name: "安装 ChatGPT" });
    await waitFor(() => expect(install).toBeEnabled());
    fireEvent.click(install);
    await waitFor(() => expect(backend.sources).toEqual([{ kind: "download" }]));

    // All bytes in: the step ends once they are on disk, not "still downloading".
    backend.emit(packageEvent({ phase: "downloading", done: 400 * 1024 * 1024, total: 400 * 1024 * 1024 }));
    expect(await screen.findByRole("progressbar", { name: "下载完成，正在写入磁盘" })).toHaveAttribute(
      "aria-valuenow",
      "100"
    );
    // After the check passed the file is saved before it is used.
    backend.emit(packageEvent({ phase: "saving", message: "校验通过，正在保存到安装包文件夹" }));
    expect(await screen.findByText("校验通过，正在保存")).toBeVisible();
    expect(backend.installs).toEqual([]);

    // Without administrator rights Windows' own window asks.
    backend.emit(readyPackage(NEW, null));
    await waitFor(() => expect(backend.installs).toEqual(["appInstaller"]));
    expect(await screen.findByText("请在 Windows 安装窗口中确认")).toBeVisible();
    expect(screen.getByRole("button", { name: "完成设置" })).toBeDisabled();

    // Back from the installer, but Windows has nothing registered yet.
    fireEvent.focus(window);
    expect(await screen.findByText(/安装还没有生效/)).toBeVisible();
    expect(screen.getByRole("button", { name: "完成设置" })).toBeDisabled();

    registered = true;
    backend.setStatus(null);
    fireEvent.click(screen.getByRole("button", { name: "重新检测" }));
    expect(await screen.findByRole("heading", { name: "使用 Windows 中的 ChatGPT" })).toBeVisible();
    expect(screen.getByRole("button", { name: "完成设置" })).toBeEnabled();
    expect(openOfficialStore).not.toHaveBeenCalled();
  });

  test("without administrator rights the update goes through Windows' window and is confirmed by itself", async () => {
    let registeredVersion = OLD;
    const backend = packageBackend((method) => ({
      kind: "handedOver",
      method,
      baseline: OLD,
      target: NEW,
      message: "请在 Windows 安装窗口中核对发布者和版本后确认"
    }));
    const bridge = makeBridge({
      installed: true,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(registeredVersion),
      checkUpdateStatus: async () => officialUpdate(OLD, NEW),
      confirmOfficialUpdate: confirmFrom(() => registeredVersion),
      ...backend.overrides()
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "立即更新" }));
    await waitFor(() => expect(backend.sources).toHaveLength(1));
    backend.emit(readyPackage(NEW, OLD));
    await waitFor(() => expect(backend.installs).toEqual(["appInstaller"]));
    expect(await screen.findByText("请在 Windows 安装窗口中确认")).toBeVisible();

    // Cancelled in App Installer: the registration did not change.
    fireEvent.focus(window);
    expect(await screen.findByText(`Windows 中仍是 ${OLD}，安装还没有生效`)).toBeVisible();
    expect(screen.queryByText(/已更新到/)).toBeNull();
    fireEvent.click(await otherWay("重新打开安装窗口"));
    await waitFor(() => expect(backend.installs).toEqual(["appInstaller", "appInstaller"]));
    expect(await screen.findByText("请在 Windows 安装窗口中确认")).toBeVisible();

    // Confirmed there: coming back is enough.
    registeredVersion = NEW;
    backend.setStatus(null);
    fireEvent.focus(window);
    expect(await screen.findByText(`已更新到 ${NEW}`)).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("button", { name: "重新检测" })).toBeNull());
    expect(screen.queryByText(/这里已同步/)).toBeNull();
  });

  test("a computer that cannot install the package hands it to IT", async () => {
    const backend = packageBackend(() => ({ kind: "rejected", message: "" }));
    const bridge = makeBridge({
      installed: true,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(OLD),
      checkUpdateStatus: async () => officialUpdate(OLD, NEW),
      ...backend.overrides()
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "立即更新" }));
    await waitFor(() => expect(backend.sources).toHaveLength(1));
    backend.emit(readyPackage(NEW, OLD, { appInstaller: false, canElevate: false }));
    expect(await screen.findByText(`${NEW} 已下载并校验`)).toBeVisible();
    expect(screen.getByText(/这台电脑不能直接安装/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "立即更新" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "打开安装包位置" }));
    await waitFor(() => expect(backend.openFolder).toHaveBeenCalled());
    expect(backend.installs).toEqual([]);
  });

  test("a cancelled or failed download installs nothing and can be repeated", async () => {
    const backend = packageBackend(() => ({ kind: "rejected", message: "" }));
    const bridge = makeBridge({
      installed: true,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(OLD),
      checkUpdateStatus: async () => officialUpdate(OLD, NEW),
      ...backend.overrides()
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "立即更新" }));
    backend.emit(packageEvent({ phase: "resolving", message: "正在向微软官方服务器查询安装包" }));
    fireEvent.click(await screen.findByRole("button", { name: "取消" }));
    await waitFor(() => expect(backend.cancel).toHaveBeenCalled());
    backend.emit(packageEvent({ kind: "cancelled", message: "已取消，没有保留未完成的文件" }));
    expect(await screen.findByText("已取消，没有保留未完成的文件")).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "立即更新" }));
    await waitFor(() => expect(backend.sources).toEqual([{ kind: "download" }, { kind: "download" }]));
    backend.emit(packageEvent({ kind: "failed", message: "下载失败：无法连接微软服务器" }));
    expect(await screen.findByText("下载失败：无法连接微软服务器")).toBeVisible();
    expect(screen.getByRole("button", { name: "立即更新" })).toBeEnabled();
    expect(backend.installs).toEqual([]);

    // A file picked later is only verified: a click on the update is over.
    backend.emit(readyPackage(NEW, OLD, { canElevate: true }));
    expect(await screen.findByText(`新版 ${NEW} 已准备好`)).toBeVisible();
    expect(backend.installs).toEqual([]);
  });

  test("a cancel while preparing is kept even if the package turns out ready", async () => {
    // The job may end in the moment of the click: whatever the backend
    // answers then, "ready" can still arrive after it.
    for (const accepted of [true, false]) {
      const cancelOfficialPackage = vi.fn(async () => accepted);
      const cancelOfficialInstall = vi.fn(async () => false);
      const backend = packageBackend(() => ({ kind: "rejected", message: "" }));
      const bridge = makeBridge({
        installed: true,
        getProxyLaunchStatus: async () => officialProxyStatus(OLD),
        getRuntimeStatus: async () => officialRuntime(OLD, true),
        checkUpdateStatus: async () => officialUpdate(OLD, NEW),
        ...backend.overrides(),
        cancelOfficialPackage,
        cancelOfficialInstall
      });

      const view = render(<App bridge={bridge} />);
      fireEvent.click(await screen.findByRole("button", { name: "更新并重启 ChatGPT" }));
      await waitFor(() => expect(backend.sources).toEqual([{ kind: "download" }]));
      backend.emit(packageEvent({ phase: "verifying", message: "正在校验" }));
      expect(await screen.findByText("正在校验微软签名")).toBeVisible();
      fireEvent.click(screen.getByRole("button", { name: "取消" }));
      await waitFor(() => expect(cancelOfficialPackage).toHaveBeenCalledOnce());

      backend.emit(readyPackage(NEW, OLD, { canElevate: true }));
      expect(await screen.findByText(`新版 ${NEW} 已准备好`)).toBeVisible();
      expect(backend.installs).toEqual([]);
      expect(cancelOfficialInstall).not.toHaveBeenCalled();

      // Installing it takes another click, without another download.
      fireEvent.click(screen.getByRole("button", { name: "更新并重启 ChatGPT" }));
      await waitFor(() => expect(backend.installs).toEqual(["elevated"]));
      expect(backend.sources).toHaveLength(1);
      view.unmount();
    }
  });

  test("a background update while downloading is reported without installing", async () => {
    const backend = packageBackend(() => ({ kind: "rejected", message: "" }));
    const bridge = makeBridge({
      installed: true,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(OLD),
      checkUpdateStatus: async () => officialUpdate(OLD, NEW),
      ...backend.overrides()
    });

    render(<App bridge={bridge} />);
    fireEvent.click(await screen.findByRole("button", { name: "立即更新" }));
    await waitFor(() => expect(backend.sources).toHaveLength(1));
    backend.emit(
      packageEvent({
        kind: "notNeeded",
        message: `Windows 中已是 ${NEW}（可能已由 Microsoft Store 在后台更新），无需安装`,
        registeredVersion: NEW
      })
    );
    expect(await screen.findByText(/无需安装/)).toBeVisible();
    expect(backend.installs).toEqual([]);
  });

  test("an installed official app takes an IT package without any update check succeeding", async () => {
    const offline = async () => {
      throw new Error("无法连接微软服务器");
    };
    const deferred = async () => ({
      ...officialUpdate(OLD, NEW),
      kind: "skipped" as const,
      title: `已暂缓 ChatGPT ${NEW}`,
      actions: []
    });
    for (const [label, checkUpdateStatus] of [
      ["offline", offline],
      ["same version", async () => officialUpToDate(OLD)],
      ["deferred", deferred]
    ] as const) {
      let registeredVersion = OLD;
      const forgetInstalledOfficialPackages = vi.fn(async () => {});
      const backend = packageBackend((method) => {
        registeredVersion = NEW;
        return { kind: "handedOver", method, baseline: OLD, target: NEW, message: "" };
      });
      const bridge = makeBridge({
        installed: true,
        pickLocalMsix: async () => "D:\\IT\\OpenAI.Codex.msix",
        forgetInstalledOfficialPackages,
        getProxyLaunchStatus: async () => officialProxyStatus(OLD),
        getRuntimeStatus: async () => officialRuntime(registeredVersion),
        checkUpdateStatus,
        confirmOfficialUpdate: confirmFrom(() => registeredVersion),
        ...backend.overrides()
      });

      const view = render(<App bridge={bridge} />);
      // Quiet by default: no update and no Store are offered.
      expect(await screen.findByRole("button", { name: "检查更新" })).toBeVisible();
      expect(screen.queryByRole("button", { name: "立即更新" })).toBeNull();
      const pick = await otherWay("使用本地安装包");
      expect(screen.queryByRole("menuitem", { name: "打开 Microsoft Store" })).toBeNull();
      fireEvent.click(pick);
      await waitFor(() =>
        expect(backend.sources, label).toEqual([{ kind: "localFile", path: "D:\\IT\\OpenAI.Codex.msix" }])
      );
      backend.emit(packageEvent({ phase: "verifying", message: "正在校验" }));
      expect(await screen.findByText("正在校验微软签名")).toBeVisible();
      // Picking a file only checks it. Installing takes the user's click.
      backend.emit(readyPackage(NEW, OLD, { canElevate: true }));
      expect(await screen.findByText(`新版 ${NEW} 已准备好`)).toBeVisible();
      expect(backend.installs).toEqual([]);

      backend.setStatus(null);
      fireEvent.click(screen.getByRole("button", { name: "立即更新" }));
      expect(await screen.findByText(`已更新到 ${NEW}`)).toBeVisible();
      expect(backend.installs).toEqual(["elevated"]);
      await waitFor(() => expect(forgetInstalledOfficialPackages).toHaveBeenCalled());
      view.unmount();
    }
  });

  test("local package picking reports closed dialogs, failures, same versions and cancellation honestly", async () => {
    let answer: () => Promise<string | null> = async () => null;
    const pickLocalMsix = vi.fn(() => answer());
    const backend = packageBackend(() => ({ kind: "rejected", message: "" }));
    const bridge = makeBridge({
      installed: true,
      pickLocalMsix,
      getProxyLaunchStatus: async () => officialProxyStatus(OLD),
      getRuntimeStatus: async () => officialRuntime(OLD),
      checkUpdateStatus: async () => {
        throw new Error("无法连接微软服务器");
      },
      ...backend.overrides()
    });

    render(<App bridge={bridge} />);
    // Closing the dialog without a file changes nothing.
    fireEvent.click(await otherWay("使用本地安装包"));
    await waitFor(() => expect(pickLocalMsix).toHaveBeenCalledTimes(1));
    expect(backend.sources).toEqual([]);

    // While the dialog is open a second click cannot open another one.
    let release: (path: string | null) => void = () => {};
    answer = () => new Promise((resolve) => (release = resolve));
    fireEvent.click(await otherWay("使用本地安装包"));
    await waitFor(() => expect(pickLocalMsix).toHaveBeenCalledTimes(2));
    const again = await otherWay("使用本地安装包");
    expect(again).toBeDisabled();
    fireEvent.click(again);
    expect(pickLocalMsix).toHaveBeenCalledTimes(2);
    await act(async () => release(null));
    await waitFor(() => expect(again).toBeEnabled());

    // The dialog itself failed: say so and keep the way to try again.
    answer = async () => {
      throw new Error("文件选择窗口被策略禁用");
    };
    fireEvent.click(again);
    expect(await screen.findByText("文件选择窗口被策略禁用")).toBeVisible();

    // The same version as installed is refused by the backend, not offered.
    answer = async () => `D:\\IT\\OpenAI.Codex_${OLD}.msix`;
    fireEvent.click(await otherWay("使用本地安装包"));
    await waitFor(() => expect(backend.sources).toHaveLength(1));
    expect(screen.queryByText("文件选择窗口被策略禁用")).toBeNull();
    backend.emit(
      packageEvent({
        kind: "failed",
        message: `安装包版本 ${OLD} 不高于 Windows 中已安装的 ${OLD}，不会用它替换现有安装`,
        rejection: { kind: "notNewer" }
      })
    );
    expect(await screen.findByText(/不会用它替换现有安装/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "立即更新" })).toBeNull();

    // Cancel during Windows' signature check: "cancelling" until the job says so.
    answer = async () => "D:\\IT\\OpenAI.Codex.msix";
    fireEvent.click(await otherWay("使用本地安装包"));
    await waitFor(() => expect(backend.sources).toHaveLength(2));
    backend.emit(packageEvent({ phase: "verifying", message: "正在校验" }));
    fireEvent.click(await screen.findByRole("button", { name: "取消" }));
    await waitFor(() => expect(backend.cancel).toHaveBeenCalledOnce());
    expect(await screen.findByRole("button", { name: "正在取消…" })).toBeDisabled();
    expect(screen.getByText(/等 Windows 完成当前校验后停止/)).toBeVisible();
    expect(screen.queryByText(/已取消/)).toBeNull();
    backend.emit(packageEvent({ kind: "cancelled", message: "已取消，没有保留未完成的文件" }));
    expect(await screen.findByText("已取消，没有保留未完成的文件")).toBeVisible();

    // Cancel while the checked file is saved: the save finishes, then stops.
    fireEvent.click(await otherWay("使用本地安装包"));
    await waitFor(() => expect(backend.sources).toHaveLength(3));
    backend.emit(packageEvent({ phase: "saving", message: "正在保存" }));
    fireEvent.click(await screen.findByRole("button", { name: "取消" }));
    await waitFor(() => expect(backend.cancel).toHaveBeenCalledTimes(2));
    expect(await screen.findByText("等保存完成后停止，并删除这次保存的文件。")).toBeVisible();
    backend.emit(packageEvent({ kind: "cancelled", message: "已取消，没有保留未完成的文件" }));
    expect(await screen.findByText("已取消，没有保留未完成的文件")).toBeVisible();
  });
});

const OLD = "26.1215.9514.0";
const NEW = "26.1218.6710.0";

/** Open "其他方式" if needed and return one of its entries. */
async function otherWay(name: string) {
  const trigger = await screen.findByRole("button", { name: "其他方式" });
  if (trigger.getAttribute("aria-expanded") !== "true") fireEvent.click(trigger);
  return screen.getByRole("menuitem", { name });
}

function installStep(
  step: OfficialInstallProgress["step"],
  overrides: Partial<OfficialInstallProgress> = {}
): OfficialInstallProgress {
  return {
    step,
    hold: null,
    cancellable: step === "checking" || step === "preparing" || step === "waiting" || step === "closing",
    message: "",
    cancelling: false,
    ...overrides
  };
}

/** The backend's answer: only the version registered now decides. */
function confirmFrom(registered: () => string): AppBridge["confirmOfficialUpdate"] {
  return async (baseline, target) =>
    registered() === target
      ? { outcome: { kind: "updated", version: target }, finished: true, message: `已更新到 ${target}` }
      : {
          outcome: { kind: "pending", version: baseline },
          finished: false,
          message: `Windows 中仍是 ${baseline}，安装还没有生效`
        };
}

function officialUpToDate(version: string) {
  return {
    ...updateStatus,
    kind: "upToDate" as const,
    title: "ChatGPT 已是最新版本",
    message: `当前版本 ${version} 已是最新`,
    currentVersion: version,
    latestVersion: version,
    actions: []
  };
}

function officialRuntime(version: string | null, running = false): RuntimeStatus {
  return {
    runtime: "official",
    official: version
      ? { productName: "ChatGPT", version, running, hasSkydive: true }
      : null,
    officialError: null,
    runningVersions: []
  };
}

function officialProxyStatus(version: string): ProxyLaunchStatus {
  return {
    runtime: "official",
    managedInstall: true,
    currentVersion: version,
    knownLatest: null,
    canLaunch: true,
    codexExe: null,
    productName: "ChatGPT",
    runningVersions: [],
    message: "可以启动 ChatGPT"
  };
}

function officialUpdate(current: string, latest: string) {
  return {
    ...updateStatus,
    title: "发现 ChatGPT 新版本",
    message: `当前版本 ${current}，Microsoft Store 可更新到 ${latest}`,
    currentVersion: current,
    latestVersion: latest
  };
}

function packageEvent(overrides: Partial<OfficialPackageEvent>): OfficialPackageEvent {
  return {
    kind: "working",
    phase: null,
    message: "",
    done: null,
    total: null,
    package: null,
    registeredVersion: null,
    appInstaller: true,
    canElevate: false,
    rejection: null,
    ...overrides
  };
}

function readyPackage(
  version: string,
  registeredVersion: string | null,
  overrides: Partial<OfficialPackageEvent> = {}
): OfficialPackageEvent {
  return packageEvent({
    kind: "ready",
    message: `已下载并校验 ${version}`,
    registeredVersion,
    package: {
      version,
      architecture: "x64",
      size: 412 * 1024 * 1024,
      signer: "CN=50BDFD77-8903-4850-9FFE-6E8522F64D5B",
      sha256: "a".repeat(64),
      path: `C:\\Users\\tester\\AppData\\Local\\Programs\\CodexWindowsCN\\official-packages\\OpenAI.Codex_${version}_x64__2p2nqsd0c76g0.msix`,
      fileName: `OpenAI.Codex_${version}_x64__2p2nqsd0c76g0.msix`,
      folder: "C:\\Users\\tester\\AppData\\Local\\Programs\\CodexWindowsCN\\official-packages",
      revocationChecked: true
    },
    ...overrides
  });
}

/** Fake backend for the official package: records calls, emits events. */
function packageBackend(install: (method: OfficialInstallMethod) => OfficialInstallResult) {
  let emit: ((event: OfficialPackageEvent) => void) | null = null;
  const sources: OfficialPackageSource[] = [];
  const installs: OfficialInstallMethod[] = [];
  let status: OfficialPackageEvent | null = null;
  return {
    sources,
    installs,
    cancel: vi.fn(async () => true),
    openFolder: vi.fn(async () => {}),
    emit: (event: OfficialPackageEvent) => {
      status = event;
      act(() => emit?.(event));
    },
    setStatus: (event: OfficialPackageEvent | null) => {
      status = event;
    },
    overrides(): Partial<AppBridge> {
      return {
        onOfficialPackageEvent: (handler) => {
          emit = handler;
          return () => {
            emit = null;
          };
        },
        getOfficialPackageStatus: async () => status,
        startOfficialPackage: async (source) => {
          sources.push(source);
          return true;
        },
        cancelOfficialPackage: this.cancel,
        openOfficialPackageFolder: this.openFolder,
        installOfficialPackage: async (method) => {
          installs.push(method);
          return install(method);
        }
      };
    }
  };
}

async function choosePortableInstall() {
  fireEvent.click(await screen.findByRole("button", { name: /^便携版/ }));
  fireEvent.click(screen.getByRole("button", { name: "下一步" }));
}

function makeBridge(
  overrides: Partial<AppBridge> & { installed: boolean }
): AppBridge {
  const bridge: AppBridge = {
    getAppStatus: async () => appStatus,
    getInstallerDefaults: async () => installerDefaults,
    startInstall: async () => ({ accepted: true, cancellable: true }),
    startOfficialSetup: async () => ({ accepted: true, cancellable: false }),
    checkOfficialRoot: async (root) => ({ root, isDefault: root === installerDefaults.officialRoot, existing: false }),
    pickOfficialRoot: async () => null,
    getOfficialSetupConflicts: async () => [],
    pickLocalMsix: async () => null,
    openOfficialStore: async () => ({ opened: true, registeredVersion: null, message: "已打开 Microsoft Store。" }),
    confirmOfficialUpdate: async (baselineVersion) => ({
      outcome: { kind: "pending", version: baselineVersion },
      finished: false,
      message: `当前仍是 ${baselineVersion}`
    }),
    startOfficialPackage: async () => true,
    getOfficialPackageStatus: async () => null,
    forgetInstalledOfficialPackages: async () => {},
    cancelOfficialPackage: async () => true,
    installOfficialPackage: async () => ({ kind: "rejected", message: "没有已校验的安装包" }),
    getOfficialInstallProgress: async () => null,
    cancelOfficialInstall: async () => false,
    interruptOfficialApp: async () => true,
    openOfficialPackageFolder: async () => {},
    onOfficialPackageEvent: () => () => {},
    cancelInstall: async () => ({ accepted: true, cancellable: true }),
    getInstallStatus: async () => null,
    onInstallEvent: () => () => {},
    getProxyLaunchStatus: async () =>
      overrides.installed
        ? {
            managedInstall: true,
            currentVersion: "1.0.0",
            knownLatest: "1.2.0",
            canLaunch: true,
            codexExe: "C:\\Users\\tester\\AppData\\Local\\Codex\\versions\\1.2.0\\Codex.exe",
            productName: "ChatGPT",
            runningVersions: [],
            message: "可以启动 Codex"
          }
        : {
            managedInstall: false,
            currentVersion: null,
            knownLatest: null,
            canLaunch: false,
            codexExe: null,
            productName: "Codex",
            runningVersions: [],
            message: "尚未完成安装"
          },
    launchCodex: async () => launchedResult,
    launchInstalledCodex: async () => launchedResult,
    getVersionInventory: async () => versionInventory,
    getRunningVersions: async () => [],
    getRuntimeStatus: async () => ({ runtime: null, official: null, officialError: null, runningVersions: [] }),
    openProjectRepository: async () => {},
    deleteInstalledVersion: async (version) => ({
      applied: true,
      message: `已删除版本 ${version}`,
      inventory: versionInventory
    }),
    saveVersionSettings: async (request) => ({
      applied: true,
      message: "版本策略已保存",
      inventory: { ...versionInventory, ...request }
    }),
    setDesktopShortcut: async (enabled) => ({
      applied: true,
      message: enabled ? "已创建 ChatGPT 桌面快捷方式" : "已移除 ChatGPT 桌面快捷方式",
      inventory: { ...versionInventory, desktopShortcutExists: enabled }
    }),
    setAssistantDesktopShortcut: async (enabled) => ({
      applied: true,
      message: enabled
        ? "已创建中文助手桌面快捷方式"
        : "已移除中文助手桌面快捷方式",
      inventory: { ...versionInventory, assistantDesktopShortcutExists: enabled }
    }),
    checkUpdateStatus: async () => updateStatus,
    startUpdate: async () => ({ accepted: true }),
    getUpdateStatus: async () => null,
    applyUpdateAction: async () => ({ applied: true, message: "已保存更新提醒设置" }),
    onUpdateEvent: () => () => {},
    getUninstallConfirmation: async () => uninstallConfirmation,
    getUninstallStatus: async () => uninstallStatus,
    startUninstall: async () => ({ accepted: true }),
    getUninstallProgress: async () => null,
    onUninstallEvent: () => () => {},
    checkLauncherUpdateStatus: async () => launcherUpdateStatus,
    startLauncherUpdate: async () => ({ accepted: true }),
    restartLauncher: async () => {},
    getLauncherUpdateProgress: async () => null,
    applyLauncherUpdateAction: async () => ({
      applied: true,
      message: "已保存自更新提醒设置"
    }),
    onLauncherUpdateEvent: () => () => {}
  };

  return { ...bridge, ...overrides };
}
