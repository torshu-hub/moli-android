//! The connection to Hyundai Europe, as Home Assistant makes it today
//! (`hyundai_kia_connect_api` 5.4.4, 25 Nov. 2026, `KiaUvoApiEU` and
//! `cci_auth`): e-mail and password, no web page, no token to paste.
//!
//! 1. A device is registered with the vehicle API (`notifications/register`,
//!    signed by a `Stamp`); its id goes with every call.
//! 2. The `OneApp` login: the authorize page (its cookies kept), the RSA key,
//!    the password sent encrypted, a redirect carrying a code.
//! 3. The code is traded for the app's tokens (CCI), then those for the token
//!    the vehicle API takes (CCS, an hour). Both calls carry the app's
//!    `X-Fingerprint` (an HMAC Hyundai checks since 14 Oct. 2026).
//! 4. The CCI tokens are kept in the vault (`session`): a renewal needs no
//!    password, and a restart of Moli no new login.
//!
//! The constants below are the app's (as the library reads them from it):
//! they change with Hyundai's app releases, and the login with them.

use std::time::Duration;

use anyhow::{Context as _, bail};
use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD, Engine as _};
use http::{Method, StatusCode};
use num_bigint::BigUint;
use ring::rand::{SecureRandom as _, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use crate::net::{self, Jar, Payload};

/// The vehicle API (`ccapi`), on port 8080.
pub(crate) const CCAPI: &str = "https://prd.eu-ccapi.hyundai.com:8080";
const IDP: &str = "https://idpconnect-eu.hyundai.com";
const CCI: &str = "https://cci-api-eu.hyundai.com";

pub(crate) const SERVICE_ID: &str = "6d477c38-3ca4-4cf3-9557-2a1929a94654";
pub(crate) const APP_ID: &str = "014d2225-8495-4735-812d-2616334fd15d";
/// XOR key of the `Stamp` (base64, as the app holds it).
const CFB: &str = "RFtoRq/vDXJmRndoZaZQyfOot7OrIqGVFj96iY2WL3yyH5Z/pUvlUhqmCxD2t+D65SQ=";
const ONEAPP_CLIENT_ID: &str = "4f4953b5-02e1-4dbc-8599-87e983ee1be5";
const ONEAPP_REDIRECT: &str = "https://oneapp.hyundai.com/redirect";
const PACKAGE_ID: &str = "com.hyundai.oneapp.eu";
/// The Android `OneApp` build the fingerprint gate checks the signature against.
const CLIENT_NAME: &str = "HyundaiEU";
const CLIENT_VERSION: &str = "1.4.0";
const CLIENT_OS_CODE: &str = "android";
const CLIENT_OS_VERSION: &str = "14";
const CLIENT_DEVICE_MODEL: &str = "SM-S918B";
/// The HMAC key's secret pieces (`secret`, `piece`, `suffix`), Hyundai's.
const FINGERPRINT_PIECES: [&str; 3] = ["OsZDfDuCyVX", "yfqjCoA2JbX", "2MrLpGwNBC"];

pub(crate) const USER_AGENT_API: &str = "okhttp/3.12.0";
const USER_AGENT_CCI: &str = "okhttp/4.12.0";
const USER_AGENT_LOGIN: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36_CCS_APP_AOS";

/// The language the app's headers declare.
const LANGUAGE: &str = "fr";
const LIMIT: Duration = Duration::from_secs(30);
/// A CCS token is renewed this long before it ends (the library's margin).
const MARGIN: Duration = Duration::from_secs(360);
const FLOOR: Duration = Duration::from_secs(300);

// ------------------------------------------------------------- signatures

/// The `Stamp` header: the app id and the time, XOR the app's key.
pub(crate) fn stamp_at(unix_seconds: i64) -> String {
    let key = BASE64_STANDARD.decode(CFB).unwrap_or_default();
    let raw = format!("{APP_ID}:{unix_seconds}");
    let mixed: Vec<u8> = key.iter().zip(raw.bytes()).map(|(a, b)| a ^ b).collect();
    BASE64_STANDARD.encode(mixed)
}

pub(crate) fn stamp() -> String {
    stamp_at(jiff::Timestamp::now().as_second())
}

/// `X-Fingerprint`: HMAC-SHA256 keyed by the client identity and the app's
/// pieces, over the identity, the OS version, the timestamp and the body
/// without its white space.
pub(crate) fn fingerprint(timestamp: &str, body: &str) -> String {
    use std::fmt::Write as _;
    let identity = format!("{PACKAGE_ID}{CLIENT_NAME}{CLIENT_VERSION}{CLIENT_OS_CODE}");
    let key = format!("{identity}{}", FINGERPRINT_PIECES.concat());
    let compact: String = body.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let message = format!("{identity}{CLIENT_OS_VERSION}{timestamp}{compact}");
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key.as_bytes());
    let tag = ring::hmac::sign(&key, message.as_bytes());
    let mut out = String::with_capacity(64);
    for b in tag.as_ref() {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn random_bytes(n: usize) -> Vec<u8> {
    let mut out = vec![0; n];
    // ring's system generator does not fail on the platforms Moli runs on.
    let _ = SystemRandom::new().fill(&mut out);
    out
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn uuid4() -> String {
    let mut b = random_bytes(16);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex(&b);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// The current UTC offset of Hyundai's data time zone, `+01:00`.
fn offset() -> String {
    let seconds = jiff::tz::TimeZone::get("Europe/Berlin")
        .map_or(3600, |tz| tz.to_offset(jiff::Timestamp::now()).seconds());
    let sign = if seconds < 0 { '-' } else { '+' };
    let s = seconds.unsigned_abs();
    format!("{sign}{:02}:{:02}", s / 3600, (s % 3600) / 60)
}

/// The headers of the fingerprint-gated app endpoints, signed over `body`.
fn signed_headers(device_id: &str, body: &str) -> Vec<(&'static str, String)> {
    let timestamp = jiff::Timestamp::now().as_millisecond().to_string();
    let request_id = format!(
        "{}_{}_AOS",
        hex(&random_bytes(12)).to_uppercase(),
        device_id.replace('-', "")
    );
    vec![
        ("client-id", PACKAGE_ID.into()),
        ("client-name", CLIENT_NAME.into()),
        ("client-version", CLIENT_VERSION.into()),
        ("client-os-code", CLIENT_OS_CODE.into()),
        ("client-os-version", CLIENT_OS_VERSION.into()),
        ("client-device-id", device_id.into()),
        ("client-device-model", CLIENT_DEVICE_MODEL.into()),
        ("client-notification-provider-type", "FCM".into()),
        ("locale", LANGUAGE.to_uppercase()),
        ("timezone", offset()),
        ("App-Request-Id", request_id),
        ("X-Brand", "Hyundai".into()),
        ("X-Region", "eu".into()),
        ("user-agent", USER_AGENT_CCI.into()),
        ("accept", "*/*".into()),
        ("accept-language", LANGUAGE.into()),
        ("X-Fingerprint", fingerprint(&timestamp, body)),
        ("X-Timestamp", timestamp),
    ]
}

/// The headers of the older, unsigned app endpoints (the library's fallback
/// when the gate answers with its own refusal).
fn legacy_headers(device_id: &str) -> Vec<(&'static str, String)> {
    vec![
        ("client-id", PACKAGE_ID.into()),
        ("client-name", "hyundai".into()),
        ("client-version", "1.3.3".into()),
        ("client-os-code", "ios".into()),
        ("client-os-version", "18.7".into()),
        ("client-device-id", device_id.into()),
        ("client-device-model", "iPhone".into()),
        ("client-notification-provider-type", "APNS".into()),
        ("locale", LANGUAGE.to_uppercase()),
        ("timezone", offset()),
        ("accept", "application/json".into()),
        ("accept-language", LANGUAGE.into()),
        ("user-agent", USER_AGENT_API.into()),
    ]
}

/// The fingerprint gate's own refusals (9035 missing, 9036 wrong, 9037 late).
fn gate_refused(answer: &net::Answer) -> bool {
    answer.status.is_client_error() && matches!(answer.json()["code"].as_i64(), Some(9035..=9037))
}

/// RSA PKCS#1 v1.5 encryption of the password with Hyundai's key, in hex.
pub(crate) fn encrypt_password(n_b64: &str, e_b64: &str, password: &str) -> anyhow::Result<String> {
    let decode = |s: &str| BASE64_URL_SAFE_NO_PAD.decode(s.trim_end_matches('='));
    let n = BigUint::from_bytes_be(&decode(n_b64).context("RSA modulus")?);
    let e = BigUint::from_bytes_be(&decode(e_b64).context("RSA exponent")?);
    let k = usize::try_from(n.bits().div_ceil(8))?;
    let message = password.as_bytes();
    if k < 11 || message.len() > k - 11 {
        bail!("password too long for Hyundai's key");
    }
    let mut padding = random_bytes(k - message.len() - 3);
    for b in &mut padding {
        while *b == 0 {
            *b = random_bytes(1)[0];
        }
    }
    let mut block = Vec::with_capacity(k);
    block.extend_from_slice(&[0, 2]);
    block.extend_from_slice(&padding);
    block.push(0);
    block.extend_from_slice(message);
    let cipher = BigUint::from_bytes_be(&block).modpow(&e, &n).to_bytes_be();
    let mut out = vec![0; k - cipher.len()];
    out.extend_from_slice(&cipher);
    Ok(hex(&out))
}

// ---------------------------------------------------------------- session

/// The app's tokens, kept in the vault (`session`).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Session {
    pub(crate) device_id: String,
    #[serde(default)]
    pub(crate) access_token: String,
    #[serde(default)]
    pub(crate) refresh_token: String,
    #[serde(default)]
    pub(crate) exchangeable_access_token: String,
    #[serde(default)]
    pub(crate) exchangeable_refresh_token: String,
    #[serde(default)]
    pub(crate) non_ccs_token: String,
    #[serde(default)]
    pub(crate) non_ccs_refresh_token: String,
    #[serde(default)]
    pub(crate) id_token: String,
}

impl Session {
    fn merge(&mut self, answer: &Json) {
        let take = |field: &mut String, key: &str| {
            if let Some(v) = answer[key].as_str().filter(|v| !v.is_empty()) {
                v.clone_into(field);
            }
        };
        take(&mut self.access_token, "accessToken");
        take(&mut self.refresh_token, "refreshToken");
        take(
            &mut self.exchangeable_access_token,
            "exchangeableAccessToken",
        );
        take(
            &mut self.exchangeable_refresh_token,
            "exchangeableRefreshToken",
        );
        take(&mut self.non_ccs_token, "nonCcsToken");
        take(&mut self.non_ccs_refresh_token, "nonCcsRefreshToken");
        take(&mut self.id_token, "idToken");
    }

    pub(crate) fn has_tokens(&self) -> bool {
        !self.refresh_token.is_empty()
    }
}

/// Why a login did not give a session.
#[derive(Debug)]
pub(crate) enum LoginError {
    /// Hyundai says the e-mail or the password is wrong.
    Credentials,
    /// The account must accept new terms in Hyundai's app or site first.
    Consent,
    /// Anything else (network, a refusal Hyundai does not explain, a change
    /// of Hyundai's API): tried again later.
    Other(anyhow::Error),
}

impl std::fmt::Display for LoginError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Credentials => f.write_str("invalid credentials"),
            Self::Consent => f.write_str("consent required"),
            Self::Other(e) => write!(f, "{e:#}"),
        }
    }
}

