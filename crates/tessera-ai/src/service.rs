//! Service brains: a model server the owner connects, asked over HTTP.
//!
//! Two dialects cover nearly every server there is:
//!
//! - **OpenAI-compatible** `POST {endpoint}/chat/completions` — OpenAI
//!   itself, and llama.cpp's `llama-server`, LM Studio, Ollama, vLLM and
//!   most hosted model APIs.
//! - **Anthropic** `POST {endpoint}/v1/messages`.
//!
//! What is sent is a picture and a question, and nothing else: the photo is
//! decoded, shrunk to [`LONG_SIDE`] and encoded again as a fresh JPEG, so
//! no EXIF travels — no location, no time, no camera, no file name. What is
//! *in* the picture travels; the owner was told so before any of this ran.
//!
//! Where a server really runs is found out, not assumed: see [`locate`].
//!
//! An **Ollama** server — on this computer, or ollama.com itself — is also
//! asked about its model ([`ollama_model`]): whether it sees pictures,
//! makes embeddings or thinks, and whether Ollama has retired it. A model
//! that cannot see is never handed a photo to describe, a thinking model is
//! asked not to think (a photo's caption needs none, and thinking is paid
//! for in an Ollama Cloud plan's usage), and a retired model says so, with
//! the replacement Ollama names.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use image::{imageops, DynamicImage, RgbImage};
use serde::Serialize;
use serde_json::{json, Value};
use tessera_core::{Error, Locality, NewOcrRegion, NewTag, Result, ServiceApi};
use zeroize::Zeroizing;

use crate::caption::Captioner;
use crate::objects::ObjectDetector;
use crate::ocr::OcrReader;

/// The long side of the picture sent. Enough to read a street sign in a
/// phone photo; the size every current vision model takes without
/// shrinking it again.
pub const LONG_SIDE: u32 = 1568;
/// A local model on a CPU can take minutes over one photo.
const TIMEOUT: Duration = Duration::from_secs(600);
/// After a failure — a wrong key, a server that is off — wait this long
/// before asking again, rather than asking every few seconds forever.
const BACK_OFF: Duration = Duration::from_secs(60);
/// A busy service (429, 503) is asked again this many times, waiting as
/// long as it says — Ollama Cloud, for one, runs only so many requests at
/// once on a plan — before the failure holds the service back.
const RETRIES: u32 = 3;
/// The longest wait for a busy service before trying again.
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// The API version this was written against (Anthropic).
const ANTHROPIC_VERSION: &str = "2026-10-21";

const DESCRIBE: &str = "Describe this photograph in one or two plain sentences: what is in it \
and what is happening. Say only what you can see. Do not guess who anyone is or name them. \
Do not mention the image itself — no \"this image shows\".";

const READ: &str = "Transcribe every piece of legible text in this image, exactly as written, \
one line of the image per line of your answer. Do not add, explain, translate or correct \
anything. If there is no legible text, answer with exactly: NONE";

/// A model server, and how to ask it about a picture.
pub struct Service {
    api: ServiceApi,
    endpoint: String,
    model: String,
    key: Option<Zeroizing<String>>,
    agent: ureq::Agent,
    /// For a subscription brain: the provider's app, where it is, and
    /// Tessera's private home for it.
    app: Option<(crate::apps::App, std::path::PathBuf, std::path::PathBuf)>,
    id: String,
    trouble: Mutex<Option<(Instant, String)>>,
    /// What an Ollama server said about the model, and when it was asked —
    /// asked again after [`BACK_OFF`] while there is no answer.
    ollama: Mutex<Option<(Instant, Option<OllamaModel>)>>,
}

impl std::fmt::Debug for Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Service").field("id", &self.id).finish()
    }
}

fn bad(msg: impl Into<String>) -> Error {
    Error::InvalidData(msg.into())
}

