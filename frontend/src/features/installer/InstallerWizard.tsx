import { CheckCircle2, ChevronDown, Copy, FolderOpen, LoaderCircle } from "lucide-react";
import { useState, type ReactNode } from "react";
import type { Fetcher, OfficialEntry } from "../../bridge";
import {
  fetcherLabels,
  installerStepLabel,
  modeSubtitle
} from "../../appModel";
import type { ReadyAppController } from "../../useAppController";
import { OfficialPackageCard } from "../official/OfficialPackageCard";
import { AssistantMark } from "../../components/AssistantMark";
import { ProductShell } from "../../components/Shell";
import { ProgressScreen } from "../../components/Progress";

export function InstallerWizard({ controller }: { controller: ReadyAppController }) {
  const {
    activeMode,
    cancelInstall,
    chooseMode,
    installEvent,
    installFailure,
    installForm,
    installProgress,
    installerDefaults,
    installerStep,
    installState,
    installedProductName,
    launchMessage,
    patchInstallForm,
    setInstallerStep,
    startInstall,
    status
  } = controller;

  const { official, officialError } = controller.runtime;
  const officialChosen = controller.installRuntime === "official";
  const stepTitle =
    installerStep === "welcome"
      ? "安装向导"
      : officialChosen && installerStep !== "mode" && installerStep !== "path"
        ? "官方安装"
        : activeMode?.label ?? "安装向导";
  const portableModes = [...installerDefaults.modes].sort(
    (left, right) => portableModeOrder.indexOf(left.mode) - portableModeOrder.indexOf(right.mode)
  );
  const [advancedOpen, setAdvancedOpen] = useState(false);
  const localMsixMissing = installForm.fetcher === "localFile" && !installForm.localMsix.trim();
  const [copyState, setCopyState] = useState<"idle" | "copied" | "failed">("idle");
  const errorTitle = installEvent?.title ?? "安装失败";
  const errorDetail = installFailure && installFailure !== errorTitle ? installFailure : null;

  const copyErrorDetail = async () => {
    const text = [errorTitle, errorDetail, installEvent?.detail]
      .filter((line, index, lines) => line && lines.indexOf(line) === index)
      .join("\n");
    try {
      await navigator.clipboard.writeText(text);
      setCopyState("copied");
    } catch {
      setCopyState("failed");
    }
  };

  return (
    <ProductShell
      bodyClassName="installer-body"
      footer={<InstallerFooter controller={controller} />}
      modeLabel="安装向导"
      productName={status.productName}
      stageLabel={installerStepLabel[installerStep]}
      stageStep={setupStepIndex[installerStep]}
      title={stepTitle}
    >
      {installerStep === "welcome" ? (
        <section className="screen runtime-choice">
          <div className="runtime-choice-head">
            <p className="eyebrow">{status.v1Boundary}</p>
            <h2>选择安装方式</h2>
            <p className="muted">选好后日常只显示这一套。以后想换，卸载助手后重新安装即可。</p>
          </div>
          <div className="mode-list" aria-label="安装方式">
            <button
              aria-pressed={officialChosen}
              className="mode-card runtime-card"
              onClick={() => controller.chooseInstallRuntime("official")}
              type="button"
            >
              <strong className="runtime-card-title">
                官方安装
                <em className="recommend-tag">推荐</em>
              </strong>
              <span>由 Windows 安装和管理。助手从微软官方下载、校验后交给 Windows 安装和更新，不需要打开商店。Skydive 等需要 Windows 应用身份的功能只能用这种方式。</span>
              <small className={official ? "detect-state found" : officialError ? "detect-state warn" : "detect-state"}>
                {official
                  ? `已检测到 ${official.productName} ${official.version}`
                  : officialError
                    ? "暂时无法确认官方安装"
                    : "尚未安装，下一步可由助手下载安装"}
              </small>
            </button>
            <button
              aria-pressed={!officialChosen}
              className="mode-card runtime-card"
              onClick={() => controller.chooseInstallRuntime("portable")}
              type="button"
            >
              <strong className="runtime-card-title">便携版</strong>
              <span>放在自选文件夹，可保留多个历史版本，由助手下载更新。没有 Windows 应用身份，不能使用 Skydive。</span>
            </button>
          </div>
        </section>
      ) : null}

      {installerStep === "official" ? (
        <OfficialStep controller={controller} />
      ) : null}

      {installerStep === "mode" ? (
        <section className="screen">
          <h2>便携版放在哪里</h2>
          <div className="mode-list" aria-label="便携版位置">
            {portableModes.map((mode) => (
              <button
                aria-pressed={mode.mode === installForm.mode}
                className="mode-card"
                key={mode.mode}
                onClick={() => chooseMode(mode.mode)}
                type="button"
              >
                <strong>{mode.label}</strong>
                <span>{modeSubtitle(mode)}</span>
              </button>
            ))}
          </div>
        </section>
      ) : null}

      {installerStep === "path" ? (
        <section className="screen">
          <h2>安装位置</h2>
          <label className="field">
            <span>目标文件夹</span>
            <input
              onChange={(event) => patchInstallForm({ root: event.target.value })}
              value={installForm.root}
            />
          </label>
          <p className="fine-print">
            versions 子目录会保存不同版本；current 稳定入口用于后续启动和更新。
          </p>
        </section>
      ) : null}

      {installerStep === "options" ? (
        <section className="screen">
          <h2>安装选项</h2>
          <div className="option-stack">
            <label>
              <input
                checked={installForm.createShortcut}
                onChange={(event) => patchInstallForm({ createShortcut: event.target.checked })}
                type="checkbox"
              />
              创建开始菜单快捷方式
            </label>
            <label>
              <input
                checked={installForm.createDesktopShortcut}
                onChange={(event) =>
                  patchInstallForm({ createDesktopShortcut: event.target.checked })
                }
                type="checkbox"
              />
              创建 ChatGPT 桌面快捷方式
            </label>
            <label>
              <input
                checked={installForm.createAssistantDesktopShortcut}
                onChange={(event) =>
                  patchInstallForm({ createAssistantDesktopShortcut: event.target.checked })
                }
                type="checkbox"
              />
              创建中文助手桌面快捷方式
            </label>
            <label>
              <input
                checked={installForm.registerUninstall}
                onChange={(event) => patchInstallForm({ registerUninstall: event.target.checked })}
                type="checkbox"
              />
              写入 Windows 卸载入口
            </label>
          </div>
          <div className="installer-advanced">
            <button
              aria-controls="installer-advanced-options"
              aria-expanded={advancedOpen}
              className="advanced-toggle"
              onClick={() => setAdvancedOpen((open) => !open)}
              type="button"
            >
              高级选项
              <ChevronDown aria-hidden="true" size={13} />
            </button>
            {advancedOpen ? (
              <div className="option-stack" id="installer-advanced-options">
                <label>
                  <input
                    checked={installForm.useCurrentJunction}
                    onChange={(event) => patchInstallForm({ useCurrentJunction: event.target.checked })}
                    type="checkbox"
                  />
                  维护 current 稳定入口
                </label>
                <div className="inline-fields">
                  <label className="select-field">
                    <span>保留版本</span>
                    <select
                      onChange={(event) => patchInstallForm({ keepVersions: Number(event.target.value) })}
                      value={installForm.keepVersions}
                    >
                      {[1, 2, 3, 5].map((count) => (
                        <option key={count} value={count}>
                          {count}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="select-field">
                    <span>下载方式</span>
                    <select
                      onChange={(event) => patchInstallForm({ fetcher: event.target.value as Fetcher })}
                      value={installForm.fetcher}
                    >
                      {installerDefaults.fetchers.map((fetcher) => (
                        <option key={fetcher} value={fetcher}>
                          {fetcherLabels[fetcher]}
                        </option>
                      ))}
                    </select>
                  </label>
                </div>
                {installForm.fetcher === "localFile" ? (
                  <div className="local-msix-field">
                    <span>本地 MSIX 文件</span>
                    <div className="path-picker">
                      <input
                        aria-label="本地 MSIX 文件"
                        onChange={(event) => patchInstallForm({ localMsix: event.target.value })}
                        placeholder="选择或粘贴 .msix / .msixbundle 文件路径"
                        value={installForm.localMsix}
                      />
                      <button className="button secondary" onClick={() => void controller.pickLocalMsix()} type="button">
                        选择文件
                      </button>
                    </div>
                    <p className="fine-print">请保留 Microsoft Store 原始文件名，助手据此识别版本。</p>
                    {controller.localMsixError ? (
                      <p className="error-text local-msix-error" role="alert">{controller.localMsixError}</p>
                    ) : null}
                  </div>
                ) : null}
              </div>
            ) : null}
            {!advancedOpen && localMsixMissing ? (
              <p className="fine-print">已选择本地 MSIX，请在高级选项中选择文件。</p>
            ) : null}
          </div>
        </section>
      ) : null}

      {installerStep === "progress" ? (
        <ProgressScreen
          detail={installEvent?.detail}
          indeterminate={installProgress === null}
          progress={installProgress}
          title={installEvent?.title ?? (installState === "starting" ? "正在准备安装" : "正在安装")}
        />
      ) : null}

      {installerStep === "done" ? (
        officialChosen ? (
          <section className="screen center-screen">
            <p className="success-text">已设置官方安装</p>
            {installEvent?.version ? (
              <p className="muted">
                {official?.productName ?? "ChatGPT"} {installEvent.version} 由 Windows 管理。有新版时助手会提示，下载校验后交给 Windows 更新。
              </p>
            ) : null}
            <code>{controller.officialSetupRoot}</code>
            {installEvent?.message ? <p className="fine-print">{installEvent.message}</p> : null}
            {launchMessage ? <span className="inline-status">{launchMessage}</span> : null}
          </section>
        ) : (
          <section className="screen center-screen">
            <p className="success-text">{installedProductName} 便携版已安装</p>
            {installEvent?.version ? <p className="muted">版本 {installEvent.version}</p> : null}
            <code>{installForm.root}</code>
            {launchMessage ? <span className="inline-status">{launchMessage}</span> : null}
          </section>
        )
      ) : null}

      {installerStep === "error" ? (
        <section className="screen">
          <p className="error-text">{errorTitle}</p>
          {errorDetail ? <p className="muted">{errorDetail}</p> : null}
          {!installFailure ? <p className="muted">安装过程中出现错误</p> : null}
          <div className="error-detail-actions">
            <button className="button secondary" onClick={() => void copyErrorDetail()} type="button">
              <Copy size={15} />
              复制错误详情
            </button>
            {copyState === "copied" ? <span className="muted" role="status">已复制，可粘贴到反馈中</span> : null}
            {copyState === "failed" ? <span className="error-text-inline" role="alert">复制失败，请手动选择文字复制</span> : null}
          </div>
        </section>
      ) : null}
    </ProductShell>
  );
}

// Only the three setup screens show progress dots; other screens keep the plain label.
const portableModeOrder = ["user", "system", "portable"];

const setupStepIndex: Partial<Record<keyof typeof installerStepLabel, { current: number; total: number }>> = {
  mode: { current: 1, total: 3 },
  path: { current: 2, total: 3 },
  options: { current: 3, total: 3 }
};

function InstallerFooter({ controller }: { controller: ReadyAppController }) {
  const {
    cancelInstall,
    installCancellable,
    installForm,
    installerStep,
    installState,
    installedProductName,
    launchInstalledCodex,
    launchState,
    setInstallerStep,
    startInstall
  } = controller;

  if (installerStep === "welcome") {
    return (
      <>
        <span className="footer-note">日常只管理所选的一种，改选需卸载助手后重装</span>
        <button
          className="button primary"
          onClick={() => {
            if (controller.installRuntime === "official") {
              void controller.refreshRuntime(true);
              setInstallerStep("official");
              return;
            }
            setInstallerStep("mode");
          }}
          type="button"
        >
          下一步
        </button>
      </>
    );
  }

  if (installerStep === "official") {
    const registered = controller.runtime.official;
    return (
      <>
        <button className="button secondary" onClick={() => setInstallerStep("welcome")} type="button">
          返回
        </button>
        <button
          className="button primary"
          disabled={!registered || installState !== "idle" || !controller.officialRoot || controller.officialRootPicking}
          onClick={controller.startOfficialSetup}
          type="button"
        >
          完成设置
        </button>
      </>
    );
  }

  if (installerStep === "mode") {
    return (
      <>
        <button className="button secondary" onClick={() => setInstallerStep("welcome")} type="button">
          返回
        </button>
        <button className="button primary" onClick={() => setInstallerStep("path")} type="button">
          下一步
        </button>
      </>
    );
  }

  if (installerStep === "path") {
    return (
      <>
        <button className="button secondary" onClick={() => setInstallerStep("mode")} type="button">
          返回
        </button>
        <button
          className="button primary"
          disabled={installForm.root.trim() === ""}
          onClick={() => setInstallerStep("options")}
          type="button"
        >
          下一步
        </button>
      </>
    );
  }

  if (installerStep === "options") {
    return (
      <>
        <button className="button secondary" onClick={() => setInstallerStep("path")} type="button">
          返回
        </button>
        <button
          className="button primary"
          disabled={
            installState !== "idle" ||
            (controller.installForm.fetcher === "localFile" && !controller.installForm.localMsix.trim())
          }
          onClick={startInstall}
          type="button"
        >
          安装
        </button>
      </>
    );
  }

  if (installerStep === "progress") {
    if (!installCancellable) {
      return (
        <span className="footer-note">
          {controller.installRuntime === "official" ? "正在设置，请稍候" : "管理员安装进行中，完成前请勿关闭窗口"}
        </span>
      );
    }
    return (
      <>
        <span />
        <button
          className="button secondary"
          disabled={installState === "cancelling"}
          onClick={cancelInstall}
          type="button"
        >
          {installState === "cancelling" ? "取消中" : "取消安装"}
        </button>
      </>
    );
  }

  if (installerStep === "done") {
    return (
      <>
        <span />
        <button
          className="button primary"
          disabled={launchState !== "idle"}
          onClick={launchInstalledCodex}
          type="button"
        >
          {launchState === "idle"
            ? `启动 ${controller.installRuntime === "official" ? controller.runtime.official?.productName ?? "ChatGPT" : installedProductName}`
            : "启动中"}
        </button>
      </>
    );
  }

  const official = controller.installRuntime === "official";
  return (
    <>
      <button className="button secondary" onClick={() => setInstallerStep(official ? "official" : "options")} type="button">
        返回
      </button>
      <button className="button primary" onClick={official ? controller.startOfficialSetup : startInstall} type="button">
        重试
      </button>
    </>
  );
}

type OfficialOptionField =
  | "createShortcut"
  | "createDesktopShortcut"
  | "createAssistantDesktopShortcut"
  | "registerUninstall";

function officialOptions(
  productName: string
): { entry: OfficialEntry; field: OfficialOptionField; label: string }[] {
  return [
    { entry: "startMenu", field: "createShortcut", label: "创建开始菜单快捷方式" },
    { entry: "desktop", field: "createDesktopShortcut", label: `创建 ${productName} 桌面快捷方式` },
    { entry: "assistantDesktop", field: "createAssistantDesktopShortcut", label: "创建中文助手桌面快捷方式" },
    { entry: "uninstall", field: "registerUninstall", label: "写入 Windows 卸载入口" }
  ];
}

function officialEntryName(entry: OfficialEntry, productName: string) {
  switch (entry) {
    case "startMenu":
      return "开始菜单快捷方式";
    case "desktop":
      return `${productName} 桌面快捷方式`;
    case "assistantDesktop":
      return "中文助手桌面快捷方式";
    case "uninstall":
      return "Windows 卸载入口";
  }
}

/**
 * Where the assistant goes for the official installation. Only the
 * assistant, its settings and the downloaded packages live here; ChatGPT
 * and Skydive stay with Windows. Locked while a package is being prepared
 * or handed to Windows.
 */
function OfficialRootField({ controller }: { controller: ReadyAppController }) {
  const {
    installerDefaults,
    officialPackage,
    officialRootCheck,
    officialRootInput,
    officialRootLocked,
    officialRootPickError,
    officialRootPicking
  } = controller;
  const input = officialRootInput ?? "";
  const check = officialRootCheck.input === input ? officialRootCheck : null;
  const packageBusy = officialPackage.event?.kind === "working" || officialPackage.installing !== null;
  const offerDefault = input !== installerDefaults.officialRoot && check?.kind !== "checking";

  let note: ReactNode = null;
  if (officialRootPickError) {
    note = <p className="error-text official-root-note" role="alert">{officialRootPickError}</p>;
  } else if (check?.kind === "error") {
    note = <p className="error-text official-root-note" role="alert">{check.message}</p>;
  } else if (packageBusy) {
    note = <p className="fine-print official-root-note">正在处理安装包，完成或取消后才能更改位置。</p>;
  } else if (check?.kind === "ok") {
    note = (
      <p className="fine-print official-root-note">
        {check.choice.existing
          ? "这里已有官方安装的助手设置，将沿用原来的更新设置。"
          : "只放助手、设置和下载的安装包；ChatGPT 和 Skydive 仍由 Windows 管理。"}
      </p>
    );
  } else {
    note = <p className="fine-print official-root-note">正在检查位置…</p>;
  }

  return (
    <div className="field official-root-field">
      <span>助手安装位置</span>
      <div className="path-picker">
        <input
          aria-invalid={check?.kind === "error"}
          aria-label="助手安装位置"
          disabled={officialRootLocked}
          onChange={(event) => controller.changeOfficialRoot(event.target.value)}
          spellCheck={false}
          value={input}
        />
        <button
          className="button secondary"
          disabled={officialRootLocked}
          onClick={() => void controller.pickOfficialRoot()}
          type="button"
        >
          {officialRootPicking ? <LoaderCircle className="spin" size={15} /> : <FolderOpen size={15} />}
          浏览…
        </button>
      </div>
      <div className="official-root-status">
        {note}
        {offerDefault ? (
          <button
            className="button subtle"
            disabled={officialRootLocked}
            onClick={() => controller.changeOfficialRoot(installerDefaults.officialRoot)}
            type="button"
          >
            恢复默认位置
          </button>
        ) : null}
      </div>
    </div>
  );
}

function OfficialStep({ controller }: { controller: ReadyAppController }) {
  const {
    installForm,
    officialBusy,
    officialConflicts,
    officialFeedback,
    patchInstallForm,
    runtime
  } = controller;
  const { official, officialError } = runtime;
  const takenNames = official
    ? officialOptions(official.productName)
        .filter(({ entry }) => officialConflicts.includes(entry))
        .map(({ entry }) => officialEntryName(entry, official.productName))
    : [];

  return (
    <section className="screen official-step">
      {official ? (
        <>
          <h2>使用 Windows 中的 {official.productName}</h2>
          <div className="official-summary">
            <CheckCircle2 aria-hidden="true" size={18} />
            <div className="official-summary-copy">
              <strong>{official.productName} {official.version}</strong>
              <span>由 Windows 管理，直接使用，不重复下载。有新版时助手从微软官方下载、校验，交给 Windows 原地更新。</span>
            </div>
          </div>
          <OfficialRootField controller={controller} />
          <div className="option-stack">
            {officialOptions(official.productName).map(({ entry, field, label }) => {
              const taken = officialConflicts.includes(entry);
              return (
                <label className={taken ? "option-taken" : undefined} key={entry}>
                  <input
                    checked={installForm[field] && !taken}
                    disabled={taken}
                    onChange={(event) => patchInstallForm({ [field]: event.target.checked })}
                    type="checkbox"
                  />
                  <span>{label}</span>
                  {taken ? <em className="option-tag">已存在</em> : null}
                </label>
              );
            })}
          </div>
          {takenNames.length > 0 ? (
            <p className="fine-print official-taken-note">
              {takenNames.join("、")}已由另一套安装使用，本次保持原样。
            </p>
          ) : null}
        </>
      ) : (
        <>
          <h2>先安装官方应用</h2>
          <p className="muted">
            {officialError
              ? "暂时无法读取 Windows 应用注册信息。可以稍后重新检测，或先准备好安装包。"
              : "Windows 中还没有 ChatGPT。助手可以下载并校验微软原始安装包，再由你在 Windows 安装窗口中确认。"}
          </p>
          {officialError ? <p className="fine-print">{officialError}</p> : null}
          <OfficialRootField controller={controller} />
          <OfficialPackageCard controller={controller} target={null} />
          <div className="official-actions">
            <button
              className="button secondary"
              disabled={officialBusy}
              onClick={() => void controller.confirmOfficialInstall()}
              type="button"
            >
              重新检测
            </button>
          </div>
        </>
      )}
      {officialFeedback && !official ? (
        <span className="inline-status" role="status">{officialFeedback.message}</span>
      ) : null}
    </section>
  );
}