impl From<anyhow::Error> for LoginError {
    fn from(e: anyhow::Error) -> Self {
        Self::Other(e)
    }
}

/// Registers a device with the vehicle API; a random id if it refuses (the
/// library does the same: the login does not depend on it).
pub(crate) async fn register_device() -> String {
    let body = json!({
        "pushRegId": hex(&random_bytes(32)),
        "pushType": "GCM",
        "uuid": uuid4(),
    })
    .to_string();
    let headers = [
        ("ccsp-service-id", SERVICE_ID.to_owned()),
        ("ccsp-application-id", APP_ID.to_owned()),
        ("Stamp", stamp()),
        ("content-type", "application/json;charset=UTF-8".to_owned()),
        ("user-agent", USER_AGENT_API.to_owned()),
    ];
    let url = format!("{CCAPI}/api/v1/spa/notifications/register");
    match net::send(Method::POST, &url, &headers, Payload::Json(body), LIMIT).await {
        Ok(answer) => {
            if let Some(id) = answer.json()["resMsg"]["deviceId"].as_str() {
                return id.to_owned();
            }
            tracing::warn!(status = answer.status.as_u16(), body = %answer.excerpt(), "hyundai: device registration refused, using a random device id");
        }
        Err(e) => {
            tracing::warn!(error = %format!("{e:#}"), "hyundai: device registration failed, using a random device id");
        }
    }
    uuid4()
}

