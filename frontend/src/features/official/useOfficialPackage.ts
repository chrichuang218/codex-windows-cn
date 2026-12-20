import { useCallback, useEffect, useRef, useState } from "react";
import type {
  AppBridge,
  OfficialInstallMethod,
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
  /** Windows got the file at least once; offer the other ways after that. */
  const [attempted, setAttempted] = useState(false);
  /** The file dialog is open; a second click must not open another one. */
  const [picking, setPicking] = useState(false);
  /**
   * Cancel was asked for. The running step (for example Windows' signature
   * check) cannot always stop at once; the job reports "cancelled" itself.
   */
  const [cancelling, setCancelling] = useState(false);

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
    setAttempted(false);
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

  const start = async (source: OfficialPackageSource) => {
    setError(null);
    setEvent(startingEvent());
    try {
      await bridge.startOfficialPackage(source, root);
    } catch (cause) {
      setEvent(null);
      setError(errorMessage(cause, "无法开始处理安装包"));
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
      if (result.kind === "handedOver" || result.kind === "blocked") setAttempted(true);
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
    setAttempted(false);
    void bridge
      .forgetInstalledOfficialPackages(root)
      .catch(() => {})
      .then(refresh);
  }, [bridge, refresh, root]);

  return {
    attempted,
    cancel,
    cancelling,
    download,
    error,
    event,
    finish,
    install,
    installing,
    openFolder,
    picking,
    pickLocal,
    refresh
  };
}

export type OfficialPackageState = ReturnType<typeof useOfficialPackage>;