impl Service {
    /// A service at `endpoint` (an OpenAI-compatible server's base URL,
    /// with its `/v1`; Anthropic's root), running `model`, with the owner's
    /// key if it needs one.
    pub fn new(
        api: ServiceApi,
        endpoint: &str,
        model: &str,
        key: Option<Zeroizing<String>>,
    ) -> Result<Self> {
        if api == ServiceApi::App {
            return Err(bad("a subscription brain is made with Service::through"));
        }
        let endpoint = endpoint.trim().trim_end_matches('/').to_string();
        let url = url::Url::parse(&endpoint).map_err(|e| bad(format!("{endpoint}: {e}")))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(bad("a service is reached over http or https"));
        }
        let model = model.trim().to_string();
        if model.is_empty() {
            return Err(bad("which model? A service needs the model's name"));
        }
        let id = format!(
            "{}:{}@{}",
            api.as_str(),
            model,
            url.host_str().unwrap_or("?")
        );
        Ok(Self {
            api,
            endpoint,
            model,
            key: key.filter(|k| !k.trim().is_empty()),
            agent: ureq::AgentBuilder::new().timeout(TIMEOUT).build(),
            app: None,
            id,
            trouble: Mutex::new(None),
            ollama: Mutex::new(None),
        })
    }

    /// A subscription brain: `app`, at `program`, signed in within
    /// Tessera's private `home` for it, asked for `model` (or whichever
    /// the app uses when none is named).
    pub fn through(
        app: crate::apps::App,
        program: std::path::PathBuf,
        home: std::path::PathBuf,
        model: &str,
    ) -> Self {
        let model = model.trim().to_string();
        Self {
            api: ServiceApi::App,
            endpoint: app.id().to_string(),
            id: format!(
                "app:{}@{}",
                if model.is_empty() { "default" } else { &model },
                app.id()
            ),
            model,
            key: None,
            agent: ureq::AgentBuilder::new().timeout(TIMEOUT).build(),
            app: Some((app, program, home)),
            trouble: Mutex::new(None),
            ollama: Mutex::new(None),
        }
    }

    /// The name its results are recorded under — model and host, so that
    /// changing either redoes the work.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The last thing that went wrong, while it is still holding the
    /// service back.
    pub fn problem(&self) -> Option<String> {
        let held = self.trouble.lock().unwrap_or_else(|e| e.into_inner());
        held.as_ref()
            .filter(|(at, _)| at.elapsed() < BACK_OFF)
            .map(|(_, why)| why.clone())
    }

    /// Stop holding the last failure against the service — for trying it
    /// a second way straight after the first.
    pub fn forgive(&self) {
        *self.trouble.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Ask a question about a picture; the answer as text.
    pub fn ask(&self, image: &DynamicImage, prompt: &str) -> Result<Answer> {
        if let Some(why) = self.problem() {
            return Err(bad(format!("{} is not answering: {why}", self.id)));
        }
        if let Some(about) = self.about() {
            if let Some(why) = about.cannot(Need::Pictures) {
                let why = format!("{}: {why}", self.model);
                *self.trouble.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some((Instant::now(), why.clone()));
                return Err(bad(why));
            }
        }
        let jpeg = picture(image);
        let result = match self.api {
            ServiceApi::Openai => self.ask_openai(&jpeg, prompt),
            ServiceApi::Anthropic => self.ask_anthropic(&jpeg, prompt),
            ServiceApi::App => match &self.app {
                Some((app, program, home)) => app
                    .ask(program, home, &self.model, &jpeg, prompt)
                    .map(|text| Answer::Text(without_thinking(&text))),
                None => Err(bad("this brain has no app to ask")),
            },
        };
        let mut held = self.trouble.lock().unwrap_or_else(|e| e.into_inner());
        match &result {
            Err(e) => *held = Some((Instant::now(), e.to_string())),
            Ok(_) => *held = None,
        }
        result
    }

    /// The vector a service's embedding model gives `text` — what search
    /// by meaning runs on when the brain is a service (see `words`).
    pub fn embed(&self, text: &str) -> Result<Vec<f32>> {
        if let Some(why) = self.problem() {
            return Err(bad(format!("{} is not answering: {why}", self.id)));
        }
        let result = (|| {
            if self.api != ServiceApi::Openai {
                return Err(bad(
                    "this kind of brain makes no embeddings — search by meaning needs an \
                     embedding model from an OpenAI-compatible service, or a local model",
                ));
            }
            if let Some(why) = self.about().and_then(|a| a.cannot(Need::Embeddings)) {
                return Err(bad(format!("{}: {why}", self.model)));
            }
            let mut headers = Vec::new();
            if let Some(key) = &self.key {
                headers.push(("authorization", format!("Bearer {}", key.as_str())));
            }
            let answer = self.post(
                &format!("{}/embeddings", self.endpoint),
                &json!({ "model": self.model, "input": text }),
                &headers,
            )?;
            let vector: Vec<f32> = answer["data"][0]["embedding"]
                .as_array()
                .ok_or_else(|| bad("the service gave no embedding — is this an embedding model?"))?
                .iter()
                .filter_map(|v| v.as_f64().map(|f| f as f32))
                .collect();
            if vector.is_empty() {
                return Err(bad("the service gave an empty embedding"));
            }
            Ok(vector)
        })();
        let mut held = self.trouble.lock().unwrap_or_else(|e| e.into_inner());
        match &result {
            Err(e) => *held = Some((Instant::now(), e.to_string())),
            Ok(_) => *held = None,
        }
        result
    }

    /// Sign in: ask the service which models this key may use. Sends the
    /// key and nothing else — no picture, nothing of the library.
    ///
    /// Also says whether the key was really checked. Several providers
    /// show their list of models to anyone, so getting the list proves
    /// nothing about the key there: the list is asked for again without
    /// it, and if it still comes, the key is unchecked until first use.
    pub fn models(api: ServiceApi, endpoint: &str, key: Option<&str>) -> Result<SignedIn> {
        if api == ServiceApi::App {
            return Err(bad("a subscription is signed in to on the Brains screen"));
        }
        let key = key.map(str::trim).filter(|k| !k.is_empty());
        let models = Self::list(api, endpoint, key)?;
        let key_checked = match key {
            Some(_) => Self::list(api, endpoint, None).is_err(),
            None => false,
        };
        let about = if api == ServiceApi::Openai {
            ollama_models(endpoint, &models)
        } else {
            BTreeMap::new()
        };
        Ok(SignedIn {
            models,
            key_checked,
            about,
        })
    }

    fn list(api: ServiceApi, endpoint: &str, key: Option<&str>) -> Result<Vec<String>> {
        // The model is not known yet; any name makes a client.
        let service = Self::new(
            api,
            endpoint,
            "-",
            key.map(|k| Zeroizing::new(k.to_string())),
        )?;
        let (url, mut headers) = match api {
            ServiceApi::App => return Ok(Vec::new()),
            ServiceApi::Openai => (format!("{}/models", service.endpoint), Vec::new()),
            ServiceApi::Anthropic => (
                format!("{}/v1/models?limit=1000", service.endpoint),
                vec![("anthropic-version", ANTHROPIC_VERSION.to_string())],
            ),
        };
        if let Some(key) = &service.key {
            headers.push(match api {
                ServiceApi::Anthropic => ("x-api-key", key.as_str().to_string()),
                _ => ("authorization", format!("Bearer {}", key.as_str())),
            });
        }
        let mut request = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(20))
            .build()
            .get(&url);
        for (name, value) in &headers {
            request = request.set(name, value);
        }
        let listed: Value = match request.call() {
            Ok(response) => response
                .into_string()
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .ok_or_else(|| bad("the service's list of models could not be read"))?,
            Err(ureq::Error::Status(code, response)) => {
                let said = response.into_string().unwrap_or_default().to_lowercase();
                // Some say 400 for a key they do not know.
                return Err(bad(match code {
                    401 | 403 => format!("the service refused the key ({code})"),
                    400 if said.contains("key") => "the service refused the key (400)".to_string(),
                    404 => "this service does not list its models — type the model's name \
                            instead; the key is checked the first time the brain is tested"
                        .to_string(),
                    _ => format!(
                        "the service answered {code} when asked for its models — check the address"
                    ),
                }));
            }
            Err(e) => return Err(bad(format!("the service could not be reached: {e}"))),
        };
        // `data` everywhere but a few that answer with a bare list.
        let entries = listed["data"]
            .as_array()
            .or_else(|| listed["models"].as_array())
            .or_else(|| listed.as_array())
            .cloned()
            .unwrap_or_default();
        let mut models: Vec<String> = entries
            .iter()
            .filter_map(|m| {
                m["id"]
                    .as_str()
                    .or_else(|| m["name"].as_str())
                    .or(m.as_str())
            })
            .map(|id| id.trim_start_matches("models/").to_string())
            .collect();
        models.sort();
        models.dedup();
        Ok(models)
    }

    /// Check that the service answers and can see a picture — with a
    /// picture Tessera draws, never one of the owner's.
    pub fn test(&self) -> Result<String> {
        let image = DynamicImage::ImageRgb8(test_card());
        match self.ask(
            &image,
            "What colours are the two halves of this image? Answer in a few words.",
        )? {
            Answer::Text(text) => Ok(text),
            Answer::Declined => Err(bad("the service declined to look at a test picture")),
        }
    }

    fn post(&self, url: &str, body: &Value, headers: &[(&str, String)]) -> Result<Value> {
        let body = body.to_string();
        let mut attempt = 0;
        loop {
            let mut request = self.agent.post(url).set("content-type", "application/json");
            for (name, value) in headers {
                request = request.set(name, value);
            }
            match request.send_string(&body) {
                Err(ureq::Error::Status(429 | 503, response)) if attempt < RETRIES => {
                    attempt += 1;
                    std::thread::sleep(busy_wait(response.header("retry-after"), attempt));
                }
                done => return Self::answered(done),
            }
        }
    }

    fn answered(done: std::result::Result<ureq::Response, ureq::Error>) -> Result<Value> {
        match done {
            Ok(response) => {
                let text = response
                    .into_string()
                    .map_err(|e| bad(format!("the answer could not be read: {e}")))?;
                serde_json::from_str(&text)
                    .map_err(|e| bad(format!("the answer was not JSON: {e}")))
            }
            Err(ureq::Error::Status(code, response)) => {
                let text = response.into_string().unwrap_or_default();
                let said = serde_json::from_str::<Value>(&text)
                    .ok()
                    .and_then(|v| {
                        v["error"]["message"]
                            .as_str()
                            .or_else(|| v["error"].as_str())
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| text.chars().take(200).collect());
                Err(bad(match code {
                    401 | 403 => format!("the service refused the key ({code}): {said}"),
                    404 => format!("no such model or address ({code}): {said}"),
                    429 => format!("the service says too many requests (429): {said}"),
                    _ => format!("the service answered {code}: {said}"),
                }))
            }
            Err(e) => Err(bad(format!("the service could not be reached: {e}"))),
        }
    }

    /// What the server says about the model, when it is Ollama.
    fn about(&self) -> Option<OllamaModel> {
        if self.api != ServiceApi::Openai {
            return None;
        }
        let mut held = self.ollama.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, about)) = held.as_ref() {
            if about.is_some() || at.elapsed() < BACK_OFF {
                return about.clone();
            }
        }
        let about = ollama_model(&self.endpoint, &self.model);
        *held = Some((Instant::now(), about.clone()));
        about
    }

    fn ask_openai(&self, jpeg: &[u8], prompt: &str) -> Result<Answer> {
        let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
        let body = json!({
            "model": self.model,
            // Room for a model that thinks before it answers.
            "max_tokens": 4096,
            "messages": [{
                "role": "user",
                "content": [
                    { "type": "text", "text": prompt },
                    { "type": "image_url",
                      "image_url": { "url": format!("data:image/jpeg;base64,{data}") } },
                ],
            }],
        });
        let mut body = body;
        if self.about().is_some_and(|a| a.thinks) {
            // A caption needs no thinking, and in an Ollama Cloud plan it is
            // paid for. "none" turns it off; a model that cannot stop
            // (gpt-oss) thinks as little as it can.
            body["reasoning_effort"] = json!("none");
        }
        let mut headers = Vec::new();
        if let Some(key) = &self.key {
            headers.push(("authorization", format!("Bearer {}", key.as_str())));
        }
        let answer = self.post(
            &format!("{}/chat/completions", self.endpoint),
            &body,
            &headers,
        )?;
        let choice = &answer["choices"][0];
        if choice["finish_reason"] == "content_filter" {
            return Ok(Answer::Declined);
        }
        let text = choice["message"]["content"].as_str().unwrap_or_default();
        let text = without_thinking(text);
        if text.is_empty() {
            return Err(bad(if choice["finish_reason"] == "length" {
                "the model ran out of room before answering"
            } else {
                "the model gave no answer"
            }));
        }
        Ok(Answer::Text(text))
    }

    fn ask_anthropic(&self, jpeg: &[u8], prompt: &str) -> Result<Answer> {
        let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
        let mut body = json!({
            "model": self.model,
            "max_tokens": 4096,
            "messages": [{
                "role": "user",
                "content": [
                    { "type": "image",
                      "source": { "type": "base64", "media_type": "image/jpeg", "data": data } },
                    { "type": "text", "text": prompt },
                ],
            }],
        });
        let model = self.model.as_str();
        // Describing and reading a photo is routine work: the least effort
        // that does it, on the models that take an effort setting.
        const EFFORT: [&str; 9] = [
            "claude-fable-5",
            "claude-mythos-5",
            "claude-opus-5",
            "claude-opus-4-8",
            "claude-opus-4-7",
            "claude-opus-4-6",
            "claude-sonnet-5",
            "claude-sonnet-4-6",
            "claude-haiku-5",
        ];
        if EFFORT.iter().any(|m| model.starts_with(m)) {
            body["output_config"] = json!({ "effort": "low" });
        }
        let mut headers = vec![("anthropic-version", ANTHROPIC_VERSION.to_string())];
        if let Some(key) = &self.key {
            headers.push(("x-api-key", key.as_str().to_string()));
        }
        // On the models that decline by category, let the service hand a
        // declined photo to its own fallback model rather than leave it
        // undescribed. Same service, same destination.
        const FALLBACK: [&str; 5] = [
            "claude-fable-5-2",
            "claude-fable-5-1",
            "claude-opus-5-5",
            "claude-opus-5",
            "claude-sonnet-5-5",
        ];
        if FALLBACK.contains(&model) {
            body["fallbacks"] = json!("default");
            headers.push(("anthropic-beta", "server-side-fallback-2026-07-01".into()));
        }
        let answer = self.post(&format!("{}/v1/messages", self.endpoint), &body, &headers)?;
        if answer["stop_reason"] == "refusal" {
            return Ok(Answer::Declined);
        }
        let text: String = answer["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let text = text.trim().to_string();
        if text.is_empty() {
            return Err(bad(if answer["stop_reason"] == "max_tokens" {
                "the model ran out of room before answering"
            } else {
                "the model gave no answer"
            }));
        }
        Ok(Answer::Text(text))
    }
}