/// The authorize page, its redirects followed on Hyundai's login host, its
/// cookies kept for the sign-in.
async fn authorize(jar: &mut Jar) -> anyhow::Result<()> {
    let query = net::form_encode(&[
        ("response_type", "code"),
        ("client_id", ONEAPP_CLIENT_ID),
        ("redirect_uri", ONEAPP_REDIRECT),
        ("lang", "en"),
        ("state", "ccsp"),
        ("country", "de"),
    ]);
    let mut url = format!("{IDP}/auth/api/v2/user/oauth2/authorize?{query}");
    for _ in 0..10 {
        let mut headers = vec![("user-agent", USER_AGENT_LOGIN.to_owned())];
        if let Some(cookie) = jar.header() {
            headers.push(("cookie", cookie));
        }
        let answer = net::send(Method::GET, &url, &headers, Payload::None, LIMIT).await?;
        jar.take(&answer.headers);
        if answer.status.is_redirection()
            && let Some(next) = answer.header("location")
        {
            let next = if next.starts_with('/') {
                format!("{IDP}{next}")
            } else {
                next.to_owned()
            };
            if next.contains("/error?status=400") {
                bail!(
                    "Hyundai's login refused the request (blocked as abusive, not a password problem)"
                );
            }
            if !next.starts_with(IDP) {
                return Ok(());
            }
            url = next;
            continue;
        }
        if String::from_utf8_lossy(&answer.body)
            .to_lowercase()
            .contains("abusing")
        {
            bail!(
                "Hyundai's login refused the request (blocked as abusive, not a password problem)"
            );
        }
        if !answer.status.is_success() {
            bail!("authorize: HTTP {}", answer.status.as_u16());
        }
        return Ok(());
    }
    bail!("authorize: too many redirects")
}

