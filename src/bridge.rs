use serde_json::{json, Value};
use std::{collections::{HashMap, VecDeque}, io::Read, sync::{Arc, Mutex}, thread, time::{Duration, Instant}};
use tiny_http::{Header, Method, Response, Server};

#[derive(Clone)]
pub struct Bridge { inner: Arc<Mutex<State>> }
struct State {
    latest: Option<Value>,
    sessions: HashMap<String, (Value, Instant)>,
    last_seen: Option<Instant>,
    commands: VecDeque<Value>,
    next_id: u64,
    acknowledgements: VecDeque<Value>,
    request_count: u64,
    port: u16,
}
#[derive(Clone)]
pub struct Snapshot {
    pub latest: Option<Value>,
    pub sessions: Vec<Value>,
    pub connected: bool,
    pub age: Option<Duration>,
    pub queued: usize,
    pub request_count: u64,
    pub acknowledgements: Vec<Value>,
    pub port: u16,
}
impl Bridge {
    pub fn start() -> Self {
        let bridge = Self { inner: Arc::new(Mutex::new(State {
            latest: None, sessions: HashMap::new(), last_seen: None, commands: VecDeque::new(), next_id: 1,
            acknowledgements: VecDeque::new(), request_count: 0, port: 0,
        })) };
        let state = bridge.inner.clone();
        thread::Builder::new().name("bgsi-local-bridge".into()).spawn(move || {
            // Select an available loopback port. Larp discovers it by probing
            // this range, so no executor-side configuration is required.
            let mut bound = None;
            for port in 17676u16..=17700u16 {
                if let Ok(server) = Server::http(format!("127.0.0.1:{port}")) {
                    bound = Some((server, port));
                    break;
                }
            }
            let (server, port) = match bound {
                Some(value) => value,
                None => { eprintln!("BGSI bridge could not bind any port in 17676-17700"); return; }
            };
            state.lock().unwrap_or_else(|e| e.into_inner()).port = port;
            eprintln!("BGSI local bridge listening on 127.0.0.1:{port}");
            for mut request in server.incoming_requests() {
                let method = request.method().clone();
                let path = request.url().split('?').next().unwrap_or("/");
                let response = if method == Method::Get && path == "/v1/health" {
                    Response::from_string(format!("{{\"ok\":true,\"relay\":true,\"protocol\":2,\"port\":{port}}}"))
                        .with_header(json_header())
                } else if method == Method::Post && path == "/v1/heartbeat" {
                    let mut body = String::new();
                    let parsed = request.as_reader().take(800_001).read_to_string(&mut body)
                        .ok().filter(|_| body.len() <= 800_000)
                        .and_then(|_| serde_json::from_str::<Value>(&body).ok());
                    match parsed {
                        Some(payload) if payload.is_object() => {
                            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                            let now = Instant::now();
                            guard.latest = Some(payload.clone());
                            let user_id = payload.get("userId").and_then(Value::as_str).filter(|s| !s.is_empty())
                                .map(str::to_owned).unwrap_or_else(|| payload.get("username").and_then(Value::as_str).unwrap_or("unknown").to_owned());
                            guard.sessions.insert(user_id, (payload.clone(), now));
                            guard.sessions.retain(|_, (_, seen)| now.duration_since(*seen) < Duration::from_secs(45));
                            guard.last_seen = Some(now);
                            guard.request_count = guard.request_count.saturating_add(1);
                            if let Some(results) = payload.get("commandResults").and_then(Value::as_array) {
                                for result in results {
                                    guard.acknowledgements.push_back(result.clone());
                                }
                                while guard.acknowledgements.len() > 100 { guard.acknowledgements.pop_front(); }
                            }
                            let commands: Vec<Value> = guard.commands.drain(..).collect();
                            let reply = json!({"ok":true,"relay":true,"protocol":2,"heartbeatSeconds":0.25,"commands":commands});
                            Response::from_string(reply.to_string()).with_header(json_header())
                        }
                        _ => Response::from_string("{\"ok\":false,\"error\":\"invalid JSON payload\"}")
                            .with_status_code(400).with_header(json_header()),
                    }
                } else {
                    Response::from_string("{\"ok\":false,\"error\":\"not found\"}")
                        .with_status_code(404).with_header(json_header())
                };
                let _ = request.respond(response);
            }
        }).expect("BGSI bridge thread");
        bridge
    }
    pub fn snapshot(&self) -> Snapshot {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let age = state.last_seen.map(|t| t.elapsed());
        let mut sessions: Vec<Value> = state.sessions.values().map(|(value, _)| value.clone()).collect();
        sessions.sort_by(|a, b| a.get("username").and_then(Value::as_str).unwrap_or("").cmp(b.get("username").and_then(Value::as_str).unwrap_or("")));
        Snapshot { latest: state.latest.clone(), sessions, connected: age.map(|a| a < Duration::from_secs(5)).unwrap_or(false),
            age, queued: state.commands.len(), request_count: state.request_count,
            acknowledgements: state.acknowledgements.iter().cloned().collect(), port: state.port }
    }
    pub fn queue_config(&self, config: Value) -> Result<u64, String> {
        if !config.is_object() { return Err("Config must be a JSON object".into()); }
        if config.as_object().map(|o| o.is_empty()).unwrap_or(true) { return Err("Config cannot be empty".into()); }
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if state.commands.len() >= 100 { return Err("Command queue is full".into()); }
        let id = state.next_id;
        state.next_id = state.next_id.saturating_add(1);
        state.commands.push_back(json!({"id":id,"type":"apply-config","config":config}));
        Ok(id)
    }
}
fn json_header() -> Header {
    Header::from_bytes("Content-Type", "application/json; charset=utf-8").expect("valid response header")
}
