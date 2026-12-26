import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type MainPath =
  | "install"
  | "proxyLaunch"
  | "checkAndUpdate"
  | "uninstall"
  | "launcherSelfUpdate";

export type AppStatus = {
  productName: string;
  v1Boundary: string;
  mainPaths: MainPath[];
};

export type InstallMode = "portable" | "user" | "system";
export type Fetcher = "direct" | "winget" | "localFile";
export type AppKind = "codex" | "chatGpt";
export type UpdatePolicy = "always" | "daily" | "weekly" | "never";

export type InstallModeDefaults = {
  mode: InstallMode;
  label: string;
  defaultRoot: string;
  createShortcut: boolean;
  createDesktopShortcut: boolean;
  createAssistantDesktopShortcut: boolean;
  registerUninstall: boolean;
  keepVersions: number;
  keepAllVersions: boolean;
  useCurrentJunction: boolean;
};

export type InstallerDefaults = {
  /** Default assistant folder for the official installation; the wizard may change it. */
  officialRoot: string;
  recommendedMode: InstallMode;
  recommendedFetcher: Fetcher;
  modes: InstallModeDefaults[];
  fetchers: Fetcher[];
};

export type InstallRequest = {
  mode: InstallMode;
  root: string;
  createShortcut: boolean;
  createDesktopShortcut: boolean;
  createAssistantDesktopShortcut: boolean;
  registerUninstall: boolean;
  keepVersions: number;
  keepAllVersions: boolean;
  fetcher: Fetcher;
  useCurrentJunction: boolean;
  localMsix: string | null;
};

export type InstallStart = {
  accepted: boolean;
  cancellable: boolean;
};

export type InstallEvent = {
  kind: "phase" | "progress" | "done" | "error";
  title: string;
  detail: string;
  progress: number | null;
  version: string | null;
  message: string | null;
  /** App found in the just-installed folder (finished portable installs). */
  productName?: string | null;
};

export type ProxyLaunchStatus = {
  /** Saved installation method; absent for older backends and the installer. */
  runtime?: AppRuntime | null;
  managedInstall: boolean;
  currentVersion: string | null;
  knownLatest: string | null;
  canLaunch: boolean;
  codexExe: string | null;
  productName: string;
  runningVersions: string[];
  message: string;
};

export type ProxyLaunchResult = {
  launched: boolean;
  switchRequired: boolean;
  version: string | null;
  productName: string | null;
  runningVersions: string[];
  message: string;
};

/** The installation method chosen in the installer and saved in the config. */
export type AppRuntime = "portable" | "official";

export type OfficialInstallation = {
  productName: string;
  version: string;
  running: boolean;
  hasSkydive: boolean;
};

export type RuntimeStatus = {
  /** `null` while the installer is showing. */
  runtime: AppRuntime | null;
  official: OfficialInstallation | null;
  officialError: string | null;
  runningVersions: string[];
};

/** A Windows entry point official setup may create. */
export type OfficialEntry = "startMenu" | "desktop" | "assistantDesktop" | "uninstall";

export type OfficialSetupRequest = {
  /** Folder chosen in the wizard; the backend checks it again. */
  root: string | null;
  createShortcut: boolean;
  createDesktopShortcut: boolean;
  createAssistantDesktopShortcut: boolean;
  registerUninstall: boolean;
};

/** A folder typed or picked for the official assistant, as the backend will use it. */
export type OfficialRootChoice = {
  root: string;
  isDefault: boolean;
  /** Already holds an official setup of the assistant; its settings stay. */
  existing: boolean;
};

export type OfficialStoreResult = {
  opened: boolean;
  registeredVersion: string | null;
  message: string;
};

export type OfficialUpdateOutcome =
  | { kind: "updated"; version: string }
  | { kind: "partial"; version: string; latest: string }
  | { kind: "pending"; version: string }
  | { kind: "alreadyCurrent"; version: string }
  | { kind: "missing" };

export type OfficialUpdateResult = {
  outcome: OfficialUpdateOutcome;
  finished: boolean;
  message: string;
};

export type OfficialPackagePhase = "checking" | "resolving" | "downloading" | "copying" | "verifying" | "saving";

