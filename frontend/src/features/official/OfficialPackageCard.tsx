import { Download, FolderOpen, LoaderCircle, RefreshCw, X } from "lucide-react";
import type { ReactNode } from "react";
import { compareDottedVersion, updateActionLabels } from "../../appModel";
import type {
  OfficialInstallProgress,
  OfficialPackageEvent,
  OfficialPackagePhase,
  UpdateAction
} from "../../bridge";
import { MoreMenu, type MoreMenuItem } from "../../components/MoreMenu";
import { StatusMessage } from "../../components/StatusMessage";
import type { ReadyAppController } from "../../useAppController";
import { officialInstallMethod } from "./useOfficialPackage";

const phaseTitles: Record<OfficialPackagePhase, string> = {
  checking: "正在读取 Windows 中的版本",
  resolving: "正在向微软官方服务器查询",
  downloading: "正在下载",
  copying: "正在复制所选安装包",
  verifying: "正在校验微软签名",
  saving: "校验通过，正在保存"
};

/** All bytes arrived; the download step ends once they are written to disk. */
const DOWNLOAD_WRITING = "下载完成，正在写入磁盘";

/** Reminders worth a menu entry; how often to check is a setting. */
const reminderActions: Exclude<UpdateAction, "updateNow">[] = ["snoozeSevenDays", "skipThisVersion"];

