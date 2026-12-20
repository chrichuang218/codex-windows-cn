//! Update check + defer-decision helpers.
//!
//! The update check is cheap: it resolves the Store's latest version string
//! via FE3 SyncUpdates (no download) and compares against `config.current_version`.
//! Callers apply the user's response by mutating the Config and saving it.
//!
//! Decision flow:
//!   1. Policy == Never          → Skipped
//!   2. suppress_until_unix > now → Skipped
//!   3. Resolve latest
//!      - err                     → Error (show but let user continue)
//!      - == current              → UpToDate
//!      - != current              → Available { current, latest }
//!
//! The policy (Always/Daily/Weekly) only gates *automatic* checks from proxy
//! mode — an explicit "Check for updates" action bypasses it.

use crate::config::{Config, UpdatePolicy};
use crate::store::{self, Fetcher};
use std::time::{SystemTime, UNIX_EPOCH};

/// Owner/repo for the launcher's own GitHub releases. Tweak here if the
/// project ever moves.
pub const LAUNCHER_REPO: &str = "chrichuang218/codex-windows-cn";
pub const LAUNCHER_LATEST_RELEASE_URL: &str =
    "https://github.com/chrichuang218/codex-windows-cn/releases/latest";
pub const LAUNCHER_LATEST_API: &str =
    "https://api.github.com/repos/chrichuang218/codex-windows-cn/releases/latest";