/** A package file that passed every check, as recorded in its receipt. */
export type OfficialPackageSummary = {
  version: string;
  architecture: string;
  size: number;
  signer: string;
  sha256: string;
  path: string;
  fileName: string;
  folder: string;
  /** False when certificate revocation could not be checked (offline). */
  revocationChecked: boolean;
};

export type OfficialPackageEvent = {
  kind: "working" | "ready" | "notNeeded" | "failed" | "cancelled";
  phase: OfficialPackagePhase | null;
  message: string;
  done: number | null;
  total: number | null;
  package: OfficialPackageSummary | null;
  registeredVersion: string | null;
  /** Windows App Installer can open the file for the user to confirm. */
  appInstaller: boolean;
  /** Elevating keeps this Windows account (administrator behind UAC). */
  canElevate: boolean;
  rejection: { kind: string } | null;
};

export type OfficialPackageSource = { kind: "download" } | { kind: "localFile"; path: string };

export type OfficialInstallMethod = "appInstaller" | "elevated";

export type OfficialInstallBlock =
  | "cancelled"
  | "inUse"
  | "policy"
  | "needsAdmin"
  | "downgrade"
  | "diskFull"
  | "unavailable"
  | "other";

/** What was stopped for the switch, by whether Windows reports it running again. */
export type OfficialRecovery = {
  restored: string[];
  /** Not running again, each with what the user can do. */
  unrestored: string[];
};

export type OfficialInstallResult =
  | {
      kind: "handedOver";
      method: OfficialInstallMethod;
      baseline: string | null;
      target: string;
      message: string;
      recovery?: OfficialRecovery;
    }
  | {
      kind: "blocked";
      method: OfficialInstallMethod;
      block: OfficialInstallBlock;
      message: string;
      recovery?: OfficialRecovery;
    }
  | { kind: "alreadyCurrent"; version: string; message: string }
  | { kind: "rejected"; message: string };

export type OfficialInstallStep =
  | "checking"
  | "preparing"
  | "waiting"
  | "closing"
  | "releasing"
  | "installing"
  | "restoring";

/** The administrator install while it runs. */
export type OfficialInstallProgress = {
  step: OfficialInstallStep;
  /**
   * While ChatGPT is closed: why it waits for the user. `busy`: it works on
   * something; `window`: it asks something; `stuck`: it cannot be ended.
   */
  hold: "busy" | "window" | "stuck" | null;
  /** The switch has not begun; whether a cancel is in time is its answer. */
  cancellable: boolean;
  /** What it does or waits for, one per line. */
  message: string;
  cancelling: boolean;
};

export type LaunchRequest = {
  /** Portable installs only: a concrete managed version. */
  version: string | null;
  switchRunning: boolean;
  /** The running instances the user agreed to close. */
  confirmedRunning?: string[];
};

export type LaunchInstalledRequest = {
  root: string;
  useCurrentJunction: boolean;
};

export type InstalledVersionStatus = {
  version: string;
  appKind: AppKind;
  productName: string;
  executable: string;
  sizeBytes: number;
  installedAtUnix: number;
  isDefault: boolean;
  isRunning: boolean;
  canDelete: boolean;
};

export type VersionInventory = {
  productName: string;
  root: string;
  defaultVersion: string | null;
  runningVersions: string[];
  keepVersions: number;
  keepAllVersions: boolean;
  updatePolicy: UpdatePolicy;
  fetcher: Fetcher;
  useCurrentJunction: boolean;
  desktopShortcutExists: boolean;
  assistantDesktopShortcutExists: boolean;
  /** Official installs: entry points that belong to another installation. */
  takenEntries: OfficialEntry[];
  versions: InstalledVersionStatus[];
};

export type VersionSettingsRequest = {
  keepVersions: number;
  keepAllVersions: boolean;
  updatePolicy: UpdatePolicy;
};

export type VersionActionResult = {
  applied: boolean;
  message: string;
  inventory: VersionInventory;
};

export type DesktopShortcutActionResult = {
  applied: boolean;
  message: string;
  inventory: VersionInventory;
};

export type UpdateStatusKind = "upToDate" | "available" | "skipped" | "error";
export type UpdateAction =
  | "updateNow"
  | "notNow"
  | "skipThisVersion"
  | "snoozeOneDay"
  | "snoozeSevenDays"
  | "never";

