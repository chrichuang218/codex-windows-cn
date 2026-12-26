import { useCallback, useEffect, useRef, useState } from "react";
import type {
  AppBridge,
  OfficialInstallMethod,
  OfficialInstallProgress,
  OfficialInstallResult,
  OfficialPackageEvent,
  OfficialPackageSource
} from "../../bridge";

const POLL_INTERVAL_MS = 700;

function errorMessage(cause: unknown, fallback: string) {
  return cause instanceof Error ? cause.message : typeof cause === "string" && cause.trim() ? cause : fallback;
}

function startingEvent(): OfficialPackageEvent {
  return {
    kind: "working",
    phase: "checking",
    message: "正在读取 Windows 中的版本",
    done: null,
    total: null,
    package: null,
    registeredVersion: null,
    appInstaller: false,
    canElevate: false,
    rejection: null
  };
}

/**
 * How this computer installs a verified package: the administrator helper
 * where elevating keeps the account, since only it can release what is in
 * use and give it back; otherwise App Installer. `null` leaves it to IT.
 */
export function officialInstallMethod(event: OfficialPackageEvent): OfficialInstallMethod | null {
  if (event.canElevate) return "elevated";
  return event.appInstaller ? "appInstaller" : null;
}

/**
 * Download/verify job for the official package. Backend events drive the
 * state; polling while a job runs covers events lost on the way. Installing
 * only hands the verified file to Windows: the caller confirms the result
 * from the registration.
 *
 * `root` is the folder chosen in the wizard (`null` for an installed
 * assistant, which uses its own folder). Another folder starts from a clean
 * state, so a package kept in the previous one is never shown or installed.
 */
