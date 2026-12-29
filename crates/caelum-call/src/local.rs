// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What a [group call](crate::group) has of this device outside the browser:
//! its sound and pictures are encoded and played here.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use str0m::media::Mid;
use tokio::sync::mpsc;

use crate::group::{Heard, Link, Local, People, Playing, Session, participants};
use crate::livekit::crypt::Keys;
use crate::livekit::room::{Side, Track};
use crate::peer::{self, Codec, Input, NewTrack, Peer};
use crate::picture::{Film, Filmed, MOST_BITRATE, Screen, Subject};
use crate::sound::{ScreenSound, Sound, Voice};
use crate::{
    CallKey, Devices, Event, IceCandidate, IceServer, Kind, Layer, MediaRoom, Participant, SdpKind,
    Source, View,
};

/// What the sound needs, of the bits a second that get through.
const SOUND_BITRATE: u64 = 60_000;

/// The user is asked which screen once it is to be filmed.
pub(crate) type Asked = ();

pub(crate) fn ask_for_screen() -> Asked {}

/// Where one of the things this device sends goes, once it can.
#[derive(Default)]
struct Outlet {
    to: Mutex<Option<(Peer, Mid)>>,
    off: AtomicBool,
}

/// What encoders send through, on threads of their own.
struct Outlets {
    encrypted: AtomicBool,
    keys: Mutex<Keys>,
    sound: Outlet,
    camera: Outlet,
    screen: Outlet,
    screen_sound: Outlet,
}

impl Outlets {
    fn of(&self, source: Source) -> &Outlet {
        match source {
            Source::Microphone => &self.sound,
            Source::Camera => &self.camera,
            Source::Screen => &self.screen,
            Source::ScreenSound => &self.screen_sound,
        }
    }

    fn send(
        &self,
        source: Source,
        time: u64,
        layer: Option<Layer>,
        loudness: Option<i8>,
        data: Vec<u8>,
    ) {
        let outlet = self.of(source);
        if outlet.off.load(Ordering::Relaxed) {
            return;
        }
        let Some((peer, track)) = lock(&outlet.to).clone() else {
            return;
        };
        let codec = Codec::own(source.kind());
        // Nothing goes out in the clear while the key is still to come.
        let data = match self.encrypted.load(Ordering::Relaxed) {
            true => lock(&self.keys).lock(codec, &data),
            false => Some(data),
        };
        if let Some(data) = data {
            peer.send(Input::Write {
                track,
                codec,
                layer,
                time,
                loudness,
                data,
            });
        }
    }
}

/// What the UI sees of the call.
#[derive(Clone)]
pub(crate) struct Shared {
    sound: Arc<Mutex<Option<Sound>>>,
    pub own: Arc<View>,
    people: Arc<Mutex<People<Voice>>>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            sound: Arc::default(),
            own: View::new(),
            people: Arc::default(),
        }
    }
}

impl Shared {
    pub fn people(&self) -> Vec<Participant> {
        let sound = lock(&self.sound);
        participants(&lock(&self.people), |voice| {
            sound.as_ref().map_or(0., |sound| sound.level(*voice))
        })
    }