export type UpdateStatus = {
  kind: UpdateStatusKind;
  title: string;
  message: string;
  currentVersion: string | null;
  latestVersion: string | null;
  productName?: string | null;
  actions: UpdateAction[];
};

export type UpdateStart = {
  accepted: boolean;
};

export type UpdateActionResult = {
  applied: boolean;
  message: string;
};

export type UpdateEvent = {
  kind: "phase" | "progress" | "done" | "error";
  title: string;
  detail: string;
  progress: number | null;
  version: string | null;
  message: string | null;
};

export type LauncherUpdateStatusKind = "upToDate" | "available" | "skipped" | "error";
export type LauncherUpdateAction =
  | "updateNow"
  | "viewRelease"
  | "notNow"
  | "skipThisVersion"
  | "snoozeOneDay"
  | "snoozeSevenDays"
  | "never";

export type LauncherUpdateStatus = {
  kind: LauncherUpdateStatusKind;
  title: string;
  message: string;
  currentVersion: string | null;
  latestVersion: string | null;
  releaseUrl: string | null;
  actions: LauncherUpdateAction[];
};

export type LauncherUpdateStart = {
  accepted: boolean;
};

export type LauncherUpdateActionResult = {
  applied: boolean;
  message: string;
};

export type LauncherUpdateEvent = {
  kind: "phase" | "progress" | "done" | "error";
  title: string;
  detail: string;
  progress: number | null;
  message: string | null;
};

export type UninstallConfirmation = {
  title: string;
  root: string;
  deleteItems: string[];
  preserveItems: string[];
};

export type UninstallStatus = {
  kind: "ready" | "blocked";
  title: string;
  message: string;
};

export type UninstallStart = {
  accepted: boolean;
};

export type UninstallEvent = {
  kind: "phase" | "progress" | "done" | "error";
  title: string;
  detail: string;
  progress: number | null;
  logPath: string | null;
  message: string | null;
};

