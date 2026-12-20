import { Download, FileUp, FolderOpen, LoaderCircle, RefreshCw, ShieldCheck, UserCog, X } from "lucide-react";
import type { OfficialPackageEvent, OfficialPackagePhase } from "../../bridge";
import type { ReadyAppController } from "../../useAppController";
import { StatusMessage } from "../../components/StatusMessage";

const phaseTitles: Record<OfficialPackagePhase, string> = {
  checking: "正在读取 Windows 中的版本",
  resolving: "正在向微软官方服务器查询",
  downloading: "正在下载官方安装包",
  copying: "正在复制所选安装包",
  verifying: "正在校验签名和安装包内容",
  saving: "校验通过，正在保存安装包"
};

/** All bytes arrived; the download step ends once they are written to disk. */
const DOWNLOAD_WRITING = "下载完成，正在写入磁盘";

export function formatBytes(bytes: number) {
  if (bytes >= 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024 / 1024).toFixed(1)} GB`;
  if (bytes >= 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(0)} MB`;
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

function progressPercent(event: OfficialPackageEvent) {
  if (event.done === null || !event.total) return null;
  return Math.min(100, Math.round((event.done / event.total) * 100));
}

/**
 * Official package flow in one place: download or pick a file, verified
 * result, hand-over to Windows and the ways out (administrator install, IT,
 * Microsoft Store). `target` is the update version when one is offered.
 * Without `offerDownload` (installed, no update known: offline, the check
 * failed or found nothing newer) only a local file can be picked.
 */