/// What signing in to a service found.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SignedIn {
    /// The models it lists.
    pub models: Vec<String>,
    /// Whether the key was checked: the list came with it and not without.
    pub key_checked: bool,
    /// What an Ollama server says about each model; empty for any other.
    pub about: BTreeMap<String, OllamaModel>,
}

/// What a service said about a picture.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Answer {
    /// Its answer.
    Text(String),
    /// It would not look at this one. Recorded as nothing found, so the
    /// photo is not asked about again and again.
    Declined,
}

/// The picture as sent: no larger than [`LONG_SIDE`], a new JPEG made from
/// the pixels alone — nothing of the original file's metadata.
pub fn picture(image: &DynamicImage) -> Vec<u8> {
    let rgb = image.to_rgb8();
    let (w, h) = rgb.dimensions();
    let long = w.max(h).max(1);
    let rgb = if long > LONG_SIDE {
        let scale = f64::from(LONG_SIDE) / f64::from(long);
        imageops::resize(
            &rgb,
            ((f64::from(w) * scale).round() as u32).max(1),
            ((f64::from(h) * scale).round() as u32).max(1),
            imageops::FilterType::Triangle,
        )
    } else {
        rgb
    };
    let mut out = Cursor::new(Vec::new());
    let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88).encode_image(&rgb);
    out.into_inner()
}