    pub fn problem(&self) -> Option<String> {
        lock(&self.sound).as_ref()?.problem()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A track of someone else's that arrives.
pub(crate) struct Incoming {
    track: Track,
    voice: Voice,
    view: Arc<View>,
    screen: Option<Screen>,
    /// A frame could not be read, so the next does not follow the last.
    gap: bool,
}

/// This device in a group call.
pub(crate) struct Here {
    devices: Devices,
    shared: Shared,
    outlets: Arc<Outlets>,
    started: Instant,
    /// The microphone and the camera are to be on.
    sound: bool,
    camera: bool,
    film: Option<Film>,
    /// The user's screen from when they are asked which, and whether they
    /// chose one.
    screen: Option<Film>,
    sharing: bool,
    /// What the computer plays goes out with it.
    sounds: bool,
    /// How many bits a second get through, once that is known.
    bitrate: Option<u64>,
    /// The number of the latest film.
    films: u64,
    /// Those of the camera's and the screen's.
    numbers: (u64, u64),
    filmed: mpsc::UnboundedSender<OfFilm>,
    voices: Voice,
}

/// What became of a film, by its number.
type OfFilm = (Source, u64, Filmed);

impl Here {
    pub fn new(
        devices: Devices,
        sound: bool,
        shared: Shared,
    ) -> (Self, mpsc::UnboundedReceiver<OfFilm>) {
        let (filmed, films) = mpsc::unbounded_channel();
        let outlets = Outlets {
            encrypted: true.into(),
            keys: Mutex::default(),
            sound: Outlet::default(),
            camera: Outlet::default(),
            screen: Outlet::default(),
            screen_sound: Outlet::default(),
        };
        outlets.sound.off.store(!sound, Ordering::Relaxed);
        let here = Self {
            devices,
            shared,
            outlets: Arc::new(outlets),
            started: Instant::now(),
            sound,
            camera: false,
            film: None,
            screen: None,
            sharing: false,
            sounds: false,
            bitrate: None,
            films: 0,
            numbers: (0, 0),
            filmed,
            voices: 0,
        };
        (here, films)
    }

    /// Has pictures go out from now on, or once the user chose a screen.
    fn start_film(&mut self, subject: Subject) -> Result<Film, String> {
        self.films += 1;
        let number = self.films;
        let source = match subject {
            Subject::Screen(..) => {
                self.numbers.1 = number;
                Source::Screen
            }
            _ => {
                self.numbers.0 = number;
                Source::Camera
            }
        };
        let (outlets, tell) = (self.outlets.clone(), self.filmed.clone());
        let film = Film::start(
            subject,
            self.started,
            self.shared.own.clone(),
            move |one| outlets.send(source, one.time, one.layer, None, one.data),
            move |filmed| {
                let _ = tell.send((source, number, filmed));
            },
        );
        film.map_err(|e| format!("{e:#}"))
    }

    fn start_screen(&mut self) -> Result<(), String> {
        if self.screen.is_some() {
            return Ok(());
        }
        let film = match self.devices.screen.clone() {
            Some(open) => ScreenSound::new()
                .map_err(|e| format!("{e:#}"))
                .and_then(|sound| {
                    let (sound, outlets) = (Mutex::new(sound), self.outlets.clone());
                    // Without its loudness, so that the server does not take
                    // it for speech.
                    let listen = Arc::new(move |samples: &[f32]| {
                        lock(&sound).hear(samples, Instant::now(), |one| {
                            outlets.send(Source::ScreenSound, one.time, None, None, one.data);
                        });
                    });
                    self.start_film(Subject::Screen(open, listen))
                }),
            None => Err("A screen cannot be shared here.".into()),
        };
        self.screen = Some(film?);
        Ok(())
    }

    /// The bitrate the pictures would use if they could, for the publisher.
    fn desire(&self) -> Input {
        let next = self.film.as_ref().and_then(Film::next_bitrate);
        Input::Desire {
            bitrate: MOST_BITRATE * (u64::from(self.film.is_some()) + u64::from(self.sharing)),
            least: match next.filter(|_| !self.sharing) {
                // A little more, as it is not used up to the last bit.
                Some(next) => next * 11 / 10 + SOUND_BITRATE,
                None => 0,
            },
        }
    }

    /// Has the camera and the screen share what gets through, and the user
    /// see one of them.
    fn share_out(&self) {
        if let Some(film) = &self.film {
            film.set_hidden(self.sharing);
        }
        let Some(rate) = self.bitrate else {
            return;
        };
        // Who shares a screen wants it read.
        let screen = match (self.sharing, self.film.is_some()) {
            (true, true) => (rate * 2 / 3).min(MOST_BITRATE),
            (true, false) => rate,
            (false, _) => 0,
        };
        if let Some(film) = &self.screen {
            film.set_bitrate(screen);
        }
        if let Some(film) = &self.film {
            film.set_bitrate(rate - screen);
        }
    }

    fn film_of(&self, source: Source) -> Option<&Film> {
        match source {
            Source::Microphone | Source::ScreenSound => None,
            Source::Camera => self.film.as_ref(),
            Source::Screen => self.screen.as_ref(),
        }
    }

    fn want_keyframes(&self) {
        for film in [&self.film, &self.screen].into_iter().flatten() {
            film.want_keyframe(None);
        }
    }

    fn forget(&self, voices: impl IntoIterator<Item = Incoming>) {
        if let Some(sound) = &*lock(&self.shared.sound) {
            for incoming in voices {
                sound.forget(incoming.voice);
            }
        }
    }

    /// Turns the microphone and the speakers on, once there is a call.
    fn start_sound(&mut self) {
        let mut sound = lock(&self.shared.sound);
        if sound.is_some() {
            return;
        }
        let outlets = self.outlets.clone();
        let started = Sound::start(self.devices.sound.clone(), !self.sound, move |packet| {
            let loudness = Some(packet.loudness);
            outlets.send(Source::Microphone, packet.time, None, loudness, packet.data);
        });
        match started {
            Ok(started) => *sound = Some(started),
            Err(e) => log::error!("call: no sound: {e:#}"),
        }
    }

    fn frame(&self, link: &mut Link<Self>, mut frame: peer::Frame) {
        let Some(incoming) = link.incoming.get_mut(&frame.track) else {
            return;
        };
        let injected = &link.room.injected;
        let last = frame.parts.last();
        if !injected.is_empty() && last.is_some_and(|part| part.ends_with(injected)) {
            return;
        }
        let track = &incoming.track;
        // In an encrypted call, what is not was not sent by who it says.
        let parts = match (link.media.encrypted, track.encrypted) {
            (_, true) => {
                let keys = lock(&self.outlets.keys);
                let unlock = |part: &Arc<[u8]>| {
                    let open = keys.unlock(&track.identity, frame.codec, part)?;
                    Some(open.into())
                };
                frame.parts.iter().map(unlock).collect()
            }
            (true, false) => None,
            (false, false) => Some(std::mem::take(&mut frame.parts)),
        };
        let Some(mut parts) = parts else {
            incoming.gap = true;
            return;
        };
        if frame.codec == Codec::Opus {
            if let Some(sound) = &*lock(&self.shared.sound)
                && let Some(data) = parts.pop()
            {
                sound.receive(incoming.voice, frame.time, data);
            }
            return;
        }
        frame.parts = parts;
        frame.follows &= !std::mem::take(&mut incoming.gap);
        let screen = match &incoming.screen {
            Some(screen) => screen,
            None => {
                let Some(peer) = link.subscriber.clone() else {
                    return;
                };
                let id = frame.track;
                let ask = move || peer.send(Input::WantKeyframe(id));
                match Screen::start(incoming.view.clone(), ask) {
                    Ok(screen) => incoming.screen.insert(screen),
                    Err(e) => {
                        log::error!("call: cannot show pictures: {e}");
                        return;
                    }
                }
            }
        };
        screen.receive(frame);
    }
}

impl Session<Here> {
    fn share_out(&self) {
        for publisher in self.publishers() {
            publisher.send(self.local.desire());
        }
        self.local.share_out();
    }

    fn end_screen(&mut self) {
        self.local.screen = None;
        let outlets = &self.local.outlets;
        outlets.screen.off.store(true, Ordering::Relaxed);
        outlets.screen_sound.off.store(true, Ordering::Relaxed);
        if std::mem::take(&mut self.local.sharing) {
            self.publish(Source::Screen, true);
        }
        if std::mem::take(&mut self.local.sounds) {
            self.publish(Source::ScreenSound, true);
        }
        self.share_out();
    }

    fn turn_camera(&mut self, on: bool) {
        let off = &self.local.outlets.camera.off;
        off.store(!on, Ordering::Relaxed);
        if !on {
            let was_on = std::mem::take(&mut self.local.camera);
            self.local.film = None;
            self.share_out();
            if was_on {
                self.publish(Source::Camera, true);
            }
            return;
        }
        if self.local.film.is_some() {
            return;
        }
        let Some(open) = self.local.devices.camera.clone() else {
            self.emit(Event::Camera(Err("There is no camera to use.".into())));
            return;
        };
        match self.local.start_film(Subject::LayeredCamera(open)) {
            Ok(film) => {
                self.local.film = Some(film);
                self.local.camera = true;
                self.share_out();
                self.publish(Source::Camera, false);
            }
            Err(why) => self.emit(Event::Camera(Err(why))),
        }
    }
}

impl Local for Here {
    type Peer = Peer;
    type Event = peer::Event;
    type Incoming = HashMap<Mid, Incoming>;
    type Voice = Voice;
    type News = OfFilm;

    fn begin(session: &mut Session<Self>, pictures: bool) {
        if pictures {
            session.turn_camera(true);
        }
    }

    fn joins(&mut self, media: &MediaRoom) -> Result<(), String> {
        if media.sends {
            let encrypted = &self.outlets.encrypted;
            encrypted.store(media.encrypted, Ordering::Relaxed);
        }
        Ok(())
    }

    fn set_key(&mut self, key: CallKey) {
        let mut keys = lock(&self.outlets.keys);
        if key.own {
            keys.set_own(key.index, &key.key);
            drop(keys);
            // Those who had no key yet see nothing before that.
            self.want_keyframes();
        } else {
            keys.set(&key.identity, key.index, &key.key);
        }
    }

    fn set_sound(&mut self, on: bool) {
        self.sound = on;
        self.outlets.sound.off.store(!on, Ordering::Relaxed);
        if let Some(sound) = &*lock(&self.shared.sound) {
            sound.set_muted(!on);
        }
    }

    fn set_camera(session: &mut Session<Self>, on: bool) {
        session.turn_camera(on);
        session.emit(Event::Camera(Ok(session.local.camera)));
    }

    fn set_screen(session: &mut Session<Self>, asked: Option<Asked>) {
        if asked.is_none() {
            session.end_screen();
            session.emit(Event::Screen(Ok(false)));
        } else if let Err(why) = session.local.start_screen() {
            session.emit(Event::Screen(Err(why)));
        }
    }

    fn news(session: &mut Session<Self>, (source, number, filmed): OfFilm) {
        let local = &mut session.local;
        let latest = match source {
            Source::Screen => local.numbers.1,
            _ => local.numbers.0,
        };
        if number != latest {
            return;
        }
        match (source, filmed) {
            (Source::Screen, Filmed::Began) if local.screen.is_some() => {
                local.sharing = true;
                local.outlets.screen.off.store(false, Ordering::Relaxed);
                session.share_out();
                session.publish(Source::Screen, false);
                session.emit(Event::Screen(Ok(true)));
            }
            (Source::Screen, Filmed::Sounds) if local.screen.is_some() => {
                local.sounds = true;
                let off = &local.outlets.screen_sound.off;
                off.store(false, Ordering::Relaxed);
                session.publish(Source::ScreenSound, false);
                session.emit(Event::ScreenSound);
            }
            (Source::Screen, Filmed::Over(why)) if local.screen.is_some() => {
                session.end_screen();
                session.emit(Event::Screen(why.map_or(Ok(false), Err)));
            }
            (Source::Camera, Filmed::Over(why)) if local.film.is_some() => {
                session.turn_camera(false);
                session.emit(Event::Camera(why.map_or(Ok(false), Err)));
            }
            // It is over already, or was on from the start.
            _ => {}
        }
    }

    fn sending(&self) -> Vec<(Source, bool)> {
        let on = [
            (Source::Camera, self.camera),
            (Source::Screen, self.sharing),
            (Source::ScreenSound, self.sounds),
        ];
        let on = on.into_iter().filter(|(_, on)| *on);
        std::iter::once((Source::Microphone, !self.sound))
            .chain(on.map(|(source, _)| (source, false)))
            .collect()
    }

    fn opens(&mut self, _: &mut Link<Self>) {}

    fn start(
        &self,
        _: &Link<Self>,
        servers: Vec<IceServer>,
    ) -> (Peer, mpsc::UnboundedReceiver<peer::Event>) {
        Peer::start(peer::Config {
            servers,
            network: self.devices.network.clone(),
            relayed: self.devices.relayed,
            ..peer::Config::default()
        })
    }

    fn supplies(&self, publisher: &Peer) {
        if self.film.is_some() || self.sharing {
            publisher.send(Input::Desire {
                bitrate: MOST_BITRATE,
                least: 0,
            });
        }
    }

    fn offer(&self, publisher: &Peer, source: Source, name: String) {
        publisher.send(Input::Offer(vec![NewTrack {
            layered: source == Source::Camera,
            kind: source.kind(),
            both_ways: false,
            stream: "caelum".into(),
            track: name,
        }]));
    }

    fn wanted(&self, _: Option<&Peer>, layers: Vec<Layer>) {
        if let Some(film) = &self.film {
            film.set_wanted(&layers);
        }
    }

    fn describe(peer: &Peer, kind: SdpKind, sdp: String) {
        peer.send(Input::Remote { kind, sdp });
    }

    fn candidate(peer: &Peer, candidate: IceCandidate) {
        peer.send(Input::Candidate(candidate.candidate));
    }

    fn connected(&mut self, side: Side) {
        match side {
            Side::Subscriber => self.start_sound(),
            Side::Publisher => self.want_keyframes(),
        }
    }

    fn heard(session: &mut Session<Self>, ix: usize, side: Side, event: peer::Event) {
        let (local, link) = session.link(ix);
        match event {
            peer::Event::Track {
                id,
                sends: true,
                own: Some(name),
                ..
            } if side == Side::Publisher => {
                let named = |source: &Source| source.track_name() == name;
                if let Some(source) = Source::ALL.into_iter().find(named) {
                    let to = link.publisher.clone().map(|peer| (peer, id));
                    *lock(&local.outlets.of(source).to) = to;
                    if let Some(film) = local.film_of(source) {
                        film.want_keyframe(None);
                    }
                }
            }
            peer::Event::Frame(frame) => local.frame(link, frame),
            peer::Event::KeyframeWanted(track, layer) => {
                let to = |source: &Source| {
                    let to = lock(&local.outlets.of(*source).to);
                    to.as_ref().is_some_and(|(_, id)| *id == track)
                };
                let source = Source::ALL.into_iter().find(to);
                if let Some(film) = source.and_then(|source| local.film_of(source)) {
                    film.want_keyframe(layer);
                }
            }
            peer::Event::Bitrate(rate) if side == Side::Publisher => {
                local.bitrate = Some(rate.saturating_sub(SOUND_BITRATE));
                session.share_out();
            }
            _ => {}
        }
    }

    fn sort_out(&mut self, link: &mut Link<Self>) {
        let mut before = std::mem::take(&mut link.incoming);
        for (line, track) in link.room.lines() {
            let line = Mid::from(line.as_str());
            let known = before
                .remove(&line)
                .filter(|known| known.track.sid == track.sid);
            let incoming = match known {
                Some(known) => Incoming { track, ..known },
                None => {
                    self.voices += 1;
                    Incoming {
                        track,
                        voice: self.voices,
                        view: View::new(),
                        screen: None,
                        gap: true,
                    }
                }
            };
            link.incoming.insert(line, incoming);
        }
        self.forget(before.into_values());
    }

    fn playing(incoming: &Self::Incoming) -> impl Iterator<Item = (&Track, Playing<Voice>)> {
        incoming.values().map(|incoming| {
            let playing = match incoming.track.kind {
                Kind::Audio => Playing::Sound(incoming.voice),
                Kind::Video => Playing::Pictures(incoming.view.clone()),
            };
            (&incoming.track, playing)
        })
    }

    fn show(&self, people: People<Voice>) {
        *lock(&self.shared.people) = people;
    }

    fn closed(&mut self, link: &mut Link<Self>) {
        for peer in [&link.publisher, &link.subscriber].into_iter().flatten() {
            peer.send(Input::Close);
        }
        if link.media.sends {
            for source in Source::ALL {
                *lock(&self.outlets.of(source).to) = None;
            }
        }
        self.forget(std::mem::take(&mut link.incoming).into_values());
    }

    fn stop(&mut self) {
        self.film = None;
        self.screen = None;
        lock(&self.shared.sound).take();
    }
}

impl From<peer::Event> for Heard<peer::Event> {
    fn from(event: peer::Event) -> Self {
        match event {
            peer::Event::Description { kind, sdp } => Self::Description { kind, sdp },
            peer::Event::Candidate(candidate) => Self::Candidate(candidate),
            peer::Event::Connected => Self::Connected,
            peer::Event::Interrupted => Self::Interrupted,
            // Media servers may not take up a connection from elsewhere.
            peer::Event::Stuck => Self::Lost("the connection was lost".into()),
            peer::Event::Ended(why) => {
                Self::Lost(why.unwrap_or_else(|| "the media server closed a connection".into()))
            }
            other => Self::Other(other),
        }
    }
}
