//! Talks to the model server: status polling and streaming chat requests.
//! Each runs on its own thread and reports through [`Events`].

use crate::app::{Event, Events};
use crate::http::{Closer, Conn};
use crate::files;
use crate::store::{Message, Role, Sampling, Thinking, Tool};
use serde_json::{Map, Value, json};
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Unknown,
    Offline,
    Unloaded,
    Loading,
    Reading,
    Generating,
    Idle,
}

/// What the window shows about the server. Values are rounded, so that equal
/// snapshots mean there is nothing to redraw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub state: State,
    pub ctx: u64,
    /// Used and total, in tenths of a GB.
    pub vram: Option<(u64, u64)>,
    pub experts_pct: Option<u64>,
    pub device: String,
    pub model: String,
    pub model_size: u64,
    /// The model's full name on the server, to load it again.
    pub model_id: String,
    /// Whether the model reads pictures.
    pub images: bool,
    /// Tokens guessed ahead per step, when the server says so.
    pub mtp: Option<u64>,
    /// How long the model can think. Empty when the server does not say.
    pub levels: Vec<Thinking>,
    pub last_error: Option<String>,
    /// Prompt tokens read so far and in total, while reading.
    pub reading: (u64, u64),
    /// Prompt tokens per second, while reading.
    pub reading_speed: u64,
    /// Prompt tokens per second of an earlier request, for a server that does not say how far it is.
    pub usual_speed: Option<u64>,
    /// Tokens written so far, while writing.
    pub written: u64,
    /// The tokens of the last prompt that the server still knew, and all of them.
    pub cached: Option<(u64, u64)>,
}

impl Snapshot {
    pub fn online(&self) -> bool {
        !matches!(self.state, State::Offline | State::Unknown)
    }
}

fn get(port: u16, path: &str) -> Option<Value> {
    let conn = Conn::open(port, Some(Duration::from_secs(5))).ok()?;
    let r = conn.send("GET", path, None).ok()?;
    if r.status != 200 {
        return None;
    }
    serde_json::from_str(&r.text().ok()?).ok()
}

fn tenths(bytes: &Value) -> u64 {
    (bytes.as_f64().unwrap_or(0.0) / 1024f64.powi(3) * 10.0).round() as u64
}

