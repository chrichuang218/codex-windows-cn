import { useCallback, useEffect, useRef, useState } from "react";
import type {
  AppBridge,
  AppRuntime,
  OfficialEntry,
  OfficialInstallMethod,
  OfficialRootChoice,
  RuntimeStatus,
  InstallEvent,
  LauncherUpdateAction,
  LauncherUpdateEvent,
  UninstallEvent,
  UpdateAction,
  UpdateEvent
} from "./bridge";
import {
  fallbackLauncherUpdateStatus,
  fallbackProxyLaunchStatus,
  fallbackUninstallConfirmation,
  fallbackUninstallStatus,
  fallbackUpdateStatus
} from "./bridge";
import type { InstallForm, InstallerStep, LoadedAppData, WorkspacePanel } from "./appTypes";
import type { Feedback } from "./components/StatusMessage";
import {
  compareDottedVersion,
  formFromMode,
  initialInstallEvent,
  mergeInstallEvent,
  toPercent
} from "./appModel";
import { officialInstallMethod, useOfficialPackage } from "./features/official/useOfficialPackage";

/**
 * Windows got the package (App Installer, administrator install) or the user
 * went to the Store. `baseline` is the registration at that moment; only a
 * later registration change counts as installed or updated.
 */
export type InstallVisit = {
  baseline: string | null;
  target: string | null;
  via: "store" | OfficialInstallMethod;
};

/** One click on "更新": download and verify, then install, confirm and restore. */
export type OfficialFlow = { stage: "preparing" | "installing" };

/** Result of checking the folder typed for the official assistant; `input` is the text checked. */
export type OfficialRootCheck =
  | { kind: "checking"; input: string }
  | { kind: "ok"; input: string; choice: OfficialRootChoice }
  | { kind: "error"; input: string; message: string };

/** Typing is checked after a short pause; the default folder right away. */
const ROOT_CHECK_DELAY_MS = 250;

/** Join short statements that may or may not end with a full stop. */
function sentences(...parts: (string | null)[]) {
  return parts
    .filter((part): part is string => Boolean(part))
    .map((part) => part.replace(/。$/, ""))
    .join("。");
}

function errorMessage(cause: unknown, fallback: string) {
  return cause instanceof Error ? cause.message : typeof cause === "string" && cause.trim() ? cause : fallback;
}

const updateReminderActions: UpdateAction[] = [
  "updateNow",
  "notNow",
  "skipThisVersion",
  "snoozeOneDay",
  "snoozeSevenDays",
  "never"
];

function cachedUpdateStatusFromProxy(
  proxyStatus: LoadedAppData["proxyStatus"]
): LoadedAppData["updateStatus"] {
  const currentVersion = proxyStatus.currentVersion;
  const latestVersion = proxyStatus.knownLatest;
  const productName = proxyStatus.productName || "Codex";

  if (
    currentVersion &&
    latestVersion &&
    compareDottedVersion(latestVersion, currentVersion) > 0
  ) {
    return {
      kind: "available",
      title: `发现 ${productName} 新版本`,
      message: `当前版本 ${currentVersion}，可更新到 ${latestVersion}`,
      currentVersion,
      latestVersion,
      productName,
      actions: updateReminderActions
    };
  }

  if (currentVersion && latestVersion) {
    return {
      kind: "upToDate",
      title: `${productName} 已是最新版本`,
      message: `当前版本 ${currentVersion}`,
      currentVersion,
      latestVersion,
      productName,
      actions: []
    };
  }

  if (currentVersion) {
    return {
      kind: "skipped",
      title: `${productName} 已安装`,
      message: "后台检查更新中，不影响启动。",
      currentVersion,
      latestVersion: currentVersion,
      productName,
      actions: []
    };
  }

  return {
    kind: "skipped",
    title: `${productName} 已安装`,
    message: "后台检查更新中，不影响启动。",
    currentVersion,
    latestVersion,
    productName,
    actions: []
  };
}

function mergeProgressEvent<
  T extends { kind: string; title: string; detail: string; progress: number | null }
>(
  current: T | null,
  event: T
): T {
  if (current?.kind === "done" || current?.kind === "error") {
    return current;
  }

  if (event.kind !== "progress" || event.detail.trim() !== "" || !current) {
    return event;
  }

  return {
    ...event,
    title: current.title,
    detail: current.detail
  };
}