/// The code of a sign-in: the e-mail and the encrypted password.
async fn sign_in(jar: &mut Jar, username: &str, password: &str) -> Result<String, LoginError> {
    let certs = net::send(
        Method::GET,
        &format!("{IDP}/auth/api/v1/accounts/certs"),
        &[("user-agent", USER_AGENT_LOGIN.to_owned())],
        Payload::None,
        LIMIT,
    )
    .await?;
    if certs.status != StatusCode::OK {
        return Err(anyhow::anyhow!("RSA key: HTTP {}", certs.status.as_u16()).into());
    }
    let key = certs.json()["retValue"].clone();
    let (Some(n), Some(e)) = (key["n"].as_str(), key["e"].as_str()) else {
        return Err(anyhow::anyhow!("RSA key: unexpected answer {}", certs.excerpt()).into());
    };
    let encrypted = encrypt_password(n, e, password)?;
    let form = net::form_encode(&[
        ("client_id", ONEAPP_CLIENT_ID),
        ("encryptedPassword", "true"),
        ("password", &encrypted),
        ("redirect_uri", ONEAPP_REDIRECT),
        ("scope", ""),
        ("nonce", ""),
        ("state", "ccsp"),
        ("username", username),
        ("connector_session_key", ""),
        ("kid", key["kid"].as_str().unwrap_or("")),
        ("_csrf", ""),
    ]);
    let mut headers = vec![("user-agent", USER_AGENT_LOGIN.to_owned())];
    if let Some(cookie) = jar.header() {
        headers.push(("cookie", cookie));
    }
    let answer = net::send(
        Method::POST,
        &format!("{IDP}/auth/account/signin"),
        &headers,
        Payload::Form(form),
        LIMIT,
    )
    .await?;
    if answer.status != StatusCode::FOUND {
        return Err(anyhow::anyhow!(
            "sign-in: HTTP {} {}",
            answer.status.as_u16(),
            answer.excerpt()
        )
        .into());
    }
    let location = answer.header("location").unwrap_or("").to_owned();
    signin_outcome(&location)
}

