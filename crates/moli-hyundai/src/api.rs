//! The vehicle API (`prd.eu-ccapi.hyundai.com:8080`): one client per
//! account, which keeps its token valid and its session in the vault.

use std::fmt;
use std::time::Duration;

use http::Method;
use moli_runtime::DriverCtx;
use serde_json::{Value as Json, json};
use tokio::time::Instant;

use crate::auth::{self, APP_ID, CCAPI, LoginError, SERVICE_ID, Session, USER_AGENT_API};
use crate::net::{self, Payload};

pub(crate) const USERNAME_KEY: &str = "username";
pub(crate) const PASSWORD_KEY: &str = "password";
pub(crate) const PIN_KEY: &str = "pin";
const SESSION_KEY: &str = "session";
const LIMIT: Duration = Duration::from_secs(30);

/// What Hyundai answered when it did not do what was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The token is no longer taken (`7501`, « token expired »).
    Token,
    /// The device id is no longer known (`4002`).
    Device,
    /// The PIN is wrong (`4003`), or its control token (`4032`).
    Pin,
    /// The same order is already on its way (`4004`).
    Duplicate,
    /// This car does not take this order (`4005`).
    Unsupported,
    /// The car did not answer (`4081`, `9999`).
    NotReached,
    /// Hyundai cannot reach the car now (`5031`).
    Unavailable,
    /// Too many calls (`5091`, `BK02`): quiet for a while.
    TooMany,
    /// Something else, said in `message`.
    Other,
}

#[derive(Debug)]
pub(crate) enum ApiError {
    Login(LoginError),
    Refused {
        refusal: Refusal,
        code: String,
        message: String,
    },
    Transport(anyhow::Error),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Login(e) => write!(f, "login: {e}"),
            Self::Refused { code, message, .. } => write!(f, "Hyundai {code}: {message}"),
            Self::Transport(e) => write!(f, "{e:#}"),
        }
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        Self::Transport(e)
    }
}

impl From<LoginError> for ApiError {
    fn from(e: LoginError) -> Self {
        Self::Login(e)
    }
}

impl ApiError {
    pub(crate) fn refusal(&self) -> Option<Refusal> {
        match self {
            Self::Refused { refusal, .. } => Some(*refusal),
            _ => None,
        }
    }
}

/// Hyundai's verdict on an answer (the library's `_check_response_for_errors`).
pub(crate) fn verdict(status: http::StatusCode, body: &Json) -> Result<(), ApiError> {
    let refused = |code: &str, message: String| {
        let refusal = match code {
            "7501" => Refusal::Token,
            "4002" => Refusal::Device,
            "4003" | "4032" => Refusal::Pin,
            "4004" => Refusal::Duplicate,
            "4005" => Refusal::Unsupported,
            "4081" | "9999" => Refusal::NotReached,
            "5031" => Refusal::Unavailable,
            "5091" | "BK02" | "4292" => Refusal::TooMany,
            _ => Refusal::Other,
        };
        Err(ApiError::Refused {
            refusal,
            code: code.to_owned(),
            message,
        })
    };
    if body["retCode"].as_str() == Some("F") {
        let code = match &body["resCode"] {
            Json::String(s) => s.clone(),
            other => other.to_string(),
        };
        let message = match &body["resMsg"] {
            Json::String(s) => s.clone(),
            other => other.to_string(),
        };
        return refused(&code, message);
    }
    if let Some(error) = body["error"].as_str().or_else(|| body["errMsg"].as_str()) {
        let lower = error.to_lowercase();
        if lower.contains("token") && lower.contains("expired") {
            return refused("7501", error.to_owned());
        }
        return refused("error", error.to_owned());
    }
    if body["retMsg"].as_str() == Some("Received unexpected statusCode") {
        return refused("7501", "Received unexpected statusCode".to_owned());
    }
    if status == http::StatusCode::UNAUTHORIZED {
        return refused("7501", format!("HTTP {}", status.as_u16()));
    }
    if !status.is_success() {
        return refused(&status.as_u16().to_string(), body.to_string());
    }
    Ok(())
}

/// The account's connection: its secrets, its session, its tokens.
pub(crate) struct Client {
    username: String,
    password: String,
    pin: String,
    session: Session,
    token: Option<(String, Instant)>,
    control: Option<(String, Instant)>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Client(<secrets>)")
    }
}

impl Client {
    /// `None` when a secret is missing.
    pub(crate) fn load(ctx: &DriverCtx) -> Option<Self> {
        let session = ctx
            .secret(SESSION_KEY)
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Some(Self {
            username: ctx.secret(USERNAME_KEY)?.trim().to_owned(),
            password: ctx.secret(PASSWORD_KEY)?,
            pin: ctx.secret(PIN_KEY).unwrap_or_default().trim().to_owned(),
            session,
            token: None,
            control: None,
        })
    }

