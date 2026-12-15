use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    io::Read,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

use crate::{inventory::Inventory, items::{self, Item, Job, JobStatus}};
use tiny_http::{Header, Method, Request, Response, Server};

#[derive(Clone)]
pub struct Bridge {
    inner: Arc<Mutex<State>>,
    /// Wakes the held command requests when something is queued for them.
    wake: Arc<Condvar>,
}
struct State {
    players: HashMap<String, (Player, Instant)>,
    /// Recent hatch-rate reports per player, for a steady average.
    rates: HashMap<String, VecDeque<(Instant, f64)>>,
    last_seen: Option<Instant>,
    /// For whichever client checks in next (config changes).
    commands: VecDeque<Value>,
    /// For one account, by player key, with when each was queued.
    targeted: HashMap<String, VecDeque<(Instant, Value)>>,
    jobs: BTreeMap<u64, Job>,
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
    /// Potions, powerups and runes, kept the same way.
    pub items: Option<Arc<Vec<Item>>>,
}
impl Player {
    #[cfg(test)]
    pub fn test(key: &str) -> Self {
        Player { key: key.into(), id: key.into(), username: key.into(), display_name: key.into(), ..Default::default() }
    }

    fn from_heartbeat(payload: &Value) -> Self {
        // Clients send these as strings or numbers. Cap the length so a bad
        // payload can't bloat memory.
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
            items: payload.get("items").filter(|v| v.is_array()).map(|v| Arc::new(items::parse(v))),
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
fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.trim().chars().take(80).collect::<String>(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}
pub struct Snapshot {
    pub players: Vec<Player>,
    pub connected: bool,
    pub queued: usize,
    pub last_result: Option<String>,
    pub port: u16,
    /// Item uses still going, and ones that finished in the last minute.
    pub jobs: Vec<Job>,
}
const FORGET_AFTER: Duration = Duration::from_secs(45);
const STALE_AFTER: Duration = Duration::from_secs(5);
const RATE_WINDOW: Duration = Duration::from_secs(30);
/// Longest a client's command request is held open.
const MAX_HOLD: Duration = Duration::from_secs(10);
/// A targeted command nobody has collected through the fast channel by now
/// rides the account's next heartbeat instead (older larp, or a stalled poll).
const HEARTBEAT_FALLBACK: Duration = Duration::from_millis(1200);
/// An account that hasn't picked a command up by now isn't going to.
const PICKUP_TIMEOUT: Duration = Duration::from_secs(20);
/// Larp gives up on a single use after three minutes.
const RUN_TIMEOUT: Duration = Duration::from_secs(200);
const KEEP_FINISHED: Duration = Duration::from_secs(60);

impl Bridge {
    pub fn start() -> Self {
        let bridge = Self::new();
        let worker = bridge.clone();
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
            worker.lock().port = port;
            eprintln!("BGSI local bridge listening on 127.0.0.1:{port}");
            for request in server.incoming_requests() {
                // Each request on its own thread: command requests are held open
                // and must not hold up heartbeats.
                let bridge = worker.clone();
                let spawned = thread::Builder::new().name("bgsi-request".into())
                    .spawn(move || { let _ = bridge.handle(request, port); });
                if let Err(error) = spawned { eprintln!("BGSI bridge could not start a request thread: {error}"); }
            }
        }).expect("BGSI bridge thread");
        bridge
    }

    fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(State {
                players: HashMap::new(), rates: HashMap::new(), last_seen: None, commands: VecDeque::new(),
                targeted: HashMap::new(), jobs: BTreeMap::new(), next_id: 1, last_result: None, port: 0,
            })),
            wake: Arc::new(Condvar::new()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> { self.inner.lock().unwrap_or_else(|e| e.into_inner()) }

    fn handle(&self, mut request: Request, port: u16) -> std::io::Result<()> {
        let method = request.method().clone();
        let url = request.url().to_owned();
        let (path, query) = url.split_once('?').unwrap_or((&url, ""));
        let response = match (method, path) {
            (Method::Get, "/v1/health") => ok(json!({"ok":true,"relay":true,"protocol":2,"port":port,"commands":true})),
            (Method::Get, "/v1/commands") => {
                let user = param(query, "user").unwrap_or_default();
                let wait = param(query, "wait").and_then(|w| w.parse::<f64>().ok()).filter(|w| w.is_finite() && *w >= 0.0)
                    .map_or(Duration::ZERO, |w| Duration::from_secs_f64(w).min(MAX_HOLD));
                ok(json!({"ok":true,"commands":self.take_commands(user, wait)}))
            }
            (Method::Post, "/v1/heartbeat") => match read_json(&mut request) {
                Some(payload) => ok(self.heartbeat(&payload)),
                None => bad_request(),
            },
            (Method::Post, "/v1/result") => match read_json(&mut request) {
                Some(result) => { self.result(&result); ok(json!({"ok":true})) }
                None => bad_request(),
            },
            _ => Response::from_string("{\"ok\":false,\"error\":\"not found\"}").with_status_code(404).with_header(json_header()),
        };
        request.respond(response)
    }

    fn heartbeat(&self, payload: &Value) -> Value {
        // Parsed before taking the lock: an inventory can be a few thousand pets.
        let mut player = Player::from_heartbeat(payload);
        let mut guard = self.lock();
        let now = Instant::now();
        if let Some((old, _)) = guard.players.get(&player.key) {
            if player.inventory.is_none() { player.inventory = old.inventory.clone(); }
            if player.items.is_none() { player.items = old.items.clone(); }
        }
        if let Some(rate) = player.hatch_rate {
            let samples = guard.rates.entry(player.key.clone()).or_default();
            samples.push_back((now, rate));
            while samples.front().is_some_and(|(at, _)| now.duration_since(*at) > RATE_WINDOW) {
                samples.pop_front();
            }
            player.hatch_rate = Some(average(samples));
        }
        let key = player.key.clone();
        guard.players.insert(key.clone(), (player, now));
        guard.players.retain(|_, (_, seen)| now.duration_since(*seen) < FORGET_AFTER);
        let State { players, rates, .. } = &mut *guard;
        rates.retain(|key, _| players.contains_key(key));
        guard.last_seen = Some(now);
        for result in payload.get("commandResults").and_then(Value::as_array).into_iter().flatten() {
            guard.last_result = Some(result.to_string().chars().take(400).collect());
            let Some(id) = result.get("id").and_then(Value::as_u64) else { continue };
            let success = result.get("success").and_then(Value::as_bool).unwrap_or(false);
            let error = result.get("error").and_then(Value::as_str).map(str::to_owned);
            finish(&mut guard, id, success, None, error);
        }
        let mut commands: Vec<Value> = guard.commands.drain(..).collect();
        // Targeted commands go out the fast channel; anything it hasn't collected
        // shortly comes along here.
        let mut late = Vec::new();
        if let Some(queue) = guard.targeted.get_mut(&key) {
            while queue.front().is_some_and(|(at, _)| now.duration_since(*at) >= HEARTBEAT_FALLBACK) {
                if let Some((_, command)) = queue.pop_front() { late.push(command); }
            }
        }
        mark_sent(&mut guard, &late);
        commands.extend(late);
        expire(&mut guard);
        json!({"ok":true,"relay":true,"protocol":2,"heartbeatSeconds":0.25,"commands":commands})
    }

    /// Hands a client its commands, waiting up to `wait` for one to be queued.
    fn take_commands(&self, user: &str, wait: Duration) -> Vec<Value> {
        let deadline = Instant::now() + wait;
        let mut guard = self.lock();
        loop {
            if let Some(queue) = guard.targeted.get_mut(user).filter(|q| !q.is_empty()) {
                let commands: Vec<Value> = queue.drain(..).map(|(_, c)| c).collect();
                mark_sent(&mut guard, &commands);
                return commands;
            }
            let now = Instant::now();
            if now >= deadline { return Vec::new(); }
            guard = self.wake.wait_timeout(guard, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// A client reporting on a command: running, done or failed, often with
    /// fresh item counts.
    fn result(&self, result: &Value) {
        let user = text(result.get("userId"));
        let fresh = result.get("items").filter(|v| v.is_array()).map(|v| Arc::new(items::parse(v)));
        let mut guard = self.lock();
        if let (Some(fresh), Some((player, _))) = (fresh, guard.players.get_mut(&user)) {
            player.items = Some(fresh);
        }
        let Some(id) = result.get("id").and_then(Value::as_u64) else { return };
        let used = result.get("used").and_then(Value::as_f64).filter(|n| n.is_finite() && *n >= 0.0).map(|n| n as u64);
        let error = result.get("error").and_then(Value::as_str).map(str::to_owned);
        match result.get("status").and_then(Value::as_str) {
            Some("running") => {
                if let Some(job) = guard.jobs.get_mut(&id).filter(|j| j.status.active()) {
                    job.status = JobStatus::Running;
                    job.updated = Instant::now();
                }
            }
            Some("done") => finish(&mut guard, id, true, used, None),
            Some("failed") => finish(&mut guard, id, false, used, error),
            _ => {}
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut state = self.lock();
        expire(&mut state);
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
            jobs: state.jobs.values().cloned().collect(),
        }
    }

    pub fn queue_config(&self, config: Value) -> Result<u64, String> {
        if !config.is_object() { return Err("Config must be a JSON object".into()); }
        if config.as_object().map(|o| o.is_empty()).unwrap_or(true) { return Err("Config cannot be empty".into()); }
        let mut state = self.lock();
        if state.commands.len() >= 100 { return Err("Command queue is full".into()); }
        let id = next_id(&mut state);
        state.commands.push_back(json!({"id":id,"type":"apply-config","config":config}));
        Ok(id)
    }

    /// Asks one account to use `quantity` of an item. The account's held
    /// command request returns with it straight away.
    pub fn use_item(&self, player: &str, item: &Item, quantity: u64) -> Result<u64, String> {
        if !item.usable { return Err("This item can't be used from the dashboard".into()); }
        let quantity = quantity.clamp(1, item.amount.max(1));
        let mut state = self.lock();
        if !state.players.contains_key(player) { return Err("That account is offline".into()); }
        let queue_len = state.targeted.get(player).map_or(0, VecDeque::len);
        if queue_len >= 50 { return Err("Too many uses waiting for this account".into()); }
        let id = next_id(&mut state);
        let command = json!({
            "id": id, "type": "use-item", "itemKey": item.key, "itemType": item.kind, "itemName": item.raw_name,
            "level": item.level, "tier": item.tier, "quantity": quantity,
        });
        let now = Instant::now();
        state.targeted.entry(player.to_owned()).or_default().push_back((now, command));
        state.jobs.insert(id, Job {
            id, player: player.to_owned(), item: item.key.clone(), quantity,
            status: JobStatus::Queued, used: None, error: None, created: now, updated: now,
        });
        drop(state);
        self.wake.notify_all();
        Ok(id)
    }
}

fn next_id(state: &mut State) -> u64 {
    let id = state.next_id;
    state.next_id = state.next_id.saturating_add(1);
    id
}

fn mark_sent(state: &mut State, commands: &[Value]) {
    let now = Instant::now();
    for id in commands.iter().filter_map(|c| c.get("id").and_then(Value::as_u64)) {
        if let Some(job) = state.jobs.get_mut(&id).filter(|j| j.status == JobStatus::Queued) {
            job.status = JobStatus::Sent;
            job.updated = now;
        }
    }
}

fn finish(state: &mut State, id: u64, success: bool, used: Option<u64>, error: Option<String>) {
    if let Some(job) = state.jobs.get_mut(&id).filter(|j| j.status.active()) {
        job.status = if success { JobStatus::Done } else { JobStatus::Failed };
        job.used = used.or(success.then_some(job.quantity));
        job.error = error.map(|e| e.chars().take(200).collect());
        job.updated = Instant::now();
    }
}

/// Gives up on uses nobody answered and forgets old finished ones.
fn expire(state: &mut State) {
    let now = Instant::now();
    let mut abandoned = Vec::new();
    for job in state.jobs.values_mut() {
        let waited = now.duration_since(job.updated);
        let reason = match job.status {
            JobStatus::Queued if waited > PICKUP_TIMEOUT => Some("The account didn't pick it up. Is larp up to date?"),
            JobStatus::Sent | JobStatus::Running if waited > RUN_TIMEOUT => Some("The account stopped answering"),
            _ => None,
        };
        if let Some(reason) = reason {
            job.status = JobStatus::Failed;
            job.error = Some(reason.into());
            job.updated = now;
            abandoned.push((job.player.clone(), job.id));
        }
    }
    for (player, id) in abandoned {
        if let Some(queue) = state.targeted.get_mut(&player) {
            queue.retain(|(_, c)| c.get("id").and_then(Value::as_u64) != Some(id));
        }
    }
    state.jobs.retain(|_, job| job.status.active() || now.duration_since(job.updated) < KEEP_FINISHED);
    state.targeted.retain(|_, queue| !queue.is_empty());
}

fn param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query.split('&').filter_map(|pair| pair.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v)
}

fn read_json(request: &mut Request) -> Option<Value> {
    let mut body = String::new();
    request.as_reader().take(800_001).read_to_string(&mut body).ok().filter(|_| body.len() <= 800_000)?;
    serde_json::from_str::<Value>(&body).ok().filter(Value::is_object)
}

fn ok(value: Value) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(value.to_string()).with_header(json_header())
}

fn bad_request() -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string("{\"ok\":false,\"error\":\"invalid JSON payload\"}").with_status_code(400).with_header(json_header())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn potion() -> Item {
        items::parse(&json!([{"key": "Potion|Lucky|1|", "type": "Potion", "rawName": "Lucky", "level": 1, "amount": 10, "usable": true}]))
            .remove(0)
    }

    fn online(bridge: &Bridge, id: &str) {
        bridge.heartbeat(&json!({"userId": id, "username": format!("user{id}")}));
    }

    #[test]
    fn held_request_returns_the_moment_an_item_is_used() {
        let bridge = Bridge::new();
        online(&bridge, "42");
        let waiter = bridge.clone();
        let started = Instant::now();
        let poll = thread::spawn(move || waiter.take_commands("42", Duration::from_secs(5)));
        thread::sleep(Duration::from_millis(100));
        let id = bridge.use_item("42", &potion(), 3).unwrap();
        let commands = poll.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(1), "held request wasn't woken");
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0]["id"], id);
        assert_eq!(commands[0]["itemName"], "Lucky");
        assert_eq!(commands[0]["quantity"], 3);
        assert_eq!(bridge.snapshot().jobs[0].status, JobStatus::Sent);
    }

    #[test]
    fn commands_only_reach_their_own_account() {
        let bridge = Bridge::new();
        online(&bridge, "1");
        online(&bridge, "2");
        bridge.use_item("2", &potion(), 1).unwrap();
        assert!(bridge.take_commands("1", Duration::ZERO).is_empty());
        let reply = bridge.heartbeat(&json!({"userId": "1"}));
        assert_eq!(reply["commands"].as_array().unwrap().len(), 0);
        assert_eq!(bridge.take_commands("2", Duration::ZERO).len(), 1);
    }

    #[test]
    fn uncollected_commands_fall_back_to_the_heartbeat() {
        let bridge = Bridge::new();
        online(&bridge, "7");
        bridge.use_item("7", &potion(), 1).unwrap();
        assert_eq!(bridge.heartbeat(&json!({"userId": "7"}))["commands"].as_array().unwrap().len(), 0);
        bridge.lock().targeted.get_mut("7").unwrap()[0].0 -= HEARTBEAT_FALLBACK;
        assert_eq!(bridge.heartbeat(&json!({"userId": "7"}))["commands"].as_array().unwrap().len(), 1);
        assert!(bridge.take_commands("7", Duration::ZERO).is_empty());
    }

    #[test]
    fn results_update_the_job_and_the_item_counts() {
        let bridge = Bridge::new();
        online(&bridge, "9");
        let id = bridge.use_item("9", &potion(), 4).unwrap();
        bridge.take_commands("9", Duration::ZERO);
        bridge.result(&json!({"userId": "9", "id": id, "status": "running"}));
        assert_eq!(bridge.snapshot().jobs[0].status, JobStatus::Running);
        bridge.result(&json!({"userId": "9", "id": id, "status": "done", "used": 4,
            "items": [{"key": "Potion|Lucky|1|", "type": "Potion", "rawName": "Lucky", "amount": 6, "usable": true}]}));
        let snap = bridge.snapshot();
        assert_eq!((snap.jobs[0].status, snap.jobs[0].used), (JobStatus::Done, Some(4)));
        assert_eq!(snap.players[0].items.as_ref().unwrap()[0].amount, 6);
        // Items survive heartbeats that don't carry them.
        online(&bridge, "9");
        assert_eq!(bridge.snapshot().players[0].items.as_ref().unwrap()[0].amount, 6);
        // A late heartbeat result doesn't overwrite the outcome.
        bridge.heartbeat(&json!({"userId": "9", "commandResults": [{"id": id, "success": false, "error": "x"}]}));
        assert_eq!(bridge.snapshot().jobs[0].status, JobStatus::Done);
    }

    #[test]
    fn failures_and_refusals() {
        let bridge = Bridge::new();
        assert!(bridge.use_item("5", &potion(), 1).is_err(), "offline account");
        online(&bridge, "5");
        let mut trophy = potion();
        trophy.usable = false;
        assert!(bridge.use_item("5", &trophy, 1).is_err());
        let id = bridge.use_item("5", &potion(), 99).unwrap();
        assert_eq!(bridge.take_commands("5", Duration::ZERO)[0]["quantity"], 10, "capped at the amount owned");
        bridge.result(&json!({"userId": "5", "id": id, "status": "failed", "error": "Safe Mode is enabled"}));
        let job = &bridge.snapshot().jobs[0];
        assert_eq!((job.status, job.error.as_deref()), (JobStatus::Failed, Some("Safe Mode is enabled")));
    }

    #[test]
    fn unanswered_uses_expire() {
        let bridge = Bridge::new();
        online(&bridge, "3");
        bridge.use_item("3", &potion(), 1).unwrap();
        for job in bridge.lock().jobs.values_mut() { job.updated -= PICKUP_TIMEOUT + Duration::from_secs(1); }
        let snap = bridge.snapshot();
        assert_eq!(snap.jobs[0].status, JobStatus::Failed);
        assert!(bridge.take_commands("3", Duration::ZERO).is_empty());
    }

    #[test]
    fn reads_query_parameters() {
        assert_eq!(param("user=42&wait=8", "wait"), Some("8"));
        assert_eq!(param("user=42", "wait"), None);
    }
}