/// A picture to test a service with: red on the left, blue on the right.
fn test_card() -> RgbImage {
    RgbImage::from_fn(256, 128, |x, _| {
        if x < 128 {
            image::Rgb([220, 30, 30])
        } else {
            image::Rgb([30, 60, 220])
        }
    })
}

/// A reasoning model's thinking, where a server leaves it in the answer.
fn without_thinking(text: &str) -> String {
    let mut text = text.to_string();
    while let (Some(start), Some(end)) = (text.find("<think>"), text.find("</think>")) {
        if end < start {
            break;
        }
        text.replace_range(start..end + "</think>".len(), "");
    }
    text.trim().to_string()
}

/// Where a service really runs, and what to call where photos go.
///
/// The address says some of it: this computer, the owner's own network,
/// or the internet. But an address on this computer is not proof the
/// photos stay here — Ollama answers on `localhost` for its cloud models
/// and runs them on its own servers. When the server on this computer is
/// Ollama, it is asked which its model is, and a model it runs elsewhere
/// is placed where it runs.
pub fn locate(api: ServiceApi, endpoint: &str, model: &str) -> (Locality, String) {
    if api == ServiceApi::App {
        // The app is here; what it is given goes to its maker.
        return match crate::apps::App::parse(endpoint) {
            Ok(app) => (Locality::Internet, app.destination().to_string()),
            Err(_) => (Locality::Internet, endpoint.to_string()),
        };
    }
    let Ok(url) = url::Url::parse(endpoint.trim()) else {
        return (Locality::Internet, endpoint.to_string());
    };
    let host = url.host_str().unwrap_or_default().to_string();
    let shown = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.clone(),
    };
    let locality = host_locality(&host);
    if locality != Locality::ThisComputer || api != ServiceApi::Openai {
        return (locality, shown);
    }
    if let Some(remote) = ollama_remote(&url, model) {
        return (
            Locality::Internet,
            format!("{remote} (through Ollama on this computer)"),
        );
    }
    (Locality::ThisComputer, format!("this computer ({shown})"))
}