export function useAppController(bridge: AppBridge) {
  const [status, setStatus] = useState<LoadedAppData["status"] | null>(null);
  const [installerDefaults, setInstallerDefaults] =
    useState<LoadedAppData["installerDefaults"] | null>(null);
  const [proxyStatus, setProxyStatus] = useState<LoadedAppData["proxyStatus"] | null>(null);
  const [updateStatus, setUpdateStatus] =
    useState<LoadedAppData["updateStatus"]>(fallbackUpdateStatus);
  const [updateCheckReady, setUpdateCheckReady] = useState(false);
  const [launcherUpdateStatus, setLauncherUpdateStatus] =
    useState<LoadedAppData["launcherUpdateStatus"]>(fallbackLauncherUpdateStatus);
  const [launcherUpdateCheckReady, setLauncherUpdateCheckReady] = useState(false);
  const [uninstallConfirmation, setUninstallConfirmation] =
    useState<LoadedAppData["uninstallConfirmation"] | null>(null);
  const [uninstallStatus, setUninstallStatus] =
    useState<LoadedAppData["uninstallStatus"] | null>(null);
  const [installForm, setInstallForm] = useState<InstallForm | null>(null);
  const [localMsixError, setLocalMsixError] = useState<string | null>(null);
  const [installerStep, setInstallerStep] = useState<InstallerStep>("welcome");
  const [workspacePanel, setWorkspacePanel] = useState<WorkspacePanel>("home");
  const [forcedWorkspace, setForcedWorkspace] = useState(false);
  const [installState, setInstallState] = useState<
    "idle" | "starting" | "running" | "cancelling"
  >("idle");
  const [installCancellable, setInstallCancellable] = useState(true);
  const [installEvent, setInstallEvent] = useState<InstallEvent | null>(null);
  const [installFailure, setInstallFailure] = useState<string | null>(null);
  const [launchState, setLaunchState] = useState<"idle" | "launching">("idle");
  const [launchMessage, setLaunchMessage] = useState<string | null>(null);
  const [installedProductName, setInstalledProductName] = useState("Codex");
  const [updateState, setUpdateState] = useState<"idle" | "running">("idle");
  const [updateEvent, setUpdateEvent] = useState<UpdateEvent | null>(null);
  const [updateMessage, setUpdateMessage] = useState<string | null>(null);
  const [launcherUpdateState, setLauncherUpdateState] = useState<"idle" | "running">("idle");
  const [launcherUpdateEvent, setLauncherUpdateEvent] = useState<LauncherUpdateEvent | null>(null);
  const [launcherUpdateMessage, setLauncherUpdateMessage] = useState<string | null>(null);
  const [uninstallState, setUninstallState] = useState<"idle" | "running">("idle");
  const [uninstallEvent, setUninstallEvent] = useState<UninstallEvent | null>(null);
  const [uninstallMessage, setUninstallMessage] = useState<string | null>(null);
  const [runtime, setRuntime] = useState<RuntimeStatus | null>(null);
  const runtimeRequest = useRef<Promise<RuntimeStatus> | null>(null);
  // Chosen on the first installer screen; recommended, never switched for the user.
  const [installRuntime, setInstallRuntime] = useState<AppRuntime>("official");
  // Registration seen when Windows got the package or the Store opened; confirmed on return.
  const [installVisit, setInstallVisit] = useState<InstallVisit | null>(null);
  const [officialFeedback, setOfficialFeedback] = useState<Feedback | null>(null);
  const [officialBusy, setOfficialBusy] = useState(false);
  const [officialFlow, setOfficialFlow] = useState<OfficialFlow | null>(null);
  // Stopped for an update and not running again, each with what to do.
  const [officialAttention, setOfficialAttention] = useState<string[]>([]);
  // The registered version this window already told the user about.
  const seenOfficialVersion = useRef<string | null>(null);
  // Shortcuts or uninstall entry another installation already uses.
  const [officialConflicts, setOfficialConflicts] = useState<OfficialEntry[]>([]);
  // Assistant folder for the official installation: typed or picked text,
  // its check, and the folder setup actually used.
  const [officialRootInput, setOfficialRootInput] = useState<string | null>(null);
  const [officialRootCheck, setOfficialRootCheck] = useState<OfficialRootCheck>({ kind: "checking", input: "" });
  const [officialRootPicking, setOfficialRootPicking] = useState(false);
  const [officialRootPickError, setOfficialRootPickError] = useState<string | null>(null);
  const [officialSetupRoot, setOfficialSetupRoot] = useState<string | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);

  const [manualUpdateChecking, setManualUpdateChecking] = useState(false);
  const [manualLauncherChecking, setManualLauncherChecking] = useState(false);
  const updateCheckPending = useRef<number | null>(null);
  const launcherCheckPending = useRef<number | null>(null);
  const updateCheckGeneration = useRef(0);
  const launcherCheckGeneration = useRef(0);

  const refreshRuntime = useCallback(async (force = false) => {
    if (runtimeRequest.current && !force) return;
    const request = bridge.getRuntimeStatus();
    runtimeRequest.current = request;
    try {
      const next = await request;
      if (runtimeRequest.current !== request) return;
      setRuntime(current => JSON.stringify(current) === JSON.stringify(next) ? current : next);
    } catch (cause) {
      if (runtimeRequest.current === request) {
        setRuntime(current => ({
          runtime: current?.runtime ?? null,
          official: null,
          runningVersions: [],
          officialError: errorMessage(cause, "无法读取运行状态")
        }));
      }
    } finally {
      if (runtimeRequest.current === request) runtimeRequest.current = null;
    }
  }, [bridge]);

  useEffect(() => {
    void refreshRuntime();
    const refreshVisible = () => {
      if (document.visibilityState === "visible") void refreshRuntime();
    };
    window.addEventListener("focus", refreshVisible);
    document.addEventListener("visibilitychange", refreshVisible);
    return () => {
      runtimeRequest.current = null;
      window.removeEventListener("focus", refreshVisible);
      document.removeEventListener("visibilitychange", refreshVisible);
    };
  }, [refreshRuntime]);

  const refreshUpdateStatus = useCallback(async (proxy: LoadedAppData["proxyStatus"], manual = false) => {
    if (manual && updateCheckPending.current !== null) return;
    setManualUpdateChecking(manual);
    const generation = ++updateCheckGeneration.current;
    updateCheckPending.current = generation;
    try {
      const next = proxy.managedInstall ? await bridge.checkUpdateStatus(manual) : fallbackUpdateStatus;
      if (generation === updateCheckGeneration.current) {
        setUpdateStatus(next);
      }
    } catch (cause) {
      if (generation === updateCheckGeneration.current) {
        setUpdateStatus({
          kind: "error",
          title: "检查更新失败",
          message: errorMessage(cause, `无法读取 ${proxy.productName} 更新状态`),
          currentVersion: proxy.currentVersion,
          latestVersion: proxy.knownLatest,
          productName: proxy.productName,
          actions: []
        });
      }
    } finally {
      // An invalidated result still owns its pending slot until the request finishes.
      if (updateCheckPending.current === generation) {
        updateCheckPending.current = null;
        setManualUpdateChecking(false);
      }
      if (generation === updateCheckGeneration.current) {
        setUpdateCheckReady(true);
      }
    }
  }, [bridge]);

  const refreshLauncherStatus = useCallback(async (manual = false) => {
    if (manual && launcherCheckPending.current !== null) return;
    setManualLauncherChecking(manual);
    const generation = ++launcherCheckGeneration.current;
    launcherCheckPending.current = generation;
    try {
      const next = await bridge.checkLauncherUpdateStatus(manual);
      if (generation === launcherCheckGeneration.current) {
        setLauncherUpdateStatus(next);
      }
    } catch (cause) {
      if (generation === launcherCheckGeneration.current) {
        setLauncherUpdateStatus((current) => ({
          ...current,
          kind: "error",
          title: "检查启动器更新失败",
          message: errorMessage(cause, "无法读取启动器更新状态"),
          actions: []
        }));
      }
    } finally {
      if (launcherCheckPending.current === generation) {
        launcherCheckPending.current = null;
        setManualLauncherChecking(false);
      }
      if (generation === launcherCheckGeneration.current) {
        setLauncherUpdateCheckReady(true);
      }
    }
  }, [bridge]);

  useEffect(() => {
    let alive = true;

    Promise.all([
      bridge.getAppStatus(),
      bridge.getInstallerDefaults(),
      bridge.getProxyLaunchStatus().catch(() => fallbackProxyLaunchStatus),
      bridge.getUninstallConfirmation().catch(() => fallbackUninstallConfirmation),
      bridge.getUninstallStatus().catch(() => fallbackUninstallStatus)
    ])
      .then(
        ([
          nextStatus,
          nextInstallerDefaults,
          nextProxyStatus,
          nextUninstallConfirmation,
          nextUninstallStatus
        ]) => {
          if (!alive) {
            return;
          }

          setStatus(nextStatus);
          setInstallerDefaults(nextInstallerDefaults);
          setProxyStatus(nextProxyStatus);
          setUninstallConfirmation(nextUninstallConfirmation);
          setUninstallStatus(nextUninstallStatus);
          setInstallForm(formFromMode(nextInstallerDefaults, nextInstallerDefaults.recommendedMode));
          setOfficialRootInput(nextInstallerDefaults.officialRoot);

          setUpdateStatus(nextProxyStatus.managedInstall
            ? cachedUpdateStatusFromProxy(nextProxyStatus)
            : fallbackUpdateStatus);
          void refreshUpdateStatus(nextProxyStatus);
          void refreshLauncherStatus();
        }
      )
      .catch((cause: unknown) => {
        if (alive) {
          setLoadError(errorMessage(cause, "无法读取应用状态"));
        }
      });

    return () => {
      alive = false;
      updateCheckGeneration.current += 1;
      launcherCheckGeneration.current += 1;
    };
  }, [bridge, refreshUpdateStatus, refreshLauncherStatus]);

  useEffect(
    () =>
      bridge.onInstallEvent((event) => {
        setInstallEvent((current) => mergeInstallEvent(current, event));
      }),
    [bridge]
  );

  useEffect(() => {
    if (installerStep !== "progress" || installState === "idle") {
      return;
    }

    let alive = true;
    const poll = () => {
      bridge
        .getInstallStatus()
        .then((event) => {
          if (alive && event) {
            setInstallEvent((current) => mergeInstallEvent(current, event));
          }
        })
        .catch(() => {});
    };

    poll();
    const timer = window.setInterval(poll, 500);

    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [bridge, installerStep, installState]);

  useEffect(() => bridge.onUpdateEvent((event) => {
    setUpdateEvent((current) => mergeProgressEvent(current, event));
  }), [bridge]);
  useEffect(
    () =>
      bridge.onLauncherUpdateEvent((event) => {
        setLauncherUpdateEvent((current) => mergeProgressEvent(current, event));
      }),
    [bridge]
  );
  useEffect(() => bridge.onUninstallEvent(setUninstallEvent), [bridge]);

  useEffect(() => {
    if (uninstallState !== "running") {
      return;
    }

    let alive = true;
    const poll = () => {
      bridge
        .getUninstallProgress()
        .then((event) => {
          if (alive && event) {
            setUninstallEvent(event);
          }
        })
        .catch(() => {});
    };

    poll();
    const timer = window.setInterval(poll, 500);

    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [bridge, uninstallState]);

  useEffect(() => {
    if (updateState !== "running") {
      return;
    }

    let alive = true;
    const poll = () => {
      bridge
        .getUpdateStatus()
        .then((event) => {
          if (alive && event) {
            setUpdateEvent((current) => mergeProgressEvent(current, event));
          }
        })
        .catch(() => {});
    };

    poll();
    const timer = window.setInterval(poll, 500);

    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [bridge, updateState]);

  useEffect(() => {
    if (launcherUpdateState !== "running") {
      return;
    }

    let alive = true;
    const poll = () => {
      bridge
        .getLauncherUpdateProgress()
        .then((event) => {
          if (alive && event) {
            setLauncherUpdateEvent((current) => mergeProgressEvent(current, event));
          }
        })
        .catch(() => {});
    };

    poll();
    const timer = window.setInterval(poll, 500);

    return () => {
      alive = false;
      window.clearInterval(timer);
    };
  }, [bridge, launcherUpdateState]);

  useEffect(() => {
    if (installEvent?.kind === "done") {
      setInstallState("idle");
      setInstallerStep("done");
      // The finished event names what is in the target folder. The inventory
      // reads the assistant's own folder, which for a fresh installer is not
      // the install target, so it is only a fallback for older backends.
      if (installEvent.productName) {
        setInstalledProductName(installEvent.productName);
      } else {
        bridge
          .getVersionInventory()
          .then((inventory) => setInstalledProductName(inventory.productName))
          .catch(() => {});
      }
    }
    if (installEvent?.kind === "error") {
      setInstallState("idle");
      setInstallFailure(installEvent.message ?? installEvent.detail);
      setInstallerStep("error");
    }
  }, [bridge, installEvent]);

  useEffect(() => {
    if (updateEvent?.kind === "done") {
      updateCheckGeneration.current += 1;
      setUpdateState("idle");
      const version = updateEvent.version;
      if (version) {
        const productName =
          updateStatus.productName ?? proxyStatus?.productName ?? installedProductName;
        setUpdateStatus({
          kind: "upToDate",
          title: `${productName} 已更新`,
          message: `当前版本 ${version}`,
          currentVersion: version,
          latestVersion: version,
          productName,
          actions: []
        });
      }
      bridge
        .getProxyLaunchStatus()
        .then((nextProxyStatus) => {
          setProxyStatus(nextProxyStatus);
        })
        .catch(() => {});
    }
    if (updateEvent?.kind === "error") {
      setUpdateState("idle");
    }
  }, [bridge, installedProductName, proxyStatus?.productName, updateEvent, updateStatus.productName]);

  useEffect(() => {
    if (launcherUpdateEvent?.kind === "done" || launcherUpdateEvent?.kind === "error") {
      setLauncherUpdateState("idle");
    }
    if (launcherUpdateEvent?.kind === "done") {
      launcherCheckGeneration.current += 1;
      setLauncherUpdateCheckReady(true);
      setLauncherUpdateStatus((current) => ({
        ...current,
        kind: "skipped",
        title: launcherUpdateEvent.title,
        message: launcherUpdateEvent.message ?? launcherUpdateEvent.detail,
        actions: []
      }));
    }
  }, [launcherUpdateEvent]);

  useEffect(() => {
    if (uninstallEvent?.kind === "done" || uninstallEvent?.kind === "error") {
      setUninstallState("idle");
    }
  }, [uninstallEvent]);

  const chooseMode = (mode: InstallForm["mode"]) => {
    if (!installerDefaults) {
      return;
    }
    setInstallForm(formFromMode(installerDefaults, mode));
  };

  const patchInstallForm = (patch: Partial<InstallForm>) => {
    setInstallForm((current) => (current ? { ...current, ...patch } : current));
  };

  const startInstall = async () => {
    if (!installForm) {
      return;
    }

    setInstallState("starting");
    setInstallCancellable(installForm.mode !== "system");
    setInstallEvent(initialInstallEvent(installForm.fetcher));
    setInstallFailure(null);
    setInstallerStep("progress");

    try {
      const result = await bridge.startInstall({
        mode: installForm.mode,
        root: installForm.root,
        createShortcut: installForm.createShortcut,
        createDesktopShortcut: installForm.createDesktopShortcut,
        createAssistantDesktopShortcut: installForm.createAssistantDesktopShortcut,
        registerUninstall: installForm.registerUninstall,
        keepVersions: installForm.keepVersions,
        keepAllVersions: installForm.keepAllVersions,
        fetcher: installForm.fetcher,
        useCurrentJunction: installForm.useCurrentJunction,
        localMsix: installForm.fetcher === "localFile" ? installForm.localMsix.trim() || null : null
      });
      setInstallCancellable(result.cancellable);
      setInstallState("running");
    } catch (cause) {
      setInstallState("idle");
      setInstallFailure(errorMessage(cause, "安装启动失败"));
      setInstallerStep("error");
    }
  };

  const pickLocalMsix = async () => {
    setLocalMsixError(null);
    try {
      const path = await bridge.pickLocalMsix();
      if (path) patchInstallForm({ localMsix: path });
    } catch (cause) {
      setLocalMsixError(errorMessage(cause, "无法打开文件选择窗口"));
    }
  };

  // Only the installer wizard chooses a folder; an installed assistant uses its own.
  const wizardOfficial = proxyStatus ? !proxyStatus.managedInstall && installRuntime === "official" : false;
  const officialRoot =
    officialRootCheck.kind === "ok" && officialRootCheck.input === officialRootInput
      ? officialRootCheck.choice.root
      : null;

  useEffect(() => {
    if (!wizardOfficial || officialRootInput === null) return;
    const input = officialRootInput;
    setOfficialRootCheck({ kind: "checking", input });
    let active = true;
    const delay = input === installerDefaults?.officialRoot ? 0 : ROOT_CHECK_DELAY_MS;
    const timer = window.setTimeout(() => {
      bridge.checkOfficialRoot(input).then(
        (choice) => {
          if (active) setOfficialRootCheck({ kind: "ok", input, choice });
        },
        (cause) => {
          if (active) setOfficialRootCheck({ kind: "error", input, message: errorMessage(cause, "无法使用这个位置") });
        }
      );
    }, delay);
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [bridge, installerDefaults?.officialRoot, officialRootInput, wizardOfficial]);

  useEffect(() => {
    if (installerStep !== "official" || installRuntime !== "official" || !officialRoot) {
      setOfficialConflicts([]);
      return;
    }
    let active = true;
    bridge.getOfficialSetupConflicts(officialRoot).then(
      (next) => {
        if (active) setOfficialConflicts(next);
      },
      // Setup checks again and keeps anything already in use.
      () => {
        if (active) setOfficialConflicts([]);
      }
    );
    return () => {
      active = false;
    };
  }, [bridge, installRuntime, installerStep, officialRoot]);

  const startOfficialSetup = async () => {
    if (!installForm || !officialRoot) {
      return;
    }
    const free = (entry: OfficialEntry) => !officialConflicts.includes(entry);
    setOfficialSetupRoot(officialRoot);

    setInstallState("starting");
    setInstallCancellable(false);
    setInstallEvent({
      kind: "phase",
      title: "正在确认官方安装",
      detail: "正在读取 Windows 应用注册信息。",
      progress: null,
      version: null,
      message: null
    });
    setInstallFailure(null);
    setInstallerStep("progress");

    try {
      await bridge.startOfficialSetup({
        root: officialRoot,
        createShortcut: installForm.createShortcut && free("startMenu"),
        createDesktopShortcut: installForm.createDesktopShortcut && free("desktop"),
        createAssistantDesktopShortcut:
          installForm.createAssistantDesktopShortcut && free("assistantDesktop"),
        registerUninstall: installForm.registerUninstall && free("uninstall")
      });
      setInstallState("running");
    } catch (cause) {
      setInstallState("idle");
      setInstallFailure(errorMessage(cause, "设置启动失败"));
      setInstallerStep("error");
    }
  };

  // Opening the Store never counts as installing or updating; only a later
  // registration change reported by the backend does.
  const openOfficialStore = async (targetVersion: string | null) => {
    setOfficialBusy(true);
    setOfficialFeedback(null);
    setOfficialAttention([]);
    try {
      const result = await bridge.openOfficialStore(targetVersion);
      if (result.opened) {
        setInstallVisit({ baseline: result.registeredVersion, target: targetVersion, via: "store" });
        setOfficialFeedback({ message: result.message, tone: "info" });
      } else {
        setInstallVisit(null);
        seenOfficialVersion.current = result.registeredVersion;
        setOfficialFeedback({ message: result.message, tone: "success" });
        if (proxyStatus) void refreshUpdateStatus(proxyStatus);
      }
    } catch (cause) {
      setOfficialFeedback({ message: errorMessage(cause, "无法打开 Microsoft Store"), tone: "error" });
    } finally {
      setOfficialBusy(false);
      void refreshRuntime(true);
    }
  };

  // Portable installs never touch the official package folder. The wizard
  // reads and writes packages only in a folder that passed the check.
  const officialPackageEnabled = proxyStatus
    ? proxyStatus.runtime === "official" || (wizardOfficial && officialRoot !== null)
    : false;
  const officialPackage = useOfficialPackage(
    bridge,
    officialPackageEnabled,
    wizardOfficial ? officialRoot : null
  );
  const finishOfficialPackage = officialPackage.finish;
  // The folder stays put while a package is being prepared or handed over,
  // so a job never ends up in a folder other than the one shown.
  const officialRootLocked =
    officialPackage.event?.kind === "working" ||
    officialPackage.picking ||
    officialPackage.installing !== null ||
    officialFlow !== null ||
    officialBusy ||
    officialRootPicking ||
    installState !== "idle";
  const officialRootReady = !wizardOfficial || officialRoot !== null;

  const changeOfficialRoot = (value: string) => {
    if (officialRootLocked) return;
    setOfficialRootPickError(null);
    setOfficialRootInput(value);
  };

  const pickOfficialRoot = async () => {
    if (officialRootLocked || officialRootInput === null) return;
    setOfficialRootPickError(null);
    setOfficialRootPicking(true);
    try {
      const picked = await bridge.pickOfficialRoot(officialRootInput);
      if (picked) setOfficialRootInput(picked);
    } catch (cause) {
      setOfficialRootPickError(errorMessage(cause, "无法打开文件夹选择窗口"));
    } finally {
      setOfficialRootPicking(false);
    }
  };

  const confirmOfficialInstall = useCallback(async (visitOverride?: InstallVisit) => {
    const visit = visitOverride ?? installVisit;
    if (!visit) {
      void refreshRuntime(true);
      return;
    }
    const { baseline, target, via } = visit;
    setOfficialBusy(true);
    if (!baseline || !target) {
      // First install or repair: only a registration that Windows reports
      // counts; opening the Store or an installer alone never does.
      try {
        const next = await bridge.getRuntimeStatus();
        runtimeRequest.current = null;
        if (next.official) seenOfficialVersion.current = next.official.version;
        setRuntime(next);
        if (next.official) {
          setInstallVisit(null);
          if (!baseline) {
            setOfficialFeedback({
              message: `已检测到 Windows 中的 ${next.official.productName} ${next.official.version}`,
              tone: "success"
            });
          } else {
            setOfficialFeedback(null);
          }
          finishOfficialPackage();
          if (proxyStatus) void refreshUpdateStatus(proxyStatus);
        } else {
          setOfficialFeedback({
            message:
              next.officialError ??
              (via === "store"
                ? "Windows 中还没有 ChatGPT。在 Microsoft Store 安装完成后回到这里，会再次检测。"
                : "Windows 中还没有 ChatGPT，安装还没有生效：可能已取消、仍在进行或被策略阻止。完成后回到这里会再次检测。"),
            tone: next.officialError ? "error" : "info"
          });
        }
      } catch (cause) {
        setOfficialFeedback({ message: errorMessage(cause, "无法重新检测官方安装"), tone: "error" });
      } finally {
        setOfficialBusy(false);
      }
      return;
    }
    try {
      const result = await bridge.confirmOfficialUpdate(baseline, target);
      const { outcome } = result;
      if (outcome.kind !== "missing") seenOfficialVersion.current = outcome.version;
      if (result.finished) {
        setInstallVisit(null);
        setOfficialFeedback({ message: result.message, tone: "success" });
        finishOfficialPackage();
        if (proxyStatus) void refreshUpdateStatus(proxyStatus);
      } else if (outcome.kind === "missing") {
        setInstallVisit(null);
        setOfficialFeedback({ message: result.message, tone: "error" });
      } else {
        // The administrator install is over; there is no window to return to.
        if (outcome.kind === "partial" && via !== "elevated") {
          setInstallVisit({ baseline: outcome.version, target, via });
        }
        setOfficialFeedback({ message: result.message, tone: "info" });
      }
    } catch (cause) {
      setOfficialFeedback({ message: errorMessage(cause, "无法重新检测官方安装"), tone: "error" });
    } finally {
      setOfficialBusy(false);
      void refreshRuntime(true);
    }
  }, [bridge, finishOfficialPackage, installVisit, proxyStatus, refreshRuntime, refreshUpdateStatus]);

  useEffect(() => {
    if (!installVisit) return;
    const confirmOnReturn = () => {
      if (document.visibilityState === "visible") void confirmOfficialInstall();
    };
    window.addEventListener("focus", confirmOnReturn);
    document.addEventListener("visibilitychange", confirmOnReturn);
    return () => {
      window.removeEventListener("focus", confirmOnReturn);
      document.removeEventListener("visibilitychange", confirmOnReturn);
    };
  }, [confirmOfficialInstall, installVisit]);

  // What the last check found, unless Windows already has it: the app may
  // have updated itself since.
  const officialVersion = runtime?.official?.version ?? null;
  const officialTarget =
    updateStatus.kind === "available" &&
    updateStatus.latestVersion &&
    (!officialVersion || compareDottedVersion(updateStatus.latestVersion, officialVersion) > 0)
      ? updateStatus.latestVersion
      : null;

  // Hand the verified package to Windows. Nothing is reported as installed
  // here: every outcome is read back from the registration, and only what
  // Windows reports as running again is called restored. The backend quits a
  // running ChatGPT for the update and opens it again, whatever the result.
  const installOfficialPackage = async (method: OfficialInstallMethod) => {
    setOfficialFeedback(null);
    setOfficialAttention([]);
    // An earlier hand-over no longer applies while this one runs.
    setInstallVisit(null);
    setOfficialFlow({ stage: "installing" });
    const result = await officialPackage.install(method);
    switch (result?.kind) {
      case "handedOver": {
        const visit: InstallVisit = { baseline: result.baseline, target: result.target, via: method };
        if (method === "elevated") {
          await confirmOfficialInstall(visit);
        } else {
          setInstallVisit(visit);
        }
        break;
      }
      case "alreadyCurrent":
        seenOfficialVersion.current = result.version;
        setOfficialFeedback({ message: result.message, tone: "success" });
        if (proxyStatus) void refreshUpdateStatus(proxyStatus);
        break;
      case "blocked":
        setOfficialFeedback({ message: result.message, tone: result.block === "cancelled" ? "info" : "error" });
        break;
      case "rejected":
        setOfficialFeedback({ message: result.message, tone: "error" });
        break;
    }
    const recovery = result?.kind === "handedOver" || result?.kind === "blocked" ? result.recovery : undefined;
    const restored = recovery?.restored.length ? `已恢复：${recovery.restored.join("、")}` : null;
    if (restored) {
      setOfficialFeedback((current) => ({
        message: sentences(current?.message ?? null, restored),
        tone: current?.tone ?? "info"
      }));
    }
    setOfficialAttention(recovery?.unrestored ?? []);
    setOfficialFlow(null);
    void refreshRuntime(true);
  };

  /** The one button: get the newest package if needed, then install it. */
  const startOfficialUpdate = async () => {
    const { event } = officialPackage;
    const stored = event?.kind === "ready" ? event.package?.version : undefined;
    const method = event?.kind === "ready" ? officialInstallMethod(event) : null;
    if (stored && method && !(officialTarget && compareDottedVersion(officialTarget, stored) > 0)) {
      await installOfficialPackage(method);
      return;
    }
    setOfficialFeedback(null);
    setOfficialAttention([]);
    setInstallVisit(null);
    setOfficialFlow({ stage: "preparing" });
    if (!(await officialPackage.download())) setOfficialFlow(null);
  };

  // The click itself ends the wish to install. The job may be done already
  // and still report "ready": that package is then kept, not installed.
  const cancelOfficialPackage = () => {
    setOfficialFlow((flow) => (flow?.stage === "preparing" ? null : flow));
    return officialPackage.cancel();
  };

  const pickOfficialPackage = () => {
    setOfficialFeedback(null);
    setOfficialAttention([]);
    return officialPackage.pickLocal();
  };

  const packageKind = officialPackage.event?.kind;
  useEffect(() => {
    if (officialFlow?.stage !== "preparing") return;
    const { event } = officialPackage;
    if (event?.kind === "ready") {
      const method = officialInstallMethod(event);
      if (method) void installOfficialPackage(method);
      else setOfficialFlow(null);
    } else if (event?.kind === "failed" || event?.kind === "cancelled") {
      setOfficialFlow(null);
    } else if (event?.kind === "notNeeded") {
      setOfficialFlow(null);
      if (event.registeredVersion) seenOfficialVersion.current = event.registeredVersion;
      void refreshRuntime(true);
      if (proxyStatus) void refreshUpdateStatus(proxyStatus);
    }
    // Runs once per finished download; the functions are recreated every render.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [officialFlow, packageKind]);

  // Updated from somewhere else, for example in ChatGPT itself: follow it.
  useEffect(() => {
    const previous = seenOfficialVersion.current;
    if (!officialVersion || officialVersion === previous) return;
    // The first version seen, and this window's own installs, are no news.
    if (previous && officialFlow?.stage !== "installing" && proxyStatus?.runtime === "official") {
      if (installVisit) {
        if (!officialBusy) void confirmOfficialInstall();
        return;
      }
      if (officialFlow && !officialTarget) {
        setOfficialFlow(null);
        void officialPackage.cancel();
      }
      if (compareDottedVersion(officialVersion, previous) > 0) {
        setOfficialFeedback({
          message: `${runtime?.official?.productName ?? "应用"} 已更新到 ${officialVersion}，这里已同步`,
          tone: "success"
        });
      }
      finishOfficialPackage();
      void refreshUpdateStatus(proxyStatus);
    }
    seenOfficialVersion.current = officialVersion;
    // Only a new registered version counts, not every change of the rest.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [officialVersion]);

  const cancelInstall = async () => {
    setInstallState("cancelling");
    setInstallEvent((current) =>
      mergeInstallEvent(current, {
        kind: "phase",
        title: "正在取消安装",
        detail: "正在停止当前安装任务。",
        progress: null,
        version: null,
        message: null
      })
    );
    try {
      await bridge.cancelInstall();
    } catch (cause) {
      setInstallFailure(cause instanceof Error ? cause.message : "取消安装失败");
      setInstallerStep("error");
      setInstallState("idle");
    }
  };

  const launchCodex = async () => {
    setLaunchState("launching");
    setLaunchMessage(null);
    try {
      const result = await bridge.launchCodex({ version: null, switchRunning: false });
      void refreshRuntime(true);
      setLaunchMessage(result.message);
    } catch (cause) {
      setLaunchMessage(errorMessage(cause, "启动应用失败"));
    } finally {
      setLaunchState("idle");
    }
  };

  const launchInstalledCodex = async () => {
    if (!installForm) {
      return;
    }

    const official = installRuntime === "official";
    // The folder setup just wrote, never the default or a folder typed since.
    const root = official ? officialSetupRoot : installForm.root;
    if (!root) {
      setLaunchMessage("找不到刚设置的助手位置，请重新运行安装向导");
      return;
    }
    setLaunchState("launching");
    setLaunchMessage(null);
    try {
      const result = await bridge.launchInstalledCodex({
        root,
        useCurrentJunction: official ? false : installForm.useCurrentJunction
      });
      if (result.productName) {
        setInstalledProductName(result.productName);
      }
      setLaunchMessage(result.message);
    } catch (cause) {
      setLaunchMessage(errorMessage(cause, "启动应用失败"));
    } finally {
      setLaunchState("idle");
    }
  };

  const startUpdate = async () => {
    updateCheckGeneration.current += 1;
    const productName = updateStatus.productName ?? proxyStatus?.productName ?? "Codex";
    setUpdateState("running");
    setUpdateEvent({
      kind: "phase",
      title: "正在下载更新",
      detail: `正在使用已配置的下载方式获取 ${productName} 更新包。`,
      progress: null,
      version: null,
      message: null
    });
    setUpdateMessage(null);
    try {
      await bridge.startUpdate();
    } catch (cause) {
      setUpdateState("idle");
      setUpdateEvent({
        kind: "error",
        title: "更新失败",
        detail: "",
        progress: null,
        version: null,
        message: cause instanceof Error ? cause.message : "启动更新失败"
      });
    }
  };

  const applyUpdateAction = async (action: UpdateAction) => {
    try {
      const result = await bridge.applyUpdateAction(action, updateStatus?.latestVersion ?? "");
      setUpdateMessage(result.message);
      if (proxyStatus) {
        await refreshUpdateStatus(proxyStatus);
      }
    } catch (cause) {
      setUpdateMessage(cause instanceof Error ? cause.message : "保存更新提醒失败");
    }
  };

  const startLauncherUpdate = async () => {
    launcherCheckGeneration.current += 1;
    setLauncherUpdateState("running");
    setLauncherUpdateEvent({
      kind: "phase",
      title: "正在准备自更新",
      detail: "正在启动自更新任务。",
      progress: null,
      message: null
    });
    setLauncherUpdateMessage(null);
    try {
      await bridge.startLauncherUpdate(launcherUpdateStatus?.latestVersion ?? "");
    } catch (cause) {
      setLauncherUpdateState("idle");
      setLauncherUpdateMessage(cause instanceof Error ? cause.message : "启动自更新失败");
    }
  };

  const applyLauncherUpdateAction = async (action: LauncherUpdateAction) => {
    try {
      const result = await bridge.applyLauncherUpdateAction(
        action,
        launcherUpdateStatus?.latestVersion ?? ""
      );
      setLauncherUpdateMessage(result.message);
      await refreshLauncherStatus();
    } catch (cause) {
      setLauncherUpdateMessage(cause instanceof Error ? cause.message : "保存自更新提醒失败");
    }
  };

  const startUninstall = async () => {
    setUninstallState("running");
    setUninstallEvent(null);
    setUninstallMessage(null);
    try {
      await bridge.startUninstall();
    } catch (cause) {
      setUninstallState("idle");
      setUninstallMessage(cause instanceof Error ? cause.message : "启动卸载失败");
    }
  };

  const installed = forcedWorkspace || (proxyStatus?.managedInstall ?? false);
  const installedVersion = updateStatus?.currentVersion ?? proxyStatus?.currentVersion ?? "未知";
  const latestVersion =
    updateStatus?.latestVersion ?? proxyStatus?.knownLatest ?? updateStatus?.currentVersion ?? "未知";
  const activeMode =
    installerDefaults && installForm
      ? installerDefaults.modes.find((mode) => mode.mode === installForm.mode) ??
        installerDefaults.modes[0]
      : null;

  return {
    activeMode,
    manualUpdateChecking,
    manualLauncherChecking,
    checkUpdateNow: () => proxyStatus && refreshUpdateStatus(proxyStatus, true),
    checkLauncherNow: () => refreshLauncherStatus(true),
    applyLauncherUpdateAction,
    applyUpdateAction,
    bridge,
    cancelInstall,
    chooseMode,
    chooseInstallRuntime: setInstallRuntime,
    confirmOfficialInstall,
    installOfficialPackage,
    startOfficialUpdate,
    cancelOfficialPackage,
    pickOfficialPackage,
    officialAttention,
    officialFlow,
    officialTarget,
    installRuntime,
    installVisit,
    officialBusy,
    officialConflicts,
    officialFeedback,
    officialPackage,
    officialRoot,
    officialRootCheck,
    officialRootInput,
    officialRootLocked,
    officialRootPickError,
    officialRootPicking,
    officialRootReady,
    officialSetupRoot,
    changeOfficialRoot,
    pickOfficialRoot,
    openOfficialStore,
    savedRuntime: (proxyStatus?.managedInstall ? proxyStatus.runtime ?? "portable" : null) as AppRuntime | null,
    startOfficialSetup,
    installEvent,
    installFailure,
    installForm,
    installCancellable,
    installProgress: toPercent(installEvent?.progress),
    installState,
    installed,
    installedProductName,
    installedVersion,
    installerDefaults,
    installerStep,
    latestVersion,
    launchCodex,
    launchInstalledCodex,
    launcherUpdateEvent,
    launcherUpdateMessage,
    launcherUpdateCheckReady,
    launcherUpdateProgress: toPercent(launcherUpdateEvent?.progress),
    launcherUpdateState,
    launcherUpdateStatus,
    launchMessage,
    launchState,
    loadError,
    patchInstallForm,
    pickLocalMsix,
    localMsixError,
    proxyStatus,
    runtime,
    refreshRuntime,
    ready:
      !!runtime &&
      !!status &&
      !!installerDefaults &&
      !!proxyStatus &&
      !!uninstallConfirmation &&
      !!uninstallStatus &&
      !!installForm &&
      updateCheckReady,
    setInstallerStep,
    setForcedWorkspace,
    setWorkspacePanel,
    startInstall,
    startLauncherUpdate,
    startUninstall,
    startUpdate,
    status,
    uninstallConfirmation,
    uninstallEvent,
    uninstallMessage,
    uninstallProgress: toPercent(uninstallEvent?.progress),
    uninstallState,
    uninstallStatus,
    updateEvent,
    updateMessage,
    updateProgress: toPercent(updateEvent?.progress),
    updateState,
    updateStatus,
    workspacePanel
  };
}

export type AppController = ReturnType<typeof useAppController>;
export type ReadyAppController = AppController & LoadedAppData & { runtime: RuntimeStatus };