export function useOfficialPackage(bridge: AppBridge, enabled: boolean, root: string | null) {
  const [event, setEvent] = useState<OfficialPackageEvent | null>(null);
  const [installing, setInstalling] = useState<OfficialInstallMethod | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** The file dialog is open; a second click must not open another one. */
  const [picking, setPicking] = useState(false);
  /**
   * Cancel was asked for. The running step (for example Windows' signature
   * check) cannot always stop at once; the job reports "cancelled" itself.
   */
  const [cancelling, setCancelling] = useState(false);
  /**
   * The administrator install while it runs. Null at first: Windows still
   * asks for permission.
   */
  const [installProgress, setInstallProgress] = useState<OfficialInstallProgress | null>(null);
  /** A cancel came after the switch had begun: the update goes on. */
  const [cancelTooLate, setCancelTooLate] = useState(false);
  /** The user chose not to wait for ChatGPT's work or its question. */
  const [interrupting, setInterrupting] = useState(false);

  const currentRoot = useRef(root);
  currentRoot.current = root;

  useEffect(() => bridge.onOfficialPackageEvent(setEvent), [bridge]);

  const refresh = useCallback(async () => {
    try {
      const next = await bridge.getOfficialPackageStatus(root);
      // An answer about a folder the user has since left is dropped.
      if (currentRoot.current === root) setEvent(next);
    } catch {
      // Status is advisory; the next action reports real errors.
    }
  }, [bridge, root]);

  useEffect(() => {
    setEvent(null);
    setError(null);
    if (enabled) void refresh();
  }, [enabled, refresh]);

  const working = event?.kind === "working";
  useEffect(() => {
    if (!working) setCancelling(false);
  }, [working]);
  useEffect(() => {
    if (!working) return;
    const timer = window.setInterval(() => {
      void bridge
        .getOfficialPackageStatus(root)
        .then((next) => {
          if (next) setEvent(next);
        })
        .catch(() => {});
    }, POLL_INTERVAL_MS);
    return () => window.clearInterval(timer);
  }, [bridge, root, working]);

  // The install call returns only when the helper ends; its progress is
  // polled from the backend meanwhile.
  const elevating = installing === "elevated";
  useEffect(() => {
    if (!elevating) {
      setInstallProgress(null);
      setCancelTooLate(false);
      setInterrupting(false);
      return;
    }
    let active = true;
    const read = () => {
      void bridge
        .getOfficialInstallProgress()
        .then((next) => {
          // Null after a step only means that the helper just ended.
          if (active && next) setInstallProgress(next);
        })
        .catch(() => {});
    };
    read();
    const timer = window.setInterval(read, POLL_INTERVAL_MS);
    return () => {
      active = false;
      window.clearInterval(timer);
    };
  }, [bridge, elevating]);

  /**
   * Cancel the administrator install. Only the answer tells whether it was in
   * time: the switch can begin in the moment of the click.
   */
  const cancelInstall = async () => {
    const update = (next: Partial<OfficialInstallProgress>) =>
      setInstallProgress((current) => (current ? { ...current, ...next } : current));
    update({ cancelling: true });
    try {
      const inTime = await bridge.cancelOfficialInstall();
      if (!inTime) update({ cancelling: false, cancellable: false });
      setCancelTooLate(!inTime);
    } catch (cause) {
      update({ cancelling: false });
      setError(errorMessage(cause, "无法取消"));
    }
  };

  /** End ChatGPT now although it works on something or asks something. */
  const interruptApp = async () => {
    setInterrupting(true);
    try {
      if (!(await bridge.interruptOfficialApp())) setInterrupting(false);
    } catch (cause) {
      setInterrupting(false);
      setError(errorMessage(cause, "无法结束应用"));
    }
  };

  /** False when the job could not start; the reason is in `error`. */
  const start = async (source: OfficialPackageSource) => {
    setError(null);
    setEvent(startingEvent());
    try {
      await bridge.startOfficialPackage(source, root);
      return true;
    } catch (cause) {
      setEvent(null);
      setError(errorMessage(cause, "无法开始处理安装包"));
      return false;
    }
  };

  const download = () => start({ kind: "download" });

  // Works without any update check: the file is judged by its own content,
  // signature and version against the registration. Closing the dialog
  // without a file changes nothing.
  const pickLocal = async () => {
    if (picking || working) return;
    setError(null);
    setPicking(true);
    let path: string | null = null;
    try {
      path = await bridge.pickLocalMsix();
    } catch (cause) {
      setError(errorMessage(cause, "无法打开文件选择窗口"));
    } finally {
      setPicking(false);
    }
    if (path) await start({ kind: "localFile", path });
  };

  const cancel = async () => {
    setCancelling(true);
    try {
      if (!(await bridge.cancelOfficialPackage())) setCancelling(false);
    } catch (cause) {
      setCancelling(false);
      setError(errorMessage(cause, "取消失败"));
    }
  };

  const install = async (method: OfficialInstallMethod): Promise<OfficialInstallResult | null> => {
    setInstalling(method);
    setError(null);
    try {
      const result = await bridge.installOfficialPackage(method, root);
      if (result.kind === "rejected" || result.kind === "alreadyCurrent") void refresh();
      return result;
    } catch (cause) {
      setError(errorMessage(cause, "无法开始安装"));
      return null;
    } finally {
      setInstalling(null);
    }
  };

  const openFolder = async () => {
    try {
      await bridge.openOfficialPackageFolder(root);
    } catch (cause) {
      setError(errorMessage(cause, "无法打开安装包所在文件夹"));
    }
  };

  /**
   * After Windows reports the new version: drop the finished package. Only
   * the assistant's own files go; reading the status never deletes anything.
   */
  const finish = useCallback(() => {
    void bridge
      .forgetInstalledOfficialPackages(root)
      .catch(() => {})
      .then(refresh);
  }, [bridge, refresh, root]);

  return {
    cancel,
    cancelInstall,
    cancelling,
    cancelTooLate,
    download,
    error,
    event,
    finish,
    install,
    installing,
    installProgress,
    interruptApp,
    interrupting,
    openFolder,
    picking,
    pickLocal,
    refresh
  };
}

export type OfficialPackageState = ReturnType<typeof useOfficialPackage>;