#[derive(Debug, Clone)]
pub enum UpdateDecision {
    /// Skip the check entirely (policy=Never, suppressed, or policy cooldown).
    Skipped { reason: String },
    /// Check ran; we're on the latest version.
    UpToDate {
        version: String,
        product_name: String,
    },
    /// Check ran; a newer version exists.
    Available {
        current: String,
        latest: String,
        product_name: String,
    },
    /// The Store temporarily returned a version below the previously observed one.
    Unavailable {
        current: String,
        latest: String,
        observed: String,
        product_name: String,
    },
    /// Check failed — surface the error but don't block the app.
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeferChoice {
    /// Update right now.
    UpdateNow,
    /// Remind me on the next scheduled check.
    NotNow,
    /// Skip this specific version forever.
    SkipThisVersion,
    /// Snooze 1 day.
    SnoozeOneDay,
    /// Snooze 7 days.
    SnoozeSevenDays,
    /// Turn off all update prompts.
    Never,
}

/// Automatic check — honors policy cooldown + suppress_until. Use this from
/// proxy-mode startup.
pub fn check_auto(cfg: &Config, product_id: &str) -> UpdateDecision {
    if let Some(reason) = auto_check_skip_reason(cfg) {
        return UpdateDecision::Skipped { reason };
    }
    let decision = check_now(cfg, product_id);
    // Honor "skip this version" only while the Store's latest still matches
    // the skipped version — once Microsoft publishes something newer, the
    // suppression is implicitly lifted.
    if let UpdateDecision::Available { latest, .. } = &decision {
        if cfg.skipped_version.as_deref() == Some(latest.as_str()) {
            return UpdateDecision::Skipped {
                reason: format!("version {latest} skipped by user"),
            };
        }
    }
    decision
}

/// True when `check_auto` will perform the Store version lookup instead of
/// skipping immediately due to policy, snooze, or cooldown.
pub fn auto_check_will_query(cfg: &Config) -> bool {
    auto_check_skip_reason(cfg).is_none()
}

/// Reuse the last successful Store result while an automatic check is inside
/// its cooldown. This keeps a known update visible without performing a new
/// network request.
pub fn cached_update_decision(cfg: &Config, product_name: &str) -> Option<UpdateDecision> {
    if cfg.update_policy == UpdatePolicy::Never {
        return None;
    }
    if cfg
        .suppress_until_unix
        .is_some_and(|until| now_unix() < until)
    {
        return None;
    }
    let latest = cfg.known_latest.as_ref()?;
    if cfg.skipped_version.as_deref() == Some(latest.as_str()) {
        return None;
    }
    if version_gt(latest, &cfg.current_version) {
        return Some(UpdateDecision::Available {
            current: cfg.current_version.clone(),
            latest: latest.clone(),
            product_name: product_name.to_string(),
        });
    }
    Some(UpdateDecision::UpToDate {
        version: cfg.current_version.clone(),
        product_name: product_name.to_string(),
    })
}

/// Force a check regardless of policy/suppression. Use this when the user
/// explicitly clicks "Check for updates".
pub fn check_now(cfg: &Config, product_id: &str) -> UpdateDecision {
    decision_from_lookup(cfg, store::resolve_latest_product(cfg.fetcher, product_id))
}

/// The decision for one lookup on Microsoft's servers. A failed lookup is
/// described in Chinese here, without the English chain and its request URLs
/// but with the cause and error code, for portable and official screens.
pub fn decision_from_lookup(
    cfg: &Config,
    lookup: anyhow::Result<store::ResolvedProduct>,
) -> UpdateDecision {
    match lookup {
        Ok(product) => decision_from_product(cfg, product),
        Err(e) => UpdateDecision::Error(crate::microsoft_error::update_check_failed(&format!(
            "{e:#}"
        ))),
    }
}

fn decision_from_product(cfg: &Config, product: store::ResolvedProduct) -> UpdateDecision {
    if let Some(latest) = &cfg.known_latest {
        if version_gt(latest, &product.version) {
            return UpdateDecision::Unavailable {
                current: cfg.current_version.clone(),
                latest: latest.clone(),
                observed: product.version,
                product_name: product.title,
            };
        }
    }
    if version_gt(&product.version, &cfg.current_version) {
        UpdateDecision::Available {
            current: cfg.current_version.clone(),
            latest: product.version,
            product_name: product.title,
        }
    } else {
        UpdateDecision::UpToDate {
            version: cfg.current_version.clone(),
            product_name: product.title,
        }
    }
}

/// Apply a defer choice to `cfg`. Caller is responsible for saving afterward.
/// `latest` is the version the user was prompted about (used for SkipThisVersion).
pub fn apply_defer(cfg: &mut Config, choice: DeferChoice, latest: &str) {
    let now = now_unix();
    cfg.last_check_unix = Some(now);
    cfg.known_latest = Some(latest.to_string());
    match choice {
        DeferChoice::UpdateNow => {
            cfg.suppress_until_unix = None;
            cfg.skipped_version = None;
        }
        DeferChoice::NotNow => {
            // Let normal policy cooldown govern the next check — nothing to do.
        }
        DeferChoice::SkipThisVersion => {
            // Suppress prompts specifically for this version. `check_auto`
            // filters Available decisions where latest == skipped_version;
            // once the Store moves past this version, prompts resume.
            cfg.skipped_version = Some(latest.to_string());
        }
        DeferChoice::SnoozeOneDay => cfg.suppress_until_unix = Some(now + 86_400),
        DeferChoice::SnoozeSevenDays => cfg.suppress_until_unix = Some(now + 7 * 86_400),
        DeferChoice::Never => {
            cfg.update_policy = UpdatePolicy::Never;
            cfg.suppress_until_unix = None;
        }
    }
}

/// Record a successful up-to-date check — bumps `last_check_unix` + known_latest.
pub fn record_check(cfg: &mut Config, latest: &str) {
    cfg.last_check_unix = Some(now_unix());
    cfg.known_latest = Some(latest.to_string());
}

/// Record an automatic check attempt so cooldown policies also apply after an
/// available update or a transient error.
pub fn record_auto_check(cfg: &mut Config, decision: &UpdateDecision) {
    cfg.last_check_unix = Some(now_unix());
    match decision {
        UpdateDecision::Available { latest, .. } => cfg.known_latest = Some(latest.clone()),
        UpdateDecision::UpToDate { version, .. } => cfg.known_latest = Some(version.clone()),
        UpdateDecision::Skipped { .. }
        | UpdateDecision::Error(_)
        | UpdateDecision::Unavailable { .. } => {}
    }
}

// -- Official (Windows-registered) package ---------------------------------

/// Fixed Microsoft Store product page for the desktop app. Official installs
/// are updated there; the assistant never deploys the package itself.
pub const OFFICIAL_STORE_URI: &str = "ms-windows-store://pdp/?productid=9PLM9XGG6VKS";

/// Adapt a Store decision for an official install whose `current_version`
/// was just set to the live registered version.
///
/// FE3 sometimes answers with an older build than one it reported before.
/// The Store page still delivers the newer build, so a known newer version
/// stays offered; a lower answer is never taken as proof of being current.
pub fn official_decision(cfg: &Config, decision: UpdateDecision, manual: bool) -> UpdateDecision {
    let decision = match decision {
        UpdateDecision::Unavailable {
            current,
            latest,
            product_name,
            ..
        } => {
            if version_gt(&latest, &current) {
                UpdateDecision::Available {
                    current,
                    latest,
                    product_name,
                }
            } else {
                UpdateDecision::UpToDate {
                    version: current,
                    product_name,
                }
            }
        }
        other => other,
    };
    if let UpdateDecision::Available { latest, .. } = &decision {
        if !manual && cfg.skipped_version.as_deref() == Some(latest.as_str()) {
            return UpdateDecision::Skipped {
                reason: format!("version {latest} skipped by user"),
            };
        }
    }
    decision
}

/// What the registration looks like after the user went to the Store.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum OfficialUpdateOutcome {
    /// The registered version reached the version the user went to get.
    Updated { version: String },
    /// The registration changed but is still below the target.
    Partial { version: String, latest: String },
    /// Nothing changed yet: the Store may still be downloading or installing.
    Pending { version: String },
    /// Already at the target before the Store was opened (for example a
    /// background Store update). Not reported as an update by the assistant.
    AlreadyCurrent { version: String },
    /// The package is no longer registered for this user.
    Missing,
}

