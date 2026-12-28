use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::{
    sync::{broadcast, mpsc, watch, Notify},
    time::{sleep, sleep_until, timeout, Instant},
};
use tokio_tungstenite::{connect_async, tungstenite::Message as Ws};

use crate::{
    crypto::Crypto,
    http::{encode, socket_error, Http},
    media::*,
    model::Track,
    Error, Permission, Result,
};

#[derive(Debug, Clone)]
pub struct Caller {
    /// Same id as [`User::id`](crate::User::id).
    pub id: String,
    pub bot: bool,
    pub muted: bool,
    pub deafened: bool,
    /// Where they stand in the room, once they have moved.
    pub position: Option<(f64, f64)>,
    pub sharing_screen: bool,
    pub camera_on: bool,
    slot: u8,
    account: i64,
}

/// Places a room can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    Chillquarters,
    ChillquartersNight,
    ExecutiveDecisions,
}
impl Scene {
    fn id(self) -> &'static str {
        match self {
            Scene::Chillquarters => "chill",
            Scene::ChillquartersNight => "chillnight",
            Scene::ExecutiveDecisions => "exec",
        }
    }
    fn of(id: &str) -> Scene {
        match id {
            "chillnight" => Scene::ChillquartersNight,
            "exec" => Scene::ExecutiveDecisions,
            _ => Scene::Chillquarters,
        }
    }
    /// Where the seats of this place are.
    pub fn seats(self) -> [(f64, f64); 8] {
        match self {
            Scene::Chillquarters => [(855.0, 345.0), (1017.0, 332.0), (1155.0, 320.0), (733.0, 520.0), (1252.0, 518.0), (845.0, 660.0), (1012.0, 712.0), (1157.0, 645.0)],
            Scene::ChillquartersNight => [(741.0, 308.0), (934.0, 294.0), (1098.0, 278.0), (596.0, 515.0), (1213.0, 512.0), (730.0, 682.0), (927.0, 745.0), (1097.0, 665.0)],
            Scene::ExecutiveDecisions => [(837.0, 345.0), (982.0, 332.0), (1153.0, 340.0), (712.0, 500.0), (1245.0, 488.0), (845.0, 668.0), (985.0, 683.0), (1178.0, 643.0)],
        }
    }
}

/// What the bot goes around in the room. Everything by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Collisions {
    /// The table, the plants and the other objects.
    pub furniture: bool,
    pub seats: bool,
    pub people: bool,
}
impl Collisions {
    pub const ALL: Collisions = Collisions { furniture: true, seats: true, people: true };
    /// The bot goes through everything.
    pub const NONE: Collisions = Collisions { furniture: false, seats: false, people: false };
}
impl Default for Collisions {
    fn default() -> Self {
        Self::ALL
    }
}

/// Source of a sound played live by a bot.
const LIVE: &str = "live";
/// Volume of the speaker when nothing was playing: low enough to keep talking.
const START_VOLUME: f64 = 0.1;

/// What the speaker of the room is playing.
#[derive(Debug, Clone, PartialEq)]
pub struct Speaker {
    pub name: String,
    pub playing: bool,
    pub looping: bool,
    /// Seconds.
    pub position: f64,
    /// From 0 to 1.
    pub volume: f64,
    source: String,
    id: String,
    at: Option<Instant>,
}
impl Speaker {
    fn read(m: &Value) -> Option<Speaker> {
        let t = m.get("track")?;
        Some(Speaker {
            name: t["name"].as_str()?.into(),
            playing: m["playing"] == true,
            looping: m["loop"] == true,
            position: m["pos"].as_f64().unwrap_or(0.0) + if m["playing"] == true { (m["now"].as_f64().unwrap_or(0.0) - m["at"].as_f64().unwrap_or(0.0)).max(0.0) / 1000.0 } else { 0.0 },
            volume: m["vol"].as_f64().unwrap_or(START_VOLUME),
            source: t["src"].as_str()?.into(),
            id: t["id"].as_str().unwrap_or("").into(),
            at: Some(Instant::now()),
        })
    }
    fn now(&self) -> f64 {
        self.position + self.at.filter(|_| self.playing).map_or(0.0, |a| a.elapsed().as_secs_f64())
    }
    fn json(&self) -> Value {
        json!({ "track": { "src": self.source, "name": self.name, "id": self.id }, "playing": self.playing, "loop": self.looping, "pos": self.now(), "vol": self.volume })
    }
}

/// Tracks offered by Nookup in every room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinTrack {
    Overdrive,
    BlueHour,
}

/// What happens in the call. See [`Call::events`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum CallEvent {
    Joined(Caller),
    Left(Caller),
    /// Muted, deafened, moved, or started or stopped sharing.
    Changed(Caller),
    SceneChanged(Scene),
    SpeakerChanged(Option<Speaker>),
    /// During [`Call::speaker_live`], the room chief pressed next (`forward`) or previous. The bot chooses what to play.
    SpeakerSkipped { forward: bool },
    /// The room chief allowed the bot to manage the room (`true`), refused, or no longer does.
    ManagerChanged(bool),
    Closed,
}

