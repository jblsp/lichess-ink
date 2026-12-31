use super::{
    Gate,
    store::{Session, timestamp, valid_name, valid_secret},
};
use crate::{
    account::{AccountNotice, PAIRING_SECONDS, PairingCard},
    cloud::{CloudEval, CloudResult, MULTIPV_MAX},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    cell::Cell,
    fmt::Write,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
use ureq::{Agent, Body, http::Response};

const LICHESS: &str = "https://lichess.org";
pub(super) const RELAY: &str = env!("INK_VALIDATED_AUTH_ORIGIN");
pub(super) const CLIENT: &str = "lichess-ink.jblsp.com";
pub(super) const POLL: Duration = Duration::from_secs(5);
const DEADLINE: Duration = Duration::from_secs(PAIRING_SECONDS);

#[derive(Deserialize)]
struct Attempt {
    pairing: String,
    redirect_uri: String,
    client_id: String,
    expires_in: u64,
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
enum Outcome {
    Pending,
    Approved { state: String, code: String },
    Denied,
    Expired,
}

#[derive(Deserialize)]
pub(super) struct Token {
    access_token: String,
    expires_in: u64,
}

#[derive(Deserialize)]
struct Profile {
    username: String,
}

#[derive(Deserialize)]
pub(super) struct RawEval {
    depth: u32,
    #[serde(default)]
    knodes: u64,
    pvs: Vec<RawPv>,
}

#[derive(Deserialize)]
struct RawPv {
    moves: String,
    cp: Option<i32>,
    mate: Option<i32>,
}

fn decode<T: DeserializeOwned>(mut reply: Response<Body>) -> Result<T, AccountNotice> {
    if !reply.status().is_success() {
        return Err(if reply.status().as_u16() == 410 {
            AccountNotice::Expired
        } else {
            AccountNotice::Unavailable
        });
    }
    reply
        .body_mut()
        .with_config()
        .limit(32 * 1024)
        .read_json()
        .map_err(|_| AccountNotice::Unavailable)
}

pub(super) fn secret() -> Result<String, AccountNotice> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| AccountNotice::Unavailable)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub(super) struct Client<Clock> {
    pub(super) gate: Arc<Gate>,
    pub(super) route: u64,
    agent: Agent,
    pub(super) now: Clock,
    blocked_until: Cell<Option<Instant>>,
}

impl<Clock: Fn() -> Instant> Client<Clock> {
    pub(super) fn new(agent: Agent, gate: Arc<Gate>, now: Clock) -> Self {
        Self {
            route: gate.route(),
            gate,
            agent,
            now,
            blocked_until: Cell::new(None),
        }
    }

    fn blocked(&self, now: Instant) -> bool {
        self.blocked_until.get().is_some_and(|until| now < until)
    }

    pub(super) fn probe_wait(&self, scheduled: Instant) -> Duration {
        self.blocked_until
            .get()
            .map_or(scheduled, |until| scheduled.max(until))
            .saturating_duration_since((self.now)())
    }

    pub(super) fn connected(&self) -> bool {
        self.route % 2 == 1
            && self.gate.route() == self.route
            && !self.gate.closed.load(Ordering::Acquire)
    }

    fn request(
        &self,
        send: impl FnOnce(&Agent) -> Result<Response<Body>, ureq::Error>,
    ) -> Result<Response<Body>, AccountNotice> {
        if !self.connected() || self.blocked((self.now)()) {
            return Err(AccountNotice::Unavailable);
        }
        let reply = send(&self.agent).map_err(|_| AccountNotice::Unavailable)?;
        if reply.status().as_u16() == 429 {
            // Lichess requires a full minute without requests across all endpoints.
            let wait = retry_after(&reply, timestamp().unwrap_or_default());
            let now = (self.now)();
            self.blocked_until
                .set(Some(now.checked_add(wait).unwrap_or(now + MIN_COOLDOWN)));
        }
        Ok(reply)
    }

    pub(super) fn profile(&self, token: &str) -> Result<Response<Body>, AccountNotice> {
        self.request(|agent| {
            agent
                .get(format!("{LICHESS}/api/account"))
                .header("Authorization", format!("Bearer {token}"))
                .call()
        })
    }

    pub(super) fn revoke(&self, token: &str) -> bool {
        self.request(|agent| {
            agent
                .delete(format!("{LICHESS}/api/token"))
                .header("Authorization", format!("Bearer {token}"))
                .call()
        })
        .is_ok_and(|response| matches!(response.status().as_u16(), 204 | 401))
    }

    pub(super) fn cloud_eval(&self, fen: &str, multi_pv: u8) -> CloudResult {
        let mut reply = match self.request(|agent| {
            agent
                .get(format!("{LICHESS}/api/cloud-eval"))
                .query("fen", fen)
                .query("multiPv", multi_pv.clamp(1, MULTIPV_MAX).to_string())
                .query("variant", "standard")
                .call()
        }) {
            Ok(reply) => reply,
            Err(_) => return CloudResult::Failed,
        };
        match reply.status().as_u16() {
            200 => {}
            404 => return CloudResult::NotFound,
            _ => return CloudResult::Failed,
        }
        let raw: RawEval = match reply.body_mut().with_config().limit(32 * 1024).read_json() {
            Ok(raw) => raw,
            Err(_) => return CloudResult::Failed,
        };
        cloud_result_from_raw(fen, raw)
    }

    pub(super) fn exchange(
        &self,
        redirect_uri: &str,
        code: &str,
        verifier: &str,
    ) -> Result<Token, AccountNotice> {
        decode(self.request(|agent| {
            agent.post(format!("{LICHESS}/api/token")).send_form([
                ("grant_type", "authorization_code"),
                ("client_id", CLIENT),
                ("redirect_uri", redirect_uri),
                ("code", code),
                ("code_verifier", verifier),
            ])
        })?)
    }

    pub(super) fn begin(&self, id: u64) -> Result<(Pairing, Arc<PairingCard>), AccountNotice> {
        let verifier = secret()?;
        let nonce = secret()?;
        let claim = secret()?;
        let mut claim_hash = String::with_capacity(64);
        for byte in Sha256::digest(claim.as_bytes()) {
            write!(claim_hash, "{byte:02x}").unwrap();
        }
        let start = (self.now)();
        let attempt: Attempt = decode(self.request(|agent| {
            agent
                .post(format!("{RELAY}/pairings"))
                .send_json(serde_json::json!({
                    "challenge": URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
                    "nonce": nonce,
                    "claim_hash": claim_hash,
                }))
        })?)?;
        let card = PairingCard::new(&attempt.pairing).ok_or(AccountNotice::Unavailable)?;
        if attempt.redirect_uri != format!("{RELAY}/oauth/callback")
            || attempt.client_id != CLIENT
            || attempt.expires_in == 0
        {
            return Err(AccountNotice::Unavailable);
        }
        let deadline = start + DEADLINE.min(Duration::from_secs(attempt.expires_in));
        let pairing = Pairing {
            id,
            claim_url: format!("{RELAY}/pairings/{}", attempt.pairing),
            auth: format!("Bearer {claim}"),
            expected_state: format!("{}.{nonce}", attempt.pairing),
            redirect: attempt.redirect_uri,
            verifier,
            deadline,
            next: ((self.now)() + POLL).min(deadline),
        };
        Ok((pairing, card))
    }

    pub(super) fn abandon(&self, pairing: &Pairing) {
        let _ = self.request(|agent| {
            agent
                .delete(&pairing.claim_url)
                .header("Authorization", &pairing.auth)
                .call()
        });
    }

    pub(super) fn poll(&self, pairing: &mut Pairing) -> Result<Option<Session>, AccountNotice> {
        if (self.now)() >= pairing.deadline {
            self.abandon(pairing);
            return Err(AccountNotice::Expired);
        }
        let outcome: Outcome = decode(self.request(|agent| {
            agent
                .post(&pairing.claim_url)
                .header("Authorization", &pairing.auth)
                .send_empty()
        })?)?;
        let current = || {
            self.connected() && self.gate.account() == pairing.id && (self.now)() < pairing.deadline
        };
        let (state, code) = match outcome {
            Outcome::Pending => {
                pairing.next = ((self.now)() + POLL).min(pairing.deadline);
                return Ok(None);
            }
            Outcome::Denied => return Err(AccountNotice::Denied),
            Outcome::Expired => return Err(AccountNotice::Expired),
            Outcome::Approved { state, code } => (state, code),
        };
        if !current() || state != pairing.expected_state || !valid_secret(&code, 1, 512) {
            return Err(AccountNotice::Unavailable);
        }
        let token = self.exchange(&pairing.redirect, &code, &pairing.verifier)?;
        if !valid_secret(&token.access_token, 1, 4096) {
            return Err(AccountNotice::Unavailable);
        }
        let profile = (|| {
            if !current() || token.expires_in == 0 {
                return Err(AccountNotice::Unavailable);
            }
            let expires = timestamp()
                .map_err(|_| AccountNotice::Storage)?
                .checked_add(token.expires_in)
                .filter(|&n| n != u64::MAX)
                .ok_or(AccountNotice::Unavailable)?;
            let profile: Profile = decode(self.profile(&token.access_token)?)?;
            if !current() || !valid_name(&profile.username) {
                return Err(AccountNotice::Unavailable);
            }
            Ok((profile.username, expires))
        })();
        match profile {
            Ok((username, expires)) => Ok(Some(Session {
                username,
                token: token.access_token,
                expires,
            })),
            Err(err) => {
                self.revoke(&token.access_token);
                Err(err)
            }
        }
    }
}

pub(super) struct Pairing {
    pub(super) id: u64,
    pub(super) next: Instant,
    deadline: Instant,
    claim_url: String,
    auth: String,
    expected_state: String,
    redirect: String,
    verifier: String,
}

const MIN_COOLDOWN: Duration = Duration::from_secs(60);

pub(super) fn retry_after(reply: &Response<Body>, now: u64) -> Duration {
    let Some(value) = reply
        .headers()
        .get("Retry-After")
        .and_then(|h| h.to_str().ok())
    else {
        return MIN_COOLDOWN;
    };
    let seconds = value.trim().parse::<u64>().ok().or_else(|| {
        let date =
            time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc2822)
                .ok()?;
        Some(
            u64::try_from(date.unix_timestamp())
                .ok()?
                .saturating_sub(now),
        )
    });
    MIN_COOLDOWN.max(Duration::from_secs(seconds.unwrap_or_default()))
}

pub(super) fn cloud_result_from_raw(fen: &str, raw: RawEval) -> CloudResult {
    if raw.pvs.is_empty() {
        return CloudResult::NotFound;
    }
    let lines: Vec<_> = raw
        .pvs
        .into_iter()
        .take(MULTIPV_MAX as usize)
        .map(|pv| (pv.cp, pv.mate, pv.moves))
        .collect();
    match CloudEval::from_lines(fen, raw.depth, raw.knodes, &lines) {
        Some(eval) => CloudResult::Found(Arc::new(eval)),
        None => CloudResult::Failed,
    }
}

pub(super) fn account_agent() -> Agent {
    // Ring provides the supported ARMv7 TLS algorithms without bundling a second provider.
    #[allow(deprecated)]
    let crypto = Arc::new(rustls::crypto::ring::default_provider());
    Agent::config_builder()
        .https_only(true)
        .proxy(None)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .unversioned_rustls_crypto_provider(crypto)
                .build(),
        )
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(5)))
        .user_agent("Lichess Ink (https://lichess-ink.jblsp.com)")
        .build()
        .into()
}