/// Where an address is, by the address alone.
pub fn host_locality(host: &str) -> Locality {
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") {
        return Locality::ThisComputer;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if ip.is_loopback() {
            return Locality::ThisComputer;
        }
        let private = match ip {
            IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
            IpAddr::V6(v6) => {
                let first = v6.segments()[0];
                (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
            }
        };
        return if private {
            Locality::ThisNetwork
        } else {
            Locality::Internet
        };
    }
    if host.ends_with(".local") || host.ends_with(".lan") || host.ends_with(".home.arpa") {
        return Locality::ThisNetwork;
    }
    Locality::Internet
}

/// If the server at `url` is Ollama and runs `model` somewhere else, where.
fn ollama_remote(url: &url::Url, model: &str) -> Option<String> {
    let mut tags = url.clone();
    tags.set_path("/api/tags");
    tags.set_query(None);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(4))
        .build();
    let listed: Value = agent
        .get(tags.as_str())
        .call()
        .ok()
        .and_then(|r| r.into_string().ok())
        .and_then(|t| serde_json::from_str(&t).ok())?;
    let wanted = model.trim();
    let entry = listed["models"].as_array()?.iter().find(|m| {
        let name = m["name"].as_str().unwrap_or_default();
        name == wanted || name.strip_suffix(":latest") == Some(wanted)
    })?;
    let remote = entry["remote_host"].as_str()?;
    Some(
        url::Url::parse(remote)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| remote.to_string()),
    )
}

