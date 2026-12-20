import {
  AppWindow,
  ArrowLeft,
  CheckCircle2,
  ChevronDown,
  CircleAlert,
  Copy,
  Download,
  ExternalLink,
  FileUp,
  FolderOpen,
  HardDrive,
  Info,
  Layers3,
  LayoutDashboard,
  Link2,
  LoaderCircle,
  MonitorUp,
  Play,
  RefreshCw,
  Rocket,
  Settings2,
  ShieldCheck,
  Star,
  Trash2,
  X
} from "lucide-react";
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import type {
  InstalledVersionStatus,
  LauncherUpdateEvent,
  LauncherUpdateStatus,
  UpdatePolicy,
  VersionInventory
} from "../../bridge";
import {
  launcherUpdateActionLabels,
  updatePolicyLabels,
  updateActionLabels,
  workspacePanelLabel
} from "../../appModel";
import type { LauncherUpdateAction, UpdateAction } from "../../bridge";
import type { ReadyAppController } from "../../useAppController";
import { OfficialPackageCard } from "../official/OfficialPackageCard";
import { AssistantMark } from "../../components/AssistantMark";
import { ProgressScreen } from "../../components/Progress";
import { StatusMessage, type Feedback } from "../../components/StatusMessage";

const updateDeferActionOrder: Exclude<UpdateAction, "updateNow">[] = [
  "notNow",
  "snoozeOneDay",
  "snoozeSevenDays",
  "skipThisVersion",
  "never"
];

const launcherDeferActionOrder: Exclude<LauncherUpdateAction, "updateNow" | "viewRelease">[] = [
  "notNow",
  "snoozeOneDay",
  "snoozeSevenDays",
  "skipThisVersion",
  "never"
];

const compactUpdatePolicyLabels: Record<UpdatePolicy, string> = {
  always: "每次",
  daily: "每天",
  weekly: "每周",
  never: "从不"
};

type PendingSwitch = {
  /** Version passed back on confirm/retry; always null for the official app. */
  requestVersion: string | null;
  /** What will be started, with its source, e.g. "便携版 26.1.0". */
  targetLabel: string;
  runningVersions: string[];
  /** Close was requested; waiting for the app to exit (it may sit in the tray). */
  waitingSince?: number;
};

// Apps that minimise to the tray need the user to quit them from there.
const SWITCH_WAIT_MS = 90_000;
const SWITCH_RETRY_MS = 1_500;

type BusyAction = "launch" | "delete" | "settings" | "shortcut" | null;

