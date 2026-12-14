//! Interactive fallback for AnyRouter account balance queries on macOS.
//! The site handles verification in a temporary WebKit session. Start with
//! an anonymous navigation. Only after the API answers JSON do we repeat
//! the original GET with native headers, never credentials in JavaScript.
use super::{balance_service::MAX_BODY_BYTES, http_client, query_script::ScriptRequest};
use crate::{models::Provider, shared_runtime::query_schemes};
use objc2_foundation::{NSMutableURLRequest, NSString, NSURLRequestCachePolicy, NSURL};
use objc2_web_kit::WKWebView;
use serde_json::Value;
use std::time::Duration;
use tauri::{
    webview::{NewWindowResponse, PageLoadEvent},
    AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tokio::sync::{mpsc, oneshot, Semaphore, SemaphorePermit};

const CANCELLED: &str = "已取消站点验证";
const LOAD_FAILED: &str = "无法加载站点验证窗口";
const NOT_JSON: &str = "验证后额度接口仍未返回 JSON，请确认站点支持该接口";
static WINDOW_SLOT: Semaphore = Semaphore::const_new(1);

const ANYROUTER_ORIGIN: &str = "https://anyrouter.top";
const ACCOUNT_PATH: &str = "/api/user/self";
const INTERACTIVE_DELAY: Duration = Duration::from_secs(3);

pub(super) fn is_anyrouter_account(base: &str, script: &str) -> bool {
    base.trim()
        .trim_end_matches('/')
        .eq_ignore_ascii_case(ANYROUTER_ORIGIN)
        && query_schemes::scheme_script(query_schemes::SCHEME_NEWAPI_ACCOUNT).as_deref()
            == Some(script.trim())
}

pub(super) async fn retry(
    app: &AppHandle,
    provider: &Provider,
    request: ScriptRequest,
) -> Result<Value, String> {
    // The system WebView cannot reliably honour a per-provider proxy.
    if http_client::normalized_proxy_url(provider.http_proxy.as_deref()).is_some() {
        return Err("AnyRouter 要求站点验证。验证窗口无法沿用供应商代理，已停止重试".into());
    }
    let target = Url::parse(&request.url).map_err(|_| "AnyRouter 查询地址无效")?;
    if !is_account_url(&target) {
        return Err("验证窗口仅支持 AnyRouter 账户余额接口".into());
    }
    let mut session = Session::open(app, &target)?;
    tokio::time::timeout(Duration::from_secs(120), session.verify(&target))
        .await
        .map_err(|_| "AnyRouter 站点验证超时".to_string())??;
    tokio::time::timeout(Duration::from_secs(30), session.fetch(&target, request))
        .await
        .map_err(|_| "验证后查询 AnyRouter 余额超时".to_string())?
}

fn is_account_url(url: &Url) -> bool {
    url.origin().ascii_serialization() == ANYROUTER_ORIGIN
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == ACCOUNT_PATH
        && url.query().is_none()
        && url.fragment().is_none()
}

/// Keep the 3.28.1 template byte-identical so older keys without a scheme
/// marker still match it. Only pass the balance field to that extractor.
pub(super) fn account_balance_fields(account: Value) -> Result<Value, String> {
    if account["success"] == false || !account["error"].is_null() {
        return Err("AnyRouter 账户查询失败，请检查账户令牌和用户 ID".into());
    }
    let quota = &account["data"]["quota"];
    let number = quota
        .as_f64()
        .or_else(|| quota.as_str()?.trim().parse::<f64>().ok());
    if !number.is_some_and(f64::is_finite) {
        return Err("AnyRouter 未返回有效的账户额度".into());
    }
    Ok(serde_json::json!({ "data": { "quota": quota } }))
}

struct Session {
    window: WebviewWindow,
    loads: mpsc::Receiver<Option<Url>>,
    _permit: SemaphorePermit<'static>,
}

impl Session {
    fn open(app: &AppHandle, target: &Url) -> Result<Self, String> {
        // A bulk refresh must not spawn a window for every key. Never open
        // a third-party page while the application is in the background.
        let permit = WINDOW_SLOT
            .try_acquire()
            .map_err(|_| "已有站点正在验证，请稍后单独刷新此额度")?;
        let (tx, loads) = mpsc::channel(8);
        let loaded = tx.clone();
        let window = WebviewWindowBuilder::new(
            app,
            format!("quota-verification-{}", nanoid::nanoid!()),
            WebviewUrl::External(target.clone()),
        )
        .title("CC Use · AnyRouter 账户余额验证 · anyrouter.top")
        .visible(false)
        .focused(false)
        .inner_size(720.0, 560.0)
        .center()
        .incognito(true)
        .devtools(false)
        .on_navigation(is_account_url)
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, _| false)
        .on_page_load(move |_, payload| {
            if payload.event() == PageLoadEvent::Finished && is_account_url(payload.url()) {
                let _ = loaded.try_send(Some(payload.url().clone()));
            }
        })
        .build()
        .map_err(|_| LOAD_FAILED)?;
        window.on_window_event(move |event| {
            if matches!(
                event,
                WindowEvent::Destroyed | WindowEvent::CloseRequested { .. }
            ) {
                let _ = tx.try_send(None);
            }
        });
        Ok(Self {
            window,
            loads,
            _permit: permit,
        })
    }

    async fn next_page(&mut self) -> Result<Url, String> {
        self.loads
            .recv()
            .await
            .flatten()
            .ok_or_else(|| CANCELLED.to_string())
    }

    async fn verify(&mut self, target: &Url) -> Result<(), String> {
        // A slow first load is not evidence that the user needs to interact.
        // Start the grace period only once a non-JSON document has loaded.
        let first = self.next_page().await?;
        if first == *target && self.read_json(true).await?.is_some() {
            return Ok(());
        }
        let mut shown = false;
        loop {
            // Only cancel a pending receive. Once we have the navigation
            // event we must let its JSON read finish, even on a slow site.
            if !shown {
                match tokio::time::timeout(INTERACTIVE_DELAY, self.next_page()).await {
                    Ok(page) => {
                        page?;
                    }
                    Err(_) => {
                        if self.has_visible_controls().await? {
                            self.show_verification()?;
                            shown = true;
                        }
                        continue;
                    }
                }
            } else {
                self.next_page().await?;
            }
            if self.read_json(true).await?.is_some() {
                if shown {
                    self.window.hide().map_err(|_| CANCELLED)?;
                }
                return Ok(());
            }
        }
    }

    async fn has_visible_controls(&self) -> Result<bool, String> {
        // Check visibility only. All interaction belongs to the user.
        let raw = self.evaluate(r#"(() => {
            if (document.contentType !== 'text/html') return false;
            const controls = document.querySelectorAll(
                'button, input:not([type="hidden"]), iframe, canvas, [role="button"], [role="checkbox"], [role="slider"], [tabindex="0"]'
            );
            return Array.from(controls).some(el => {
                const style = getComputedStyle(el);
                const rect = el.getBoundingClientRect();
                return style.visibility === 'visible' && style.opacity !== '0'
                    && rect.width > 0 && rect.height > 0 && rect.bottom > 0 && rect.right > 0
                    && rect.top < innerHeight && rect.left < innerWidth;
            });
        })()"#).await?;
        Ok(raw == "true")
    }

    fn show_verification(&self) -> Result<(), String> {
        if !self
            .window
            .get_webview_window("main")
            .is_some_and(|w| w.is_focused().unwrap_or(false))
        {
            return Err("站点需要人机验证，请在密钥页单独刷新此额度".into());
        }
        self.window.show().map_err(|_| LOAD_FAILED)?;
        self.window.set_focus().map_err(|_| LOAD_FAILED.to_string())
    }

    async fn fetch(&mut self, target: &Url, request: ScriptRequest) -> Result<Value, String> {
        while let Ok(page) = self.loads.try_recv() {
            page.ok_or(CANCELLED)?;
        }
        // As in Wry's load_url_with_headers, use WebKit's native request
        // API. The raw WKWebView is only borrowed on the UI thread here.
        let (started, result) = oneshot::channel();
        let url = target.as_str().to_owned();
        self.window
            .with_webview(move |webview| {
                let ok = NSURL::URLWithString(&NSString::from_str(&url)).is_some_and(|url| {
                    let get = NSMutableURLRequest::requestWithURL(&url);
                    get.setCachePolicy(NSURLRequestCachePolicy::ReloadIgnoringLocalCacheData);
                    get.setValue_forHTTPHeaderField(
                        Some(&NSString::from_str("application/json")),
                        &NSString::from_str("Accept"),
                    );
                    for (name, value) in request.headers {
                        get.setValue_forHTTPHeaderField(
                            Some(&NSString::from_str(&value)),
                            &NSString::from_str(&name),
                        );
                    }
                    // SAFETY: Tauri supplies the live WKWebView for the duration of this callback.
                    let view: &WKWebView = unsafe { &*webview.inner().cast() };
                    unsafe { view.loadRequest(&get) }.is_some()
                });
                let _ = started.send(ok);
            })
            .map_err(|_| LOAD_FAILED)?;
        if !result.await.map_err(|_| CANCELLED)? || self.next_page().await? != *target {
            return Err(NOT_JSON.into());
        }
        self.read_json(false)
            .await?
            .ok_or_else(|| NOT_JSON.to_string())
    }

    async fn evaluate(&self, script: &str) -> Result<String, String> {
        let (tx, mut rx) = mpsc::channel(1);
        self.window
            .eval_with_callback(script, move |raw| {
                let _ = tx.try_send(raw);
            })
            .map_err(|_| CANCELLED)?;
        rx.recv().await.ok_or_else(|| CANCELLED.to_string())
    }

    async fn read_json(&self, anonymous: bool) -> Result<Option<Value>, String> {
        // WebKit renders JSON as a text document. Do not copy verification
        // HTML, run page-supplied code or return raw response text on errors.
        let script = format!(
            r#"(() => {{
            const nav = performance.getEntriesByType('navigation')[0];
            if (!{anonymous} && nav && nav.responseStatus >= 400) return nav.responseStatus;
            if (!document.body || !/^(application\/(?:[\w.-]+\+)?json|text\/plain)$/i.test(document.contentType)) return null;
            const text = document.body.textContent;
            return text.length <= {MAX_BODY_BYTES} ? text : null;
        }})()"#
        );
        let raw = self.evaluate(&script).await?;
        if let Ok(status) = raw.parse::<u16>() {
            return Err(format!("HTTP {status}"));
        }
        let Ok(text) = serde_json::from_str::<String>(&raw) else {
            return Ok(None);
        };
        if text.len() > MAX_BODY_BYTES {
            return Err("响应体过大，超出解析限制".into());
        }
        Ok(serde_json::from_str::<Value>(&text)
            .ok()
            .filter(Value::is_object))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.window.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_errors_and_missing_quota_never_turn_into_zero() {
        use serde_json::json;
        for invalid in [
            json!({"success":false,"data":{"quota":42}}),
            json!({"data":{}}),
            json!({"data":{"quota":""}}),
            json!({"data":{"quota":false}}),
        ] {
            assert!(account_balance_fields(invalid).is_err());
        }
        let zero = json!({"data":{"quota":0,"name":"unused"}});
        assert_eq!(
            account_balance_fields(zero).unwrap(),
            json!({"data":{"quota":0}})
        );
    }

    #[test]
    fn only_anyrouter_account_balance_can_start_verification() {
        let account = query_schemes::scheme_script(query_schemes::SCHEME_NEWAPI_ACCOUNT).unwrap();
        assert!(is_anyrouter_account("https://anyrouter.top/", &account));
        assert!(!is_anyrouter_account("https://other.example.org", &account));
        for id in [
            query_schemes::SCHEME_NEWAPI_KEY,
            query_schemes::SCHEME_OPENCODE_GO_KEY,
        ] {
            assert!(!is_anyrouter_account(
                ANYROUTER_ORIGIN,
                &query_schemes::scheme_script(id).unwrap()
            ));
        }
        assert!(!is_anyrouter_account(
            ANYROUTER_ORIGIN,
            &format!("{account} // custom")
        ));
    }

    #[test]
    fn only_the_exact_account_endpoint_may_load() {
        assert!(is_account_url(
            &Url::parse("https://anyrouter.top/api/user/self").unwrap()
        ));
        for url in [
            "https://anyrouter.top.example.org/api/user/self",
            "https://anyrouter.top:9443/api/user/self",
            "http://anyrouter.top/api/user/self",
            "https://user@anyrouter.top/api/user/self",
            "https://anyrouter.top/api/user/self?q=1",
            "https://anyrouter.top/api/user/self#fragment",
            "https://anyrouter.top/api/usage/token/",
            "tauri://localhost",
        ] {
            assert!(!is_account_url(&Url::parse(url).unwrap()));
        }
    }
}