/// What an Ollama server says about one of its models.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct OllamaModel {
    /// It can look at a picture: describe it, read it, tag it.
    pub sees_pictures: bool,
    /// It makes embeddings: search by meaning.
    pub embeds: bool,
    /// It thinks before it answers.
    pub thinks: bool,
    /// Ollama has retired it — in Ollama's words, which name what to use
    /// instead.
    pub retired: Option<String>,
}

/// What a capability needs of a model.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Need {
    /// To look at photos.
    Pictures,
    /// To make embeddings.
    Embeddings,
}

impl OllamaModel {
    /// Why this model cannot do what is needed, if it cannot.
    pub fn cannot(&self, need: Need) -> Option<String> {
        if let Some(why) = &self.retired {
            return Some(why.clone());
        }
        match need {
            Need::Pictures if !self.sees_pictures => Some(
                "Ollama says this model cannot see pictures — choose one marked \u{201c}sees \
                 pictures\u{201d}"
                    .to_string(),
            ),
            Need::Embeddings if !self.embeds => Some(
                "Ollama says this is not an embedding model — search by meaning needs one \
                 (embeddinggemma, for one, runs on this computer)"
                    .to_string(),
            ),
            _ => None,
        }
    }

    fn from_show(shown: &Value) -> Option<Self> {
        let capabilities: Vec<&str> = shown["capabilities"]
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        Some(Self {
            sees_pictures: capabilities.contains(&"vision"),
            embeds: capabilities.contains(&"embedding"),
            thinks: capabilities.contains(&"thinking"),
            retired: None,
        })
    }
}

/// The root of the Ollama API behind an OpenAI-compatible endpoint — when
/// the endpoint could be Ollama: ollama.com, or a server on this computer
/// or this network. Nobody else is asked Ollama's questions.
fn ollama_root(endpoint: &str) -> Option<url::Url> {
    let mut url = url::Url::parse(endpoint.trim()).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    if host != "ollama.com" && host_locality(&host) == Locality::Internet {
        return None;
    }
    let path = url.path().trim_end_matches('/').to_string();
    url.set_path(path.strip_suffix("/v1").unwrap_or(&path));
    url.set_query(None);
    Some(url)
}

/// Ask an Ollama server about `model` (`/api/show`, which sends the
/// model's name and nothing else). `None` when the server is not Ollama,
/// does not know the model, or did not answer.
pub fn ollama_model(endpoint: &str, model: &str) -> Option<OllamaModel> {
    let root = ollama_root(endpoint)?;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();
    let url = format!("{}/api/show", root.as_str().trim_end_matches('/'));
    match agent
        .post(&url)
        .send_string(&json!({ "model": model.trim() }).to_string())
    {
        Ok(response) => {
            let shown: Value = serde_json::from_str(&response.into_string().ok()?).ok()?;
            OllamaModel::from_show(&shown)
        }
        // Ollama answers 410 Gone for a cloud model it has retired.
        Err(ureq::Error::Status(410, response)) => {
            let said: Value = serde_json::from_str(&response.into_string().ok()?).ok()?;
            Some(OllamaModel {
                sees_pictures: false,
                embeds: false,
                thinks: false,
                retired: Some(retired_words(said["error"].as_str()?)),
            })
        }
        Err(_) => None,
    }
}

/// Ollama's words for a retired model, without its trailing request
/// reference.
fn retired_words(said: &str) -> String {
    match said.find(" (ref:") {
        Some(at) => said[..at].trim().to_string(),
        None => said.trim().to_string(),
    }
}

