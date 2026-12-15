//! OAuth pieces Kick and YouTube share: PKCE, the loopback page a browser sign-in comes back
//! to, and a token holder that refreshes on its own and says when the platform ends it.
//!
//! References: RFC 7636 (PKCE), RFC 8252 (OAuth for native apps, loopback redirects).

use crate::error::{check, Error, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

/// The port the browser comes back to. It is part of the redirect URL registered with the
/// platform, so it never changes.
pub const LOOPBACK_PORT: u16 = 51735;
pub const LOOPBACK_PATH: &str = "/callback";

/// The redirect URL to register with the platform and send with the sign-in.
pub fn redirect_uri() -> String {
    format!("http://localhost:{LOOPBACK_PORT}{LOOPBACK_PATH}")
}

/// An app registered with a platform: its client ID and secret. A desktop app cannot keep a
/// secret truly secret; Kick and Google both ask for one anyway, so it travels with the tokens.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AppCreds {
    pub client_id: String,
    pub client_secret: String,
}

impl AppCreds {
    pub fn new(id: &str, secret: &str) -> Self {
        Self { client_id: id.trim().to_string(), client_secret: secret.trim().to_string() }
    }

    pub fn is_complete(&self) -> bool {
        !self.client_id.trim().is_empty() && !self.client_secret.trim().is_empty()
    }
}

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).map_err(|e| Error::Other(format!("no randomness: {e}")))?;
    Ok(b)
}

/// A PKCE pair: the verifier kept here, the challenge sent with the sign-in.
#[derive(Debug, Clone)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    pub fn new() -> Result<Self> {
        let verifier = URL_SAFE_NO_PAD.encode(random_bytes::<32>()?);
        Ok(Self { challenge: challenge_of(&verifier), verifier })
    }
}

/// The S256 challenge for a verifier.
pub fn challenge_of(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// A random `state` that ties the answer to the sign-in that asked.
pub fn random_state() -> Result<String> {
    Ok(URL_SAFE_NO_PAD.encode(random_bytes::<16>()?))
}

/// The page that waits for the browser to come back with a code.
pub struct Loopback {
    listeners: Vec<TcpListener>,
    path: String,
}

impl Loopback {
    /// Listens on `port` on both loopback addresses, since `localhost` can mean either.
    /// Fails only when neither can be had (another copy is signing in, or the port is taken).
    pub async fn bind(port: u16) -> Result<Self> {
        let mut listeners = Vec::new();
        let mut last = None;
        for addr in [format!("127.0.0.1:{port}"), format!("[::1]:{port}")] {
            match TcpListener::bind(&addr).await {
                Ok(l) => listeners.push(l),
                Err(e) => last = Some(e),
            }
        }
        if listeners.is_empty() {
            let why = last.map(|e| e.to_string()).unwrap_or_default();
            return Err(Error::Other(format!(
                "could not open the sign-in page on port {port} ({why}). Close other sign-ins and try again"
            )));
        }
        Ok(Self { listeners, path: LOOPBACK_PATH.to_string() })
    }

    /// Listens on 127.0.0.1 alone, on any free port: for Google, whose desktop apps may
    /// come back to any loopback port. [`Loopback::port`] says which one.
    pub async fn bind_ipv4_any() -> Result<Self> {
        let l = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| Error::Other(format!("could not open the sign-in page ({e})")))?;
        Ok(Self { listeners: vec![l], path: LOOPBACK_PATH.to_string() })
    }

    /// The port actually listened on (for tests that bind port 0).
    pub fn port(&self) -> Option<u16> {
        self.listeners.first().and_then(|l| l.local_addr().ok()).map(|a| a.port())
    }

    /// Waits for the browser to come back with the code for `state`. Other requests (a
    /// favicon, a stray visit) get a short answer and the wait goes on.
    pub async fn wait(self, state: &str, cancel: &CancellationToken, limit: Duration) -> Result<String> {
        let deadline = tokio::time::sleep(limit);
        tokio::pin!(deadline);
        loop {
            let accept = async {
                match self.listeners.as_slice() {
                    [a] => a.accept().await,
                    [a, b, ..] => tokio::select! { r = a.accept() => r, r = b.accept() => r },
                    [] => std::future::pending().await,
                }
            };
            let (sock, _) = tokio::select! {
                _ = cancel.cancelled() => return Err(Error::Other("sign-in was cancelled".into())),
                _ = &mut deadline => return Err(Error::Other("the sign-in took too long, please try again".into())),
                r = accept => match r {
                    Ok(s) => s,
                    Err(e) => { log::debug!("loopback accept: {e}"); continue; }
                },
            };
            match answer(sock, &self.path, state).await {
                Some(r) => return r,
                None => continue,
            }
        }
    }
}