/// Something said in the call: 48,000 samples per second, one channel.
#[derive(Debug, Clone)]
pub struct Voice {
    pub from: Caller,
    pub samples: Vec<i16>,
}

/// A picture, or a piece of sound, from someone's shared screen.
#[derive(Debug, Clone)]
pub enum ScreenFrame {
    /// `h264` is `false` for VP8. Decoding must start on a `key` picture.
    Picture { h264: bool, key: bool, data: Vec<u8> },
    Sound(Vec<i16>),
}

/// Full volume up to 200, then it fades out until 900.
fn loudness_at(distance: f64) -> f64 {
    (1.0 - (distance - 200.0) / 700.0).clamp(0.0, 1.0).powi(2)
}

struct State {
    slot: u8,
    callers: HashMap<u8, Caller>,
    chief: i64,
    managers: Vec<i64>,
    /// The room chief said no since the bot joined.
    refused: bool,
    listen: bool,
    seated: bool,
    scene: Scene,
    speaker: Option<Speaker>,
    crypto: Crypto,
    /// With `true`, only hears the people nearby.
    voices: Vec<(mpsc::Sender<Voice>, bool)>,
    /// Chosen by the room chief. By default, from 5 people.
    proximity: Option<bool>,
    screens: HashMap<u8, (mpsc::Sender<ScreenFrame>, bool)>,
    walks: HashMap<u32, tokio::sync::oneshot::Sender<()>>,
}
impl State {
    fn me(&self) -> i64 {
        self.callers.get(&self.slot).map_or(0, |c| c.account)
    }
    fn proximity(&self) -> bool {
        self.proximity.unwrap_or(self.callers.len() >= 5)
    }
    /// How loud a person is for the bot: the same rule as between people.
    fn loudness(&self, from: &Caller) -> f64 {
        let me = self.callers.get(&self.slot).and_then(|c| c.position);
        match (me, from.position) {
            (Some(a), Some(b)) if self.proximity() => loudness_at((a.0 - b.0).hypot(a.1 - b.1)),
            _ => 1.0,
        }
    }
}

struct Shared {
    http: Http,
    group: String,
    state: Mutex<State>,
    out: mpsc::Sender<Ws>,
    video: tokio::sync::Mutex<Option<mpsc::Sender<Ws>>>,
    events: broadcast::Sender<CallEvent>,
    closed: watch::Sender<bool>,
    playing: Mutex<Option<Playback>>,
    sharing: Mutex<Option<ScreenShare>>,
}

/// A call the bot has joined. Clones share the same call.
#[derive(Clone)]
pub struct Call(Arc<Shared>);

fn caller(p: &Value) -> Option<Caller> {
    let xy = |v: &Value| Some((v.get(0)?.as_f64()?, v.get(1)?.as_f64()?));
    Some(Caller {
        id: p["uid"].as_str().unwrap_or("").into(),
        bot: p["bot"] == true,
        muted: p["muted"] == true,
        deafened: p["deaf"] == true,
        position: xy(&p["pos"]),
        sharing_screen: p["streams"]["screen"].is_object(),
        camera_on: p["streams"]["cam"].is_object(),
        slot: u8::try_from(p["slot"].as_u64()?).ok()?,
        account: p["id"].as_i64()?,
    })
}

/// How the bot comes into a call.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Entry {
    Normal,
    Deafened,
    /// For the speaker only, without a place in the room.
    Speaker,
}

impl Entry {
    fn query(self) -> &'static str {
        match self {
            Entry::Normal => "",
            Entry::Deafened => "&deaf=1",
            Entry::Speaker => "&speaker=1",
        }
    }
}