/// [`ollama_model`] for every model a server lists, a few at a time.
fn ollama_models(endpoint: &str, models: &[String]) -> BTreeMap<String, OllamaModel> {
    if ollama_root(endpoint).is_none() || models.is_empty() {
        return BTreeMap::new();
    }
    // One question first: a server that is not Ollama is not asked forty.
    let Some(first) = ollama_model(endpoint, &models[0]) else {
        return BTreeMap::new();
    };
    let mut about = BTreeMap::from([(models[0].clone(), first)]);
    for batch in models[1..].chunks(8) {
        let found: Vec<(String, Option<OllamaModel>)> = std::thread::scope(|scope| {
            let asked: Vec<_> = batch
                .iter()
                .map(|m| scope.spawn(move || (m.clone(), ollama_model(endpoint, m))))
                .collect();
            asked.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        about.extend(found.into_iter().filter_map(|(m, a)| a.map(|a| (m, a))));
    }
    about
}

/// How long to wait for a busy service: what it asked for (seconds), or
/// longer each time it is asked again; never more than [`LONGEST_WAIT`].
fn busy_wait(retry_after: Option<&str>, attempt: u32) -> Duration {
    let asked = retry_after
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    asked
        .unwrap_or_else(|| Duration::from_secs(5u64 << attempt.min(4)))
        .min(LONGEST_WAIT)
}

/// Descriptions, from a service.
pub struct ServiceCaptioner(pub std::sync::Arc<Service>);

impl Captioner for ServiceCaptioner {
    fn model_id(&self) -> &str {
        self.0.id()
    }

    fn caption(&self, image: &DynamicImage) -> Result<String> {
        Ok(match self.0.ask(image, DESCRIBE)? {
            Answer::Text(text) => text,
            Answer::Declined => String::new(),
        })
    }
}

/// Text in a photo, from a service. The service gives lines, not places
/// on the picture, so regions carry no box.
pub struct ServiceReader(pub std::sync::Arc<Service>);

impl OcrReader for ServiceReader {
    fn provider(&self) -> &str {
        self.0.id()
    }

    fn read_text(
        &self,
        _path: &std::path::Path,
        image: &DynamicImage,
    ) -> Result<Vec<NewOcrRegion>> {
        let Answer::Text(text) = self.0.ask(image, READ)? else {
            return Ok(Vec::new());
        };
        if text.trim().eq_ignore_ascii_case("none") {
            return Ok(Vec::new());
        }
        Ok(text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(NewOcrRegion::text)
            .collect())
    }
}

/// Tags, from a service — chosen from the same vocabulary the local tagger
/// uses, so a library tagged by either reads the same, and a job site is a
/// job site whoever looked at it.
pub struct ServiceTagger {
    service: std::sync::Arc<Service>,
    labels: Vec<String>,
    prompt: String,
}

impl ServiceTagger {
    /// Tags from `service`, out of [`crate::DEFAULT_VOCABULARY`].
    pub fn new(service: std::sync::Arc<Service>) -> Self {
        let labels: Vec<String> = crate::DEFAULT_VOCABULARY
            .iter()
            .map(|p| crate::tagger::tag_name(p))
            .collect();
        let prompt = format!(
            "Which of these labels name something clearly visible in this photo? Answer with \
             the matching labels only, exactly as written, separated by commas — at most five. \
             If none fit, answer NONE.\n\nLabels: {}",
            labels.join(", ")
        );
        Self {
            service,
            labels,
            prompt,
        }
    }
}

impl ObjectDetector for ServiceTagger {
    fn provider(&self) -> &str {
        self.service.id()
    }

    fn detect(&self, _path: &std::path::Path, image: &DynamicImage) -> Result<Vec<NewTag>> {
        let Answer::Text(text) = self.service.ask(image, &self.prompt)? else {
            return Ok(Vec::new());
        };
        let mut tags: Vec<NewTag> = Vec::new();
        for said in text.split([',', '\n']) {
            let said = said
                .trim()
                .trim_matches(|c: char| c == '.' || c == '"' || c == '*' || c == '-')
                .trim()
                .to_lowercase();
            // Only the vocabulary: a free answer is not a tag.
            if self.labels.contains(&said) && !tags.iter().any(|t| t.tag == said) {
                tags.push(NewTag {
                    tag: said,
                    confidence: 0.9,
                });
            }
            if tags.len() == 5 {
                break;
            }
        }
        Ok(tags)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_an_address_is() {
        for (host, want) in [
            ("localhost", Locality::ThisComputer),
            ("127.0.0.1", Locality::ThisComputer),
            ("[::1]", Locality::ThisComputer),
            ("192.168.1.20", Locality::ThisNetwork),
            ("10.0.0.5", Locality::ThisNetwork),
            ("172.20.1.1", Locality::ThisNetwork),
            ("nas.local", Locality::ThisNetwork),
            ("[fd00::2]", Locality::ThisNetwork),
            ("api.openai.com", Locality::Internet),
            ("8.8.8.8", Locality::Internet),
            ("172.32.0.1", Locality::Internet),
        ] {
            assert_eq!(host_locality(host), want, "{host}");
        }
    }

    #[test]
    fn what_is_sent_is_the_picture_alone_and_no_bigger_than_it_needs() {
        let big = DynamicImage::new_rgb8(4000, 3000);
        let jpeg = picture(&big);
        let back = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((back.width(), back.height()), (LONG_SIDE, 1176));
        // A fresh JPEG: no APP1 segment, so no EXIF of any kind.
        assert!(!jpeg.windows(6).any(|w| w == b"Exif\0\0"));
        let small = picture(&DynamicImage::new_rgb8(300, 200));
        assert_eq!(image::load_from_memory(&small).unwrap().width(), 300);
    }

    #[test]
    fn ollama_is_asked_only_where_ollama_could_be() {
        let root = |e: &str| ollama_root(e).map(|u| u.to_string());
        assert_eq!(
            root("http://127.0.0.1:11434/v1").as_deref(),
            Some("http://127.0.0.1:11434/")
        );
        assert_eq!(
            root("https://ollama.com/v1/").as_deref(),
            Some("https://ollama.com/")
        );
        assert_eq!(
            root("http://192.168.1.20:11434/v1").as_deref(),
            Some("http://192.168.1.20:11434/")
        );
        assert_eq!(root("https://api.openai.com/v1"), None);
        assert_eq!(root("https://openrouter.ai/api/v1"), None);
    }

    #[test]
    fn what_ollama_says_of_a_model_decides_what_it_is_given() {
        let shown = json!({ "capabilities": ["completion", "thinking", "tools", "vision"] });
        let seeing = OllamaModel::from_show(&shown).unwrap();
        assert!(seeing.sees_pictures && seeing.thinks && !seeing.embeds);
        assert_eq!(seeing.cannot(Need::Pictures), None);
        assert!(seeing.cannot(Need::Embeddings).is_some());

        let blind =
            OllamaModel::from_show(&json!({ "capabilities": ["completion", "tools"] })).unwrap();
        assert!(blind
            .cannot(Need::Pictures)
            .unwrap()
            .contains("cannot see pictures"));

        let words = OllamaModel::from_show(&json!({ "capabilities": ["embedding"] })).unwrap();
        assert_eq!(words.cannot(Need::Embeddings), None);

        // Not Ollama: nothing said, nothing assumed.
        assert_eq!(OllamaModel::from_show(&json!({ "model_info": {} })), None);
    }

    #[test]
    fn a_retired_model_says_what_to_use_instead() {
        let why = retired_words(
            "glm-5 was retired on July 15, 2026. Try glm-5.3-flash:cloud. (ref: 935191cd-421a)",
        );
        assert_eq!(
            why,
            "glm-5 was retired on July 15, 2026. Try glm-5.3-flash:cloud."
        );
        let gone = OllamaModel {
            sees_pictures: false,
            embeds: false,
            thinks: false,
            retired: Some(why.clone()),
        };
        assert_eq!(gone.cannot(Need::Pictures), Some(why));
    }

    #[test]
    fn a_busy_service_is_waited_for_as_long_as_it_asks_within_reason() {
        assert_eq!(busy_wait(Some("7"), 1), Duration::from_secs(7));
        assert_eq!(busy_wait(Some("3600"), 1), LONGEST_WAIT);
        assert_eq!(busy_wait(None, 1), Duration::from_secs(10));
        assert_eq!(busy_wait(Some("soon"), 2), Duration::from_secs(20));
        assert_eq!(busy_wait(None, 9), LONGEST_WAIT);
    }

    #[test]
    fn a_reasoning_models_thinking_is_not_the_answer() {
        assert_eq!(
            without_thinking("<think>red? maybe</think>\n Red and blue."),
            "Red and blue."
        );
        assert_eq!(without_thinking("Just this."), "Just this.");
    }

    #[test]
    fn a_service_needs_a_real_address_and_a_model() {
        assert!(Service::new(ServiceApi::Openai, "ftp://x", "m", None).is_err());
        assert!(Service::new(ServiceApi::Openai, "http://127.0.0.1:8080/v1", " ", None).is_err());
        let s = Service::new(
            ServiceApi::Openai,
            "http://127.0.0.1:8080/v1/",
            "qwen",
            None,
        )
        .unwrap();
        assert_eq!(s.id(), "openai:qwen@127.0.0.1");
    }
}