export function OfficialPackageCard({
  controller,
  offerDownload = true,
  target
}: {
  controller: ReadyAppController;
  offerDownload?: boolean;
  target: string | null;
}) {
  const { installVisit, officialBusy, officialPackage: pkg, runtime } = controller;
  const { event } = pkg;
  const updating = Boolean(runtime.official);
  const productName = runtime.official?.productName ?? "ChatGPT";

  if (event?.kind === "working") {
    const percent = progressPercent(event);
    const phase = event.phase ?? "checking";
    const title = phase === "downloading" && percent === 100 ? DOWNLOAD_WRITING : phaseTitles[phase];
    return (
      <div className="package-card" aria-busy="true">
        <div className="package-head">
          <LoaderCircle className="spin" size={16} aria-hidden="true" />
          <strong>{title}</strong>
          {event.done !== null ? (
            <span className="package-bytes">
              {formatBytes(event.done)}
              {event.total ? ` / ${formatBytes(event.total)}` : ""}
            </span>
          ) : null}
        </div>
        <div
          aria-label={title}
          aria-valuemax={100}
          aria-valuemin={0}
          aria-valuenow={percent ?? undefined}
          className={percent === null ? "progress-track progress-indeterminate" : "progress-track"}
          role="progressbar"
        >
          <div style={{ width: `${percent ?? 36}%` }} />
        </div>
        <div className="package-actions">
          <button
            className="button secondary"
            disabled={pkg.cancelling}
            onClick={() => void pkg.cancel()}
            type="button"
          >
            {pkg.cancelling ? <LoaderCircle className="spin" size={15} /> : <X size={15} />}
            {pkg.cancelling ? "正在取消…" : "取消"}
          </button>
        </div>
        {pkg.cancelling ? (
          <p className="package-note" role="status">
            {phase === "verifying"
              ? "正在等待 Windows 完成当前校验，结束后停止，不保留未完成的文件。"
              : phase === "saving"
                ? "正在等待保存完成，结束后停止并删除这次保存的文件。"
                : "当前步骤结束后停止，不保留未完成的文件。"}
          </p>
        ) : null}
      </div>
    );
  }

  const ready = event?.kind === "ready" ? event.package : null;
  if (ready && event) {
    const waiting = installVisit !== null && installVisit.via !== "store";
    const busy = officialBusy || pkg.installing !== null;
    const offerElevated = event.canElevate && (!event.appInstaller || pkg.attempted);
    const primaryLabel = updating ? `更新到 ${ready.version}` : `安装 ${productName}`;
    return (
      <div className="package-card">
        <div className="package-summary">
          <ShieldCheck aria-hidden="true" size={18} />
          <div className="package-summary-copy">
            <strong>已校验 {productName} {ready.version}</strong>
            <span>
              微软签名 · OpenAI.Codex · {ready.architecture} · {formatBytes(ready.size)}
              {ready.revocationChecked ? "" : " · 未能联网检查证书吊销"}
            </span>
          </div>
        </div>
        {waiting ? (
          <p className="package-note" role="status">
            {installVisit?.via === "elevated"
              ? "管理员安装已结束。以 Windows 中的实际版本为准，没有变化就不算安装成功。"
              : "请在 Windows 安装窗口中确认。完成后回到这里，助手会读取 Windows 中的实际版本；没有变化就不算安装成功。"}
          </p>
        ) : null}
        <div className="package-actions">
          {waiting ? (
            <button
              className="button primary"
              disabled={busy}
              onClick={() => void controller.confirmOfficialInstall()}
              type="button"
            >
              {officialBusy ? <LoaderCircle className="spin" size={15} /> : <RefreshCw size={15} />}
              重新检测
            </button>
          ) : event.appInstaller ? (
            <button
              className="button primary"
              disabled={busy}
              onClick={() => void controller.installOfficialPackage("appInstaller")}
              type="button"
            >
              {pkg.installing === "appInstaller" ? <LoaderCircle className="spin" size={15} /> : <Download size={15} />}
              {primaryLabel}
            </button>
          ) : null}
          {waiting && event.appInstaller ? (
            <button
              className="button secondary"
              disabled={busy}
              onClick={() => void controller.installOfficialPackage("appInstaller")}
              type="button"
            >
              重新打开安装窗口
            </button>
          ) : null}
          {offerElevated ? (
            <button
              className={event.appInstaller ? "button secondary" : "button primary"}
              disabled={busy}
              onClick={() => void controller.installOfficialPackage("elevated")}
              type="button"
            >
              {pkg.installing === "elevated" ? <LoaderCircle className="spin" size={15} /> : <UserCog size={15} />}
              以管理员身份安装
            </button>
          ) : null}
          <button className="button secondary" onClick={() => void pkg.openFolder()} type="button">
            <FolderOpen size={15} />
            打开文件位置
          </button>
        </div>
        <p className="fine-print package-note">
          {!event.appInstaller && !event.canElevate
            ? "这台电脑无法直接安装。可打开文件位置，把安装包和同名 .verified.json 校验记录交给 IT。"
            : updating
              ? "Windows 会显示发布者和版本，确认后原地更新，登录和任务数据保留。安装前请完全退出 ChatGPT。"
              : "Windows 会显示发布者和版本，确认后安装。也可以打开文件位置交给 IT 安装。"}
        </p>
        {pkg.error ? <StatusMessage tone="error">{pkg.error}</StatusMessage> : null}
      </div>
    );
  }

  const finished = event && event.kind !== "ready" ? event : null;
  const idleBusy = officialBusy || pkg.picking;
  // In the wizard nothing is downloaded or copied until the folder passed its check.
  const noFolder = !controller.officialRootReady;
  return (
    <div className="package-card">
      <div className="package-actions">
        {offerDownload ? (
          <button className="button primary" disabled={idleBusy || noFolder} onClick={() => void pkg.download()} type="button">
            <Download size={15} />
            {updating ? `下载更新${target ? ` ${target}` : ""}` : "下载官方安装包"}
          </button>
        ) : null}
        <button
          className={offerDownload ? "button secondary" : "button primary"}
          disabled={idleBusy || noFolder}
          onClick={() => void pkg.pickLocal()}
          type="button"
        >
          {pkg.picking ? <LoaderCircle className="spin" size={15} /> : <FileUp size={15} />}
          使用本地安装包
        </button>
        {offerDownload ? (
          <button
            className="button subtle"
            disabled={idleBusy}
            onClick={() => void controller.openOfficialStore(target)}
            type="button"
          >
            改用 Microsoft Store
          </button>
        ) : null}
      </div>
      <p className="fine-print package-note">
        {offerDownload
          ? "从微软官方服务器下载原始安装包，或选择 IT 提供的安装包；校验微软签名后交给 Windows 安装，不需要打开商店。"
          : `选择 IT 提供的 .msix 或 .msixbundle，不需要联网查询更新。校验微软签名、产品和架构，且版本高于当前 ${runtime.official?.version ?? ""} 才能交给 Windows 安装；原文件不会改动。`}
      </p>
      {finished ? (
        <StatusMessage tone={finished.kind === "failed" ? "error" : finished.kind === "notNeeded" ? "success" : "info"}>
          {finished.message}
        </StatusMessage>
      ) : null}
      {pkg.error ? <StatusMessage tone="error">{pkg.error}</StatusMessage> : null}
    </div>
  );
}