/// What the browser brought back on the callback path.
#[derive(Debug, PartialEq)]
pub enum Callback {
    Code(String),
    /// The platform said no (the streamer declined, or the app is set up wrong).
    Refused(String),
    /// A request that is not the answer to this sign-in.
    Other,
}

/// Reads a request line like `GET /callback?code=..&state=.. HTTP/1.1`.
pub fn parse_callback(request_line: &str, path: &str, state: &str) -> Callback {
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Callback::Other;
    };
    if method != "GET" {
        return Callback::Other;
    }
    let Ok(url) = url::Url::parse(&format!("http://localhost{target}")) else {
        return Callback::Other;
    };
    if url.path() != path {
        return Callback::Other;
    }
    let q = |k: &str| url.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    if q("state").as_deref() != Some(state) {
        return Callback::Other;
    }
    if let Some(e) = q("error") {
        let d = q("error_description").unwrap_or_default();
        return Callback::Refused(if d.is_empty() { e } else { format!("{e}: {d}") });
    }
    match q("code").filter(|c| !c.is_empty()) {
        Some(c) => Callback::Code(c),
        None => Callback::Other,
    }
}

/// Answers one browser request. `Some` ends the wait.
async fn answer(mut sock: TcpStream, path: &str, state: &str) -> Option<Result<String>> {
    let mut buf = vec![0u8; 8192];
    let mut n = 0;
    let read = async {
        loop {
            let r = sock.read(&mut buf[n..]).await.ok()?;
            if r == 0 {
                break;
            }
            n += r;
            if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") || n == buf.len() {
                break;
            }
        }
        Some(())
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.ok().flatten()?;
    let text = String::from_utf8_lossy(&buf[..n]).to_string();
    let line = text.lines().next().unwrap_or_default();
    let (status, body, result) = match parse_callback(line, path, state) {
        Callback::Code(c) => ("200 OK", PAGE_OK, Some(Ok(c))),
        Callback::Refused(e) => (
            "200 OK",
            PAGE_REFUSED,
            Some(Err(Error::Other(format!("the sign-in was not approved ({e})")))),
        ),
        Callback::Other => ("404 Not Found", PAGE_OTHER, None),
    };
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = sock.write_all(resp.as_bytes()).await;
    let _ = sock.shutdown().await;
    result
}

/// A small page in Moomu's dark look, so the tab the browser shows reads as Moomu Control's.
macro_rules! page {
    ($title:literal, $text:literal) => {
        concat!(
            "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width\">",
            "<title>Moomu Control</title><style>body{font:16px/1.5 system-ui,sans-serif;",
            "background:#141516;color:#ececed;display:grid;place-items:center;min-height:100vh;",
            "margin:0;padding:0 16px}main{max-width:420px}h1{font-size:20px;font-weight:500;",
            "margin:0 0 8px}p{margin:0;color:#9b9fa5}</style><main><h1>",
            $title,
            "</h1><p>",
            $text,
            "</p></main>"
        )
    };
}

const PAGE_OK: &str = page!("Connected", "You can close this tab and go back to Moomu Control.");
const PAGE_REFUSED: &str = page!(
    "Not connected",
    "The sign-in was not approved. Go back to Moomu Control to try again."
);
const PAGE_OTHER: &str = "Not found";

// ---------- Tokens ----------

/// A sign-in with Kick or YouTube, with the app it was made with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OAuthTokens {
    pub app: AppCreds,
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// When the access token runs out, as Unix seconds.
    #[serde(default)]
    pub expires_at: Option<i64>,
    /// The platform's id for the channel.
    pub user_id: String,
    /// The channel's name, for Settings.
    pub name: String,
}

/// A platform's token answer.
#[derive(Debug, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_in: Option<u64>,
}

impl TokenResponse {
    pub fn expires_at(&self) -> Option<i64> {
        self.expires_in
            .filter(|&s| s > 0)
            .map(|s| crate::twitch::unix_now().saturating_add(s.min(i64::MAX as u64) as i64))
    }
}

/// Runs whenever tokens change (after a refresh), to save them.
pub type SaveHook = Box<dyn Fn(&OAuthTokens) + Send + Sync>;
/// Fetches a fresh token from Moomu, which keeps the sign-in and renews it.
pub type LendFuture = futures_util::future::BoxFuture<'static, Result<OAuthTokens>>;
type LendHook = Box<dyn Fn() -> LendFuture + Send + Sync>;