export function InstalledWorkspace({ controller }: { controller: ReadyAppController }) {
  const {
    bridge,
    proxyStatus,
    setWorkspacePanel,
    updateEvent,
    updateStatus,
    workspacePanel
  } = controller;
  const [inventory, setInventory] = useState<VersionInventory | null>(null);
  const [inventoryError, setInventoryError] = useState<string | null>(null);
  const [observedRunningVersions, setObservedRunningVersions] = useState<string[] | null>(null);
  const [runningStatusError, setRunningStatusError] = useState<string | null>(null);
  const [actionFeedback, setActionFeedback] = useState<Feedback | null>(null);
  const [busyAction, setBusyAction] = useState<BusyAction>(null);
  const [pendingSwitch, setPendingSwitch] = useState<PendingSwitch | null>(null);
  const [pendingDelete, setPendingDelete] = useState<InstalledVersionStatus | null>(null);
  const inventoryGeneration = useRef(0);
  const runningRequest = useRef<Promise<string[]> | null>(null);
  const switchGeneration = useRef(0);
  const official = controller.savedRuntime === "official";

  const commitInventory = useCallback((next: VersionInventory) => {
    inventoryGeneration.current += 1;
    setInventory(next);
    setInventoryError(null);
  }, []);

  const refreshInventory = useCallback(async () => {
    const generation = inventoryGeneration.current + 1;
    inventoryGeneration.current = generation;
    try {
      const next = await bridge.getVersionInventory();
      if (inventoryGeneration.current !== generation) {
        return;
      }
      setInventory(next);
      setInventoryError(null);
    } catch (cause) {
      if (inventoryGeneration.current !== generation) {
        return;
      }
      setInventoryError(errorMessage(cause, "无法读取本机版本"));
    }
  }, [bridge]);

  const refreshRunningVersions = useCallback(async (afterLaunch = false) => {
    if (runningRequest.current && !afterLaunch) return;
    const request = bridge.getRunningVersions();
    runningRequest.current = request;
    try {
      const next = await request;
      if (runningRequest.current !== request) return;
      setObservedRunningVersions((current) =>
        current && current.length === next.length && next.every((version, index) => version === current[index])
          ? current
          : next
      );
      setRunningStatusError(null);
    } catch (cause) {
      if (runningRequest.current === request) {
        setRunningStatusError(errorMessage(cause, "无法读取运行状态"));
      }
    } finally {
      if (runningRequest.current === request) {
        runningRequest.current = null;
      }
    }
  }, [bridge]);

  useEffect(() => {
    void refreshInventory();
  }, [refreshInventory]);

  useEffect(() => {
    const refreshVisibleStatus = () => {
      if (document.visibilityState !== "visible") return;
      if (official) {
        void controller.refreshRuntime();
      } else {
        void refreshRunningVersions();
      }
    };
    const timer = window.setInterval(refreshVisibleStatus, official ? 3000 : 1000);
    window.addEventListener("focus", refreshVisibleStatus);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", refreshVisibleStatus);
      runningRequest.current = null;
    };
  }, [controller.refreshRuntime, official, refreshRunningVersions]);

  useEffect(() => {
    setActionFeedback(null);
  }, [workspacePanel]);

  useEffect(() => {
    if (updateEvent?.kind === "done") {
      void refreshInventory();
    }
  }, [refreshInventory, updateEvent]);

  const productName =
    updateStatus.productName ?? inventory?.productName ?? proxyStatus.productName ?? "Codex";
  const assistantName = "Codex Windows 中文助手";
  const launcherUpdateAvailable = controller.launcherUpdateStatus.kind === "available";
  const defaultVersion = inventory ? inventory.defaultVersion : proxyStatus.currentVersion;
  const runningVersions = observedRunningVersions ?? inventory?.runningVersions ?? proxyStatus.runningVersions;
  const runningVersion = defaultVersion && runningVersions.includes(defaultVersion)
    ? defaultVersion
    : runningVersions[0] ?? null;
  const runningIsOld = Boolean(
    runningVersion && defaultVersion && runningVersion !== defaultVersion
  );

  const launchVersion = async (
    targetVersion: string | null,
    switchRunning = false,
    confirmedRunning?: string[],
    waitingSince?: number
  ) => {
    const generation = switchGeneration.current;
    setBusyAction("launch");
    setActionFeedback(null);
    try {
      const result = await bridge.launchCodex({
        version: targetVersion,
        switchRunning,
        ...(confirmedRunning ? { confirmedRunning } : {})
      });
      if (generation !== switchGeneration.current) return;
      if (result.switchRequired) {
        // After a confirmed close request, keep waiting only for the same
        // apps. Anything new needs a fresh confirmation.
        const sameApps =
          confirmedRunning !== undefined &&
          confirmedRunning.length === result.runningVersions.length &&
          confirmedRunning.every((name, index) => name === result.runningVersions[index]);
        setPendingSwitch({
          // The official app has no selectable versions; the backend rejects
          // a version for it, so retries go out without one.
          requestVersion: official ? null : result.version,
          targetLabel: switchTargetLabel(official, result.version),
          runningVersions: result.runningVersions,
          waitingSince: sameApps ? waitingSince ?? Date.now() : undefined
        });
        return;
      }
      setPendingSwitch(null);
      setActionFeedback({ message: result.message, tone: result.launched ? "success" : "error" });
      await refreshRunningVersions(true);
    } catch (cause) {
      if (generation !== switchGeneration.current) return;
      setPendingSwitch(null);
      setActionFeedback({ message: errorMessage(cause, "启动失败"), tone: "error" });
    } finally {
      setBusyAction(null);
      if (official) void controller.refreshRuntime(true);
    }
  };

  const cancelSwitch = () => {
    switchGeneration.current += 1;
    setPendingSwitch(null);
  };

  // The backend asks the running app to close but never force-kills it.
  // Retry without close permission until it exits, then start the target.
  useEffect(() => {
    if (!pendingSwitch?.waitingSince || busyAction) return;
    const { requestVersion, runningVersions: waitingFor, waitingSince } = pendingSwitch;
    if (Date.now() - waitingSince > SWITCH_WAIT_MS) {
      cancelSwitch();
      setActionFeedback({ message: "已停止等待。退出当前应用后，可再次启动。", tone: "info" });
      return;
    }
    const timer = window.setTimeout(() => {
      void launchVersion(requestVersion, false, waitingFor, waitingSince);
    }, SWITCH_RETRY_MS);
    return () => window.clearTimeout(timer);
    // launchVersion is recreated every render; the pending state drives retries.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pendingSwitch, busyAction]);

  const deleteVersion = async () => {
    if (!pendingDelete) {
      return;
    }
    setBusyAction("delete");
    setActionFeedback(null);
    try {
      const result = await bridge.deleteInstalledVersion(pendingDelete.version);
      commitInventory(result.inventory);
      setActionFeedback({ message: result.message, tone: "success" });
      setPendingDelete(null);
    } catch (cause) {
      setActionFeedback({ message: errorMessage(cause, "删除版本失败"), tone: "error" });
    } finally {
      setBusyAction(null);
    }
  };

  const saveVersionSettings = async (
    keepVersions: number,
    keepAllVersions: boolean,
    updatePolicy: UpdatePolicy
  ) => {
    setBusyAction("settings");
    setActionFeedback(null);
    try {
      const result = await bridge.saveVersionSettings({
        keepVersions,
        keepAllVersions,
        updatePolicy
      });
      commitInventory(result.inventory);
      return true;
    } catch (cause) {
      setActionFeedback({ message: errorMessage(cause, "保存版本策略失败"), tone: "error" });
      return false;
    } finally {
      setBusyAction(null);
    }
  };

  const setDesktopShortcut = async (enabled: boolean): Promise<Feedback> => {
    setBusyAction("shortcut");
    setActionFeedback(null);
    try {
      const result = await bridge.setDesktopShortcut(enabled);
      commitInventory(result.inventory);
      return { message: result.message, tone: "success" };
    } catch (cause) {
      return { message: errorMessage(cause, "修改桌面快捷方式失败"), tone: "error" };
    } finally {
      setBusyAction(null);
    }
  };

  const setAssistantDesktopShortcut = async (
    enabled: boolean
  ): Promise<Feedback> => {
    setBusyAction("shortcut");
    setActionFeedback(null);
    try {
      const result = await bridge.setAssistantDesktopShortcut(enabled);
      commitInventory(result.inventory);
      return { message: result.message, tone: "success" };
    } catch (cause) {
      return { message: errorMessage(cause, "修改中文助手桌面快捷方式失败"), tone: "error" };
    } finally {
      setBusyAction(null);
    }
  };

  return (
    <main className="console-shell">
      <aside className="console-rail" aria-label="主导航">
        <AssistantMark className="rail-brand" label={assistantName} />
        <nav>
          <NavButton
            active={workspacePanel === "home"}
            icon={<LayoutDashboard size={18} />}
            label="概览"
            onClick={() => setWorkspacePanel("home")}
          />
          {official ? null : (
            <NavButton
              active={workspacePanel === "versions"}
              icon={<Layers3 size={18} />}
              label="版本"
              onClick={() => setWorkspacePanel("versions")}
            />
          )}
          <NavButton
            active={workspacePanel === "settings"}
            alert={launcherUpdateAvailable}
            icon={<Settings2 size={18} />}
            label="设置"
            onClick={() => setWorkspacePanel("settings")}
          />
        </nav>
        {controller.launcherUpdateStatus.currentVersion ? (
          <div className="rail-version" title="中文助手版本">
            v{controller.launcherUpdateStatus.currentVersion}
          </div>
        ) : (
          <span />
        )}
      </aside>

      <section className="console-workspace">
        <header className="console-header">
          <div>
            <p className="console-kicker">{workspacePanelLabel[workspacePanel]}</p>
            <h1>{assistantName}</h1>
          </div>
          {updateStatus.kind === "available" || updateStatus.kind === "error" ? (
            <div className="header-status">
              <span className={`status-dot ${updateStatus.kind}`} />
              {updateStatus.kind === "available" ? "有可用更新" : updateStatus.title}
            </div>
          ) : null}
        </header>

        <div className="console-content">
          {workspacePanel === "home" && official ? (
            <OfficialOverviewPanel
              busy={busyAction === "launch"}
              controller={controller}
              feedback={actionFeedback}
              onLaunch={() => void launchVersion(null)}
            />
          ) : null}
          {workspacePanel === "home" && !official ? (
            <OverviewPanel
              feedback={actionFeedback}
              busy={busyAction === "launch"}
              controller={controller}
              defaultVersion={defaultVersion}
              inventory={inventory}
              inventoryError={inventoryError ?? runningStatusError}
              onLaunch={() => void launchVersion(null)}
              onSwitchLatest={() => void launchVersion(null)}
              productName={productName}
              runningIsOld={runningIsOld}
              runningVersion={runningVersion}
            />
          ) : null}
          {workspacePanel === "versions" && !official ? (
            <VersionsPanel
              feedback={actionFeedback}
              busy={busyAction}
              inventory={inventory}
              inventoryError={inventoryError}
              runningStatusError={runningStatusError}
              runningVersions={runningVersions}
              onDelete={setPendingDelete}
              onLaunch={(version) => void launchVersion(version)}
            />
          ) : null}
          {workspacePanel === "settings" ? (
            <SettingsPanel
              feedback={actionFeedback}
              busy={busyAction !== null}
              controller={controller}
              inventory={inventory}
              official={official}
              onSave={saveVersionSettings}
              onSetAssistantDesktopShortcut={setAssistantDesktopShortcut}
              onSetDesktopShortcut={setDesktopShortcut}
              saving={busyAction === "settings"}
            />
          ) : null}
          {workspacePanel === "uninstall" ? <UninstallPanel controller={controller} /> : null}
          {workspacePanel === "launcherUpdate" ? (
            <LauncherUpdatePanel controller={controller} />
          ) : null}
        </div>
      </section>

      {pendingSwitch?.waitingSince ? (
        <ConfirmDialog
          description={`如果应用收起到了系统托盘，请右键点击托盘图标并选择“退出”。${Math.round(
            SWITCH_WAIT_MS / 1000
          )} 秒内退出后，助手会自动启动${pendingSwitch.targetLabel}。`}
          icon={<LoaderCircle className="spin" size={20} />}
          onCancel={cancelSwitch}
          title="等待当前应用退出"
        />
      ) : pendingSwitch ? (
        <ConfirmDialog
          busy={busyAction === "launch"}
          confirmLabel={busyAction === "launch" ? "正在切换" : "关闭并切换"}
          description={`当前正在运行 ${pendingSwitch.runningVersions.join(
            "、"
          )}。请先保存工作，助手会请求关闭当前应用，再启动${pendingSwitch.targetLabel}。`}
          icon={<RefreshCw size={20} />}
          onCancel={cancelSwitch}
          onConfirm={() =>
            void launchVersion(pendingSwitch.requestVersion, true, pendingSwitch.runningVersions, Date.now())
          }
          title="切换运行版本"
        />
      ) : null}

      {pendingDelete ? (
        <ConfirmDialog
          busy={busyAction === "delete"}
          confirmLabel={busyAction === "delete" ? "正在删除" : "删除版本"}
          danger
          description={`将从本机删除 ${pendingDelete.productName} ${pendingDelete.version}，登录和项目数据会保留。`}
          icon={<Trash2 size={20} />}
          onCancel={() => setPendingDelete(null)}
          onConfirm={() => void deleteVersion()}
          title="确认删除"
        />
      ) : null}
    </main>
  );
}

function OverviewPanel({
  feedback,
  busy,
  controller,
  defaultVersion,
  inventory,
  inventoryError,
  onLaunch,
  onSwitchLatest,
  productName,
  runningIsOld,
  runningVersion
}: {
  feedback: Feedback | null;
  busy: boolean;
  controller: ReadyAppController;
  defaultVersion: string | null;
  inventory: VersionInventory | null;
  inventoryError: string | null;
  onLaunch: () => void;
  onSwitchLatest: () => void;
  productName: string;
  runningIsOld: boolean;
  runningVersion: string | null;
}) {
  const {
    applyUpdateAction,
    startUpdate,
    updateEvent,
    updateProgress,
    updateState,
    updateStatus
  } = controller;

  const updating = updateState !== "idle" && Boolean(updateEvent);
  const checking = controller.manualUpdateChecking;
  const returning = defaultVersion !== null && defaultVersion === runningVersion;
  const LaunchIcon = returning ? AppWindow : Play;
  const totalSize = inventory?.versions.reduce((sum, item) => sum + item.sizeBytes, 0) ?? 0;
  const deferActions = updateDeferActionOrder.filter((action) =>
    updateStatus.actions.includes(action)
  );

  if (updating) {
    return (
      <ProgressScreen
        detail={updateEvent?.detail}
        indeterminate={updateProgress === null}
        progress={updateProgress}
        title={updateEvent?.title ?? "正在准备更新"}
      />
    );
  }

  return (
    <section className="console-view overview-view">
      {runningIsOld ? (
        <div className="version-alert">
          <CircleAlert size={18} />
          <div>
            <strong>当前仍运行历史版本 {runningVersion}</strong>
            <span>最新版 {defaultVersion} 已就绪</span>
          </div>
          <button className="button secondary" disabled={busy} onClick={onSwitchLatest} type="button">
            <RefreshCw size={15} />
            切换到最新版
          </button>
        </div>
      ) : null}

      <div className="launch-hero">
        <div className="launch-copy">
          <span className="product-chip">{productName}</span>
          <h2>{defaultVersion ?? "正在读取版本"}</h2>
          <p>{updateStatus.message}</p>
        </div>
        <button
          className="launch-button"
          disabled={!defaultVersion || busy}
          onClick={onLaunch}
          type="button"
        >
          {busy ? <LoaderCircle className="spin" size={20} /> : (
            <LaunchIcon size={20} fill={returning ? "none" : "currentColor"} aria-hidden="true" />
          )}
          {busy ? (returning ? "正在打开窗口" : "启动中") : `${returning ? "回到" : "启动"} ${productName}`}
        </button>
      </div>

      {feedback ? <StatusMessage tone={feedback.tone}>{feedback.message}</StatusMessage> : null}

      <div className="metric-strip" aria-label="安装摘要">
        <Metric icon={<Layers3 size={17} />} label="已安装" value={`${inventory?.versions.length ?? 0} 个版本`} />
        <Metric icon={<HardDrive size={17} />} label="占用空间" value={formatBytes(totalSize)} />
        <Metric
          icon={<ShieldCheck size={17} />}
          label="保留策略"
          value={inventory?.keepAllVersions ? "全部保留" : `最近 ${inventory?.keepVersions ?? 5} 个`}
        />
        <Metric
          icon={<FolderOpen size={17} />}
          label="安装位置"
          title={inventory?.root}
          value={inventory?.root || "正在读取"}
        />
      </div>

      <div className="update-band">
        <div>
          <span className="section-label">官方更新</span>
          <strong aria-live="polite">{checking ? "正在检查更新…" : updateStatus.title}</strong>
          {checking ? <CheckProgress /> : null}
        </div>
        <div className="update-actions">
          {!checking && updateStatus.actions.includes("updateNow") ? (
            <button className="button primary" onClick={startUpdate} type="button">
              <Download size={15} />
              立即更新
            </button>
          ) : !checking && updateStatus.kind === "upToDate" ? (
            <span className="verified-state"><CheckCircle2 size={16} /> 已同步</span>
          ) : null}
          <button className="button secondary" disabled={checking || updateState !== "idle"} onClick={() => void controller.checkUpdateNow()} type="button">
            <RefreshCw size={15} />{checking ? "正在检查…" : "检查更新"}
          </button>
        </div>
      </div>

      {!checking && deferActions.length > 0 ? (
        <DeferActions actions={deferActions} labels={updateActionLabels} onSelect={applyUpdateAction} />
      ) : null}

      {inventoryError ? <StatusMessage tone="error">{inventoryError}</StatusMessage> : null}
      {updateEvent?.kind === "done" ? <StatusMessage tone="success">{updateEvent.detail}</StatusMessage> : null}
      {updateEvent?.kind === "error" ? (
        <StatusMessage
          detail={updateEvent.detail}
          key={updateEvent.detail}
          tone="error"
        >
          {updateEvent.message ?? updateEvent.detail}
        </StatusMessage>
      ) : null}
    </section>
  );
}

// Official installs: one launch button and one update row. The package is
// managed by Windows; updates are downloaded from Microsoft, verified and
// handed to Windows by the assistant.
function OfficialOverviewPanel({
  busy,
  controller,
  feedback,
  onLaunch
}: {
  busy: boolean;
  controller: ReadyAppController;
  feedback: Feedback | null;
  onLaunch: () => void;
}) {
  const {
    applyUpdateAction,
    confirmOfficialInstall,
    installVisit,
    officialBusy,
    officialFeedback,
    officialPackage,
    runtime,
    updateStatus
  } = controller;
  const { official, officialError } = runtime;
  const checking = controller.manualUpdateChecking;
  const returning = Boolean(official?.running);
  const LaunchIcon = returning ? AppWindow : Play;
  const productName = official?.productName ?? updateStatus.productName ?? "ChatGPT";
  const target = updateStatus.kind === "available" ? updateStatus.latestVersion : null;
  const deferActions = updateDeferActionOrder.filter((action) =>
    updateStatus.actions.includes(action)
  );
  const packageKind = officialPackage.event?.kind;
  const packageActive = packageKind === "working" || packageKind === "ready";
  const packageOutcome = packageKind === "failed" || packageKind === "cancelled" || packageKind === "notNeeded";
  const updateOffered = !checking && target !== null && updateStatus.actions.includes("updateNow");
  // A package from IT needs no update check: offline, a failed or deferred
  // check, or one that found nothing newer still lets the user pick it. The
  // full card appears once something is under way or has a result to show.
  const showPackage =
    official !== null &&
    (packageActive ||
      packageOutcome ||
      officialPackage.error !== null ||
      (installVisit !== null && installVisit.via !== "store") ||
      updateOffered);
  const showLocalEntry = official !== null && !showPackage;
  // The package card has its own recheck once Windows got the file.
  const bandRecheck =
    installVisit !== null && official !== null && (installVisit.via === "store" || packageKind !== "ready");

  return (
    <section className="console-view overview-view">
      <div className="launch-hero">
        <div className="launch-copy">
          <span className="product-chip">{productName}</span>
          <h2>{official ? official.version : officialError ? "无法确认官方安装" : "未找到官方安装"}</h2>
          <p>
            {official
              ? "官方安装，由 Windows 管理"
              : officialError ?? "Windows 中没有找到 ChatGPT，可由助手下载官方安装包重新安装。"}
          </p>
        </div>
        {official ? (
          <button className="launch-button" disabled={busy} onClick={onLaunch} type="button">
            {busy ? <LoaderCircle className="spin" size={20} /> : (
              <LaunchIcon size={20} fill={returning ? "none" : "currentColor"} aria-hidden="true" />
            )}
            {busy ? (returning ? "正在打开窗口" : "启动中") : `${returning ? "回到" : "启动"} ${productName}`}
          </button>
        ) : null}
      </div>

      {feedback ? <StatusMessage tone={feedback.tone}>{feedback.message}</StatusMessage> : null}
      {!official ? (
        <>
          <OfficialPackageCard controller={controller} target={null} />
          <div className="official-actions">
            <button
              className="button secondary"
              disabled={officialBusy}
              onClick={() => void confirmOfficialInstall()}
              type="button"
            >
              <RefreshCw size={15} />
              重新检测
            </button>
          </div>
        </>
      ) : null}

      <div className="update-band">
        <div>
          <span className="section-label">{productName} 更新</span>
          <strong aria-live="polite">{checking ? "正在检查更新…" : updateStatus.title}</strong>
          {checking ? <CheckProgress /> : <span className="update-detail">{updateStatus.message}</span>}
        </div>
        <div className="update-actions">
          {bandRecheck ? (
            <button
              className="button primary"
              disabled={officialBusy}
              onClick={() => void confirmOfficialInstall()}
              type="button"
            >
              {officialBusy ? <LoaderCircle className="spin" size={15} /> : <RefreshCw size={15} />}
              重新检测
            </button>
          ) : !checking && updateStatus.kind === "upToDate" ? (
            <span className="verified-state"><CheckCircle2 size={16} /> 已同步</span>
          ) : null}
          <button
            className="button secondary"
            disabled={checking}
            onClick={() => void controller.checkUpdateNow()}
            type="button"
          >
            <RefreshCw size={15} />{checking ? "正在检查…" : "检查更新"}
          </button>
        </div>
      </div>

      {showPackage ? (
        <OfficialPackageCard controller={controller} offerDownload={updateOffered} target={target} />
      ) : null}
      {showLocalEntry ? (
        <div className="package-local-entry">
          <span>无法联网检查更新，或 IT 已提供安装包时，可直接选择本地安装包。</span>
          <button
            className="button subtle"
            disabled={officialBusy || officialPackage.picking}
            onClick={() => void officialPackage.pickLocal()}
            type="button"
          >
            {officialPackage.picking ? <LoaderCircle className="spin" size={15} /> : <FileUp size={15} />}
            使用本地安装包
          </button>
        </div>
      ) : null}
      {!checking && !installVisit && !packageActive && deferActions.length > 0 ? (
        <DeferActions actions={deferActions} labels={updateActionLabels} onSelect={applyUpdateAction} />
      ) : null}
      {officialFeedback ? (
        <StatusMessage tone={officialFeedback.tone}>{officialFeedback.message}</StatusMessage>
      ) : null}
    </section>
  );
}

function DeferActions<Action extends string>({
  actions,
  labels,
  onSelect
}: {
  actions: Action[];
  labels: Record<Action, string>;
  onSelect: (action: Action) => void;
}) {
  const [open, setOpen] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);
  const [primary, ...more] = actions;

  useEffect(() => {
    if (!open) return;
    const closeOnOutside = (event: MouseEvent) => {
      if (!containerRef.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", closeOnOutside);
    return () => document.removeEventListener("mousedown", closeOnOutside);
  }, [open]);

  const select = (action: Action) => {
    setOpen(false);
    onSelect(action);
  };

  return (
    <div
      className="defer-row"
      onKeyDown={(event) => {
        if (event.key === "Escape") setOpen(false);
      }}
      ref={containerRef}
    >
      <button onClick={() => select(primary)} type="button">
        {labels[primary]}
      </button>
      {more.length > 0 ? (
        <span className="defer-more">
          <button
            aria-expanded={open}
            aria-haspopup="menu"
            onClick={() => setOpen((value) => !value)}
            type="button"
          >
            其他提醒方式
            <ChevronDown aria-hidden="true" size={13} />
          </button>
          {open ? (
            <div aria-label="其他提醒方式" className="defer-menu" role="menu">
              {more.map((action) => (
                <button key={action} onClick={() => select(action)} role="menuitem" type="button">
                  {labels[action]}
                </button>
              ))}
            </div>
          ) : null}
        </span>
      ) : null}
    </div>
  );
}

function VersionsPanel({
  feedback,
  busy,
  inventory,
  inventoryError,
  runningStatusError,
  runningVersions,
  onDelete,
  onLaunch
}: {
  feedback: Feedback | null;
  busy: BusyAction;
  inventory: VersionInventory | null;
  inventoryError: string | null;
  runningStatusError: string | null;
  runningVersions: string[];
  onDelete: (version: InstalledVersionStatus) => void;
  onLaunch: (version: string) => void;
}) {
  return (
    <section className="console-view versions-view">
      <div className="view-heading">
        <div>
          <span className="section-label">本机库存</span>
          <h2>已安装版本</h2>
        </div>
        <span>{inventory?.versions.length ?? 0} 个</span>
      </div>

      {feedback ? <StatusMessage tone={feedback.tone}>{feedback.message}</StatusMessage> : null}
      {runningStatusError ? <StatusMessage tone="error">{runningStatusError}</StatusMessage> : null}

      <div className="version-list" role="list">
        {!inventory && !inventoryError ? (
          <div className="empty-state"><LoaderCircle className="spin" size={22} />正在扫描版本</div>
        ) : null}
        {inventoryError ? <StatusMessage className="empty-state" tone="error">{inventoryError}</StatusMessage> : null}
        {inventory && inventory.versions.length === 0 ? (
          <div className="empty-state">未找到可启动版本</div>
        ) : null}
        {inventory?.versions.map((item, _, versions) => {
          const isRunning = runningVersions.includes(item.version);
          const canDelete = versions.length > 1 && !isRunning;
          return (
            <div className="version-row" key={item.version} role="listitem">
              <div className={`version-mark ${item.appKind === "chatGpt" ? "chatgpt" : "codex"}`}>
                {item.appKind === "chatGpt" ? "G" : "C"}
              </div>
              <div className="version-identity">
                <strong>{item.version}</strong>
                <span>{item.productName}</span>
                {!canDelete ? (
                  <small className="version-note">
                    {isRunning ? "运行中的版本不可删除" : "当前版本不可删除"}
                  </small>
                ) : null}
              </div>
              <div className="version-meta">
                <span>{formatBytes(item.sizeBytes)}</span>
                <span>{formatDate(item.installedAtUnix)}</span>
              </div>
              <div className="version-flags">
                {item.isDefault ? <span className="flag latest">最新版</span> : null}
                {isRunning ? <span className="flag running">运行中</span> : null}
              </div>
              <div className="row-actions">
                <button
                  aria-label={isRunning
                    ? `显示 ${item.productName} ${item.version} 的窗口`
                    : `启动 ${item.productName} ${item.version}`}
                  disabled={busy !== null}
                  onClick={() => onLaunch(item.version)}
                  title={isRunning ? "显示此版本的窗口" : "启动此版本"}
                  type="button"
                >
                  {isRunning ? <AppWindow size={16} aria-hidden="true" /> : <Play size={16} aria-hidden="true" />}
                </button>
                <button
                  aria-label={`删除 ${item.productName} ${item.version}`}
                  className="danger-icon"
                  disabled={!canDelete || busy !== null}
                  onClick={() => onDelete(item)}
                  title={canDelete ? "删除此版本" : "当前版本不可删除"}
                  type="button"
                >
                  <Trash2 size={16} />
                </button>
              </div>
            </div>
          );
        })}
      </div>
    </section>
  );
}

function SettingsPanel({
  feedback,
  busy,
  controller,
  inventory,
  official,
  onSave,
  onSetAssistantDesktopShortcut,
  onSetDesktopShortcut,
  saving
}: {
  feedback: Feedback | null;
  busy: boolean;
  controller: ReadyAppController;
  inventory: VersionInventory | null;
  official: boolean;
  onSave: (count: number, keepAll: boolean, updatePolicy: UpdatePolicy) => Promise<boolean>;
  onSetAssistantDesktopShortcut: (enabled: boolean) => Promise<Feedback>;
  onSetDesktopShortcut: (enabled: boolean) => Promise<Feedback>;
  saving: boolean;
}) {
  const { bridge, launcherUpdateCheckReady, launcherUpdateStatus, setWorkspacePanel } = controller;
  const launcherUpdateSummary = formatLauncherUpdateSummary(
    launcherUpdateStatus,
    launcherUpdateCheckReady
  );
  const [keepAll, setKeepAll] = useState(inventory?.keepAllVersions ?? false);
  const [count, setCount] = useState(inventory?.keepVersions ?? 5);
  const [updatePolicy, setUpdatePolicy] = useState<UpdatePolicy>(
    inventory?.updatePolicy ?? "always"
  );
  const [dirty, setDirty] = useState(false);
  const [shortcutIntent, setShortcutIntent] = useState<boolean | null>(null);
  const [assistantShortcutIntent, setAssistantShortcutIntent] = useState<boolean | null>(null);
  const [shortcutFeedback, setShortcutFeedback] = useState<Feedback | null>(null);
  const [assistantShortcutFeedback, setAssistantShortcutFeedback] =
    useState<Feedback | null>(null);
  const [projectLinkError, setProjectLinkError] = useState<string | null>(null);
  const editRevision = useRef(0);
  // Only official installs report entries owned by another installation;
  // portable settings stay as they were.
  const officialDesktopTaken =
    official && !inventory?.desktopShortcutExists && !!inventory?.takenEntries.includes("desktop");
  const officialAssistantTaken =
    official &&
    !inventory?.assistantDesktopShortcutExists &&
    !!inventory?.takenEntries.includes("assistantDesktop");
  const savedKeepAll = inventory?.keepAllVersions;
  const savedCount = inventory?.keepVersions;
  const savedUpdatePolicy = inventory?.updatePolicy;

  useEffect(() => {
    if (
      !dirty &&
      savedKeepAll !== undefined &&
      savedCount !== undefined &&
      savedUpdatePolicy !== undefined
    ) {
      setKeepAll(savedKeepAll);
      setCount(savedCount);
      setUpdatePolicy(savedUpdatePolicy);
    }
  }, [dirty, savedKeepAll, savedCount, savedUpdatePolicy]);

  const markDirty = () => {
    editRevision.current += 1;
    setDirty(true);
  };

  const save = async () => {
    const submittedRevision = editRevision.current;
    if (
      (await onSave(count, keepAll, updatePolicy)) &&
      editRevision.current === submittedRevision
    ) {
      setDirty(false);
    }
  };

  const updateDesktopShortcut = async (enabled: boolean) => {
    setShortcutIntent(enabled);
    setShortcutFeedback(null);
    try {
      setShortcutFeedback(await onSetDesktopShortcut(enabled));
    } finally {
      setShortcutIntent(null);
    }
  };

  const updateAssistantDesktopShortcut = async (enabled: boolean) => {
    setAssistantShortcutIntent(enabled);
    setAssistantShortcutFeedback(null);
    try {
      setAssistantShortcutFeedback(await onSetAssistantDesktopShortcut(enabled));
    } finally {
      setAssistantShortcutIntent(null);
    }
  };

  const openProjectRepository = async () => {
    setProjectLinkError(null);
    try {
      await bridge.openProjectRepository();
    } catch (cause) {
      setProjectLinkError(errorMessage(cause, "无法打开项目仓库"));
    }
  };

  return (
    <section className="console-view settings-view">
      <div className="view-heading">
        <div>
          <span className="section-label">{official ? "更新策略" : "版本策略"}</span>
          <h2>{official ? "检查与维护" : "保留与维护"}</h2>
        </div>
      </div>

      <section className="strategy-settings" aria-label={official ? "更新策略设置" : "版本策略设置"}>
        {official ? null : (
        <div className="strategy-row">
          <div className="settings-copy">
            <strong>自动保留</strong>
            <span>更新完成后清理超出策略且未运行的版本</span>
          </div>
          <div className="strategy-control-group retention-controls">
            <div className="segmented" aria-label="版本保留模式">
              <button
                aria-pressed={!keepAll}
                onClick={() => {
                  if (!keepAll) return;
                  setKeepAll(false);
                  markDirty();
                }}
                type="button"
              >
                最近版本
              </button>
              <button
                aria-pressed={keepAll}
                onClick={() => {
                  if (keepAll) return;
                  setKeepAll(true);
                  markDirty();
                }}
                type="button"
              >
                全部保留
              </button>
            </div>
            <label className="count-control">
              <span>数量</span>
              <input
                aria-label="自动保留版本数量"
                disabled={keepAll}
                max={20}
                min={1}
                onChange={(event) => {
                  setCount(clamp(Number(event.target.value), 1, 20));
                  markDirty();
                }}
                type="number"
                value={count}
              />
            </label>
          </div>
        </div>
        )}

        <div className="strategy-row">
          <div className="settings-copy">
            <strong>启动时检查更新</strong>
            <span>检查 ChatGPT 和中文助手是否有新版本</span>
          </div>
          <div
            aria-label="启动时检查更新频率"
            className="settings-policy-options"
            role="group"
          >
            {(Object.keys(updatePolicyLabels) as UpdatePolicy[]).map((policy) => (
              <button
                aria-label={updatePolicyLabels[policy]}
                aria-pressed={updatePolicy === policy}
                disabled={!inventory}
                key={policy}
                onClick={() => {
                  if (updatePolicy === policy) return;
                  setUpdatePolicy(policy);
                  markDirty();
                }}
                title={updatePolicyLabels[policy]}
                type="button"
              >
                {compactUpdatePolicyLabels[policy]}
              </button>
            ))}
          </div>
        </div>

        <div className="strategy-footer">
          {feedback ? <StatusMessage tone={feedback.tone}>{feedback.message}</StatusMessage> : null}
          <button
            className="button primary save-settings"
            disabled={busy || !inventory || !dirty}
            onClick={() => void save()}
            type="button"
          >
            {saving ? <LoaderCircle className="spin" size={15} /> : <CheckCircle2 size={15} />}
            {saving ? "保存中" : dirty ? "保存设置" : "已保存"}
          </button>
        </div>
      </section>

      <ShortcutSetting
        busy={busy}
        description={
          officialDesktopTaken
            ? "桌面上的 ChatGPT 快捷方式属于另一套中文助手，这里不会改动它"
            : official
            ? "启动 Windows 中的官方 ChatGPT"
            : inventory?.desktopShortcutExists
              ? "直接启动本机最新 ChatGPT"
              : "旧安装也可补建，创建后直接启动最新 ChatGPT"
        }
        exists={inventory?.desktopShortcutExists ?? false}
        feedback={shortcutFeedback}
        intent={shortcutIntent}
        loaded={!!inventory}
        onSet={updateDesktopShortcut}
        taken={officialDesktopTaken}
        title="ChatGPT 桌面入口"
      />

      <ShortcutSetting
        busy={busy}
        description={
          officialAssistantTaken
            ? "桌面上的中文助手快捷方式属于另一套中文助手，这里不会改动它"
            : official
            ? "打开更新和快捷方式设置"
            : inventory?.assistantDesktopShortcutExists
              ? "打开安装、更新、版本和快捷方式设置"
              : "需要时可补建独立的中文助手桌面入口"
        }
        exists={inventory?.assistantDesktopShortcutExists ?? false}
        feedback={assistantShortcutFeedback}
        intent={assistantShortcutIntent}
        loaded={!!inventory}
        onSet={updateAssistantDesktopShortcut}
        taken={officialAssistantTaken}
        title="中文助手桌面入口"
      />

      <section className="maintenance-strip">
        <button
          className={launcherUpdateStatus.kind === "available" ? "maintenance-update-available" : undefined}
          onClick={() => setWorkspacePanel("launcherUpdate")}
          type="button"
        >
          <Rocket size={17} />
          <span><strong>启动器更新</strong><small>{launcherUpdateSummary}</small></span>
        </button>
        <button className="maintenance-danger" onClick={() => setWorkspacePanel("uninstall")} type="button">
          <Trash2 size={17} />
          <span><strong>卸载助手</strong><small>保留登录和项目数据</small></span>
        </button>
      </section>

      <section className="project-support" aria-label="支持项目">
        <Star size={17} aria-hidden="true" />
        <div className="settings-copy">
          <strong>支持项目</strong>
          <span>用得顺手的话，欢迎留一颗 Star。</span>
        </div>
        <button className="button subtle" onClick={() => void openProjectRepository()} type="button">
          去 GitHub 点 Star <ExternalLink size={15} aria-hidden="true" />
        </button>
      </section>
      {projectLinkError ? <StatusMessage tone="error">{projectLinkError}</StatusMessage> : null}
    </section>
  );
}

function ShortcutSetting({
  busy,
  description,
  exists,
  feedback,
  intent,
  loaded,
  onSet,
  taken = false,
  title
}: {
  busy: boolean;
  description: string;
  exists: boolean;
  feedback: Feedback | null;
  intent: boolean | null;
  loaded: boolean;
  onSet: (enabled: boolean) => Promise<void>;
  /** The entry belongs to another installation and is left alone. */
  taken?: boolean;
  title: string;
}) {
  return (
    <section className="settings-section shortcut-setting">
      <div className="settings-copy">
        <strong>{title}</strong>
        <span>{description}</span>
        {feedback ? (
          <StatusMessage className="shortcut-feedback" tone={feedback.tone}>
            {feedback.message}
          </StatusMessage>
        ) : null}
      </div>
      <div className="shortcut-actions">
        {taken ? (
          <span className="taken-state">另一套安装在用</span>
        ) : exists ? (
          <>
            <button
              aria-label={`修复${title}`}
              className="button secondary"
              disabled={busy}
              onClick={() => void onSet(true)}
              type="button"
            >
              {intent === true ? (
                <LoaderCircle className="spin" size={15} />
              ) : (
                <MonitorUp size={15} />
              )}
              修复
            </button>
            <button
              aria-label={`移除${title}`}
              className="button subtle"
              disabled={busy}
              onClick={() => void onSet(false)}
              type="button"
            >
              {intent === false ? (
                <LoaderCircle className="spin" size={15} />
              ) : (
                <Trash2 size={15} />
              )}
              移除
            </button>
          </>
        ) : (
          <button
            aria-label={`创建${title}`}
            className="button secondary"
            disabled={busy || !loaded}
            onClick={() => void onSet(true)}
            type="button"
          >
            {intent === true ? (
              <LoaderCircle className="spin" size={15} />
            ) : (
              <MonitorUp size={15} />
            )}
            创建
          </button>
        )}
      </div>
    </section>
  );
}

function UninstallPanel({ controller }: { controller: ReadyAppController }) {
  const {
    setWorkspacePanel,
    startUninstall,
    uninstallConfirmation,
    uninstallEvent,
    uninstallMessage,
    uninstallProgress,
    uninstallState,
    uninstallStatus
  } = controller;

  if (uninstallState !== "idle" || uninstallEvent) {
    if (uninstallEvent?.kind === "done" || uninstallEvent?.kind === "error") {
      return (
        <ResultState
          error={uninstallEvent.kind === "error"}
          message={uninstallEvent.message ?? uninstallEvent.detail}
          title={uninstallEvent.title}
        />
      );
    }
    return (
      <ProgressScreen
        detail={uninstallEvent?.detail}
        indeterminate={uninstallProgress === null}
        progress={uninstallProgress}
        title={uninstallEvent?.title ?? "正在卸载"}
      />
    );
  }

  const ready = uninstallStatus.kind === "ready";

  return (
    <section className="console-view maintenance-view launcher-view">
      <button className="back-button" onClick={() => setWorkspacePanel("settings")} type="button"><ArrowLeft size={15} />返回设置</button>
      <section aria-label="卸载确认" className={`launcher-card uninstall-card ${ready ? "danger" : "error"}`}>
        <span aria-hidden="true" className="launcher-card-icon">
          {ready ? <Trash2 size={20} /> : <CircleAlert size={20} />}
        </span>
        <div className="launcher-card-copy">
          <h2>{uninstallConfirmation.title}</h2>
          <p>{uninstallStatus.message}</p>
        </div>
        <div className="uninstall-grid">
          <div><strong>将删除</strong>{uninstallConfirmation.deleteItems.map((item) => <span key={item}>{item}</span>)}</div>
          <div><strong>将保留</strong>{uninstallConfirmation.preserveItems.map((item) => <span key={item}>{item}</span>)}</div>
        </div>
        <div className="launcher-card-actions uninstall-card-actions">
          <button className="button danger" disabled={!ready} onClick={startUninstall} type="button">
            <Trash2 size={15} />确认卸载
          </button>
        </div>
      </section>
      {uninstallMessage ? <StatusMessage tone="error">{uninstallMessage}</StatusMessage> : null}
    </section>
  );
}

function LauncherUpdatePanel({ controller }: { controller: ReadyAppController }) {
  const {
    applyLauncherUpdateAction,
    launcherUpdateEvent,
    launcherUpdateMessage,
    launcherUpdateProgress,
    launcherUpdateState,
    launcherUpdateStatus,
    setWorkspacePanel,
    startLauncherUpdate
  } = controller;

  if (launcherUpdateState !== "idle" || launcherUpdateEvent) {
    if (launcherUpdateEvent?.kind === "done") {
      return <LauncherUpdateDone controller={controller} event={launcherUpdateEvent} />;
    }
    if (launcherUpdateEvent?.kind === "error") {
      return <LauncherUpdateFailed event={launcherUpdateEvent} onBack={() => setWorkspacePanel("settings")} />;
    }
    return (
      <ProgressScreen
        detail={launcherUpdateEvent?.detail}
        indeterminate={launcherUpdateProgress === null}
        progress={launcherUpdateProgress}
        title={launcherUpdateEvent?.title ?? "正在自更新"}
      />
    );
  }

  const checking = controller.manualLauncherChecking;
  const deferActions = launcherDeferActionOrder.filter((action) =>
    launcherUpdateStatus.actions.includes(action)
  );
  const showRelease =
    !checking &&
    Boolean(launcherUpdateStatus.releaseUrl) &&
    launcherUpdateStatus.actions.includes("viewRelease");

  return (
    <section className="console-view maintenance-view launcher-view">
      <button className="back-button" onClick={() => setWorkspacePanel("settings")} type="button"><ArrowLeft size={15} />返回设置</button>
      <section
        aria-label="启动器版本状态"
        className={`launcher-card ${checking ? "checking" : launcherUpdateStatus.kind}`}
      >
        <span aria-hidden="true" className="launcher-card-icon">
          <LauncherStatusIcon checking={checking} kind={launcherUpdateStatus.kind} />
        </span>
        <div className="launcher-card-copy">
          <h2 aria-live="polite">{checking ? "正在检查更新…" : launcherUpdateStatus.title}</h2>
          {checking ? <CheckProgress /> : <p>{launcherVersionLine(launcherUpdateStatus)}</p>}
        </div>
        <div className="launcher-card-actions">
          {showRelease && launcherUpdateStatus.releaseUrl ? (
            <a className="button subtle" href={launcherUpdateStatus.releaseUrl} rel="noreferrer" target="_blank">
              <ExternalLink size={15} />查看发布页
            </a>
          ) : null}
          <button className="button secondary" disabled={checking || !controller.launcherUpdateCheckReady} onClick={() => void controller.checkLauncherNow()} type="button">
            <RefreshCw size={15} />{checking ? "正在检查…" : "检查更新"}
          </button>
          {!checking && launcherUpdateStatus.actions.includes("updateNow") ? (
            <button className="button primary" onClick={startLauncherUpdate} type="button"><Download size={15} />应用更新</button>
          ) : null}
        </div>
      </section>
      {!checking && deferActions.length > 0 ? (
        <DeferActions actions={deferActions} labels={launcherUpdateActionLabels} onSelect={applyLauncherUpdateAction} />
      ) : null}
      {!checking && launcherUpdateStatus.kind === "error" ? (
        <StatusMessage tone="error">{launcherUpdateStatus.message}</StatusMessage>
      ) : null}
      {launcherUpdateMessage ? <StatusMessage>{launcherUpdateMessage}</StatusMessage> : null}
    </section>
  );
}

function LauncherUpdateDone({
  controller,
  event
}: {
  controller: ReadyAppController;
  event: LauncherUpdateEvent;
}) {
  const [restarting, setRestarting] = useState(false);
  const [restartError, setRestartError] = useState<string | null>(null);

  const restart = async () => {
    setRestarting(true);
    setRestartError(null);
    try {
      await controller.bridge.restartLauncher();
    } catch (cause) {
      setRestartError(errorMessage(cause, "重启失败，请手动关闭后重新打开助手"));
      setRestarting(false);
    }
  };

  return (
    <section className="console-view maintenance-view launcher-view">
      <button className="back-button" onClick={() => controller.setWorkspacePanel("settings")} type="button"><ArrowLeft size={15} />返回设置</button>
      <section aria-label="启动器更新结果" className="launcher-card upToDate">
        <span aria-hidden="true" className="launcher-card-icon"><CheckCircle2 size={20} /></span>
        <div className="launcher-card-copy">
          <h2>{event.title}</h2>
          <p>{event.detail}</p>
        </div>
        <div className="launcher-card-actions">
          <button className="button secondary" disabled={restarting} onClick={() => controller.setWorkspacePanel("settings")} type="button">
            稍后重启
          </button>
          <button className="button primary" disabled={restarting} onClick={() => void restart()} type="button">
            {restarting ? <LoaderCircle className="spin" size={15} /> : <RefreshCw size={15} />}
            {restarting ? "正在重启" : "立即重启"}
          </button>
        </div>
      </section>
      {restartError ? <StatusMessage tone="error">{restartError}</StatusMessage> : null}
    </section>
  );
}

function LauncherUpdateFailed({
  event,
  onBack
}: {
  event: LauncherUpdateEvent;
  onBack: () => void;
}) {
  const [copyState, setCopyState] = useState<"idle" | "copied" | "failed">("idle");
  const summary = event.message ?? event.detail;
  const rawDetail = event.detail && event.detail !== summary ? event.detail : null;

  const copyDetail = async () => {
    try {
      await navigator.clipboard.writeText([event.title, summary, rawDetail].filter(Boolean).join("\n"));
      setCopyState("copied");
    } catch {
      setCopyState("failed");
    }
  };

  return (
    <section className="console-view maintenance-view launcher-view">
      <button className="back-button" onClick={onBack} type="button"><ArrowLeft size={15} />返回设置</button>
      <section aria-label="启动器更新结果" className="launcher-card error">
        <span aria-hidden="true" className="launcher-card-icon"><CircleAlert size={20} /></span>
        <div className="launcher-card-copy">
          <h2>{event.title}</h2>
          <p>{summary}</p>
        </div>
        <div className="launcher-card-actions">
          {rawDetail ? (
            <button className="button secondary" onClick={() => void copyDetail()} type="button">
              <Copy size={15} />复制错误详情
            </button>
          ) : null}
        </div>
      </section>
      {copyState === "copied" ? <StatusMessage tone="success">已复制，可粘贴到反馈中</StatusMessage> : null}
      {copyState === "failed" ? <StatusMessage tone="error">复制失败，请截图反馈</StatusMessage> : null}
    </section>
  );
}

function LauncherStatusIcon({
  checking,
  kind
}: {
  checking: boolean;
  kind: LauncherUpdateStatus["kind"];
}) {
  if (checking) return <LoaderCircle className="spin" size={20} />;
  if (kind === "upToDate") return <CheckCircle2 size={20} />;
  if (kind === "available") return <Rocket size={20} />;
  if (kind === "error") return <CircleAlert size={20} />;
  return <Info size={20} />;
}

// Status.message repeats the versions in prose; the card shows them as a compact
// comparison and falls back to the message when versions are unknown.
function launcherVersionLine(status: LauncherUpdateStatus) {
  const { currentVersion, latestVersion } = status;
  if (status.kind === "available" && currentVersion && latestVersion) {
    return `当前 v${currentVersion} → 最新 v${latestVersion}`;
  }
  if (status.kind === "upToDate" && currentVersion) {
    return `当前 v${currentVersion}`;
  }
  if (status.kind === "error") {
    return currentVersion ? `当前 v${currentVersion}` : "无法确认最新版本";
  }
  return status.message;
}

function CheckProgress() {
  return <div className="progress-track progress-indeterminate update-check-progress" role="progressbar" aria-label="正在检查更新"><div /></div>;
}

function NavButton({
  active,
  alert = false,
  icon,
  label,
  onClick
}: {
  active: boolean;
  alert?: boolean;
  icon: React.ReactNode;
  label: string;
  onClick: () => void;
}) {
  return (
    <button aria-current={active ? "page" : undefined} onClick={onClick} title={label} type="button">
      {icon}
      <span>{label}</span>
      {alert ? <span aria-hidden="true" className="nav-alert-dot" title="有可用的启动器更新" /> : null}
    </button>
  );
}

function formatLauncherUpdateSummary(status: LauncherUpdateStatus, checkReady: boolean) {
  if (!checkReady) {
    return "正在后台检查更新";
  }
  if (status.kind === "available") {
    return status.latestVersion ? `发现 v${status.latestVersion}，点击更新` : "发现新版本，点击更新";
  }
  if (status.kind === "upToDate") {
    return status.currentVersion ? `已是最新版本 v${status.currentVersion}` : "已是最新版本";
  }
  if (status.kind === "error") {
    return "检查失败，点击查看";
  }
  return status.message;
}

function Metric({
  icon,
  label,
  title,
  value
}: {
  icon: React.ReactNode;
  label: string;
  title?: string;
  value: string;
}) {
  return <div className="metric-item" title={title}>{icon}<span>{label}<strong>{value}</strong></span></div>;
}

function ConfirmDialog({
  busy = false,
  confirmLabel,
  danger = false,
  description,
  icon,
  onCancel,
  onConfirm,
  title
}: {
  busy?: boolean;
  confirmLabel?: string;
  danger?: boolean;
  description: string;
  icon: React.ReactNode;
  onCancel: () => void;
  onConfirm?: () => void;
  title: string;
}) {
  const titleId = useId();
  const descriptionId = useId();
  const dialogRef = useRef<HTMLElement>(null);
  const cancelRef = useRef<HTMLButtonElement>(null);

  // Focus starts on cancel so a stray Enter never confirms a destructive action.
  useEffect(() => {
    cancelRef.current?.focus();
  }, []);

  const handleKeyDown = (event: React.KeyboardEvent<HTMLElement>) => {
    if (event.key === "Escape") {
      event.preventDefault();
      if (!busy) onCancel();
      return;
    }
    if (event.key !== "Tab" || !dialogRef.current) return;
    const focusable = Array.from(
      dialogRef.current.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")
    );
    if (focusable.length === 0) return;
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  };

  return (
    <div className="modal-backdrop">
      <section
        aria-busy={busy}
        aria-describedby={descriptionId}
        aria-labelledby={titleId}
        aria-modal="true"
        className="confirm-dialog"
        onKeyDown={handleKeyDown}
        ref={dialogRef}
        role="dialog"
      >
        <button aria-label="关闭" className="modal-close" disabled={busy} onClick={onCancel} type="button"><X size={17} /></button>
        <div className={danger ? "dialog-icon danger" : "dialog-icon"}>{icon}</div>
        <h2 id={titleId}>{title}</h2>
        <p id={descriptionId}>{description}</p>
        <div className="dialog-actions">
          <button className="button secondary" disabled={busy} onClick={onCancel} ref={cancelRef} type="button">取消</button>
          {onConfirm ? (
            <button className={danger ? "button danger" : "button primary"} disabled={busy} onClick={onConfirm} type="button">
              {busy ? <LoaderCircle className="spin" size={15} /> : null}
              {confirmLabel}
            </button>
          ) : null}
        </div>
      </section>
    </div>
  );
}

/** Name the app a switch will start by its source, so a portable and an
 * official copy with the same version number cannot be confused. */
function switchTargetLabel(official: boolean, version: string | null) {
  if (official) return version ? `官方版 ${version}` : "官方版";
  return version ? `便携版 ${version}` : "最新便携版";
}

function ResultState({
  error,
  message,
  onBack,
  title
}: {
  error: boolean;
  message: string;
  onBack?: () => void;
  title: string;
}) {
  return (
    <section className="result-state">
      {error ? <CircleAlert size={28} /> : <CheckCircle2 size={28} />}
      <h2>{title}</h2>
      <p>{message}</p>
      {onBack ? <button className="button secondary" onClick={onBack} type="button"><ArrowLeft size={15} />返回设置</button> : null}
    </section>
  );
}

function formatBytes(bytes: number) {
  if (!bytes) {
    return "0 B";
  }
  const units = ["B", "KB", "MB", "GB"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  return `${(bytes / 1024 ** index).toFixed(index >= 3 ? 2 : 1)} ${units[index]}`;
}

function formatDate(unix: number) {
  if (!unix) {
    return "未知时间";
  }
  return new Intl.DateTimeFormat("zh-CN", { month: "2-digit", day: "2-digit" }).format(
    new Date(unix * 1000)
  );
}

function clamp(value: number, min: number, max: number) {
  if (!Number.isFinite(value)) {
    return min;
  }
  return Math.min(max, Math.max(min, Math.round(value)));
}

function errorMessage(cause: unknown, fallback: string) {
  return cause instanceof Error ? cause.message : typeof cause === "string" && cause.trim() ? cause : fallback;
}