/// What the sign-in's redirect says.
pub(crate) fn signin_outcome(location: &str) -> Result<String, LoginError> {
    if let Some(code) = net::query_value(location, "code").filter(|c| !c.is_empty()) {
        return Ok(code);
    }
    if let Some(why) = net::query_value(location, "error_description")
        .or_else(|| net::query_value(location, "error"))
    {
        if why.trim().eq_ignore_ascii_case("invalid credentials") {
            return Err(LoginError::Credentials);
        }
        return Err(anyhow::anyhow!("sign-in refused: {why}").into());
    }
    if location.contains("/web/v1/user/authorization") {
        return Err(LoginError::Consent);
    }
    if location.contains("authorize") {
        // Sent back to the login page: Hyundai's way of saying « wrong ».
        return Err(LoginError::Credentials);
    }
    Err(anyhow::anyhow!(
        "sign-in: unexpected redirect {}",
        &location[..location.len().min(200)]
    )
    .into())
}

/// Trades the sign-in's code for the app's tokens.
async fn trade_code(session: &mut Session, code: &str) -> anyhow::Result<()> {
    let query = net::form_encode(&[("code", code)]);
    let signed = signed_headers(&session.device_id, "");
    let mut answer = net::send(
        Method::POST,
        &format!("{CCI}/auth/v1/token?{query}"),
        &signed,
        Payload::None,
        LIMIT,
    )
    .await?;
    if answer.status != StatusCode::OK && gate_refused(&answer) {
        tracing::warn!(
            "hyundai: the fingerprint gate refused the code exchange, trying the older route"
        );
        answer = net::send(
            Method::POST,
            &format!("{CCI}/domain/api/v1/auth/token?{query}"),
            &legacy_headers(&session.device_id),
            Payload::None,
            LIMIT,
        )
        .await?;
    }
    if answer.status != StatusCode::OK {
        bail!(
            "code exchange: HTTP {} {}",
            answer.status.as_u16(),
            answer.excerpt()
        );
    }
    session.merge(&answer.json());
    Ok(())
}

