/** Thin HTTP helpers for api.aft.page. */
use crate::creds::load_credentials;
use crate::err::{CliError, R};
use crate::util::urlencode;
use serde_json::Value;
use std::time::{Duration, Instant};

pub const DEFAULT_API: &str = "https://api.aft.page";

pub fn api_base() -> String {
    let raw = std::env::var("AFT_API").unwrap_or_else(|_| DEFAULT_API.to_string());
    // JS strips one trailing slash.
    if let Some(stripped) = raw.strip_suffix('/') {
        stripped.to_string()
    } else {
        raw
    }
}

fn resolve_token() -> Option<String> {
    if let Ok(t) = std::env::var("AFT_TOKEN") {
        return if t.is_empty() { None } else { Some(t) };
    }
    load_credentials().and_then(|c| {
        c.get("token")
            .and_then(Value::as_str)
            .map(|s| s.to_string())
    })
}

#[derive(Default, Clone)]
pub struct Opts {
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub json: Option<Value>,
    pub token: Option<Option<String>>,
    pub body: Option<Vec<u8>>,
    pub timeout: Option<Duration>,
}

impl Opts {
    pub fn get() -> Self {
        Opts {
            method: "GET".into(),
            ..Default::default()
        }
    }
    pub fn method(mut self, m: &str) -> Self {
        self.method = m.into();
        self
    }
    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
    pub fn json(mut self, v: Value) -> Self {
        self.json = Some(v);
        self
    }
    pub fn no_token(mut self) -> Self {
        self.token = Some(None);
        self
    }
    pub fn body(mut self, b: Vec<u8>) -> Self {
        self.body = Some(b);
        self
    }
    pub fn timeout(mut self, d: Duration) -> Self {
        self.timeout = Some(d);
        self
    }
}

pub struct Resp {
    pub status: u16,
    pub body: String,
}

impl Resp {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// One blocking request with a status-as-error-free response. `None` on transport failure.
pub fn http_request(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<Vec<u8>>,
    timeout: Duration,
) -> Option<Resp> {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .build();
    let agent: ureq::Agent = config.into();

    let mut req = match method {
        "GET" => agent.get(url).force_send_body(),
        "POST" => agent.post(url),
        "PUT" => agent.put(url),
        "PATCH" => agent.patch(url),
        "DELETE" => agent.delete(url).force_send_body(),
        _ => return None,
    };
    for (k, v) in headers {
        req = req.header(k, v);
    }
    let result = match body {
        Some(p) => req.send(p),
        None => req.send_empty(),
    };
    match result {
        Ok(mut r) => {
            let status = r.status().as_u16();
            let body = r.body_mut().read_to_string().unwrap_or_default();
            Some(Resp { status, body })
        }
        Err(_) => None,
    }
}

pub fn api_fetch(path: &str, opts: Opts) -> R<Resp> {
    let method = if opts.method.is_empty() {
        "GET".to_string()
    } else {
        opts.method.clone()
    };
    let mut headers: Vec<(String, String)> = vec![("x-aft-client".into(), "cli".into())];
    headers.extend(opts.headers.clone());

    let token = match &opts.token {
        Some(t) => t.clone(),
        None => resolve_token(),
    };
    if let Some(t) = token {
        headers.push(("authorization".into(), format!("Bearer {t}")));
    }

    let mut payload: Option<Vec<u8>> = None;
    if let Some(j) = &opts.json {
        headers.push(("content-type".into(), "application/json".into()));
        payload = Some(serde_json::to_vec(j).unwrap_or_default());
    } else if let Some(b) = &opts.body {
        payload = Some(b.clone());
    }

    let url = format!("{}{}", api_base(), path);
    let timeout = opts.timeout.unwrap_or_else(|| Duration::from_secs(12 * 60));
    http_request(&method, &url, &headers, payload, timeout)
        .ok_or_else(|| CliError::new("request failed"))
}

/** Parse a JSON body; `{}` when it is not JSON — like readJson(). */
pub fn read_json(body: &str) -> Value {
    serde_json::from_str::<Value>(body).unwrap_or_else(|_| Value::Object(Default::default()))
}

/** The reason, then what to do about it, then where the build log is. */
pub fn explained_failure(snap: &Value, job_id: Option<&str>) -> String {
    let str_field = |k: &str| snap.get(k).and_then(Value::as_str).map(|s| s.to_string());
    let mut lines = vec![str_field("reason")
        .or_else(|| str_field("error"))
        .unwrap_or_else(|| "Build failed.".to_string())];
    if let Some(fix) = str_field("fix") {
        lines.push(format!("Fix: {fix}"));
    }
    if let Some(id) = job_id {
        lines.push(format!(
            "Build log: GET {DEFAULT_API}/v1/jobs/{id}/log (owner or edit token)"
        ));
    }
    lines.join("\n")
}

pub type JobFetcher<'a> = &'a dyn Fn(&str) -> R<Value>;
pub type PhaseListener<'a> = &'a dyn Fn(&str, &Value);

pub struct JobOpts<'a> {
    pub on_phase: Option<PhaseListener<'a>>,
    pub wait_ms: u64,
    pub poll_ms: u64,
    pub fetch_job: Option<JobFetcher<'a>>,
}

impl Default for JobOpts<'_> {
    fn default() -> Self {
        JobOpts {
            on_phase: None,
            wait_ms: 12 * 60 * 1000,
            poll_ms: 2000,
            fetch_job: None,
        }
    }
}

/**
 * Poll GET /v1/jobs/{id} until the build is verified live or failed.
 * `on_phase` fires once per phase change (detecting → building → starting → healing).
 */
pub fn wait_for_job(job_id: &str, opts: JobOpts) -> R<Value> {
    let default_fetch = |id: &str| -> R<Value> {
        let res = api_fetch(&format!("/v1/jobs/{}", urlencode(id)), Opts::get())?;
        Ok(read_json(&res.body))
    };
    let get: &dyn Fn(&str) -> R<Value> = opts.fetch_job.unwrap_or(&default_fetch);

    let deadline = Instant::now() + Duration::from_millis(opts.wait_ms);
    let mut last = String::new();
    while Instant::now() < deadline {
        let snap = get(job_id)?;
        let phase = snap
            .get("phase")
            .and_then(Value::as_str)
            .or_else(|| snap.get("status").and_then(Value::as_str))
            .unwrap_or("");
        if !phase.is_empty() && phase != last {
            last = phase.to_string();
            if let Some(cb) = opts.on_phase {
                cb(phase, &snap);
            }
        }
        let status = snap.get("status").and_then(Value::as_str).unwrap_or("");
        let has_url = snap
            .get("url")
            .and_then(Value::as_str)
            .map(|u| !u.is_empty())
            .unwrap_or(false);
        // "ready" is a held deploy: built and verified, at its preview URL, production untouched.
        if (status == "live" || status == "ready") && has_url {
            return Ok(snap);
        }
        if status == "failed" {
            return Err(CliError::new(explained_failure(&snap, Some(job_id))));
        }
        std::thread::sleep(Duration::from_millis(opts.poll_ms));
    }
    Err(CliError::new(format!(
        "Build timed out. Check: aft status or GET /v1/jobs/{job_id}"
    )))
}