export type AppBridge = {
  getAppStatus: () => Promise<AppStatus>;
  getInstallerDefaults: () => Promise<InstallerDefaults>;
  startInstall: (request: InstallRequest) => Promise<InstallStart>;
  startOfficialSetup: (request: OfficialSetupRequest) => Promise<InstallStart>;
  /** Check a folder typed in the official wizard; rejects with the reason. Never writes. */
  checkOfficialRoot: (root: string) => Promise<OfficialRootChoice>;
  /** Windows folder dialog for the assistant's location; null when cancelled. */
  pickOfficialRoot: (current: string) => Promise<string | null>;
  /**
   * Entry points another installation already uses; setup keeps them.
   * `root` here and below: the wizard's chosen folder, or `null` for an
   * installed assistant, which always works in its own folder.
   */
  getOfficialSetupConflicts: (root: string | null) => Promise<OfficialEntry[]>;
  /** Native file picker for a local .msix / .msixbundle; null when cancelled. */
  pickLocalMsix: () => Promise<string | null>;
  openOfficialStore: (targetVersion: string | null) => Promise<OfficialStoreResult>;
  confirmOfficialUpdate: (baselineVersion: string, targetVersion: string) => Promise<OfficialUpdateResult>;
  /** Download from Microsoft or take over a picked file, then verify it. Never installs. */
  startOfficialPackage: (source: OfficialPackageSource, root: string | null) => Promise<boolean>;
  /** Read-only: never changes the package folder. */
  getOfficialPackageStatus: (root: string | null) => Promise<OfficialPackageEvent | null>;
  /** After Windows reports the installed version: drop the assistant's own packages that are not newer. */
  forgetInstalledOfficialPackages: (root: string | null) => Promise<void>;
  cancelOfficialPackage: () => Promise<boolean>;
  /** Hand the verified file to Windows; success is read from the registration afterwards. */
  installOfficialPackage: (method: OfficialInstallMethod, root: string | null) => Promise<OfficialInstallResult>;
  /** Progress of a running administrator install; null when none runs. */
  getOfficialInstallProgress: () => Promise<OfficialInstallProgress | null>;
  /** `true` only if it certainly installs nothing; `false` once the switch began, it then finishes by itself. */
  cancelOfficialInstall: () => Promise<boolean>;
  /** Do not wait for ChatGPT's work or its question any longer; only for the running update. */
  interruptOfficialApp: () => Promise<boolean>;
  openOfficialPackageFolder: (root: string | null) => Promise<void>;
  onOfficialPackageEvent: (handler: (event: OfficialPackageEvent) => void) => () => void;
  cancelInstall: () => Promise<InstallStart>;
  getInstallStatus: () => Promise<InstallEvent | null>;
  onInstallEvent: (handler: (event: InstallEvent) => void) => () => void;
  getProxyLaunchStatus: () => Promise<ProxyLaunchStatus>;
  launchCodex: (request?: LaunchRequest) => Promise<ProxyLaunchResult>;
  launchInstalledCodex: (request: LaunchInstalledRequest) => Promise<ProxyLaunchResult>;
  getVersionInventory: () => Promise<VersionInventory>;
  getRunningVersions: () => Promise<string[]>;
  getRuntimeStatus: () => Promise<RuntimeStatus>;
  openProjectRepository: () => Promise<void>;
  deleteInstalledVersion: (version: string) => Promise<VersionActionResult>;
  saveVersionSettings: (request: VersionSettingsRequest) => Promise<VersionActionResult>;
  setDesktopShortcut: (enabled: boolean) => Promise<DesktopShortcutActionResult>;
  setAssistantDesktopShortcut: (enabled: boolean) => Promise<DesktopShortcutActionResult>;
  checkUpdateStatus: (manual?: boolean) => Promise<UpdateStatus>;
  startUpdate: () => Promise<UpdateStart>;
  getUpdateStatus: () => Promise<UpdateEvent | null>;
  applyUpdateAction: (
    action: UpdateAction,
    latestVersion: string
  ) => Promise<UpdateActionResult>;
  onUpdateEvent: (handler: (event: UpdateEvent) => void) => () => void;
  getUninstallConfirmation: () => Promise<UninstallConfirmation>;
  getUninstallStatus: () => Promise<UninstallStatus>;
  startUninstall: () => Promise<UninstallStart>;
  getUninstallProgress: () => Promise<UninstallEvent | null>;
  onUninstallEvent: (handler: (event: UninstallEvent) => void) => () => void;
  checkLauncherUpdateStatus: (manual?: boolean) => Promise<LauncherUpdateStatus>;
  startLauncherUpdate: (latestVersion: string) => Promise<LauncherUpdateStart>;
  getLauncherUpdateProgress: () => Promise<LauncherUpdateEvent | null>;
  restartLauncher: () => Promise<void>;
  applyLauncherUpdateAction: (
    action: LauncherUpdateAction,
    latestVersion: string
  ) => Promise<LauncherUpdateActionResult>;
  onLauncherUpdateEvent: (handler: (event: LauncherUpdateEvent) => void) => () => void;
};

const fallbackStatus: AppStatus = {
  productName: "Codex Windows 中文助手",
  v1Boundary: "中文安装更新助手",
  mainPaths: [
    "install",
    "proxyLaunch",
    "checkAndUpdate",
    "uninstall",
    "launcherSelfUpdate"
  ]
};

