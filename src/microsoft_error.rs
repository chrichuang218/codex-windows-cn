//! Plain-Chinese reasons for failures talking to Microsoft's servers: the
//! version check (portable and official alike) and the official package
//! download.
//!
//! The raw error chain is English and carries the request URLs. It is reduced
//! to the cause the user or IT can act on (proxy, DNS, timeout, certificate,
//! HTTP status, disk) and keeps the error code. A missing connection is only
//! named when the error itself says the network is unreachable. Each failure
//! is described once, where it comes from Microsoft's servers; other errors
//! keep their own wording.

/// The version check against Microsoft's servers failed. Worded here once;
/// the update screens show it as is.
pub fn update_check_failed(chain: &str) -> String {
    format!(
        "暂时无法从微软服务器获取版本信息，不影响启动：{}",
        describe(chain)
    )
}

/// One line of Chinese for an `anyhow` chain formatted with `{:#}`.
pub fn describe(chain: &str) -> String {
    let text = without_urls(&chain.to_ascii_lowercase());
    let os = os_error(&text);
    let http = http_status(&text);
    let has = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));
    let os_is = |codes: &[i64]| os.is_some_and(|code| codes.contains(&code));

    let reason = if os_is(&[39, 112]) || has(&["no space left", "not enough space"]) {
        "磁盘空间不足"
    } else if http == Some(407) || has(&["proxy authorization required"]) {
        "代理服务器要求登录验证"
    } else if has(&["tunnel error: unsuccessful"]) {
        "代理服务器拒绝转发到微软服务器的连接"
    } else if has(&["tunnel error", "proxy"]) {
        "无法连接代理服务器"
    } else if let Some(status) = http {
        match status {
            401 | 403 | 451 => "微软服务器或公司网络拒绝了请求",
            404 | 410 => "微软服务器上没有找到这个文件，下载链接可能已过期，请稍后重试",
            408 => "微软服务器响应超时，请稍后重试",
            429 => "向微软服务器的请求过于频繁，请稍后重试",
            500..=599 => "微软服务器暂时不可用，请稍后重试",
            _ => "微软服务器返回了错误",
        }
    } else if os_is(&[10060]) || has(&["timed out", "timeout"]) {
        "连接微软服务器超时"
    } else if os_is(&[11001, 11002, 11003, 11004])
        || has(&["dns error", "failed to lookup address", "no such host"])
    {
        "无法解析微软服务器的地址（DNS 查询失败）"
    } else if has(&["certificate", "tls", "ssl", "handshake", "schannel"]) {
        "与微软服务器的加密连接没有建立，可能是证书校验失败或连接被网络设备拦截"
    } else if os_is(&[10061]) || has(&["connection refused"]) {
        "微软服务器拒绝连接，或连接被防火墙阻止"
    } else if os_is(&[10050, 10051, 10065])
        || has(&["network is unreachable", "host is unreachable"])
    {
        "网络不可达，这台电脑当前可能没有联网"
    } else if os_is(&[10053, 10054])
        || has(&[
            "connection reset",
            "connection aborted",
            "connection closed",
            "unexpected end of file",
            "unexpected eof",
        ])
    {
        "与微软服务器的连接中途断开"
    } else if has(&["no usable msix url"]) {
        "微软服务器这次没有提供可用的下载链接，请稍后重试"
    } else if has(&["no x64 codex candidate"]) {
        "微软服务器这次没有返回适合这台电脑的安装包，请稍后重试"
    } else if has(&[
        "displayskuavailabilities",
        "wucategoryid",
        "encrypteddata",
        "parsing syncupdates",
        "xml parse error",
        "error decoding response body",
        "couldn't parse version",
        "not valid json",
    ]) {
        "微软服务器返回的内容无法识别，请稍后重试"
    } else if has(&[
        "error sending request",
        "tcp connect error",
        "client error (connect)",
    ]) {
        "无法连接微软服务器"
    } else {
        "与微软服务器通信失败，未能识别具体原因"
    };

    match code(&text, http, os) {
        Some(code) => format!("{reason}（{code}）"),
        None => reason.to_string(),
    }
}

/// Drop `(https://…)` parts so words inside a URL never decide the cause.
fn without_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("(http") {
        out.push_str(&rest[..at]);
        rest = rest[at..].find(')').map_or("", |end| &rest[at + end + 1..]);
    }
    out.push_str(rest);
    out
}

/// The last `(os error N)` in the chain, the innermost cause.
fn os_error(text: &str) -> Option<i64> {
    let start = text.rfind("(os error ")? + "(os error ".len();
    let rest = &text[start..];
    rest[..rest.find(')')?].trim().parse().ok()
}

/// Status of an HTTP error, as reqwest words it.
fn http_status(text: &str) -> Option<u16> {
    for marker in ["http status client error (", "http status server error ("] {
        if let Some(at) = text.find(marker) {
            let digits = text.get(at + marker.len()..at + marker.len() + 3)?;
            return digits.parse().ok();
        }
    }
    None
}