    pub(crate) fn missing(ctx: &DriverCtx) -> String {
        [USERNAME_KEY, PASSWORD_KEY]
            .into_iter()
            .filter(|k| ctx.secret(k).is_none())
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(crate) fn device_id(&self) -> &str {
        &self.session.device_id
    }

    /// A call made ready to go aside (a long wake), with `token`.
    pub(crate) fn prepared(&self, token: &str, call: &Call) -> Prepared {
        Prepared {
            method: call.method.clone(),
            url: format!("{CCAPI}{}", call.path),
            headers: self.headers(token, call.ccs2),
            body: call.body.as_ref().map(Json::to_string),
            limit: call.limit,
        }
    }

    pub(crate) fn has_pin(&self) -> bool {
        !self.pin.is_empty()
    }

    async fn keep(&self, ctx: &DriverCtx) {
        if let Ok(text) = serde_json::to_string(&self.session)
            && let Err(e) = ctx.store_secret(SESSION_KEY, &text).await
        {
            tracing::warn!(instance = %ctx.instance(), error = %e, "hyundai: the session is not in the vault");
        }
    }

    /// When the vehicle token ends (for the loop to renew it before).
    pub(crate) fn token_ends(&self) -> Option<Instant> {
        self.token.as_ref().map(|(_, ends)| *ends)
    }

    /// A valid vehicle token: the one in hand, else a renewal of the
    /// session, else a full login.
    pub(crate) async fn token(&mut self, ctx: &DriverCtx) -> Result<String, ApiError> {
        if let Some((token, ends)) = &self.token
            && Instant::now() < *ends
        {
            return Ok(token.clone());
        }
        self.token = None;
        if self.session.has_tokens() {
            let renewed = async {
                auth::refresh(&mut self.session).await?;
                auth::vehicle_token(&self.session).await
            }
            .await;
            match renewed {
                Ok((token, lifetime)) => {
                    self.keep(ctx).await;
                    self.token = Some((token.clone(), Instant::now() + lifetime));
                    return Ok(token);
                }
                Err(e) => {
                    tracing::warn!(instance = %ctx.instance(), error = %format!("{e:#}"), "hyundai: renewal failed, logging in again");
                }
            }
        }
        tracing::info!(instance = %ctx.instance(), "hyundai: logging in");
        let session = auth::login(&self.username, &self.password).await?;
        self.session = session;
        self.control = None;
        let (token, lifetime) = auth::vehicle_token(&self.session).await?;
        self.keep(ctx).await;
        tracing::info!(instance = %ctx.instance(), "hyundai: logged in");
        self.token = Some((token.clone(), Instant::now() + lifetime));
        Ok(token)
    }

    fn headers(&self, token: &str, ccs2: u8) -> Vec<(&'static str, String)> {
        vec![
            ("Authorization", format!("Bearer {token}")),
            ("ccsp-service-id", SERVICE_ID.to_owned()),
            ("ccsp-application-id", APP_ID.to_owned()),
            ("Stamp", auth::stamp()),
            ("ccsp-device-id", self.session.device_id.clone()),
            ("Ccuccs2protocolsupport", ccs2.to_string()),
            ("user-agent", USER_AGENT_API.to_owned()),
        ]
    }

    /// The token the PIN gives for orders (kept while it lasts).
    async fn control_token(&mut self, token: &str) -> Result<String, ApiError> {
        if let Some((control, ends)) = &self.control
            && Instant::now() < *ends
        {
            return Ok(control.clone());
        }
        if self.pin.is_empty() {
            return Err(ApiError::Refused {
                refusal: Refusal::Pin,
                code: "pin".into(),
                message: "no PIN in the vault".into(),
            });
        }
        let body = json!({"deviceId": self.session.device_id, "pin": self.pin}).to_string();
        let answer = net::send(
            Method::PUT,
            &format!("{CCAPI}/api/v1/user/pin?token="),
            &[
                ("Authorization", format!("Bearer {token}")),
                ("user-agent", USER_AGENT_API.to_owned()),
            ],
            Payload::Json(body),
            LIMIT,
        )
        .await?;
        let json = answer.json();
        let Some(control) = json["controlToken"].as_str() else {
            verdict(answer.status, &json)?;
            return Err(ApiError::Refused {
                refusal: Refusal::Pin,
                code: "4003".into(),
                message: json.to_string(),
            });
        };
        let lifetime = json["expiresTime"]
            .as_u64()
            .unwrap_or(600)
            .saturating_sub(30);
        let control = format!("Bearer {control}");
        self.control = Some((
            control.clone(),
            Instant::now() + Duration::from_secs(lifetime),
        ));
        Ok(control)
    }

    /// One call to the vehicle API, its verdict checked; a token Hyundai no
    /// longer takes is renewed once, a forgotten device registered again once.
    pub(crate) async fn call(&mut self, ctx: &DriverCtx, call: &Call) -> Result<Json, ApiError> {
        let mut retried = false;
        loop {
            let outcome = self.once(ctx, call).await;
            match outcome {
                Err(ApiError::Refused {
                    refusal: Refusal::Token,
                    ..
                }) if !retried => {
                    self.token = None;
                    self.control = None;
                }
                Err(ApiError::Refused {
                    refusal: Refusal::Device,
                    ..
                }) if !retried => {
                    self.session.device_id = auth::register_device().await;
                    self.control = None;
                    self.keep(ctx).await;
                }
                Err(ApiError::Refused {
                    refusal: Refusal::Pin,
                    ref code,
                    ..
                }) if code == "4032" && !retried => self.control = None,
                other => return other,
            }
            retried = true;
        }
    }

    async fn once(&mut self, ctx: &DriverCtx, call: &Call) -> Result<Json, ApiError> {
        let token = self.token(ctx).await?;
        let mut headers = self.headers(&token, call.ccs2);
        if call.control {
            let control = self.control_token(&token).await?;
            for (name, value) in &mut headers {
                if *name == "Authorization" {
                    value.clone_from(&control);
                }
            }
            headers.push(("AuthorizationCCSP", control));
        }
        let payload = match &call.body {
            Some(body) => Payload::Json(body.to_string()),
            None => Payload::None,
        };
        let answer = net::send(
            call.method.clone(),
            &format!("{CCAPI}{}", call.path),
            &headers,
            payload,
            call.limit,
        )
        .await?;
        let json = answer.json();
        if json.is_null() && !answer.status.is_success() {
            return Err(ApiError::Refused {
                refusal: if answer.status == http::StatusCode::UNAUTHORIZED {
                    Refusal::Token
                } else {
                    Refusal::Other
                },
                code: answer.status.as_u16().to_string(),
                message: answer.excerpt(),
            });
        }
        verdict(answer.status, &json)?;
        Ok(json)
    }
}

/// A call to send aside: its verdict only.
#[derive(Debug)]
pub(crate) struct Prepared {
    method: Method,
    url: String,
    headers: Vec<(&'static str, String)>,
    body: Option<String>,
    limit: Duration,
}

impl Prepared {
    pub(crate) async fn send(self) -> Result<(), ApiError> {
        let payload = self.body.map_or(Payload::None, Payload::Json);
        let answer = net::send(self.method, &self.url, &self.headers, payload, self.limit).await?;
        verdict(answer.status, &answer.json())
    }
}

/// One call to the vehicle API.
#[derive(Debug)]
pub(crate) struct Call {
    pub(crate) method: Method,
    /// From `/api/…`.
    pub(crate) path: String,
    pub(crate) body: Option<Json>,
    /// The car's `ccuCCS2ProtocolSupport`.
    pub(crate) ccs2: u8,
    /// An order: the PIN's control token replaces the access token.
    pub(crate) control: bool,
    pub(crate) limit: Duration,
}

impl Call {
    pub(crate) fn get(path: String, ccs2: u8) -> Self {
        Self {
            method: Method::GET,
            path,
            body: None,
            ccs2,
            control: false,
            limit: LIMIT,
        }
    }