function formatBytes(bytes: number) {
  if (bytes >= 1024 * 1024 * 1024) return `${(bytes / 1024 / 1024 / 1024).toFixed(1)} GB`;
  if (bytes >= 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(0)} MB`;
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

function progressPercent(event: OfficialPackageEvent) {
  if (event.done === null || !event.total) return null;
  return Math.min(100, Math.round((event.done / event.total) * 100));
}

/**
 * Installing and updating the official app in one place: a title that says
 * where it stands, one main button, and everything else behind "其他方式".
 */
export function OfficialPackageCard({ controller }: { controller: ReadyAppController }) {
  const { officialAttention, officialFeedback, officialPackage: pkg, runtime } = controller;
  const { event } = pkg;
  const productName = runtime.official?.productName ?? "ChatGPT";
  const outcome =
    event?.kind === "failed" || event?.kind === "cancelled" || event?.kind === "notNeeded" ? event : null;
  return (
    <section
      aria-label={runtime.official ? `${productName} 更新` : `${productName} 安装`}
      className="official-update"
    >
      <CardBody controller={controller} productName={productName} />
      {officialFeedback ? (
        <StatusMessage tone={officialFeedback.tone}>{officialFeedback.message}</StatusMessage>
      ) : outcome ? (
        <StatusMessage
          tone={outcome.kind === "failed" ? "error" : outcome.kind === "notNeeded" ? "success" : "info"}
        >
          {outcome.message}
        </StatusMessage>
      ) : null}
      {officialAttention.map((text) => (
        <StatusMessage key={text} tone="error">
          {text}
        </StatusMessage>
      ))}
      {pkg.error ? <StatusMessage tone="error">{pkg.error}</StatusMessage> : null}
    </section>
  );
}

function CardBody({ controller, productName }: { controller: ReadyAppController; productName: string }) {
  const { installVisit, officialBusy, officialFlow, officialPackage: pkg } = controller;
  const { event } = pkg;

  if (pkg.installing === "elevated") {
    return <InstallingCard controller={controller} productName={productName} progress={pkg.installProgress} />;
  }
  if (pkg.installing === "appInstaller") {
    return <WorkingCard title="正在打开 Windows 安装窗口" />;
  }
  if (officialFlow?.stage === "installing") {
    return <WorkingCard title="正在确认 Windows 中的版本" />;
  }
  if (event?.kind === "working") {
    return <PreparingCard controller={controller} event={event} />;
  }
  if (installVisit) {
    const store = installVisit.via === "store";
    const items: MoreMenuItem[] = store
      ? []
      : [
          {
            label: "重新打开安装窗口",
            disabled: officialBusy,
            onSelect: () => void controller.installOfficialPackage("appInstaller")
          },
          { label: "打开安装包位置", onSelect: () => void pkg.openFolder() }
        ];
    return (
      <Card
        actions={
          <>
            <button
              className="button primary"
              disabled={officialBusy}
              onClick={() => void controller.confirmOfficialInstall()}
              type="button"
            >
              {officialBusy ? <LoaderCircle className="spin" size={15} /> : <RefreshCw size={15} />}
              重新检测
            </button>
            <MoreMenu items={items} label="其他方式" />
          </>
        }
        detail="完成后这里会自动更新。以 Windows 中的实际版本为准，没有变化就不算成功。"
        title={store ? "请在 Microsoft Store 中完成" : "请在 Windows 安装窗口中确认"}
      />
    );
  }
  if (controller.manualUpdateChecking) {
    return <WorkingCard label="正在检查更新" title="正在检查更新…" />;
  }
  return <IdleCard controller={controller} productName={productName} />;
}

/** Nothing under way: offer the update, or say that there is none. */
function IdleCard({ controller, productName }: { controller: ReadyAppController; productName: string }) {
  const { officialBusy, officialPackage: pkg, officialTarget, runtime, updateStatus } = controller;
  const installed = runtime.official;
  const event = pkg.event?.kind === "ready" ? pkg.event : null;
  const stored = event?.package?.version ?? null;
  const ready = stored && (!installed || compareDottedVersion(stored, installed.version) > 0) ? stored : null;
  const target = officialTarget && (!ready || compareDottedVersion(officialTarget, ready) > 0) ? officialTarget : ready;
  // The verified file is what would be installed, not something newer.
  const prepared = ready !== null && target === ready;
  const method = event && prepared ? officialInstallMethod(event) : null;
  const onlyForIt = prepared && method === null;
  const offered = !installed || target !== null;
  const busy = officialBusy || pkg.picking;
  // In the wizard nothing is downloaded or copied until the folder passed its check.
  const noFolder = !controller.officialRootReady;
  const running = Boolean(installed?.running);

  const items: MoreMenuItem[] = [];
  const add = (label: string, onSelect: () => void, disabled = false) => items.push({ label, disabled, onSelect });
  if (installed && offered) add("检查更新", () => void controller.checkUpdateNow());
  if (!installed) add("重新检测", () => void controller.confirmOfficialInstall(), officialBusy);
  add("使用本地安装包", () => void controller.pickOfficialPackage(), busy || noFolder);
  if (event && prepared && method === "elevated" && event.appInstaller) {
    add("用 Windows 安装窗口打开", () => void controller.installOfficialPackage("appInstaller"), busy);
  }
  if (prepared && !onlyForIt) add("打开安装包位置", () => void pkg.openFolder());
  if (offered) add("打开 Microsoft Store", () => void controller.openOfficialStore(officialTarget), officialBusy);
  if (officialTarget) {
    for (const action of reminderActions) {
      if (updateStatus.actions.includes(action)) {
        add(updateActionLabels[action], () => void controller.applyUpdateAction(action));
      }
    }
  }
  const more = <MoreMenu items={items} label="其他方式" />;

  if (onlyForIt) {
    return (
      <Card
        actions={
          <>
            <button className="button primary" onClick={() => void pkg.openFolder()} type="button">
              <FolderOpen size={15} />
              打开安装包位置
            </button>
            {more}
          </>
        }
        detail="这台电脑不能直接安装。请把安装包和同名 .verified.json 校验记录交给 IT。"
        title={`${ready} 已下载并校验`}
      />
    );
  }

  if (offered) {
    const title = !installed ? `安装 ${productName}` : prepared ? `新版 ${target} 已准备好` : `有新版 ${target}`;
    let detail: string;
    if (!installed) {
      detail = prepared
        ? `${ready} 已下载并通过微软签名校验。`
        : "从微软官方服务器下载，校验签名后安装，不需要打开商店。";
    } else if (running) {
      detail = `当前 ${installed.version}。更新时会自动退出并重新打开 ${productName}，浏览器扩展会断开几秒。有任务在进行时会等它完成。`;
    } else {
      detail = `当前 ${installed.version}。登录和任务数据会保留，浏览器扩展会断开几秒。`;
    }
    return (
      <Card
        actions={
          <>
            <button
              className="button primary"
              disabled={busy || noFolder}
              onClick={() => void controller.startOfficialUpdate()}
              type="button"
            >
              <Download size={15} />
              {!installed ? `安装 ${productName}` : running ? `更新并重启 ${productName}` : "立即更新"}
            </button>
            {more}
          </>
        }
        detail={detail}
        hint={installed ? `也可以在 ${productName} 左下角更新，这里会自动同步。` : undefined}
        title={title}
      />
    );
  }

  // "Available" without a target: updated elsewhere since the last check.
  const current = updateStatus.kind === "available";
  return (
    <Card
      actions={
        <>
          <button
            className="button secondary"
            disabled={busy}
            onClick={() => void controller.checkUpdateNow()}
            type="button"
          >
            <RefreshCw size={15} />
            检查更新
          </button>
          {more}
        </>
      }
      detail={current ? `当前版本 ${installed?.version}` : updateStatus.message}
      title={current ? `${productName} 已是最新版本` : updateStatus.title}
    />
  );
}

/** Downloading or copying, then verifying. Nothing is installed yet. */
function PreparingCard({ controller, event }: { controller: ReadyAppController; event: OfficialPackageEvent }) {
  const { officialPackage: pkg } = controller;
  const percent = progressPercent(event);
  const phase = event.phase ?? "checking";
  const title = phase === "downloading" && percent === 100 ? DOWNLOAD_WRITING : phaseTitles[phase];
  const cancelNote =
    phase === "verifying"
      ? "等 Windows 完成当前校验后停止，不保留未完成的文件。"
      : phase === "saving"
        ? "等保存完成后停止，并删除这次保存的文件。"
        : "当前步骤结束后停止，不保留未完成的文件。";
  return (
    <WorkingCard
      actions={<CancelButton cancelling={pkg.cancelling} onCancel={() => void controller.cancelOfficialPackage()} />}
      aside={
        event.done !== null ? `${formatBytes(event.done)}${event.total ? ` / ${formatBytes(event.total)}` : ""}` : null
      }
      detail={pkg.cancelling ? cancelNote : undefined}
      percent={percent}
      title={title}
    />
  );
}

/** The administrator install, from the Windows prompt to the restored state. */
function InstallingCard({
  controller,
  productName,
  progress
}: {
  controller: ReadyAppController;
  productName: string;
  progress: OfficialInstallProgress | null;
}) {
  const { officialPackage: pkg } = controller;
  if (!progress) {
    return <WorkingCard detail="需要管理员权限，只确认这一次。" title="请在 Windows 提示中选择“是”" />;
  }
  const cancel = progress.cancellable ? (
    <CancelButton cancelling={progress.cancelling} onCancel={() => void pkg.cancelInstall()} />
  ) : null;
  switch (progress.step) {
    case "checking":
      return <WorkingCard actions={cancel} title="正在复核安装包" />;
    case "preparing":
      return <WorkingCard actions={cancel} detail={progress.message} title="正在准备新版" />;
    case "waiting":
      return (
        <WorkingCard
          actions={cancel}
          detail={
            <>
              <Lines text={progress.message} />
              <span>完成后会自动继续。助手不会结束这些程序。</span>
            </>
          }
          title="等待占用结束"
        />
      );
    case "closing": {
      const { hold } = progress;
      const canInterrupt = (hold === "busy" || hold === "window") && !progress.cancelling;
      return (
        <WorkingCard
          actions={
            <>
              {canInterrupt ? (
                <button
                  className="button secondary"
                  disabled={pkg.interrupting}
                  onClick={() => void pkg.interruptApp()}
                  type="button"
                >
                  立即结束并更新
                </button>
              ) : null}
              {cancel}
            </>
          }
          detail={
            <>
              <Lines text={progress.message} />
              {canInterrupt ? (
                <span>
                  {hold === "busy" ? "立即结束会中断正在进行的任务。" : "立即结束会丢失未保存的内容。"}
                </span>
              ) : null}
            </>
          }
          title={
            hold === "busy"
              ? `等待 ${productName} 完成任务`
              : hold === "window"
                ? `${productName} 的窗口还开着`
                : hold === "stuck"
                  ? `请手动退出 ${productName}`
                  : `正在退出 ${productName}`
          }
        />
      );
    }
    case "releasing":
    case "installing":
      return (
        <WorkingCard
          detail={
            pkg.cancelTooLate
              ? "点取消时已经开始切换，这次更新会继续完成。通常几秒，请不要关机。"
              : "通常几秒完成，请不要关机。"
          }
          title="正在切换到新版"
        />
      );
    case "restoring":
      return <WorkingCard detail={progress.message} title="正在恢复" />;
  }
}

function Lines({ text }: { text: string }) {
  return (
    <>
      {text.split("\n").map((line, index) => (
        <span key={index}>{line}</span>
      ))}
    </>
  );
}

function CancelButton({ cancelling, onCancel }: { cancelling: boolean; onCancel: () => void }) {
  return (
    <button className="button secondary" disabled={cancelling} onClick={onCancel} type="button">
      {cancelling ? <LoaderCircle className="spin" size={15} /> : <X size={15} />}
      {cancelling ? "正在取消…" : "取消"}
    </button>
  );
}

function Card({
  actions,
  detail,
  hint,
  title
}: {
  actions: ReactNode;
  detail: string;
  hint?: string;
  title: string;
}) {
  return (
    <div className="package-card">
      <div className="package-copy">
        <strong aria-live="polite">{title}</strong>
        <span>{detail}</span>
        {hint ? <span>{hint}</span> : null}
      </div>
      <div className="package-actions">{actions}</div>
    </div>
  );
}

function WorkingCard({
  actions,
  aside,
  detail,
  label,
  percent = null,
  title
}: {
  actions?: ReactNode;
  aside?: string | null;
  detail?: ReactNode;
  /** Name of the progress bar when it differs from the title. */
  label?: string;
  percent?: number | null;
  title: string;
}) {
  return (
    <div aria-busy="true" className="package-card">
      <div className="package-copy">
        <strong aria-live="polite">{title}</strong>
        {typeof detail === "string" ? <span>{detail}</span> : detail}
        {aside ? <span className="package-bytes">{aside}</span> : null}
        <div
          aria-label={label ?? title}
          aria-valuemax={100}
          aria-valuemin={0}
          aria-valuenow={percent ?? undefined}
          className={percent === null ? "progress-track progress-indeterminate" : "progress-track"}
          role="progressbar"
        >
          <div style={{ width: `${percent ?? 36}%` }} />
        </div>
      </div>
      {actions ? <div className="package-actions">{actions}</div> : null}
    </div>
  );
}