fn snapshot(port: u16, models: &mut Option<Model>) -> Snapshot {
    let Some(s) = get(port, "/api/stats") else {
        *models = None;
        return Snapshot { state: State::Offline, ..Default::default() };
    };
    // The server only knows the levels of thinking while the model is in memory.
    let in_memory = s["loading"] != true && s["unloaded"] != true;
    let served = s["model"].as_str().unwrap_or("");
    if models.as_ref().is_none_or(|m| m.served != served || in_memory && m.levels.is_none()) {
        *models = get(port, "/api/models").and_then(|m| model(&m)).map(|m| Model { served: served.to_owned(), ..m });
    }
    let state = match s["state"].as_str() {
        _ if s["loading"] == true => State::Loading,
        _ if s["unloaded"] == true => State::Unloaded,
        Some("loading") => State::Loading,
        Some("reading") => State::Reading,
        Some("generating") => State::Generating,
        _ => State::Idle,
    };
    let experts = (s["experts"][0].as_u64(), s["experts"][1].as_u64());
    let device = [s["backend"].as_str(), s["device"].as_str()];
    let m = models.clone().unwrap_or_else(|| Model { name: s["model"].as_str().unwrap_or("").to_owned(), ..Default::default() });
    Snapshot {
        state,
        ctx: s["ctx"].as_u64().unwrap_or(0),
        vram: s["vram"].is_array().then(|| (tenths(&s["vram"][0]), tenths(&s["vram"][1]))),
        experts_pct: match experts {
            (Some(hit), Some(miss)) if hit + miss > 0 => Some((100 * hit + (hit + miss) / 2) / (hit + miss)),
            _ => None,
        },
        device: device.into_iter().flatten().collect::<Vec<_>>().join(" · ").to_lowercase(),
        model: m.name,
        model_size: m.bytes,
        model_id: m.id,
        images: m.images,
        mtp: m.mtp,
        levels: m.levels.unwrap_or_default(),
        last_error: s["last_error"].as_str().map(str::to_owned),
        reading: match state {
            State::Reading => (
                s["live_prompt_read"].as_u64().unwrap_or(0),
                s["live_prompt"].as_u64().unwrap_or(0),
            ),
            _ => (0, 0),
        },
        reading_speed: match state {
            State::Reading => s["live_prefill_tok_s"].as_f64().unwrap_or(0.0) as u64,
            _ => 0,
        },
        // A short prompt says little about the speed.
        usual_speed: s["recent"].as_array().and_then(|all| {
            all.iter().rev().filter(|r| r["model"] == s["model"]).find_map(|r| {
                let new = r["prompt_tokens"].as_u64()?.checked_sub(r["cached_tokens"].as_u64()?).filter(|n| *n >= 200)?;
                let speed = new as f64 * 1000.0 / r["prefill_ms"].as_f64().filter(|ms| *ms > 0.0)?;
                Some((speed as u64).max(1))
            })
        }),
        written: match state {
            State::Generating => s["live_tokens"].as_u64().unwrap_or(0),
            _ => 0,
        },
        cached: s["recent"].as_array().and_then(|r| r.last()).and_then(|r| {
            let all = r["prompt_tokens"].as_u64().filter(|n| *n > 0)?;
            Some((r["cached_tokens"].as_u64()?.min(all), all))
        }),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Model {
    /// The file name without folder and split suffix.
    name: String,
    id: String,
    bytes: u64,
    images: bool,
    mtp: Option<u64>,
    /// None when the model was not in memory.
    levels: Option<Vec<Thinking>>,
    /// The name in the server's status, which changes with the model.
    served: String,
}

/// The loaded model.
fn model(models: &Value) -> Option<Model> {
    let list = models["models"].as_array()?;
    let m = list
        .iter()
        .find(|m| m["loaded"] == true || m["unloaded"] == true)
        .or(if list.len() == 1 { list.first() } else { None })?;
    let id = m["id"].as_str()?;
    let name = id.rsplit('/').next()?.trim_end_matches(".gguf");
    let name = match name.rsplit_once("-of-") {
        Some((head, tail)) if tail.bytes().all(|b| b.is_ascii_digit()) => {
            head.rsplit_once('-').map_or(head, |(h, _)| h)
        }
        _ => name,
    };
    Some(Model {
        name: name.to_owned(),
        id: id.to_owned(),
        bytes: m["bytes"].as_u64().unwrap_or(0),
        images: m["image"] == true,
        mtp: models["options"]["mtp"].as_u64(),
        levels: (m["unloaded"] != true).then(|| {
            let names = models["reasoning_effort"].as_array().into_iter().flatten().filter_map(Value::as_str);
            let names: Vec<_> = names.filter_map(Thinking::named).collect();
            Thinking::ALL.iter().copied().filter(|l| names.contains(l)).collect()
        }),
        served: String::new(),
    })
}

/// Polls the server's status, and sends a snapshot only when it changed.
pub struct Poller(Sender<Option<Duration>>);

impl Poller {
    pub fn start(port: u16, events: Events) -> Self {
        let (tx, rx): (Sender<_>, Receiver<Option<Duration>>) = channel();
        std::thread::spawn(move || {
            let mut every = Duration::from_secs(2);
            let mut last = Snapshot::default();
            let mut models = None;
            loop {
                let now = snapshot(port, &mut models);
                if now != last {
                    last = now.clone();
                    events.send(Event::Server(now));
                }
                match rx.recv_timeout(every) {
                    Ok(Some(d)) => every = d,
                    Ok(None) => models = None,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Self(tx)
    }

    /// Polls now, and then at this interval.
    pub fn every(&self, interval: Duration) {
        let _ = self.0.send(Some(interval));
    }

    /// Polls now, and asks again which model is loaded and how.
    pub fn refresh(&self) {
        let _ = self.0.send(None);
    }
}

pub fn unload(port: u16, events: Events) {
    std::thread::spawn(move || {
        let result = Conn::open(port, Some(Duration::from_secs(120)))
            .and_then(|c| c.send("POST", "/api/unload", Some("{}")))
            .map_err(|e| e.to_string())
            .and_then(|r| if r.status == 200 { Ok(()) } else { Err(error_text(r.status, &r.text().unwrap_or_default())) });
        events.send(Event::Unloaded(result.err()));
    });
}

/// Loads the model again with another number of tokens to guess ahead (MTP).
pub fn set_mtp(port: u16, model: String, drafts: u64, events: Events) {
    std::thread::spawn(move || {
        let body = json!({"model": model, "options": {"mtp": drafts}}).to_string();
        let result = Conn::open(port, Some(Duration::from_secs(600)))
            .and_then(|c| c.send("POST", "/api/load", Some(&body)))
            .map_err(|e| e.to_string())
            .and_then(|r| if r.status == 200 { Ok(()) } else { Err(error_text(r.status, &r.text().unwrap_or_default())) });
        events.send(Event::Reloaded(result.err()));
    });
}

#[derive(Clone, Debug)]
pub struct Options {
    pub port: u16,
    pub model: String,
    pub system: String,
    pub temperature: f32,
    pub thinking: Thinking,
    /// Thinking tokens at most. 0 leaves the server's own limit.
    pub thinking_budget: u32,
    pub sampling: Sampling,
    /// What the model can use, such as the tools for the web.
    pub tools: Vec<Value>,
    /// Where the files of the messages are.
    pub files: PathBuf,
}

/// A setting as the user sees it, without the rounding noise of a 32-bit number.
fn exact(v: f32) -> f64 {
    (v as f64 * 1000.0).round() / 1000.0
}

/// The request body for a conversation.
pub fn body(o: &Options, history: &[Message]) -> Value {
    let mut messages = Vec::new();
    if !o.system.trim().is_empty() {
        messages.push(json!({"role": "system", "content": o.system.trim()}));
    }
    for m in history {
        match m.role {
            Role::User => {
                let text = if m.prompt.is_empty() { &m.text } else { &m.prompt };
                messages.push(json!({"role": "user", "content": files::content(text, &m.files, &o.files)}));
            }
            Role::Assistant if m.text.is_empty() && m.tools.is_empty() => {}
            // The thinking goes back too: the server then finds the same text in its
            // cache and reads only the new message.
            Role::Assistant => {
                let mut reply = json!({"role": "assistant", "content": m.text});
                if !m.thinking.is_empty() {
                    reply["reasoning_content"] = m.thinking.as_str().into();
                }
                if !m.tools.is_empty() {
                    let call = |t: &Tool| json!({"id": t.id, "type": "function", "function": {"name": t.name, "arguments": t.args.to_string()}});
                    reply["tool_calls"] = m.tools.iter().map(call).collect();
                }
                messages.push(reply);
                messages.extend(m.tools.iter().map(|t| json!({"role": "tool", "tool_call_id": t.id, "content": t.output})));
            }
        }
    }
    let mut body = json!({
        "model": o.model,
        "stream": true,
        "stream_options": {"include_usage": true},
        "reasoning_effort": o.thinking.name(),
        "messages": messages,
    });
    if !o.tools.is_empty() {
        body["tools"] = json!(o.tools);
    }
    if o.sampling.max_tokens > 0 {
        body["max_tokens"] = o.sampling.max_tokens.into();
    }
    if let Some(body) = body.as_object_mut() {
        body.extend(parameters(o.temperature, o.thinking, o.thinking_budget, &o.sampling));
    }
    body
}

/// The settings for how the model writes, as fields of a request.
pub fn parameters(temperature: f32, thinking: Thinking, budget: u32, s: &Sampling) -> Map<String, Value> {
    let think = thinking != Thinking::Off;
    let mut kwargs = json!({"enable_thinking": think});
    if think && budget > 0 {
        kwargs["thinking_budget"] = budget.into();
    }
    let mut out = Map::new();
    out.insert("temperature".into(), exact(temperature).into());
    out.insert("chat_template_kwargs".into(), kwargs);
    let numbers = [
        ("top_p", s.top_p),
        ("min_p", s.min_p),
        ("repeat_penalty", s.repeat_penalty),
        ("presence_penalty", s.presence_penalty),
        ("frequency_penalty", s.frequency_penalty),
        ("dry_multiplier", s.dry_multiplier),
    ];
    for (name, v) in numbers.into_iter().filter(|(_, v)| *v != 0.0) {
        out.insert(name.into(), exact(v).into());
    }
    if s.top_k != 0 {
        out.insert("top_k".into(), s.top_k.into());
    }
    if !s.stop.is_empty() {
        out.insert("stop".into(), json!([s.stop]));
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Thinking(String),
    Text(String),
    /// The model writes what this tool gets, which can be a whole page.
    Calling(String),
    /// The model wants to use these tools, before it goes on.
    Tools(Vec<Tool>),
    Done(Stats),
    Failed(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub tokens: u64,
    /// Prompt and reply together: what the conversation takes of the context.
    pub context: u64,
    pub per_second: f32,
    /// The reply was cut because the context or the token limit was full.
    pub cut: bool,
}

/// A running chat request. Dropping it stops the server from generating.
pub struct Request {
    stopped: Arc<AtomicBool>,
    closer: Arc<Mutex<Option<Closer>>>,
}

impl Request {
    pub fn start(id: u64, options: Options, history: Vec<Message>, events: Events) -> Self {
        let stopped = Arc::new(AtomicBool::new(false));
        let closer = Arc::new(Mutex::new(None));
        let (s, c) = (stopped.clone(), closer.clone());
        std::thread::spawn(move || {
            let send = |u| {
                if !s.load(Ordering::SeqCst) {
                    events.send(Event::Chat(id, u));
                }
            };
            let end = match stream(&options, &history, &s, &c, &send) {
                Ok(stats) => Update::Done(stats),
                Err(e) => Update::Failed(e),
            };
            send(end);
        });
        Self { stopped, closer }
    }
}

impl Drop for Request {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(c) = self.closer.lock().unwrap().take() {
            c.close();
        }
    }
}

/// The server refuses more by default.
const LARGEST_REQUEST: usize = 8 * 1024 * 1024;

fn stream(
    options: &Options,
    history: &[Message],
    stopped: &AtomicBool,
    closer: &Mutex<Option<Closer>>,
    send: &dyn Fn(Update),
) -> Result<Stats, String> {
    let body = body(options, history).to_string();
    if body.len() > LARGEST_REQUEST {
        return Err("the pictures and files of this chat are more than the server takes at once (8 MB). \
                    Start a new chat for more."
            .into());
    }
    // No read timeout: the answer can wait for the model to load.
    let conn = Conn::open(options.port, None).map_err(|_| "the server is off".to_owned())?;
    {
        let mut slot = closer.lock().unwrap();
        if stopped.load(Ordering::SeqCst) {
            return Err("stopped".into());
        }
        *slot = conn.closer().ok();
    }
    let r = conn.send("POST", "/v1/chat/completions", Some(&body)).map_err(|e| format!("request failed: {e}"))?;
    if r.status != 200 {
        let status = r.status;
        return Err(error_text(status, &r.text().unwrap_or_default()));
    }
    read_stream(r.body, send)
}

fn read_stream(mut body: impl BufRead, send: &dyn Fn(Update)) -> Result<Stats, String> {
    let mut stats = Stats::default();
    let mut finished = false;
    let mut first: Option<Instant> = None;
    // Id, name and arguments of each tool, which come in pieces.
    let mut calls: Vec<(String, String, String)> = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        if body.read_line(&mut line).map_err(|e| format!("the connection broke: {e}"))? == 0 {
            break;
        }
        let Some(data) = line.trim_end().strip_prefix("data:").map(str::trim) else { continue };
        if data == "[DONE]" {
            finished = true;
            break;
        }
        let v: Value = serde_json::from_str(data).map_err(|e| format!("unreadable reply: {e}"))?;
        if !v["error"].is_null() {
            return Err(message(&v).unwrap_or_else(|| data.to_owned()));
        }
        let choice = &v["choices"][0];
        for (field, kind) in [("reasoning_content", Update::Thinking as fn(String) -> Update), ("content", Update::Text)] {
            if let Some(s) = choice["delta"][field].as_str().filter(|s| !s.is_empty()) {
                first.get_or_insert_with(Instant::now);
                stats.tokens += 1;
                send(kind(s.to_owned()));
            }
        }
        for c in choice["delta"]["tool_calls"].as_array().into_iter().flatten() {
            let i = c["index"].as_u64().unwrap_or(0) as usize;
            if i > 32 {
                continue;
            }
            calls.resize(calls.len().max(i + 1), Default::default());
            let piece = |v: &Value| v.as_str().unwrap_or_default().to_owned();
            calls[i].0 += &piece(&c["id"]);
            calls[i].1 += &piece(&c["function"]["name"]);
            calls[i].2 += &piece(&c["function"]["arguments"]);
            first.get_or_insert_with(Instant::now);
            send(Update::Calling(calls[i].1.clone()));
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            finished = true;
            stats.cut = reason == "length";
        }
        if let Some(n) = v["usage"]["completion_tokens"].as_u64() {
            stats.tokens = n;
            stats.context = v["usage"]["total_tokens"].as_u64().unwrap_or(0);
        }
        if let Some(n) = v["timings"]["predicted_per_second"].as_f64() {
            stats.per_second = n as f32;
        }
    }
    if !finished {
        return Err("the server ended the connection before the reply was complete".into());
    }
    if stats.per_second == 0.0
        && let Some(t) = first
    {
        stats.per_second = stats.tokens as f32 / t.elapsed().as_secs_f32().max(0.001);
    }
    let tools: Vec<Tool> = calls
        .into_iter()
        .enumerate()
        .filter(|(_, c)| !c.1.is_empty())
        .map(|(i, (id, name, args))| Tool {
            id: if id.is_empty() { format!("call_{i}") } else { id },
            name,
            args: serde_json::from_str(&args).unwrap_or_default(),
            ..Default::default()
        })
        .collect();
    if !tools.is_empty() {
        send(Update::Tools(tools));
    }
    Ok(stats)
}

fn message(v: &Value) -> Option<String> {
    let e = &v["error"];
    e["message"].as_str().or(e.as_str()).map(str::to_owned)
}

fn error_text(status: u16, body: &str) -> String {
    let detail = serde_json::from_str(body).ok().and_then(|v| message(&v));
    match detail {
        Some(d) => format!("the server refused the request ({status}): {d}"),
        None => format!("the server answered with error {status}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn read(raw: &str) -> (Vec<Update>, Result<Stats, String>) {
        let seen = RefCell::new(Vec::new());
        let r = read_stream(raw.as_bytes(), &|u| seen.borrow_mut().push(u));
        (seen.into_inner(), r)
    }

    #[test]
    fn separates_thinking_from_the_answer() {
        let (seen, end) = read(concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"\",\"role\":\"assistant\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"hm\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"391\"},\"finish_reason\":null}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"timings\":{\"predicted_per_second\":40.3},",
            "\"usage\":{\"completion_tokens\":25,\"total_tokens\":59}}\n\ndata: [DONE]\n\n"
        ));
        assert_eq!(seen, [Update::Thinking("hm".into()), Update::Text("391".into())]);
        assert_eq!(end.unwrap(), Stats { tokens: 25, context: 59, per_second: 40.3, cut: false });
    }

    #[test]
    fn a_broken_stream_is_an_error() {
        assert!(read("data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n").1.unwrap_err().contains("before the reply"));
        assert_eq!(read("data: {\"error\":{\"message\":\"out of memory\"}}\n\n").1.unwrap_err(), "out of memory");
    }

    #[test]
    fn model_names_lose_folder_and_split_suffix() {
        let m = json!({"models": [{"id": "/m/Fox-35B-IQ3-00001-of-00002.gguf", "bytes": 5, "loaded": true, "image": true}], "options": {"mtp": 1}});
        let m = model(&m).unwrap();
        assert_eq!((m.name.as_str(), m.bytes, m.images, m.mtp), ("Fox-35B-IQ3", 5, true, Some(1)));
        let m = json!({"models": [{"id": "/m/tiny.gguf", "bytes": 1, "loaded": false}]});
        assert_eq!(model(&m).unwrap().name, "tiny");
    }

    #[test]
    fn levels_of_thinking_come_from_the_model() {
        let levels = |unloaded: bool, names: Value| {
            model(&json!({"models": [{"id": "a", "loaded": true, "unloaded": unloaded}], "reasoning_effort": names})).unwrap().levels
        };
        use Thinking::*;
        assert_eq!(levels(false, json!(["max", "none", "medium", "0.5"])), Some(vec![Off, Medium, Max]));
        assert_eq!(levels(false, Value::Null), Some(vec![]), "an older server");
        assert_eq!(levels(true, json!([])), None, "asked again when it is loaded");
    }

    #[test]
    fn history_keeps_thinking_and_skips_empty_replies() {
        let mut o = Options {
            port: 1,
            model: "m".into(),
            system: " ".into(),
            temperature: 0.7,
            thinking: Thinking::Low,
            thinking_budget: 0,
            sampling: Sampling::default(),
            tools: Vec::new(),
            files: PathBuf::new(),
        };
        let mut reply = Message::new(Role::Assistant, "hi".into());
        reply.thinking = "greet".into();
        let h = [Message::new(Role::User, "hey".into()), reply, Message::new(Role::Assistant, String::new())];
        let b = body(&o, &h);
        assert_eq!(b["messages"], json!([
            {"role": "user", "content": "hey"},
            {"role": "assistant", "content": "hi", "reasoning_content": "greet"},
        ]));
        assert_eq!(b["chat_template_kwargs"], json!({"enable_thinking": true}));
        assert_eq!(b["reasoning_effort"], "low");
        assert_eq!(b["temperature"], json!(0.7));
        assert!(["top_p", "top_k", "min_p", "max_tokens", "stop"].iter().all(|k| b[k].is_null()), "left to the server");
        o.sampling = Sampling { top_p: 0.95, top_k: 20, max_tokens: 300, stop: "END".into(), ..Default::default() };
        let b = body(&o, &h);
        assert_eq!((&b["top_p"], &b["top_k"], &b["max_tokens"], &b["stop"]), (&json!(0.95), &json!(20), &json!(300), &json!(["END"])));
        assert!(b["min_p"].is_null() && b["tools"].is_null());
    }

    #[test]
    fn tools_come_in_pieces_and_go_back_whole() {
        let (seen, _) = read(concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"web_search\",\"arguments\":\"{\\\"query\\\":\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"fox\\\"}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n"
        ));
        let [Update::Calling(name), Update::Calling(_), Update::Tools(tools)] = &seen[..] else { panic!("{seen:?}") };
        assert_eq!(name, "web_search");
        assert_eq!((tools[0].id.as_str(), tools[0].name.as_str(), &tools[0].args), ("c1", "web_search", &json!({"query": "fox"})));
        let mut m = Message::new(Role::Assistant, String::new());
        m.tools = tools.clone();
        m.tools[0].output = "red".into();
        let o = Options { port: 1, model: "m".into(), system: String::new(), temperature: 0.7, thinking: Thinking::Low, thinking_budget: 0,
            sampling: Sampling::default(), tools: crate::web::tools(), files: PathBuf::new() };
        let b = body(&o, &[m]);
        assert_eq!(b["messages"][0]["tool_calls"][0]["function"], json!({"name": "web_search", "arguments": "{\"query\":\"fox\"}"}));
        assert_eq!(b["messages"][1], json!({"role": "tool", "tool_call_id": "c1", "content": "red"}));
        assert_eq!(b["tools"].as_array().unwrap().len(), 2);
    }
}