    pub(crate) fn post(path: String, body: Json, ccs2: u8, control: bool) -> Self {
        Self {
            method: Method::POST,
            path,
            body: Some(body),
            ccs2,
            control,
            limit: LIMIT,
        }
    }

    pub(crate) fn within(mut self, limit: Duration) -> Self {
        self.limit = limit;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::StatusCode;

    fn refusal(status: StatusCode, body: &Json) -> Option<Refusal> {
        verdict(status, body).err().and_then(|e| e.refusal())
    }

    #[test]
    fn hyundais_codes_say_what_to_do() {
        let f = |code: &str| json!({"retCode": "F", "resCode": code, "resMsg": "x"});
        assert_eq!(
            refusal(StatusCode::BAD_REQUEST, &f("4002")),
            Some(Refusal::Device)
        );
        assert_eq!(refusal(StatusCode::OK, &f("5091")), Some(Refusal::TooMany));
        assert_eq!(
            refusal(StatusCode::OK, &f("4004")),
            Some(Refusal::Duplicate)
        );
        assert_eq!(
            refusal(StatusCode::OK, &f("4081")),
            Some(Refusal::NotReached)
        );
        assert_eq!(refusal(StatusCode::OK, &f("4003")), Some(Refusal::Pin));
        assert_eq!(refusal(StatusCode::OK, &f("1234")), Some(Refusal::Other));
        assert_eq!(
            refusal(
                StatusCode::UNAUTHORIZED,
                &json!({"error": "Key not authorized: Token is expired"})
            ),
            Some(Refusal::Token)
        );
        assert_eq!(
            refusal(
                StatusCode::OK,
                &json!({"retCode": "S", "resCode": "0000", "msgId": "m"})
            ),
            None
        );
    }
}