/// Compare the registration seen when the Store was opened (`baseline`) with
/// the current one. Only a real registration change counts as success; the
/// Store's own answers are never used here.
pub fn reconcile_official_update(
    baseline: &str,
    target: &str,
    registered: Option<&str>,
) -> OfficialUpdateOutcome {
    let Some(now) = registered else {
        return OfficialUpdateOutcome::Missing;
    };
    let version = now.to_string();
    if !version_gt(target, baseline) {
        return OfficialUpdateOutcome::AlreadyCurrent { version };
    }
    if !version_gt(target, now) {
        return OfficialUpdateOutcome::Updated { version };
    }
    if now == baseline {
        return OfficialUpdateOutcome::Pending { version };
    }
    OfficialUpdateOutcome::Partial {
        version,
        latest: target.to_string(),
    }
}

/// Record a registration observed by the assistant. A changed version clears
/// reminders aimed at the previous one.
pub fn record_official_version(cfg: &mut Config, registered: &str) -> bool {
    if cfg.current_version == registered {
        return false;
    }
    cfg.current_version = registered.to_string();
    if cfg
        .skipped_version
        .as_deref()
        .is_some_and(|skipped| !version_gt(skipped, registered))
    {
        cfg.skipped_version = None;
    }
    true
}

// -- Launcher self-update check -------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)] // Skipped/Error fields are reserved for future logging.
pub enum LauncherDecision {
    /// Skipped (policy=Never, snoozed, within cooldown, or skip-this-version match).
    Skipped { reason: String },
    /// No newer tag is published. `current` is the running launcher and
    /// `latest` the published tag, which may be older than a local build.
    UpToDate { current: String, latest: String },
    /// A newer tag is published. `release_url` is the GitHub Releases page.
    Available {
        current: String,
        latest: String,
        release_url: String,
    },
    /// API call or parse failed. Surface but don't block.
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LauncherDeferChoice {
    /// Open the release page in the user's default browser. Doesn't dismiss.
    ViewRelease,
    /// Defer until next cooldown roll.
    NotNow,
    /// Suppress prompts only while GitHub's latest equals this version.
    SkipThisVersion,
    SnoozeOneDay,
    SnoozeSevenDays,
    /// Suppress launcher prompts effectively forever (suppress_until = u64::MAX).
    Never,
    /// Download the new launcher and replace the running exe in place.
    /// Caller drives the download/swap; this variant is just the action signal.
    ApplyUpdate,
}

/// Reuse a pending launcher prompt during cooldown. Due checks must reach
/// GitHub even when the cache already contains a newer-than-installed version.
pub fn pending_launcher_from_state(cfg: &Config) -> Option<LauncherDecision> {
    if launcher_auto_check_will_query(cfg) || cfg.update_policy == UpdatePolicy::Never {
        return None;
    }
    if let Some(until) = cfg.launcher_suppress_until_unix {
        if now_unix() < until {
            return None;
        }
    }
    let latest = cfg.known_latest_launcher.as_ref()?;
    if cfg.skipped_launcher_version.as_deref() == Some(latest.as_str()) {
        return None;
    }
    let current = env!("CARGO_PKG_VERSION").to_string();
    if !version_gt(latest, &current) {
        return None;
    }
    Some(LauncherDecision::Available {
        current,
        latest: latest.clone(),
        release_url: format!("https://github.com/{LAUNCHER_REPO}/releases/tag/v{latest}"),
    })
}

/// Automatic launcher-update check. Honors the shared `update_policy` and
/// its own cooldown timestamp, plus launcher-specific snooze and
/// skip-this-version.
pub fn check_launcher_auto(cfg: &Config) -> LauncherDecision {
    if let Some(reason) = launcher_auto_check_skip_reason(cfg) {
        return LauncherDecision::Skipped { reason };
    }

    let decision = check_launcher_now();
    if let LauncherDecision::Available { latest, .. } = &decision {
        if cfg.skipped_launcher_version.as_deref() == Some(latest.as_str()) {
            return LauncherDecision::Skipped {
                reason: format!("launcher version {latest} skipped by user"),
            };
        }
    }
    decision
}

/// True when `check_launcher_auto` will call GitHub instead of skipping
/// immediately due to policy, launcher snooze, or shared cooldown.
pub fn launcher_auto_check_will_query(cfg: &Config) -> bool {
    launcher_auto_check_skip_reason(cfg).is_none()
}

/// Force a launcher-update check regardless of policy/snooze/cooldown.
pub fn check_launcher_now() -> LauncherDecision {
    match fetch_latest_launcher_tag() {
        Ok(tag) => launcher_decision_from_tag(env!("CARGO_PKG_VERSION"), &tag),
        Err(e) => LauncherDecision::Error(format!("{e:#}")),
    }
}

/// Compare the running launcher with the latest published tag. The running
/// version is always reported as current, even when GitHub still lists an
/// older release than this build.
pub fn launcher_decision_from_tag(current: &str, tag: &str) -> LauncherDecision {
    // Releases are tagged v0.1.0 while CARGO_PKG_VERSION is plain 0.1.0.
    let latest = tag.trim_start_matches('v').to_string();
    if version_gt(&latest, current) {
        LauncherDecision::Available {
            current: current.to_string(),
            latest,
            release_url: format!("https://github.com/{LAUNCHER_REPO}/releases/tag/{tag}"),
        }
    } else {
        LauncherDecision::UpToDate {
            current: current.to_string(),
            latest,
        }
    }
}

fn fetch_latest_launcher_tag() -> anyhow::Result<String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .user_agent(concat!("codex-windows-updater/", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;

    fetch_latest_launcher_tag_from_redirect(&client).or_else(|redirect_error| {
        fetch_latest_launcher_tag_from_api(&client).map_err(|api_error| {
            anyhow::anyhow!(
                "GitHub release redirect check failed: {redirect_error:#}; \
                 GitHub API check failed: {api_error:#}"
            )
        })
    })
}

fn fetch_latest_launcher_tag_from_redirect(
    client: &reqwest::blocking::Client,
) -> anyhow::Result<String> {
    let resp = client.get(LAUNCHER_LATEST_RELEASE_URL).send()?;
    if !resp.status().is_redirection() {
        anyhow::bail!(
            "expected release redirect from {LAUNCHER_LATEST_RELEASE_URL}, got {}",
            resp.status()
        );
    }

    let location = resp
        .headers()
        .get(reqwest::header::LOCATION)
        .ok_or_else(|| anyhow::anyhow!("release redirect missing Location header"))?
        .to_str()?;

    tag_from_latest_release_location(location)
        .ok_or_else(|| anyhow::anyhow!("release redirect Location has no tag: {location}"))
}

fn fetch_latest_launcher_tag_from_api(
    client: &reqwest::blocking::Client,
) -> anyhow::Result<String> {
    use serde::Deserialize;
    #[derive(Deserialize)]
    struct LatestRelease {
        tag_name: String,
    }
    let resp = client
        .get(LAUNCHER_LATEST_API)
        .header("Accept", "application/vnd.github+json")
        .send()?
        .error_for_status()?;
    let body: LatestRelease = resp.json()?;
    Ok(body.tag_name)
}

fn tag_from_latest_release_location(location: &str) -> Option<String> {
    let without_fragment = location.split('#').next()?;
    let without_query = without_fragment.split('?').next()?;
    let marker = "/releases/tag/";
    let start = without_query.find(marker)? + marker.len();
    let tag = without_query[start..].split('/').next()?.trim();
    if tag.is_empty() {
        return None;
    }
    Some(tag.to_string())
}

/// Apply a launcher defer choice. Caller persists.
pub fn apply_launcher_defer(cfg: &mut Config, choice: LauncherDeferChoice, latest: &str) {
    let now = now_unix();
    cfg.known_latest_launcher = Some(latest.to_string());
    match choice {
        LauncherDeferChoice::ViewRelease
        | LauncherDeferChoice::NotNow
        | LauncherDeferChoice::ApplyUpdate => {
            // No state change beyond known_latest_launcher. Cooldown
            // governs next prompt. ApplyUpdate is a no-op here — the
            // self-update worker mutates state on success.
        }
        LauncherDeferChoice::SkipThisVersion => {
            cfg.skipped_launcher_version = Some(latest.to_string());
        }
        LauncherDeferChoice::SnoozeOneDay => {
            cfg.launcher_suppress_until_unix = Some(now + 86_400);
        }
        LauncherDeferChoice::SnoozeSevenDays => {
            cfg.launcher_suppress_until_unix = Some(now + 7 * 86_400);
        }
        LauncherDeferChoice::Never => {
            cfg.launcher_suppress_until_unix = Some(u64::MAX);
        }
    }
}

/// Record that the launcher update check ran. Successful checks also refresh
/// the latest launcher version cache; errors only advance the cooldown so a
/// transient GitHub limit does not get hammered on every app launch.
pub fn record_launcher_check(cfg: &mut Config, decision: &LauncherDecision) {
    cfg.last_launcher_check_unix = Some(now_unix());
    match decision {
        LauncherDecision::Available { latest, .. } => {
            cfg.known_latest_launcher = Some(latest.clone());
        }
        LauncherDecision::UpToDate { latest, .. } => {
            cfg.known_latest_launcher = Some(latest.clone());
        }
        LauncherDecision::Skipped { .. } | LauncherDecision::Error(_) => {}
    }
}

fn policy_cooldown_secs(p: UpdatePolicy) -> u64 {
    match p {
        UpdatePolicy::Always => 0,
        UpdatePolicy::Daily => 86_400,
        UpdatePolicy::Weekly => 7 * 86_400,
        UpdatePolicy::Never => u64::MAX, // unreachable (filtered earlier)
    }
}

fn auto_check_skip_reason(cfg: &Config) -> Option<String> {
    let now = now_unix();
    if cfg.update_policy == UpdatePolicy::Never {
        return Some("update_policy = never".into());
    }
    if let Some(until) = cfg.suppress_until_unix {
        if now < until {
            let days = (until - now) / 86_400;
            return Some(format!("suppressed for ~{days}d"));
        }
    }
    if let Some(last) = cfg.last_check_unix {
        let cooldown = policy_cooldown_secs(cfg.update_policy);
        if now.saturating_sub(last) < cooldown {
            return Some("within cooldown".into());
        }
    }
    None
}

fn launcher_auto_check_skip_reason(cfg: &Config) -> Option<String> {
    let now = now_unix();
    if cfg.update_policy == UpdatePolicy::Never {
        return Some("update_policy = never".into());
    }
    if let Some(until) = cfg.launcher_suppress_until_unix {
        if now < until {
            let days = (until - now) / 86_400;
            return Some(format!("launcher prompt suppressed for ~{days}d"));
        }
    }
    if let Some(last) = cfg.last_launcher_check_unix {
        let cooldown = policy_cooldown_secs(cfg.update_policy);
        if now.saturating_sub(last) < cooldown {
            return Some("within cooldown".into());
        }
    }
    None
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Dotted-numeric compare. `a > b`?
fn version_gt(a: &str, b: &str) -> bool {
    let pa: Vec<u64> = a.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    let pb: Vec<u64> = b.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    pa > pb
}

// Keep this so the `Fetcher` import stays live if we later gate by it.
#[allow(dead_code)]
fn _fetcher_check(f: Fetcher) -> Fetcher {
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::InstallMode;

    #[test]
    fn older_store_response_does_not_erase_known_update() {
        let mut cfg = test_config();
        cfg.current_version = "26.1002.7124.0".into();
        let product = |version: &str| store::ResolvedProduct {
            title: "ChatGPT".into(),
            version: version.into(),
        };
        let available = decision_from_product(&cfg, product("26.1007.2314.0"));
        record_auto_check(&mut cfg, &available);
        for observed in ["26.1002.7124.0", "26.1005.1000.0"] {
            let decision = decision_from_product(&cfg, product(observed));
            let status = crate::bridge::update_status_from_decision(decision.clone());
            assert_eq!(status.title, "暂未获取到此前发现的新版");
            assert!(status.actions.is_empty());
            assert_eq!(status.current_version.as_deref(), Some("26.1002.7124.0"));
            assert!(status.message.contains(observed));
            record_auto_check(&mut cfg, &decision);
            assert_eq!(cfg.known_latest.as_deref(), Some("26.1007.2314.0"));
        }
        assert!(matches!(
            decision_from_product(&cfg, product("26.1007.2314.0")),
            UpdateDecision::Available { .. }
        ));
        let newer = decision_from_product(&cfg, product("26.1009.1000.0"));
        record_auto_check(&mut cfg, &newer);
        assert_eq!(cfg.known_latest.as_deref(), Some("26.1009.1000.0"));
    }

    #[test]
    fn version_compare() {
        assert!(version_gt("26.500.0.0", "26.422.2437.0"));
        assert!(!version_gt("26.422.2437.0", "26.422.2437.0"));
        assert!(!version_gt("26.100.0.0", "26.422.0.0"));
        assert!(version_gt("27.0.0.0", "26.999.999.999"));
    }

    #[test]
    fn latest_release_redirect_location_yields_tag() {
        assert_eq!(
            tag_from_latest_release_location(
                "https://github.com/chrichuang218/codex-windows-cn/releases/tag/v0.2.0"
            )
            .as_deref(),
            Some("v0.2.0")
        );
        assert_eq!(
            tag_from_latest_release_location(
                "/chrichuang218/codex-windows-cn/releases/tag/v0.2.1?expanded=true"
            )
            .as_deref(),
            Some("v0.2.1")
        );
        assert_eq!(tag_from_latest_release_location("/releases/latest"), None);
    }

    #[test]
    fn automatic_check_frequency_honors_policy_and_cooldown() {
        let mut cfg = test_config();

        cfg.update_policy = UpdatePolicy::Never;
        assert!(!auto_check_will_query(&cfg));

        cfg.update_policy = UpdatePolicy::Daily;
        cfg.last_check_unix = Some(u64::MAX);
        assert!(!auto_check_will_query(&cfg));

        cfg.update_policy = UpdatePolicy::Weekly;
        assert!(!auto_check_will_query(&cfg));

        cfg.update_policy = UpdatePolicy::Always;
        assert!(auto_check_will_query(&cfg));
    }

    #[test]
    fn cached_available_update_is_reused_during_cooldown() {
        let mut cfg = test_config();
        cfg.known_latest = Some("2.0.0".into());
        cfg.last_check_unix = Some(u64::MAX);

        assert!(matches!(
            cached_update_decision(&cfg, "ChatGPT"),
            Some(UpdateDecision::Available {
                current,
                latest,
                product_name,
            }) if current == "1.0.0" && latest == "2.0.0" && product_name == "ChatGPT"
        ));
    }

    #[test]
    fn pending_launcher_cache_does_not_block_due_checks() {
        let mut cfg = test_config();
        cfg.known_latest_launcher = Some("999.0.0".into());

        for policy in [
            UpdatePolicy::Always,
            UpdatePolicy::Daily,
            UpdatePolicy::Weekly,
        ] {
            cfg.update_policy = policy;
            cfg.last_launcher_check_unix = Some(0);
            assert!(launcher_auto_check_will_query(&cfg));
            assert!(pending_launcher_from_state(&cfg).is_none());
        }

        cfg.last_launcher_check_unix = Some(u64::MAX);
        for policy in [UpdatePolicy::Daily, UpdatePolicy::Weekly] {
            cfg.update_policy = policy;
            assert!(matches!(
                pending_launcher_from_state(&cfg),
                Some(LauncherDecision::Available { latest, .. }) if latest == "999.0.0"
            ));
        }

        cfg.update_policy = UpdatePolicy::Always;
        assert!(pending_launcher_from_state(&cfg).is_none());

        cfg.update_policy = UpdatePolicy::Never;
        assert!(pending_launcher_from_state(&cfg).is_none());
        cfg.update_policy = UpdatePolicy::Daily;
        cfg.launcher_suppress_until_unix = Some(u64::MAX);
        assert!(pending_launcher_from_state(&cfg).is_none());
        cfg.launcher_suppress_until_unix = None;
        cfg.skipped_launcher_version = cfg.known_latest_launcher.clone();
        assert!(pending_launcher_from_state(&cfg).is_none());
    }

    #[test]
    fn app_and_launcher_cooldowns_are_independent() {
        let mut cfg = test_config();
        cfg.last_check_unix = Some(u64::MAX);
        assert!(!auto_check_will_query(&cfg));
        assert!(launcher_auto_check_will_query(&cfg));

        cfg.last_check_unix = None;
        cfg.last_launcher_check_unix = Some(u64::MAX);
        assert!(auto_check_will_query(&cfg));
        assert!(!launcher_auto_check_will_query(&cfg));

        cfg.last_check_unix = None;
        cfg.last_launcher_check_unix = None;
        record_auto_check(&mut cfg, &UpdateDecision::Error("offline".into()));
        assert!(launcher_auto_check_will_query(&cfg));
        record_launcher_check(&mut cfg, &LauncherDecision::Error("offline".into()));
        assert!(!auto_check_will_query(&cfg));
        assert!(!launcher_auto_check_will_query(&cfg));
    }

    fn product(version: &str) -> store::ResolvedProduct {
        store::ResolvedProduct {
            title: "ChatGPT".into(),
            version: version.into(),
        }
    }

    fn official_check(
        cfg: &mut Config,
        registered: &str,
        store: &str,
        manual: bool,
    ) -> UpdateDecision {
        cfg.runtime = crate::config::AppRuntime::Official;
        record_official_version(cfg, registered);
        let decision = official_decision(cfg, decision_from_product(cfg, product(store)), manual);
        record_auto_check(cfg, &decision);
        decision
    }

    #[test]
    fn official_update_compares_the_registered_version_with_the_store() {
        let mut cfg = test_config();
        cfg.known_latest = None;
        let decision = official_check(&mut cfg, "26.1215.4371.0", "26.1215.5372.0", false);
        assert!(matches!(
            decision,
            UpdateDecision::Available { ref current, ref latest, .. }
                if current == "26.1215.4371.0" && latest == "26.1215.5372.0"
        ));
        assert_eq!(cfg.known_latest.as_deref(), Some("26.1215.5372.0"));
    }

    #[test]
    fn official_update_ignores_an_older_store_answer() {
        // FE3 alternates between 4371 and 5372. The lower answer neither hides
        // the update nor pretends the registration is current.
        let mut cfg = test_config();
        cfg.known_latest = Some("26.1215.5372.0".into());
        let decision = official_check(&mut cfg, "26.1215.4371.0", "26.1215.4371.0", false);
        assert!(matches!(
            decision,
            UpdateDecision::Available { ref latest, .. } if latest == "26.1215.5372.0"
        ));
        assert_eq!(cfg.current_version, "26.1215.4371.0");

        let after_store = official_check(&mut cfg, "26.1215.5372.0", "26.1215.4371.0", false);
        assert!(matches!(
            after_store,
            UpdateDecision::UpToDate { ref version, .. } if version == "26.1215.5372.0"
        ));
    }

    #[test]
    fn official_update_honors_skip_only_for_automatic_checks() {
        let mut cfg = test_config();
        cfg.known_latest = None;
        cfg.skipped_version = Some("26.1215.5372.0".into());
        assert!(matches!(
            official_check(&mut cfg, "26.1215.4371.0", "26.1215.5372.0", false),
            UpdateDecision::Skipped { .. }
        ));
        assert!(matches!(
            official_check(&mut cfg, "26.1215.4371.0", "26.1215.5372.0", true),
            UpdateDecision::Available { .. }
        ));
        // Reaching the skipped version clears the skip.
        assert!(record_official_version(&mut cfg, "26.1215.5372.0"));
        assert_eq!(cfg.skipped_version, None);
        assert!(!record_official_version(&mut cfg, "26.1215.5372.0"));
    }

    #[test]
    fn store_return_is_reconciled_against_the_registration_only() {
        use OfficialUpdateOutcome::*;
        let (old, new) = ("26.1215.4371.0", "26.1215.5372.0");
        assert_eq!(
            reconcile_official_update(old, new, Some(new)),
            Updated {
                version: new.into()
            }
        );
        // The Store page was closed or is still installing.
        assert_eq!(
            reconcile_official_update(old, new, Some(old)),
            Pending {
                version: old.into()
            }
        );
        assert_eq!(
            reconcile_official_update(old, new, Some("26.1215.5000.0")),
            Partial {
                version: "26.1215.5000.0".into(),
                latest: new.into()
            }
        );
        // A newer build than the target also counts.
        assert_eq!(
            reconcile_official_update(old, new, Some("26.1216.1.0")),
            Updated {
                version: "26.1216.1.0".into()
            }
        );
        // A background Store update finished before the user clicked.
        assert_eq!(
            reconcile_official_update(new, new, Some(new)),
            AlreadyCurrent {
                version: new.into()
            }
        );
        assert_eq!(reconcile_official_update(old, new, None), Missing);
        assert_eq!(
            OFFICIAL_STORE_URI,
            "ms-windows-store://pdp/?productid=9PLM9XGG6VKS"
        );
    }

    fn test_config() -> Config {
        Config {
            install_mode: InstallMode::User,
            runtime: crate::config::AppRuntime::Portable,
            current_version: "1.0.0".into(),
            update_policy: UpdatePolicy::Daily,
            last_check_unix: None,
            last_launcher_check_unix: None,
            suppress_until_unix: None,
            known_latest: None,
            skipped_version: None,
            keep_versions: 2,
            keep_all_versions: false,
            fetcher: Fetcher::Direct,
            use_current_junction: true,
            register_uninstall: true,
            known_latest_launcher: None,
            skipped_launcher_version: None,
            launcher_suppress_until_unix: None,
        }
    }
}
