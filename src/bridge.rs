use serde_json::{json, Value};
use std::{collections::{HashMap, VecDeque}, io::Read, sync::{Arc, Mutex}, thread, time::{Duration, Instant}};

use crate::inventory::Inventory;
use tiny_http::{Header, Method, Response, Server};

#[derive(Clone)]
pub struct Bridge { inner: Arc<Mutex<State>> }
struct State {
    players: HashMap<String, (Player, Instant)>,
    /// Recent hatch-rate reports per player, for a steady average.
    rates: HashMap<String, VecDeque<(Instant, f64)>>,
    last_seen: Option<Instant>,
    commands: VecDeque<Value>,
    next_id: u64,
    last_result: Option<String>,
    port: u16,
}
/// Only what the UI shows is kept; the rest of each heartbeat is dropped.
#[derive(Clone, Default)]
pub struct Player {
    /// What the bridge files this player under: the user id, or the username.
    pub key: String,
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub egg: String,
    pub egg_asset: String,
    pub luck: Option<f64>,
    /// Hatches per minute, averaged over the last `RATE_WINDOW`. Larp
    /// measures it over only 5 seconds, so single reports jump around.
    pub hatch_rate: Option<f64>,
    /// False once the client has missed heartbeats for a few seconds.
    pub live: bool,
    /// Clients only send their pets when they change, so the last copy is kept
    /// across heartbeats. Shared, so snapshots don't copy every pet each frame.
    pub inventory: Option<Arc<Inventory>>,
}
impl Player {
    #[cfg(test)]
    pub fn test(key: &str) -> Self {
        Player { key: key.into(), id: key.into(), username: key.into(), display_name: key.into(), ..Default::default() }
    }

    fn from_heartbeat(payload: &Value) -> Self {
        // Clients send these as strings or numbers. Cap the length so a bad
        // payload can't bloat memory.
        let text = |value: Option<&Value>| match value {
            Some(Value::String(s)) => s.trim().chars().take(80).collect::<String>(),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        };
        let username = Some(text(payload.get("username"))).filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unknown".into());
        let number = |key: &str| text(payload.get(key)).replace(',', "").parse().ok().filter(|n: &f64| n.is_finite());
        let display_name = Some(text(payload.get("displayName"))).filter(|s| !s.is_empty())
            .unwrap_or_else(|| username.clone());
        let id = text(payload.get("userId"));
        Player {
            key: if id.is_empty() { username.clone() } else { id.clone() },
            inventory: payload.get("inventory").and_then(Value::as_array)
                .map(|stacks| Arc::new(Inventory::from_stacks(stacks))),
            id,
            egg: text(payload.get("currentEgg")),
            egg_asset: text(payload.get("config").and_then(|c| c.get("dashboardCurrentEggIcon"))),
            luck: number("luckPercent"),
            hatch_rate: number("hatchRate"),
            live: true,
            username,
            display_name,
        }
    }
}
pub struct Snapshot {
    pub players: Vec<Player>,
    pub connected: bool,
    pub queued: usize,
    pub last_result: Option<String>,
    pub port: u16,
}
const FORGET_AFTER: Duration = Duration::from_secs(45);
const STALE_AFTER: Duration = Duration::from_secs(5);
const RATE_WINDOW: Duration = Duration::from_secs(30);
impl Bridge {
    pub fn start() -> Self {
        let bridge = Self { inner: Arc::new(Mutex::new(State {
            players: HashMap::new(), rates: HashMap::new(), last_seen: None, commands: VecDeque::new(), next_id: 1,
            last_result: None, port: 0,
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
                            // Parsed before taking the lock: an inventory can be a few
                            // thousand pets.
                            let mut player = Player::from_heartbeat(&payload);
                            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                            let now = Instant::now();
                            if player.inventory.is_none() {
                                player.inventory = guard.players.get(&player.key).and_then(|(old, _)| old.inventory.clone());
                            }
                            if let Some(rate) = player.hatch_rate {
                                let samples = guard.rates.entry(player.key.clone()).or_default();
                                samples.push_back((now, rate));
                                while samples.front().is_some_and(|(at, _)| now.duration_since(*at) > RATE_WINDOW) {
                                    samples.pop_front();
                                }
                                player.hatch_rate = Some(average(samples));
                            }
                            guard.players.insert(player.key.clone(), (player, now));
                            guard.players.retain(|_, (_, seen)| now.duration_since(*seen) < FORGET_AFTER);
                            let State { players, rates, .. } = &mut *guard;
                            rates.retain(|key, _| players.contains_key(key));
                            guard.last_seen = Some(now);
                            if let Some(result) = payload.get("commandResults").and_then(Value::as_array).and_then(|r| r.last()) {
                                guard.last_result = Some(result.to_string().chars().take(400).collect());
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
        // Expire here as well as on heartbeat, so the list still empties when
        // every client has disconnected.
        let mut players: Vec<Player> = state.players.values()
            .filter(|(_, seen)| seen.elapsed() < FORGET_AFTER)
            .map(|(player, seen)| Player { live: seen.elapsed() < STALE_AFTER, ..player.clone() })
            .collect();
        players.sort_by_cached_key(|p| (p.display_name.to_lowercase(), p.username.to_lowercase()));
        Snapshot {
            players,
            connected: state.last_seen.is_some_and(|t| t.elapsed() < STALE_AFTER),
            queued: state.commands.len(),
            last_result: state.last_result.clone(),
            port: state.port,
        }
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
/// Time-weighted mean, so a burst of fast heartbeats doesn't outweigh the rest.
fn average(samples: &VecDeque<(Instant, f64)>) -> f64 {
    let mut weighted = 0.0;
    let mut total = 0.0;
    for (index, (at, rate)) in samples.iter().enumerate() {
        let next = samples.get(index + 1).map_or(*at + Duration::from_millis(250), |(n, _)| *n);
        let weight = next.duration_since(*at).as_secs_f64().max(0.001);
        weighted += rate * weight;
        total += weight;
    }
    if total > 0.0 { weighted / total } else { 0.0 }
}

fn json_header() -> Header {
    Header::from_bytes("Content-Type", "application/json; charset=utf-8").expect("valid response header")
}