const fallbackInstallerDefaults: InstallerDefaults = {
  officialRoot: "%LOCALAPPDATA%\\Programs\\CodexWindowsCN",
  recommendedMode: "user",
  recommendedFetcher: "direct",
  modes: [
    {
      mode: "portable",
      label: "自选文件夹",
      defaultRoot: ".\\CodexPortable",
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
      defaultRoot: "C:\\Users\\Public\\Codex",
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

export const fallbackProxyLaunchStatus: ProxyLaunchStatus = {
  managedInstall: false,
  currentVersion: null,
  knownLatest: null,
  canLaunch: false,
  codexExe: null,
  productName: "Codex",
  runningVersions: [],
  message: "尚未完成安装"
};

export const fallbackVersionInventory: VersionInventory = {
  productName: "Codex",
  root: "",
  defaultVersion: null,
  runningVersions: [],
  keepVersions: 5,
  keepAllVersions: false,
  updatePolicy: "always",
  fetcher: "direct",
  useCurrentJunction: true,
  desktopShortcutExists: false,
  assistantDesktopShortcutExists: false,
  takenEntries: [],
  versions: []
};

let fallbackDesktopShortcutExists = false;
let fallbackAssistantDesktopShortcutExists = false;

export const fallbackUpdateStatus: UpdateStatus = {
  kind: "skipped",
  title: "暂不检查更新",
  message: "尚未完成安装",
  currentVersion: null,
  latestVersion: null,
  actions: []
};

export const fallbackUninstallConfirmation: UninstallConfirmation = {
  title: "确认卸载 Codex Windows 中文助手",
  root: "尚未完成安装",
  deleteItems: ["已安装的桌面应用版本", "下载缓存", "启动器配置"],
  preserveItems: ["Codex/ChatGPT 登录数据", "日志和诊断信息"]
};

export const fallbackUninstallStatus: UninstallStatus = {
  kind: "blocked",
  title: "无法卸载",
  message: "尚未完成安装"
};

export const fallbackLauncherUpdateStatus: LauncherUpdateStatus = {
  kind: "skipped",
  title: "暂不检查启动器更新",
  message: "仅在 Tauri 桌面环境中检查自更新",
  currentVersion: null,
  latestVersion: null,
  releaseUrl: null,
  actions: []
};

export const tauriBridge: AppBridge = {
  getAppStatus: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(fallbackStatus);
    }

    return invoke<AppStatus>("app_status");
  },
  getInstallerDefaults: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(fallbackInstallerDefaults);
    }

    return invoke<InstallerDefaults>("installer_defaults");
  },
  startInstall: (request) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({ accepted: true, cancellable: true });
    }

    return invoke<InstallStart>("start_install", { request });
  },
  startOfficialSetup: (request) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({ accepted: true, cancellable: false });
    }

    return invoke<InstallStart>("start_official_setup", { request });
  },
  checkOfficialRoot: (root) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      const trimmed = root.trim();
      return trimmed
        ? Promise.resolve({ root: trimmed, isDefault: trimmed === fallbackInstallerDefaults.officialRoot, existing: false })
        : Promise.reject(new Error("请填写助手安装位置"));
    }

    return invoke<OfficialRootChoice>("check_official_root_path", { root });
  },
  pickOfficialRoot: (current) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(null);
    }

    return invoke<string | null>("pick_official_root", { current });
  },
  pickLocalMsix: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(null);
    }

    return invoke<string | null>("pick_local_msix");
  },
  getOfficialSetupConflicts: (root) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve([]);
    }

    return invoke<OfficialEntry[]>("get_official_setup_conflicts", { root });
  },
  openOfficialStore: (targetVersion) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.reject(new Error("仅在 Windows 应用中可打开 Microsoft Store"));
    }

    return invoke<OfficialStoreResult>("open_official_store", { targetVersion });
  },
  confirmOfficialUpdate: (baselineVersion, targetVersion) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({
        outcome: { kind: "pending", version: baselineVersion },
        finished: false,
        message: `当前仍是 ${baselineVersion}`
      });
    }

    return invoke<OfficialUpdateResult>("confirm_official_update", { baselineVersion, targetVersion });
  },
  startOfficialPackage: (source, root) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.reject(new Error("仅在 Windows 应用中可下载官方安装包"));
    }

    return invoke<boolean>("start_official_package", { source, root });
  },
  getOfficialPackageStatus: (root) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(null);
    }

    return invoke<OfficialPackageEvent | null>("official_package_status", { root });
  },
  forgetInstalledOfficialPackages: (root) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve();
    }

    return invoke<void>("forget_installed_official_packages", { root });
  },
  cancelOfficialPackage: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(false);
    }

    return invoke<boolean>("cancel_official_package");
  },
  installOfficialPackage: (method, root) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.reject(new Error("仅在 Windows 应用中可安装"));
    }

    return invoke<OfficialInstallResult>("install_official_package", { method, root });
  },
  getOfficialInstallProgress: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(null);
    }

    return invoke<OfficialInstallProgress | null>("official_install_progress");
  },
  cancelOfficialInstall: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(false);
    }

    return invoke<boolean>("cancel_official_install");
  },
  interruptOfficialApp: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(false);
    }

    return invoke<boolean>("interrupt_official_app");
  },
  openOfficialPackageFolder: (root) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve();
    }

    return invoke<void>("open_official_package_folder", { root });
  },
  onOfficialPackageEvent: (handler) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return () => {};
    }

    let active = true;
    let unlisten: (() => void) | null = null;
    listen<OfficialPackageEvent>("official-package://event", (event) => handler(event.payload)).then(
      (nextUnlisten) => {
        if (active) {
          unlisten = nextUnlisten;
        } else {
          nextUnlisten();
        }
      }
    );

    return () => {
      active = false;
      unlisten?.();
    };
  },
  cancelInstall: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({ accepted: true, cancellable: true });
    }

    return invoke<InstallStart>("cancel_install");
  },
  getInstallStatus: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(null);
    }

    return invoke<InstallEvent | null>("install_status");
  },
  onInstallEvent: (handler) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return () => {};
    }

    let active = true;
    let unlisten: (() => void) | null = null;
    listen<InstallEvent>("install://event", (event) => handler(event.payload)).then((nextUnlisten) => {
      if (active) {
        unlisten = nextUnlisten;
      } else {
        nextUnlisten();
      }
    });

    return () => {
      active = false;
      unlisten?.();
    };
  },
  getProxyLaunchStatus: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(fallbackProxyLaunchStatus);
    }

    return invoke<ProxyLaunchStatus>("proxy_launch_status");
  },
  launchCodex: (request) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      const version = request?.version ?? fallbackVersionInventory.defaultVersion ?? "26.707.3748.0";
      return Promise.resolve({
        launched: true,
        switchRequired: false,
        version,
        productName: "ChatGPT",
        runningVersions: [],
        message: `已启动 ChatGPT ${version}`
      });
    }

    return invoke<ProxyLaunchResult>("launch_codex", { request: request ?? null });
  },
  launchInstalledCodex: (request) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({
        launched: true,
        switchRequired: false,
        version: null,
        productName: "Codex",
        runningVersions: [],
        message: "已启动 Codex"
      });
    }

    return invoke<ProxyLaunchResult>("launch_installed_codex", { request });
  },
  getVersionInventory: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({
        ...fallbackVersionInventory,
        desktopShortcutExists: fallbackDesktopShortcutExists,
        assistantDesktopShortcutExists: fallbackAssistantDesktopShortcutExists
      });
    }
    return invoke<VersionInventory>("get_version_inventory");
  },
  getRunningVersions: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(fallbackVersionInventory.runningVersions);
    }
    return invoke<string[]>("get_running_versions");
  },
  getRuntimeStatus: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({ runtime: null, official: null, officialError: null, runningVersions: [] });
    }
    return invoke<RuntimeStatus>("get_runtime_status");
  },
  openProjectRepository: async () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      window.open("https://github.com/chrichuang218/codex-windows-cn", "_blank", "noopener,noreferrer");
      return;
    }
    await invoke<void>("open_project_repository");
  },
  deleteInstalledVersion: (version) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({
        applied: true,
        message: `已删除版本 ${version}`,
        inventory: fallbackVersionInventory
      });
    }
    return invoke<VersionActionResult>("delete_installed_version", { version });
  },
  saveVersionSettings: (request) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({
        applied: true,
        message: "版本策略已保存",
        inventory: {
          ...fallbackVersionInventory,
          ...request,
          desktopShortcutExists: fallbackDesktopShortcutExists,
          assistantDesktopShortcutExists: fallbackAssistantDesktopShortcutExists
        }
      });
    }
    return invoke<VersionActionResult>("save_version_settings", { request });
  },
  setDesktopShortcut: (enabled) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      fallbackDesktopShortcutExists = enabled;
      return Promise.resolve({
        applied: true,
        message: enabled
          ? "已创建 ChatGPT 桌面快捷方式"
          : "已移除 ChatGPT 桌面快捷方式",
        inventory: {
          ...fallbackVersionInventory,
          desktopShortcutExists: enabled,
          assistantDesktopShortcutExists: fallbackAssistantDesktopShortcutExists
        }
      });
    }
    return invoke<DesktopShortcutActionResult>("set_desktop_shortcut", { enabled });
  },
  setAssistantDesktopShortcut: (enabled) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      fallbackAssistantDesktopShortcutExists = enabled;
      return Promise.resolve({
        applied: true,
        message: enabled
          ? "已创建中文助手桌面快捷方式"
          : "已移除中文助手桌面快捷方式",
        inventory: {
          ...fallbackVersionInventory,
          desktopShortcutExists: fallbackDesktopShortcutExists,
          assistantDesktopShortcutExists: enabled
        }
      });
    }
    return invoke<DesktopShortcutActionResult>("set_assistant_desktop_shortcut", { enabled });
  },
  checkUpdateStatus: (manual?: boolean) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(fallbackUpdateStatus);
    }

    return invoke<UpdateStatus>("check_update_status", { manual: manual ?? false });
  },
  startUpdate: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({ accepted: true });
    }

    return invoke<UpdateStart>("start_update");
  },
  getUpdateStatus: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(null);
    }

    return invoke<UpdateEvent | null>("update_status");
  },
  applyUpdateAction: (action, latestVersion) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({ applied: true, message: "已保存更新提醒设置" });
    }

    return invoke<UpdateActionResult>("apply_update_action", { action, latestVersion });
  },
  onUpdateEvent: (handler) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return () => {};
    }

    let active = true;
    let unlisten: (() => void) | null = null;
    listen<UpdateEvent>("update://event", (event) => handler(event.payload)).then((nextUnlisten) => {
      if (active) {
        unlisten = nextUnlisten;
      } else {
        nextUnlisten();
      }
    });

    return () => {
      active = false;
      unlisten?.();
    };
  },
  getUninstallConfirmation: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(fallbackUninstallConfirmation);
    }

    return invoke<UninstallConfirmation>("uninstall_confirmation");
  },
  getUninstallStatus: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(fallbackUninstallStatus);
    }

    return invoke<UninstallStatus>("uninstall_status");
  },
  startUninstall: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({ accepted: true });
    }

    return invoke<UninstallStart>("start_uninstall");
  },
  getUninstallProgress: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(null);
    }

    return invoke<UninstallEvent | null>("uninstall_progress");
  },
  onUninstallEvent: (handler) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return () => {};
    }

    let active = true;
    let unlisten: (() => void) | null = null;
    listen<UninstallEvent>("uninstall://event", (event) => handler(event.payload)).then(
      (nextUnlisten) => {
        if (active) {
          unlisten = nextUnlisten;
        } else {
          nextUnlisten();
        }
      }
    );

    return () => {
      active = false;
      unlisten?.();
    };
  },
  checkLauncherUpdateStatus: (manual?: boolean) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(fallbackLauncherUpdateStatus);
    }

    return invoke<LauncherUpdateStatus>("check_launcher_update_status", { manual: manual ?? false });
  },
  startLauncherUpdate: (latestVersion) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({ accepted: true });
    }

    return invoke<LauncherUpdateStart>("start_launcher_update", { latestVersion });
  },
  getLauncherUpdateProgress: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve(null);
    }

    return invoke<LauncherUpdateEvent | null>("launcher_update_progress");
  },
  restartLauncher: () => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve();
    }

    return invoke<void>("restart_launcher");
  },
  applyLauncherUpdateAction: (action, latestVersion) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return Promise.resolve({ applied: true, message: "已保存自更新提醒设置" });
    }

    return invoke<LauncherUpdateActionResult>("apply_launcher_update_action", {
      action,
      latestVersion
    });
  },
  onLauncherUpdateEvent: (handler) => {
    if (!("__TAURI_INTERNALS__" in window)) {
      return () => {};
    }

    let active = true;
    let unlisten: (() => void) | null = null;
    listen<LauncherUpdateEvent>("launcher-update://event", (event) =>
      handler(event.payload)
    ).then((nextUnlisten) => {
      if (active) {
        unlisten = nextUnlisten;
      } else {
        nextUnlisten();
      }
    });

    return () => {
      active = false;
      unlisten?.();
    };
  }
};

export const mainPathLabels: Record<MainPath, string> = {
  install: "安装",
  proxyLaunch: "代理启动",
  checkAndUpdate: "检查更新 / 更新",
  uninstall: "卸载",
  launcherSelfUpdate: "自更新"
};