impl Call {
    pub(crate) async fn join(http: Http, group: String, entry: Entry) -> Result<Call> {
        http.need(Permission::JoinCalls)?;
        if entry == Entry::Speaker {
            http.need(Permission::ManageRooms)?;
        }
        let (ws, _) = timeout(Duration::from_secs(20), connect_async(http.socket(&format!("/call?g={}{}", encode(&group), entry.query()))?)).await.map_err(|_| Error::Network("the call did not answer".into()))?.map_err(socket_error)?;
        let (mut tx, mut rx) = ws.split();
        let hello = loop {
            match timeout(Duration::from_secs(15), rx.next()).await {
                Ok(Some(Ok(Ws::Text(t)))) => {
                    let v: Value = serde_json::from_str(&t)?;
                    if v["t"] == "hello" {
                        break v;
                    }
                }
                Ok(Some(Ok(Ws::Ping(_)))) => {}
                _ => return Err(Error::CallClosed),
            }
        };
        let slot = hello["slot"].as_u64().and_then(|s| u8::try_from(s).ok()).ok_or(Error::CallClosed)?;
        let callers: HashMap<u8, Caller> = hello["peers"].as_array().into_iter().flatten().filter_map(caller).map(|c| (c.slot, c)).collect();
        let (out, mut to_send) = mpsc::channel::<Ws>(512);
        let call = Call(Arc::new(Shared {
            http,
            group,
            state: Mutex::new(State {
                slot,
                callers,
                chief: hello["chief"].as_i64().unwrap_or(0),
                managers: hello["managers"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect(),
                refused: false,
                listen: hello["listen"] == true,
                seated: entry != Entry::Speaker,
                scene: Scene::of(hello["scene"].as_str().unwrap_or("")),
                speaker: Speaker::read(&hello["music"]),
                crypto: Crypto::new(slot),
                voices: Vec::new(),
                proximity: hello["prox"].as_bool(),
                screens: HashMap::new(), walks: HashMap::new(),
            }),
            out,
            video: Default::default(),
            events: broadcast::channel(256).0,
            closed: watch::channel(false).0,
            playing: Default::default(),
            sharing: Default::default(),
        }));
        let keys: Vec<Value> = {
            let s = call.state();
            s.callers.keys().filter(|k| **k != slot).map(|k| s.crypto.announce(*k)).collect()
        };
        for k in keys {
            call.say(k)?;
        }
        // Someone without a place is not shown in the room.
        if entry != Entry::Speaker {
            call.sit()?;
        }
        tokio::spawn(async move {
            while let Some(m) = to_send.recv().await {
                let bye = matches!(m, Ws::Close(_));
                if tx.send(m).await.is_err() || bye {
                    break;
                }
            }
        });
        let c = call.clone();
        tokio::spawn(async move {
            let mut ears = HashMap::new();
            // The server pings every 25 seconds: a longer silence means the line is cut.
            while let Ok(Some(Ok(m))) = timeout(Duration::from_secs(70), rx.next()).await {
                match m {
                    Ws::Text(t) => {
                        if let Ok(v) = serde_json::from_str(&t) {
                            c.read(&v, &mut ears);
                        }
                    }
                    Ws::Binary(b) => c.hear(&b, &mut ears),
                    Ws::Close(_) => break,
                    _ => {}
                }
            }
            c.end();
        });
        Ok(call)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn say(&self, v: Value) -> Result {
        if self.is_closed() {
            return Err(Error::CallClosed);
        }
        self.0.out.try_send(Ws::text(v.to_string())).map_err(|_| Error::CallClosed)
    }
    fn end(&self) {
        if self.0.closed.send_replace(true) {
            return;
        }
        if let Some(p) = self.0.playing.lock().unwrap_or_else(|e| e.into_inner()).take() {
            p.stop();
        }
        if let Some(p) = self.0.sharing.lock().unwrap_or_else(|e| e.into_inner()).take() {
            p.stop();
        }
        {
            let mut s = self.state();
            s.voices.clear();
            s.screens.clear();
        }
        let _ = self.0.events.send(CallEvent::Closed);
    }

    fn read(&self, m: &Value, ears: &mut HashMap<u8, Decoder>) {
        let mut s = self.state();
        let slot = m["slot"].as_u64().and_then(|x| u8::try_from(x).ok());
        let mut answers = Vec::new();
        let mut events = Vec::new();
        let mut seat = false;
        match m["t"].as_str().unwrap_or("") {
            "join" => {
                if let Some(c) = caller(&m["peer"]) {
                    s.crypto.forget(c.slot);
                    answers.push(s.crypto.announce(c.slot));
                    ears.remove(&c.slot);
                    s.callers.insert(c.slot, c.clone());
                    events.push(CallEvent::Joined(c));
                }
            }
            "leave" => {
                if let Some(slot) = slot {
                    answers = s.crypto.left(slot);
                    ears.remove(&slot);
                    s.screens.remove(&slot);
                    events.extend(s.callers.remove(&slot).map(CallEvent::Left));
                }
            }
            "e2ee" => answers.extend(s.crypto.receive(m)),
            "chief" => s.chief = m["id"].as_i64().unwrap_or(0),
            "managers" => {
                let me = s.me();
                let before = s.managers.contains(&me);
                s.managers = m["ids"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
                let now = s.managers.contains(&me);
                s.refused = before && !now;
                if now != before {
                    events.push(CallEvent::ManagerChanged(now));
                }
            }
            "skip" => events.push(CallEvent::SpeakerSkipped { forward: m["forward"].as_bool() == Some(true) }),
            "manager_refused" => {
                s.refused = true;
                events.push(CallEvent::ManagerChanged(false));
            }
            "walked" => {
                if let Some(done) = m["id"].as_u64().and_then(|id| s.walks.remove(&(id as u32))) {
                    let _ = done.send(());
                }
            }
            "scene" => {
                s.scene = Scene::of(m["id"].as_str().unwrap_or(""));
                // Everyone starts again from a seat of the new place.
                s.callers.values_mut().for_each(|c| c.position = None);
                seat = s.seated;
                events.push(CallEvent::SceneChanged(s.scene));
            }
            "prox" => s.proximity = m["v"].as_bool(),
            "music" => {
                s.speaker = Speaker::read(&m["m"]);
                events.push(CallEvent::SpeakerChanged(s.speaker.clone()));
            }
            t @ ("pos" | "flags" | "stream") => {
                let mut stopped = None;
                let mine = slot == Some(s.slot);
                if let Some(c) = slot.and_then(|x| s.callers.get_mut(&x)) {
                    match t {
                        "pos" => c.position = m["x"].as_f64().zip(m["y"].as_f64()),
                        "flags" => (c.muted, c.deafened) = (m["muted"] == true, m["deaf"] == true),
                        _ if m["kind"] == "screen" => {
                            c.sharing_screen = m["on"] == true;
                            stopped = (!c.sharing_screen).then_some(c.slot);
                        }
                        _ => c.camera_on = m["on"] == true,
                    }
                    // The bot's own steps are not news.
                    if !(mine && t == "pos") {
                        events.push(CallEvent::Changed(c.clone()));
                    }
                }
                if let Some(x) = stopped {
                    s.screens.remove(&x);
                } else if let (Some((_, h264)), "stream", true) = (slot.and_then(|x| s.screens.get_mut(&x)), t, m["kind"] == "screen") {
                    *h264 = m["codec"] == "avc";
                }
            }
            _ => {}
        }
        drop(s);
        for a in answers {
            let _ = self.say(a);
        }
        if seat {
            let _ = self.sit();
        }
        for e in events {
            let _ = self.0.events.send(e);
        }
    }

    fn hear(&self, frame: &[u8], ears: &mut HashMap<u8, Decoder>) {
        let mut s = self.state();
        s.voices.retain(|v| !v.0.is_closed());
        if s.voices.is_empty() || frame.is_empty() {
            return;
        }
        let (Some(from), Some(packet)) = (s.callers.get(&frame[0]).cloned(), s.crypto.open(frame, 1)) else { return };
        if !ears.contains_key(&frame[0]) {
            let Some(d) = Decoder::new() else { return };
            ears.insert(frame[0], d);
        }
        let Some(samples) = ears.get_mut(&frame[0]).and_then(|d| d.decode(&packet)) else { return };
        let loud = s.loudness(&from);
        for (v, nearby) in &s.voices {
            let samples = match loud {
                l if !nearby || l >= 1.0 => samples.clone(),
                l if l <= 0.0 => continue,
                l => samples.iter().map(|x| (f64::from(*x) * l) as i16).collect(),
            };
            // A bot that is too slow loses sound rather than memory.
            let _ = v.try_send(Voice { from: from.clone(), samples });
        }
    }

    pub fn group_id(&self) -> &str {
        &self.0.group
    }
    /// Everyone in the call, the bot included.
    pub fn callers(&self) -> Vec<Caller> {
        self.state().callers.values().cloned().collect()
    }
    pub fn caller(&self, user_id: &str) -> Option<Caller> {
        self.state().callers.values().find(|c| c.id == user_id).cloned()
    }
    /// What happens in the call from now on.
    pub fn events(&self) -> broadcast::Receiver<CallEvent> {
        self.0.events.subscribe()
    }
    pub fn is_closed(&self) -> bool {
        *self.0.closed.borrow()
    }
    /// Waits for the end of the call. A bot left alone is removed after 30 seconds.
    pub async fn closed(&self) {
        let _ = self.0.closed.subscribe().wait_for(|c| *c).await;
    }
    pub async fn leave(&self) {
        let _ = self.0.out.send(Ws::Close(None)).await;
        self.end();
    }
    /// Turns the microphone of the bot off or on. What it plays is not heard while it is off.
    pub fn set_muted(&self, muted: bool) -> Result {
        self.flags(Some(muted), None)
    }
    /// Turns the headset of the bot off or on. While it is off, the bot receives no voice, no screen and no camera, and it can still speak.
    ///
    /// Everyone in the call is told when a bot that can listen turns it on. Without [`Permission::ListenToCalls`], it stays off.
    /// To come in with the headset off, see [`GroupRef::join_call_deafened`](crate::GroupRef::join_call_deafened).
    pub fn set_deafened(&self, deafened: bool) -> Result {
        if !deafened {
            self.0.http.need(Permission::ListenToCalls)?;
            if !self.state().listen {
                return Err(Error::MissingPermission(Permission::ListenToCalls));
            }
        }
        self.flags(None, Some(deafened))
    }
    pub fn is_muted(&self) -> bool {
        let s = self.state();
        s.callers.get(&s.slot).is_some_and(|c| c.muted)
    }
    pub fn is_deafened(&self) -> bool {
        let s = self.state();
        s.callers.get(&s.slot).is_some_and(|c| c.deafened)
    }
    fn flags(&self, muted: Option<bool>, deafened: Option<bool>) -> Result {
        let m = {
            let mut s = self.state();
            let slot = s.slot;
            let Some(c) = s.callers.get_mut(&slot) else { return Err(Error::CallClosed) };
            let (muted, deafened) = (muted.unwrap_or(c.muted), deafened.unwrap_or(c.deafened));
            if (muted, deafened) == (c.muted, c.deafened) {
                return Ok(());
            }
            // Nookup does not send the bot its own changes back.
            (c.muted, c.deafened) = (muted, deafened);
            json!({ "t": "flags", "muted": muted, "deaf": deafened })
        };
        self.say(m)
    }

    /// Plays a sound in the call: a file, a link or samples. It replaces the one already playing.
    ///
    /// The sound continues on its own. Keep the [`Playback`] to pause it, change its volume or wait for its end.
    pub async fn play(&self, audio: impl Into<Audio>) -> Result<Playback> {
        if self.is_closed() {
            return Err(Error::CallClosed);
        }
        let mut pcm = Pcm::open(audio.into())?;
        let mut next = pcm.next().await?;
        let p = Playback(Arc::new(Control { paused: AtomicBool::new(false), volume: AtomicU32::new(1f32.to_bits()), wake: Notify::new(), done: watch::channel(false).0 }));
        if let Some(old) = self.0.playing.lock().unwrap_or_else(|e| e.into_inner()).replace(p.clone()) {
            old.stop();
        }
        let mut encoder = Encoder::new(64_000)?;
        let (call, control) = (self.clone(), p.clone());
        tokio::spawn(async move {
            let mut due = Instant::now();
            while let Some(mut f) = next {
                if control.is_done() || call.is_closed() {
                    break;
                }
                if control.0.paused.load(Ordering::Relaxed) {
                    let _ = timeout(Duration::from_millis(500), control.0.wake.notified()).await;
                    (due, next) = (Instant::now(), Some(f));
                    continue;
                }
                let volume = f32::from_bits(control.0.volume.load(Ordering::Relaxed));
                if volume != 1.0 {
                    f.iter_mut().for_each(|s| *s = (*s as f32 * volume).clamp(-32768.0, 32767.0) as i16);
                }
                let packet = encoder.encode(&f);
                sleep_until(due).await;
                call.send_sound(level(&f), &packet);
                due += Duration::from_millis(20);
                // After a cut in the source, start again from now instead of sending everything at once.
                if due + Duration::from_millis(200) < Instant::now() {
                    due = Instant::now();
                }
                next = tokio::select! {
                    n = pcm.next() => n.ok().flatten(),
                    _ = control.finished() => None,
                };
            }
            control.stop();
        });
        Ok(p)
    }
    fn send_sound(&self, level: u8, packet: &[u8]) {
        if packet.is_empty() {
            return;
        }
        let sealed = self.state().crypto.seal(&[level], packet);
        let _ = self.0.out.try_send(Ws::binary(sealed));
    }

    /// Hears what people say. Needs [`Permission::ListenToCalls`], for bots verified by Nookup only.
    /// Everyone is heard at full volume, wherever they are in the room.
    pub fn listen(&self) -> Result<mpsc::Receiver<Voice>> {
        self.voices(false)
    }
    /// Hears what people say as someone in the room would: with the proximity chat on, voices fade with the distance to the bot,
    /// and people too far away are not heard. Move the bot to hear them. Needs [`Permission::ListenToCalls`].
    pub fn listen_nearby(&self) -> Result<mpsc::Receiver<Voice>> {
        self.voices(true)
    }
    /// The proximity chat is on: by the choice of the room chief, or else from 5 people in the call.
    pub fn proximity(&self) -> bool {
        self.state().proximity()
    }
    fn voices(&self, nearby: bool) -> Result<mpsc::Receiver<Voice>> {
        self.0.http.need(Permission::ListenToCalls)?;
        let mut s = self.state();
        if !s.listen {
            return Err(Error::MissingPermission(Permission::ListenToCalls));
        }
        let (tx, rx) = mpsc::channel(256);
        s.voices.push((tx, nearby));
        Ok(rx)
    }

    async fn video_line(&self) -> Result<mpsc::Sender<Ws>> {
        let mut line = self.0.video.lock().await;
        if let Some(l) = line.as_ref().filter(|l| !l.is_closed()) {
            return Ok(l.clone());
        }
        let (ws, _) = connect_async(self.0.http.socket(&format!("/call?g={}&v=1", encode(&self.0.group)))?).await.map_err(socket_error)?;
        let (mut tx, mut rx) = ws.split();
        let (out, mut to_send) = mpsc::channel::<Ws>(120);
        let call = self.clone();
        tokio::spawn(async move {
            while let Some(m) = to_send.recv().await {
                if tx.send(m).await.is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            let mut closed = call.0.closed.subscribe();
            let mut ears: HashMap<u8, Decoder> = HashMap::new();
            loop {
                let m = tokio::select! {
                    m = rx.next() => m,
                    _ = closed.changed() => None,
                };
                match m {
                    Some(Ok(Ws::Binary(b))) => call.see(&b, &mut ears),
                    Some(Ok(Ws::Close(_))) | Some(Err(_)) | None => break,
                    _ => {}
                }
            }
            // Without its sender, the other half stops too and the line closes.
            call.0.video.lock().await.take();
        });
        *line = Some(out.clone());
        Ok(out)
    }
    fn see(&self, frame: &[u8], ears: &mut HashMap<u8, Decoder>) {
        if frame.len() < 4 || frame[1] == 1 {
            return;
        }
        let s = self.state();
        let Some((to, h264)) = s.screens.get(&frame[0]) else { return };
        let Some(data) = s.crypto.open(frame, 2) else { return };
        let out = if frame[1] == 2 {
            if !ears.contains_key(&frame[0]) {
                let Some(d) = Decoder::new() else { return };
                ears.insert(frame[0], d);
            }
            ears.get_mut(&frame[0]).and_then(|d| d.decode(&data)).map(ScreenFrame::Sound)
        } else {
            Some(ScreenFrame::Picture { h264: *h264, key: frame[2] == 1, data })
        };
        if let Some(f) = out {
            let _ = to.try_send(f);
        }
    }

    /// Shares a screen in the call: a video, a link, the screen of the machine or pictures drawn by the bot.
    /// Needs [`Permission::ShareScreen`].
    pub async fn share_screen(&self, video: impl Into<Video>) -> Result<ScreenShare> {
        self.0.http.need(Permission::ShareScreen)?;
        if self.is_closed() {
            return Err(Error::CallClosed);
        }
        let video: Video = video.into();
        let (w, h, sound) = (video.width, video.height, video.sound());
        let mut pictures = Vp8::open(video).await?;
        let line = self.video_line().await?;
        let share = ScreenShare(Arc::new(watch::channel(false).0));
        if let Some(old) = self.0.sharing.lock().unwrap_or_else(|e| e.into_inner()).replace(share.clone()) {
            old.stop();
        }
        self.say(json!({ "t": "stream", "kind": "screen", "on": true, "w": w, "h": h, "codec": "vp8" }))?;
        let start = Instant::now() + Duration::from_millis(100);
        if let Some(mut pcm) = sound.and_then(|a| Pcm::open(a).ok()) {
            let (call, share, line) = (self.clone(), share.clone(), line.clone());
            tokio::spawn(async move {
                let Ok(mut encoder) = Encoder::new(96_000) else { return };
                let mut due = start;
                // A video without sound ends here at once.
                while let Ok(Some(f)) = pcm.next().await {
                    sleep_until(due).await;
                    if share.is_done() || call.is_closed() {
                        break;
                    }
                    let sealed = call.state().crypto.seal(&[2, 0], &encoder.encode(&f));
                    let _ = line.try_send(Ws::binary(sealed));
                    due += Duration::from_millis(20);
                }
            });
        }
        let (call, handle) = (self.clone(), share.clone());
        tokio::spawn(async move {
            let (mut lost, mut first) = (false, None);
            loop {
                let p = tokio::select! {
                    p = pictures.next() => p,
                    _ = handle.finished() => None,
                };
                let Some(p) = p else { break };
                let zero = *first.get_or_insert(p.seconds);
                sleep_until(start + Duration::from_secs_f64((p.seconds - zero).max(0.0))).await;
                if handle.is_done() || call.is_closed() {
                    break;
                }
                // When the line is full, wait for the next full picture: the ones in between could not be shown.
                if lost && !p.key {
                    continue;
                }
                let sealed = call.state().crypto.seal(&[0, p.key as u8], &p.data);
                lost = line.try_send(Ws::binary(sealed)).is_err();
                if line.is_closed() {
                    break;
                }
            }
            pictures.stop().await;
            handle.stop();
            let last = {
                let mut s = call.0.sharing.lock().unwrap_or_else(|e| e.into_inner());
                let mine = s.as_ref().is_some_and(|x| Arc::ptr_eq(&x.0, &handle.0));
                if mine {
                    s.take();
                }
                mine
            };
            if last {
                let _ = call.say(json!({ "t": "stream", "kind": "screen", "on": false }));
            }
        });
        Ok(share)
    }

    /// Receives the screen shared by someone. Needs [`Permission::ListenToCalls`].
    pub async fn watch_screen(&self, user_id: &str) -> Result<mpsc::Receiver<ScreenFrame>> {
        self.0.http.need(Permission::ListenToCalls)?;
        let c = self.caller(user_id).filter(|c| c.sharing_screen).ok_or_else(|| Error::Other("This person is not sharing their screen.".into()))?;
        if !self.state().listen {
            return Err(Error::MissingPermission(Permission::ListenToCalls));
        }
        self.video_line().await?;
        let (tx, rx) = mpsc::channel(240);
        self.state().screens.insert(c.slot, (tx, false));
        self.say(json!({ "t": "watch", "slot": c.slot, "kind": "screen", "on": true }))?;
        Ok(rx)
    }

    /// Puts the bot on a free seat. It is done for you when the bot joins and when the place changes.
    pub fn sit(&self) -> Result {
        let (x, y) = {
            let s = self.state();
            let taken: Vec<_> = s.callers.values().filter(|c| c.slot != s.slot).filter_map(|c| c.position).collect();
            let seats = s.scene.seats();
            let start = s.slot as usize;
            (0..seats.len()).map(|i| seats[(start + i) % seats.len()]).find(|p| taken.iter().all(|t| (t.0 - p.0).hypot(t.1 - p.1) > 96.0)).unwrap_or((1000.0, 850.0))
        };
        self.move_to(x, y)
    }
    /// Moves the bot in the room at once. The room is about 2,000 wide and 1,000 high.
    /// On furniture, a seat or someone, the bot is put at the nearest free place. The exact place of a seat makes it sit.
    pub fn move_to(&self, x: f64, y: f64) -> Result {
        if !(x.is_finite() && y.is_finite()) {
            return Err(Error::Other("A position must be a real number.".into()));
        }
        let (x, y) = (x.clamp(0.0, 2000.0), y.clamp(0.0, 1000.0));
        self.say(json!({ "t": "pos", "x": x, "y": y }))?;
        let mut s = self.state();
        let slot = s.slot;
        if let Some(c) = s.callers.get_mut(&slot) {
            c.position = Some((x, y));
        }
        Ok(())
    }
    /// Chooses what the bot goes around, until it leaves the call. `Collisions::NONE` lets it go through everything.
    pub fn set_collisions(&self, on: Collisions) -> Result {
        self.say(json!({ "t": "collisions", "furniture": on.furniture, "seats": on.seats, "people": on.people }))
    }
    /// Makes the bot walk to a place, and returns once it is there. It goes around the furniture, the seats and the people.
    /// When the place is taken, it stops right next to it. Another move cancels this one.
    pub async fn walk_to(&self, x: f64, y: f64) -> Result {
        if !(x.is_finite() && y.is_finite()) {
            return Err(Error::Other("A position must be a real number.".into()));
        }
        let (id, (tx, rx)) = (rand::random::<u32>(), tokio::sync::oneshot::channel());
        self.state().walks.insert(id, tx);
        let sent = self.say(json!({ "t": "walk", "id": id, "x": x, "y": y }));
        if sent.is_ok() {
            tokio::select! {
                _ = rx => {}
                _ = self.closed() => {}
                _ = sleep(Duration::from_secs(60)) => {}
            }
        }
        self.state().walks.remove(&id);
        sent
    }
    /// The room chief allowed this bot to manage the room: place, speaker, distance and speed.
    pub fn can_manage_room(&self) -> bool {
        let s = self.state();
        let me = s.me();
        s.managers.contains(&me) || s.chief == me
    }
    /// Waits for the room chief to answer. When a bot with [`Permission::ManageRooms`] joins, Nookup asks the chief by itself.
    /// `false` if the chief refuses, if the call ends or if nobody answers in time.
    pub async fn wait_for_room(&self, at_most: Duration) -> Result<bool> {
        self.0.http.need(Permission::ManageRooms)?;
        let mut news = self.events();
        let answer = async {
            loop {
                if self.can_manage_room() {
                    return true;
                }
                if self.state().refused || self.is_closed() {
                    return false;
                }
                if let Err(broadcast::error::RecvError::Closed) = news.recv().await {
                    return false;
                }
            }
        };
        Ok(timeout(at_most, answer).await.unwrap_or(false))
    }
    fn manage(&self, v: Value) -> Result {
        self.0.http.need(Permission::ManageRooms)?;
        if self.can_manage_room() { self.say(v) } else { Err(Error::NotRoomManager) }
    }
    /// Removes someone from the call, from their id. Room managers only, and never the room chief. The person can come back.
    pub fn kick(&self, user_id: &str) -> Result {
        let who = self.caller(user_id).ok_or("This person is not in the call.")?;
        if who.account == self.state().chief {
            return Err("The room chief cannot be removed from the call.".into());
        }
        self.manage(json!({ "t": "kick", "id": user_id }))
    }
    pub fn scene(&self) -> Scene {
        self.state().scene
    }
    /// Changes the place shown by the room. Room managers only.
    pub fn set_scene(&self, scene: Scene) -> Result {
        self.manage(json!({ "t": "scene", "id": scene.id() }))
    }
    /// With proximity, people hear each other according to their distance. Room managers only.
    pub fn set_proximity(&self, on: bool) -> Result {
        self.manage(json!({ "t": "prox", "v": on }))
    }
    /// Walking speed in the room, from 0 to 5. Room managers only.
    pub fn set_speed(&self, speed: u8) -> Result {
        self.manage(json!({ "t": "speed", "v": speed.min(5) }))
    }
    /// What the speaker of the room is playing.
    pub fn speaker(&self) -> Option<Speaker> {
        self.state().speaker.clone().map(|s| Speaker { position: s.now(), at: Some(Instant::now()), ..s })
    }
    fn speaker_start(&self, source: String, name: &str, id: &str) -> Result {
        let volume = self.speaker().map_or(START_VOLUME, |s| s.volume);
        self.manage(json!({ "t": "music", "m": { "track": { "src": source, "name": name, "id": id }, "playing": true, "loop": false, "pos": 0, "vol": volume } }))
    }
    /// Plays a track of the bot's library on the speaker of the room (see [`Http::upload_music`]). Room managers only.
    pub fn speaker_play(&self, track: &Track) -> Result {
        self.speaker_start(format!("/api/music/{}", track.id), &track.name, &track.id)
    }
    pub fn speaker_play_builtin(&self, track: BuiltinTrack) -> Result {
        match track {
            BuiltinTrack::Overdrive => self.speaker_start("/music/overdrive.mp3".into(), "Overdrive", "overdrive"),
            BuiltinTrack::BlueHour => self.speaker_start("/music/blue-hour.mp3".into(), "Blue Hour", "blue-hour"),
        }
    }
    /// Plays a sound live on the speaker of the room, such as an online radio: people hear it from the speaker, which shows `name`.
    /// Room managers only.
    ///
    /// It takes the place of [`Call::play`]: a bot plays one sound at a time. The sound stops when something else is put on the speaker,
    /// and the speaker stops when the sound ends. The room chief can pause it and change its volume.
    pub async fn speaker_live(&self, name: &str, audio: impl Into<Audio>) -> Result<Playback> {
        self.start_live(name, "", audio.into()).await
    }
    /// Like [`Call::speaker_live`], with a picture shown round in the middle of the disc instead of the bot's avatar, such as the logo of the radio.
    ///
    /// `image` is an `https` address of at most 1000 characters, to a PNG, JPEG, GIF, WebP or AVIF of at most 5 MB. A square one looks best.
    /// The avatar stays when the picture cannot be loaded.
    pub async fn speaker_live_with_image(&self, name: &str, image: &str, audio: impl Into<Audio>) -> Result<Playback> {
        self.start_live(name, image, audio.into()).await
    }
    async fn start_live(&self, name: &str, image: &str, audio: Audio) -> Result<Playback> {
        self.0.http.need(Permission::ManageRooms)?;
        if !self.can_manage_room() {
            return Err(Error::NotRoomManager);
        }
        let p = self.play(audio).await?;
        let mut news = self.events();
        let volume = self.speaker().map_or(START_VOLUME, |s| s.volume);
        let track = json!({ "src": LIVE, "name": name, "id": "", "image": image });
        if let Err(e) = self.manage(json!({ "t": "music", "m": { "track": track, "playing": true, "loop": false, "pos": 0, "vol": volume } })) {
            p.stop();
            return Err(e);
        }
        let (call, sound) = (self.clone(), p.clone());
        tokio::spawn(async move {
            let mut started = false;
            loop {
                let event = tokio::select! {
                    _ = sound.finished() => break,
                    e = news.recv() => e,
                };
                match event {
                    Ok(CallEvent::SpeakerChanged(s)) => match s.is_some_and(|s| s.source == LIVE) {
                        true => started = true,
                        false if started => {
                            if call.is_playing(&sound) {
                                sound.stop();
                            }
                            return;
                        }
                        false => {}
                    },
                    Ok(CallEvent::Closed) | Err(broadcast::error::RecvError::Closed) => return,
                    _ => {}
                }
            }
            // Another sound may already have taken its place.
            if call.is_playing(&sound) && call.speaker().is_some_and(|s| s.source == LIVE) {
                let _ = call.speaker_stop();
            }
        });
        Ok(p)
    }
    fn is_playing(&self, p: &Playback) -> bool {
        self.0.playing.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|x| Arc::ptr_eq(&x.0, &p.0))
    }
    fn speaker_change(&self, f: impl FnOnce(&mut Speaker)) -> Result {
        let mut s = self.speaker().ok_or_else(|| Error::Other("The speaker is not playing anything.".into()))?;
        f(&mut s);
        s.at = None;
        self.manage(json!({ "t": "music", "m": s.json() }))
    }
    pub fn speaker_pause(&self) -> Result {
        self.speaker_change(|s| s.playing = false)
    }
    pub fn speaker_resume(&self) -> Result {
        self.speaker_change(|s| s.playing = true)
    }
    /// From 0 to 1.
    pub fn speaker_volume(&self, volume: f64) -> Result {
        self.speaker_change(|s| s.volume = volume.clamp(0.0, 1.0))
    }
    /// Seconds from the start of the track.
    pub fn speaker_seek(&self, seconds: f64) -> Result {
        self.speaker_change(|s| s.position = seconds.max(0.0))
    }
    pub fn speaker_loop(&self, on: bool) -> Result {
        self.speaker_change(|s| s.looping = on)
    }
    pub fn speaker_stop(&self) -> Result {
        self.manage(json!({ "t": "music", "m": null }))
    }
}

struct Control {
    paused: AtomicBool,
    volume: AtomicU32,
    wake: Notify,
    done: watch::Sender<bool>,
}

/// A sound being played. Dropping it does not stop the sound.
#[derive(Clone)]
pub struct Playback(Arc<Control>);
impl Playback {
    pub fn pause(&self) {
        self.0.paused.store(true, Ordering::Relaxed);
    }
    pub fn resume(&self) {
        self.0.paused.store(false, Ordering::Relaxed);
        self.0.wake.notify_one();
    }
    /// 1 is the original volume, 0.5 half of it, 2 at most.
    pub fn set_volume(&self, volume: f32) {
        self.0.volume.store(volume.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }
    pub fn stop(&self) {
        self.0.done.send_replace(true);
        self.0.wake.notify_one();
    }
    pub fn is_done(&self) -> bool {
        *self.0.done.borrow()
    }
    pub async fn finished(&self) {
        let _ = self.0.done.subscribe().wait_for(|d| *d).await;
    }
}

/// A screen being shared. Dropping it does not stop the sharing.
#[derive(Clone)]
pub struct ScreenShare(Arc<watch::Sender<bool>>);
impl ScreenShare {
    pub fn stop(&self) {
        self.0.send_replace(true);
    }
    pub fn is_done(&self) -> bool {
        *self.0.borrow()
    }
    pub async fn finished(&self) {
        let _ = self.0.subscribe().wait_for(|d| *d).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voices_fade_like_between_people() {
        assert_eq!(loudness_at(0.0), 1.0);
        assert_eq!(loudness_at(200.0), 1.0);
        assert_eq!(loudness_at(550.0), 0.25);
        assert_eq!(loudness_at(900.0), 0.0);
        assert_eq!(loudness_at(2000.0), 0.0);
    }
}