/// A Windows error code such as `0x80090325`, if one is in the chain.
fn hresult(text: &str) -> Option<&str> {
    let at = text.find("0x8")?;
    let code = text.get(at..at + 10)?;
    code[2..]
        .bytes()
        .all(|b| b.is_ascii_hexdigit())
        .then_some(code)
}

fn code(text: &str, http: Option<u16>, os: Option<i64>) -> Option<String> {
    if let Some(status) = http {
        return Some(format!("HTTP {status}"));
    }
    if let Some(code) = hresult(text) {
        return Some(format!("错误 0x{}", code[2..].to_ascii_uppercase()));
    }
    os.map(|code| format!("错误 {code}"))
}

#[cfg(test)]
mod tests {
    use super::describe;

    const CATALOG: &str = "DisplayCatalog lookup failed: error sending request for url (https://displaycatalog.mp.microsoft.com/v7.0/products/9PLM9XGG6VKS?market=US&languages=en-US)";

    /// Chinese only, apart from short codes and names users know.
    fn assert_plain(message: &str) {
        assert!(!message.contains("://"), "{message}");
        for word in message.split(|c: char| !c.is_ascii_alphanumeric()) {
            let latin = word.bytes().any(|b| b.is_ascii_alphabetic());
            let known = ["HTTP", "DNS"].contains(&word)
                || (word.starts_with('0') && word.len() <= 10)
                || word.chars().all(|c| c.is_ascii_hexdigit());
            assert!(!latin || known, "{word:?} in {message}");
        }
    }

    fn check(chain: &str, expect: &[&str]) -> String {
        let message = describe(chain);
        assert_plain(&message);
        for part in expect {
            assert!(message.contains(part), "{part:?} missing from {message}");
        }
        message
    }

    #[test]
    fn an_unreachable_proxy_is_named_with_its_code() {
        let message = check(
            &format!("{CATALOG}: client error (Connect): tunnel error: failed to create underlying connection: tcp connect error: 由于目标计算机积极拒绝，无法连接。 (os error 10061)"),
            &["代理", "10061"],
        );
        assert!(!message.contains("联网"), "{message}");
    }

    #[test]
    fn proxy_refusals_and_authentication() {
        check(
            &format!("{CATALOG}: client error (Connect): tunnel error: unsuccessful"),
            &["代理服务器拒绝转发"],
        );
        check(
            &format!(
                "{CATALOG}: client error (Connect): tunnel error: proxy authorization required"
            ),
            &["代理服务器要求登录验证"],
        );
    }

    #[test]
    fn http_errors_keep_the_status() {
        check(
            "FE3 GetCookie failed: HTTP status client error (403 Forbidden) for url (https://fe3.delivery.mp.microsoft.com/ClientWebService/client.asmx)",
            &["拒绝了请求", "HTTP 403"],
        );
        check(
            "HTTP status server error (503 Service Unavailable) for url (https://tlu.dl.delivery.mp.microsoft.com/filestreamingservice/files/abc)",
            &["暂时不可用", "HTTP 503"],
        );
        check(
            "HTTP status client error (404 Not Found) for url (https://tlu.dl.delivery.mp.microsoft.com/x)",
            &["过期", "HTTP 404"],
        );
    }

    #[test]
    fn connection_failures_are_told_apart() {
        check(&format!("{CATALOG}: operation timed out"), &["超时"]);
        check(
            &format!(
                "{CATALOG}: client error (Connect): dns error: 不知道这样的主机。 (os error 11001)"
            ),
            &["DNS", "11001"],
        );
        check(
            &format!("{CATALOG}: client error (Connect): invalid peer certificate: UnknownIssuer"),
            &["加密连接"],
        );
        let refused = check(
            &format!("{CATALOG}: client error (Connect): tcp connect error: 由于目标计算机积极拒绝，无法连接。 (os error 10061)"),
            &["拒绝连接", "10061"],
        );
        assert!(!refused.contains("代理") && !refused.contains("联网"));
        check(
            &format!("{CATALOG}: client error (Connect): tcp connect error: 不能访问网络。 (os error 10051)"),
            &["没有联网", "10051"],
        );
        check(
            "读取安装包失败（已下载 1048576 字节）: error decoding response body: 远程主机强迫关闭了一个现有的连接。 (os error 10054)",
            &["中途断开", "10054"],
        );
    }

    #[test]
    fn local_and_server_side_problems() {
        check("磁盘空间不足。 (os error 112)", &["磁盘空间不足", "112"]);
        check(
            "FE3 GetExtendedUpdateInfo2 failed: no usable MSIX URL in GetExtendedUpdateInfo2 response",
            &["下载链接"],
        );
        check(
            "Parsing SyncUpdates response failed: XML parse error: unexpected end",
            &["无法识别"],
        );
    }

    #[test]
    fn words_inside_urls_do_not_decide_the_cause() {
        let message = check(
            "error sending request for url (https://proxy.example/files/0x8abcdef1?tls=1): operation timed out",
            &["超时"],
        );
        assert!(
            !message.contains("代理") && !message.contains("0x"),
            "{message}"
        );
    }

    #[test]
    fn unknown_errors_are_not_blamed_on_the_network() {
        let message = check("something unexpected happened", &["未能识别"]);
        assert!(!message.contains("联网"));
    }
}