/// Holds a sign-in, sends requests with it and refreshes it when the platform asks.
pub struct Session {
    http: reqwest::Client,
    /// Where refresh tokens are swapped for new access tokens.
    token_url: String,
    /// The sign-in. Kick and Google both want the client secret with a refresh.
    tokens: Mutex<OAuthTokens>,
    on_save: Option<SaveHook>,
    on_change: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Set when Moomu lends the token: renewing asks Moomu instead of the platform.
    lender: OnceLock<LendHook>,
    lost: AtomicBool,
}

impl Session {
    pub fn new(http: reqwest::Client, token_url: &str, tokens: OAuthTokens, on_save: Option<SaveHook>) -> Self {
        Self {
            http,
            token_url: token_url.to_string(),
            tokens: Mutex::new(tokens),
            on_save,
            on_change: OnceLock::new(),
            lender: OnceLock::new(),
            lost: AtomicBool::new(false),
        }
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    pub async fn tokens(&self) -> OAuthTokens {
        self.tokens.lock().await.clone()
    }

    /// The platform ended the sign-in: refreshing failed for good. Connecting again fixes it.
    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::SeqCst)
    }

    /// Renew the token by asking `f` (Moomu) instead of the platform. Set once, right after
    /// [`Self::new`]. An `Unauthorized` answer from `f` ends the sign-in.
    pub fn lend_with(&self, f: impl Fn() -> LendFuture + Send + Sync + 'static) {
        let _ = self.lender.set(Box::new(f));
    }

    /// Moomu lends this sign-in's token.
    pub fn is_lent(&self) -> bool {
        self.lender.get().is_some()
    }

    /// Runs `f` once the sign-in is lost. Set once.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        let _ = self.on_change.set(Box::new(f));
    }

    fn mark_lost(&self) {
        if !self.lost.swap(true, Ordering::SeqCst) {
            if let Some(f) = self.on_change.get() {
                f();
            }
        }
    }

    /// Sends a request built by `build` with the access token, refreshing first when it is
    /// about to run out, and once more if the platform answers 401.
    pub async fn send<F>(&self, build: F) -> Result<reqwest::Response>
    where
        F: Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        check(self.send_raw(build).await?).await
    }

    /// Like send, but let a provider classify non-success responses before
    /// check consumes the error body and discards headers such as Retry-After.
    pub(crate) async fn send_raw<F>(&self, build: F) -> Result<reqwest::Response>
    where
        F: Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    {
        if self.is_lost() {
            return Err(Error::Unauthorized { status: 401, body: "the sign-in has ended".into() });
        }
        let token = {
            let t = self.tokens.lock().await;
            let soon = t.expires_at.is_some_and(|e| e - crate::twitch::unix_now() < 60);
            (t.access_token.clone(), soon)
        };
        let token = if token.1 {
            self.refresh(&token.0).await?;
            self.tokens.lock().await.access_token.clone()
        } else {
            token.0
        };
        let resp = build(&self.http).bearer_auth(&token).send().await?;
        if resp.status().as_u16() != 401 {
            return Ok(resp);
        }
        self.refresh(&token).await?;
        let token = self.tokens.lock().await.access_token.clone();
        Ok(build(&self.http).bearer_auth(&token).send().await?)
    }

    /// Swaps the refresh token for a new access token, unless another request already did.
    async fn refresh(&self, failed: &str) -> Result<()> {
        let mut t = self.tokens.lock().await;
        if t.access_token != failed {
            return Ok(());
        }
        if let Some(lend) = self.lender.get() {
            return match lend().await {
                Ok(new) if !t.user_id.is_empty() && t.user_id != new.user_id => {
                    // Never retry a pending operation using another channel's credentials.
                    drop(t);
                    self.mark_lost();
                    Err(Error::Unauthorized { status: 409, body: "the linked channel changed".into() })
                }
                Ok(new) => {
                    *t = new;
                    Ok(())
                }
                Err(e) if e.is_unauthorized() => {
                    drop(t);
                    self.mark_lost();
                    Err(e)
                }
                Err(e) => Err(e),
            };
        }
        let Some(rt) = t.refresh_token.clone() else {
            drop(t);
            self.mark_lost();
            return Err(Error::Unauthorized { status: 401, body: "the sign-in has ended".into() });
        };
        let resp = self
            .http
            .post(&self.token_url)
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", rt.as_str()),
                ("client_id", t.app.client_id.as_str()),
                ("client_secret", t.app.client_secret.as_str()),
            ])
            .send()
            .await?;
        let status = resp.status().as_u16();
        // 400 invalid_grant and 401 both mean the refresh token is no good any more.
        if status == 400 || status == 401 || status == 403 {
            let body = resp.text().await.unwrap_or_default();
            drop(t);
            log::warn!("refresh refused ({status}): {}", body.chars().take(200).collect::<String>());
            self.mark_lost();
            return Err(Error::Unauthorized { status, body });
        }
        let tok: TokenResponse = check(resp).await?.json().await?;
        t.expires_at = tok.expires_at();
        t.access_token = tok.access_token;
        // Google keeps the refresh token it gave first; Kick sends a new one each time.
        if let Some(r) = tok.refresh_token.filter(|r| !r.is_empty()) {
            t.refresh_token = Some(r);
        }
        if let Some(f) = &self.on_save {
            f(&t);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_matches_rfc_7636_example() {
        // RFC 7636, appendix B.
        assert_eq!(
            challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let p = Pkce::new().unwrap();
        assert_eq!(p.verifier.len(), 43);
        assert_eq!(challenge_of(&p.verifier), p.challenge);
    }

    #[test]
    fn callback_reads_code_and_checks_state() {
        let path = "/callback";
        assert_eq!(
            parse_callback("GET /callback?code=abc&state=s1 HTTP/1.1", path, "s1"),
            Callback::Code("abc".into())
        );
        assert_eq!(parse_callback("GET /callback?code=abc&state=s2 HTTP/1.1", path, "s1"), Callback::Other);
        assert_eq!(parse_callback("GET /favicon.ico HTTP/1.1", path, "s1"), Callback::Other);
        assert_eq!(parse_callback("POST /callback?code=abc&state=s1 HTTP/1.1", path, "s1"), Callback::Other);
        assert_eq!(
            parse_callback("GET /callback?error=access_denied&state=s1 HTTP/1.1", path, "s1"),
            Callback::Refused("access_denied".into())
        );
        assert_eq!(parse_callback("", path, "s1"), Callback::Other);
    }

    #[tokio::test]
    async fn loopback_waits_past_stray_requests() {
        let lb = Loopback::bind(0).await.unwrap();
        let port = lb.port().unwrap();
        let cancel = CancellationToken::new();
        let wait = tokio::spawn(async move { lb.wait("st", &cancel, Duration::from_secs(10)).await });
        let get = |target: &'static str| async move {
            let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            s.write_all(format!("GET {target} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes()).await.unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).await.unwrap();
            out
        };
        assert!(get("/favicon.ico").await.starts_with("HTTP/1.1 404"));
        let page = get("/callback?state=st&code=xyz").await;
        assert!(page.starts_with("HTTP/1.1 200") && page.contains("Connected"));
        assert_eq!(wait.await.unwrap().unwrap(), "xyz");
    }

    #[tokio::test]
    async fn session_refreshes_once_on_401_and_saves() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::Arc;
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let base = crate::testutil::mock(move |head, body| {
            if head.starts_with("POST /token") {
                assert!(body.contains("grant_type=refresh_token") && body.contains("client_secret=sec"));
                return (200, r#"{"access_token":"new","refresh_token":"r2","expires_in":3600}"#.into());
            }
            c.fetch_add(1, Ordering::SeqCst);
            if head.to_ascii_lowercase().contains("authorization: bearer new") {
                (200, "{}".into())
            } else {
                (401, "{}".into())
            }
        })
        .await;
        let saved = Arc::new(std::sync::Mutex::new(None));
        let s2 = saved.clone();
        let t = OAuthTokens {
            app: AppCreds::new("id", "sec"),
            access_token: "old".into(),
            refresh_token: Some("r1".into()),
            expires_at: None,
            user_id: "1".into(),
            name: "x".into(),
        };
        let sess = Session::new(
            reqwest::Client::new(),
            &format!("{base}/token"),
            t,
            Some(Box::new(move |t: &OAuthTokens| *s2.lock().unwrap() = Some(t.clone()))),
        );
        let url = format!("{base}/thing");
        sess.send(|h| h.get(&url)).await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let s = saved.lock().unwrap().clone().unwrap();
        assert_eq!((s.access_token.as_str(), s.refresh_token.as_deref()), ("new", Some("r2")));
        assert!(!sess.is_lost());
    }

    #[tokio::test]
    async fn refused_refresh_ends_the_sign_in() {
        let base = crate::testutil::mock(|head, _| {
            if head.starts_with("POST /token") {
                (400, r#"{"error":"invalid_grant"}"#.into())
            } else {
                (401, "{}".into())
            }
        })
        .await;
        let t = OAuthTokens {
            app: AppCreds::new("id", "sec"),
            access_token: "old".into(),
            refresh_token: Some("r1".into()),
            expires_at: None,
            user_id: "1".into(),
            name: "x".into(),
        };
        let sess = Session::new(reqwest::Client::new(), &format!("{base}/token"), t, None);
        let url = format!("{base}/thing");
        assert!(sess.send(|h| h.get(&url)).await.unwrap_err().is_unauthorized());
        assert!(sess.is_lost());
    }
}