fn token_headers(
    session: &Session,
    mut headers: Vec<(&'static str, String)>,
) -> Vec<(&'static str, String)> {
    headers.push(("authorization", format!("Bearer {}", session.access_token)));
    headers.push(("Authentication", session.non_ccs_token.clone()));
    if !session.exchangeable_access_token.is_empty() {
        headers.push((
            "exchangeable-token",
            session.exchangeable_access_token.clone(),
        ));
        headers.push(("non-ccs-token", session.non_ccs_token.clone()));
    }
    headers
}

/// The token the vehicle API takes, and how long it lasts.
pub(crate) async fn vehicle_token(session: &Session) -> anyhow::Result<(String, Duration)> {
    let url = |base: &str| format!("{base}?serviceType=CCS");
    let mut answer = net::send(
        Method::POST,
        &url(&format!("{CCI}/auth/v1/token-exchange")),
        &token_headers(session, signed_headers(&session.device_id, "")),
        Payload::None,
        LIMIT,
    )
    .await?;
    if answer.status != StatusCode::OK && gate_refused(&answer) {
        tracing::warn!(
            "hyundai: the fingerprint gate refused the token exchange, trying the older route"
        );
        answer = net::send(
            Method::POST,
            &url(&format!("{CCI}/domain/api/v1/auth/token-exchange")),
            &token_headers(session, legacy_headers(&session.device_id)),
            Payload::None,
            LIMIT,
        )
        .await?;
    }
    if answer.status != StatusCode::OK {
        bail!(
            "token exchange: HTTP {} {}",
            answer.status.as_u16(),
            answer.excerpt()
        );
    }
    let json = answer.json();
    let token = json["accessToken"]
        .as_str()
        .or_else(|| json["ccsAccessToken"].as_str())
        .filter(|t| !t.is_empty())
        .with_context(|| format!("token exchange: no token in {}", answer.excerpt()))?;
    // `expiresTime` is a lifetime in seconds (an hour, seen live on 30 Oct.).
    let lifetime = json["expiresTime"]
        .as_u64()
        .or_else(|| json["expiresTime"].as_str().and_then(|s| s.parse().ok()))
        .map_or(Duration::from_secs(3600), Duration::from_secs);
    Ok((token.to_owned(), lifetime.saturating_sub(MARGIN).max(FLOOR)))
}

/// A full login: a new device and new tokens.
pub(crate) async fn login(username: &str, password: &str) -> Result<Session, LoginError> {
    let mut session = Session {
        device_id: register_device().await,
        ..Session::default()
    };
    let mut jar = Jar::default();
    authorize(&mut jar).await?;
    let code = sign_in(&mut jar, username, password).await?;
    trade_code(&mut session, &code).await?;
    if !session.has_tokens() {
        return Err(anyhow::anyhow!("code exchange: no tokens").into());
    }
    Ok(session)
}

/// Renews the app's tokens without the password.
pub(crate) async fn refresh(session: &mut Session) -> anyhow::Result<()> {
    let body = json!({
        "accessToken": session.access_token,
        "refreshToken": session.refresh_token,
        "exchangeableAccessToken": session.exchangeable_access_token,
        "exchangeableRefreshToken": session.exchangeable_refresh_token,
        "nonCcsToken": session.non_ccs_token,
        "nonCcsRefreshToken": session.non_ccs_refresh_token,
        "idToken": session.id_token,
    })
    .to_string();
    let mut answer = net::send(
        Method::POST,
        &format!("{CCI}/auth/v2/token-refresh"),
        &signed_headers(&session.device_id, &body),
        Payload::Json(body.clone()),
        LIMIT,
    )
    .await?;
    if answer.status != StatusCode::OK && gate_refused(&answer) {
        tracing::warn!("hyundai: the fingerprint gate refused the renewal, trying the older route");
        answer = net::send(
            Method::POST,
            &format!("{CCI}/domain/api/v2/auth/token-refresh"),
            &token_headers(session, legacy_headers(&session.device_id)),
            Payload::Json(body),
            LIMIT,
        )
        .await?;
    }
    if answer.status != StatusCode::OK {
        bail!(
            "renewal: HTTP {} {}",
            answer.status.as_u16(),
            answer.excerpt()
        );
    }
    session.merge(&answer.json());
    // A cookie `t=` may carry a newer exchangeable token.
    for value in answer.headers.get_all("set-cookie") {
        if let Ok(text) = value.to_str()
            && let Some(rest) = text.split(';').find_map(|p| p.trim().strip_prefix("t="))
            && !rest.is_empty()
        {
            rest.clone_into(&mut session.exchangeable_access_token);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fingerprint_matches_hyundais_live_vector() {
        // The library's live-pinned Hyundai vector (an exchange that answered
        // 200 on 14 Oct. 2026): empty body, this timestamp.
        assert_eq!(
            fingerprint("1792000084084", ""),
            "df04e3dadd52288ce5b280b368af261272556b5360adbc90a817a167526e2946"
        );
    }

    #[test]
    fn white_space_in_the_body_does_not_change_the_signature() {
        assert_eq!(
            fingerprint("1", r#"{"a": "b", "c": 1}"#),
            fingerprint("1", r#"{"a":"b","c":1}"#)
        );
    }

    #[test]
    fn the_stamp_is_the_app_id_and_time_under_the_apps_key() {
        let stamp = stamp_at(1_700_000_000);
        let key = BASE64_STANDARD.decode(CFB).unwrap();
        let mixed = BASE64_STANDARD.decode(&stamp).unwrap();
        let clear: Vec<u8> = key.iter().zip(&mixed).map(|(a, b)| a ^ b).collect();
        assert_eq!(
            String::from_utf8(clear).unwrap(),
            format!("{APP_ID}:1700000000")
        );
    }

    #[test]
    #[allow(clippy::many_single_char_names)]
    fn the_password_is_padded_and_encrypted_with_the_key() {
        // Decrypting with the test key gives the PKCS#1 v1.5 block back.
        let (n, e, d) = test_key();
        let n_b64 = BASE64_URL_SAFE_NO_PAD.encode(n.to_bytes_be());
        let e_b64 = BASE64_URL_SAFE_NO_PAD.encode(e.to_bytes_be());
        let cipher = encrypt_password(&n_b64, &e_b64, "secret pass").unwrap();
        let k = usize::try_from(n.bits().div_ceil(8)).unwrap();
        assert_eq!(cipher.len(), 2 * k);
        let c = BigUint::parse_bytes(cipher.as_bytes(), 16).unwrap();
        let mut block = c.modpow(&d, &n).to_bytes_be();
        while block.len() < k {
            block.insert(0, 0);
        }
        assert_eq!(&block[..2], &[0, 2]);
        let zero = block[2..].iter().position(|b| *b == 0).unwrap() + 2;
        assert!(zero >= 10, "at least 8 bytes of padding");
        assert_eq!(&block[zero + 1..], b"secret pass");
    }

    /// An RSA key on two Mersenne primes (2^127 − 1, 2^89 − 1): 216 bits,
    /// enough for the round trip of a short password.
    #[allow(clippy::many_single_char_names)]
    fn test_key() -> (BigUint, BigUint, BigUint) {
        let one = BigUint::from(1_u32);
        let p = (BigUint::from(1_u32) << 127_u32) - &one;
        let q = (BigUint::from(1_u32) << 89_u32) - &one;
        let n = &p * &q;
        let e = BigUint::from(65_537_u32);
        let phi = (&p - &one) * (&q - &one);
        let d = e.modinv(&phi).unwrap();
        (n, e, d)
    }

    #[test]
    fn the_sign_in_redirect_says_what_happened() {
        assert_eq!(
            signin_outcome("https://oneapp.hyundai.com/redirect?code=abc%3D1&state=ccsp").unwrap(),
            "abc=1"
        );
        assert!(matches!(
            signin_outcome(
                "https://x/redirect?error=access_denied&error_description=Invalid+credentials"
            ),
            Err(LoginError::Credentials)
        ));
        assert!(matches!(
            signin_outcome(
                "https://idpconnect-eu.hyundai.com/auth/api/v2/user/oauth2/authorize?x=1"
            ),
            Err(LoginError::Credentials)
        ));
        assert!(matches!(
            signin_outcome("https://idpconnect-eu.hyundai.com/web/v1/user/authorization?x"),
            Err(LoginError::Consent)
        ));
        assert!(matches!(
            signin_outcome("https://elsewhere/"),
            Err(LoginError::Other(_))
        ));
    }

    #[test]
    fn the_session_takes_what_hyundai_renews_and_keeps_the_rest() {
        let mut s = Session {
            device_id: "d".into(),
            refresh_token: "r1".into(),
            id_token: "i1".into(),
            ..Session::default()
        };
        s.merge(&json!({"accessToken": "a2", "refreshToken": "r2", "idToken": ""}));
        assert_eq!(
            (
                s.access_token.as_str(),
                s.refresh_token.as_str(),
                s.id_token.as_str()
            ),
            ("a2", "r2", "i1")
        );
        let text = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Session>(&text).unwrap(), s);
    }

    #[test]
    fn the_offset_looks_like_the_apps() {
        let o = offset();
        assert!(o == "+01:00" || o == "+02:00", "{o}");
    }
}
