// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! What a [group call](crate::group) has of this device in the browser, which
//! films, encodes and plays by itself.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use tokio::sync::mpsc;
use web_sys::RtcRtpReceiver;

use super::frames::Frames;
use super::media::{News, Own, Problem};
use super::peer::{self, Input, Peer, prefix};
use super::view::View;
use super::{Devices, describe, media};
use crate::group::{Heard, Link, Local, People, Playing, Session, participants};
use crate::livekit::room::{Side, Track};
use crate::{
    CallKey, Event, IceCandidate, IceServer, Kind, Layer, MediaRoom, Participant, SdpKind, Source,
};

pub(crate) use super::media::{Asked, ask_for_screen};

type Voice = Rc<media::Voice>;

/// What the UI sees of the call.
#[derive(Clone)]
pub(crate) struct Shared {
    pub own: Arc<View>,
    people: Rc<RefCell<People<Voice>>>,
    problem: Problem,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            own: View::new(),
            people: Rc::default(),
            problem: Problem::default(),
        }
    }
}

impl Shared {
    pub fn people(&self) -> Vec<Participant> {
        participants(&self.people.borrow(), |voice| voice.level())
    }

    pub fn problem(&self) -> Option<String> {
        self.problem.borrow().clone()
    }
}

/// A line in which others send. The browser keeps it for the next who does.
#[derive(Default)]
struct Line {
    /// What the server says is in it.
    track: Option<Track>,
    receiver: Option<RtcRtpReceiver>,
    /// It plays what is there, if it is whom it should be from.
    playing: Option<Playing<Voice>>,
}

/// The lines of a server.
#[derive(Default)]
pub(crate) struct Lines {
    /// Tells the encryption them from those of others.
    prefix: String,
    by_name: HashMap<String, Line>,
}

/// This device in a group call.
pub(crate) struct Here {
    shared: Shared,
    own: Own,
    /// The microphone is to be on.
    sound: bool,
    /// What the shared screen plays goes out.
    sounds: bool,
    /// None if nothing is encrypted, or this browser cannot.
    frames: Option<Rc<Frames>>,
    keys: Vec<CallKey>,
}

impl Here {
    pub fn new(_: Devices, sound: bool, shared: Shared) -> (Self, mpsc::UnboundedReceiver<News>) {
        let (own, news) = Own::new(sound, shared.own.clone(), shared.problem.clone());
        let here = Self {
            shared,
            own,
            sound,
            sounds: false,
            frames: None,
            keys: Vec::new(),
        };
        (here, news)
    }
}

impl Session<Here> {
    /// Has what the screen plays go out, or no longer.
    fn share_sound(&mut self) {
        let sounds = self.local.own.track(Source::ScreenSound).is_some();
        self.supply(Source::ScreenSound);
        if std::mem::replace(&mut self.local.sounds, sounds) != sounds {
            self.publish(Source::ScreenSound, !sounds);
            if sounds {
                self.emit(Event::ScreenSound);
            }
        }
    }

    fn supply(&self, source: Source) {
        for publisher in self.publishers() {
            publisher.send(Input::Send(source, self.local.own.track(source)));
        }
    }
}

impl Local for Here {
    type Peer = Peer;
    type Event = peer::Event;
    type Incoming = Lines;
    type Voice = Voice;
    type News = News;

    fn begin(session: &mut Session<Self>, pictures: bool) {
        session.local.own.start(pictures);
    }

    fn joins(&mut self, media: &MediaRoom) -> Result<(), String> {
        if !media.encrypted || self.frames.is_some() {
            return Ok(());
        }
        match Frames::start() {
            Ok(Some(frames)) => {
                for key in &self.keys {
                    frames.set_key(key);
                }
                self.frames = Some(Rc::new(frames));
                Ok(())
            }
            Ok(None) => Err("This browser cannot encrypt group calls. A newer one can.".into()),
            Err(e) => {
                log::error!("call: the encryption: {}", describe(&e));
                Err("The encryption of the call does not start.".into())
            }
        }
    }

    fn set_key(&mut self, key: CallKey) {
        if let Some(frames) = &self.frames {
            frames.set_key(&key);
        }
        // For the encryption, which starts with the first server.
        self.keys
            .retain(|old| (&old.identity, old.index) != (&key.identity, key.index));
        self.keys.push(key);
    }

    fn set_sound(&mut self, on: bool) {
        self.sound = on;
        self.own.set_sound(on);
    }

    fn set_camera(session: &mut Session<Self>, on: bool) {
        let was_on = session.local.own.is_filming();
        session.local.own.set_pictures(on);
        if !on {
            session.supply(Source::Camera);
            if was_on {
                session.publish(Source::Camera, true);
            }
            session.emit(Event::Camera(Ok(false)));
        }
    }

    fn set_screen(session: &mut Session<Self>, asked: Option<Asked>) {
        if asked.is_some() {
            return session.local.own.set_screen(asked);
        }
        let shared = session.local.own.is_sharing();
        session.local.own.set_screen(None);
        session.supply(Source::Screen);
        if shared {
            session.publish(Source::Screen, true);
        }
        session.share_sound();
        session.emit(Event::Screen(Ok(false)));
    }

    fn news(session: &mut Session<Self>, news: News) {
        let shared = session.local.own.is_sharing();
        let Some((source, there)) = session.local.own.hear(news) else {
            return;
        };
        session.supply(source);
        match source {
            Source::Microphone => {}
            Source::ScreenSound => session.share_sound(),
            Source::Camera => {
                session.publish(source, there.is_err());
                session.emit(Event::Camera(there));
            }
            Source::Screen => {
                let shares = session.local.own.is_sharing();
                if shares || shared {
                    session.publish(source, !shares);
                }
                session.emit(Event::Screen(there));
                session.share_sound();
            }
        }
    }

    fn sending(&self) -> Vec<(Source, bool)> {
        let on = [
            (Source::Camera, self.own.is_filming()),
            (Source::Screen, self.own.is_sharing()),
            (Source::ScreenSound, self.sounds),
        ];
        let on = on.into_iter().filter(|(_, on)| *on);
        std::iter::once((Source::Microphone, !self.sound))
            .chain(on.map(|(source, _)| (source, false)))
            .collect()
    }

    fn opens(&mut self, link: &mut Link<Self>) {
        link.incoming.prefix = prefix();
    }

    fn start(
        &self,
        link: &Link<Self>,
        servers: Vec<IceServer>,
    ) -> (Peer, mpsc::UnboundedReceiver<peer::Event>) {
        let frames = self.frames.clone().filter(|_| link.media.encrypted);
        Peer::start(peer::Config {
            servers,
            both_ways: false,
            frames: frames.map(|frames| (frames, link.incoming.prefix.clone())),
        })
    }

    fn supplies(&self, publisher: &Peer) {
        for source in Source::ALL {
            publisher.send(Input::Send(source, self.own.track(source)));
        }
    }

    fn offer(&self, publisher: &Peer, source: Source, name: String) {
        publisher.send(Input::Name(source, name));
        publisher.send(Input::Offer(match source {
            Source::Microphone => &[Source::Microphone],
            Source::Camera => &[Source::Camera],
            Source::Screen => &[Source::Screen],
            Source::ScreenSound => &[Source::ScreenSound],
        }));
    }

    fn wanted(&self, publisher: Option<&Peer>, layers: Vec<Layer>) {
        if let Some(publisher) = publisher {
            publisher.send(Input::Wanted(layers));
        }
    }

    fn describe(peer: &Peer, kind: SdpKind, sdp: String) {
        peer.send(Input::Remote { kind, sdp });
    }

    fn candidate(peer: &Peer, candidate: IceCandidate) {
        peer.send(Input::Candidate(candidate));
    }

    fn connected(&mut self, _: Side) {}

    fn heard(session: &mut Session<Self>, ix: usize, side: Side, event: peer::Event) {
        if let peer::Event::Arrives { line, receiver, .. } = event
            && side == Side::Subscriber
        {
            let (_, link) = session.link(ix);
            link.incoming.by_name.entry(line).or_default().receiver = Some(receiver);
            session.sort_out(ix);
        }
    }

    /// Plays them as well.
    fn sort_out(&mut self, link: &mut Link<Self>) {
        let now: HashMap<String, Track> = link.room.lines().collect();
        let lines = &mut link.incoming;
        for name in now.keys() {
            lines.by_name.entry(name.clone()).or_default();
        }
        for (name, line) in &mut lines.by_name {
            let track = now.get(name).cloned();
            let whose = |track: &Option<Track>| {
                let of = track.as_ref();
                of.map(|t| (t.sid.clone(), t.identity.clone(), t.encrypted))
            };
            let same = whose(&line.track) == whose(&track);
            line.track = track;
            if same && line.playing.is_some() == (line.track.is_some() && line.receiver.is_some()) {
                continue;
            }
            // In an encrypted call, what is not was not sent by who it
            // says: there the encryption lets nothing through.
            if !same && let Some(frames) = &self.frames {
                let track = line.track.as_ref().filter(|track| track.encrypted);
                let identity = track.map(|track| track.identity.as_str());
                let id = format!("{}{name}", lines.prefix);
                frames.set_sender(&id, identity, &link.room.injected);
            }
            line.playing = None;
            let (Some(track), Some(receiver)) = (&line.track, &line.receiver) else {
                continue;
            };
            line.playing = match track.kind {
                Kind::Audio => match media::Voice::play(&receiver.track(), &self.shared.problem) {
                    Ok(voice) => Some(Playing::Sound(Rc::new(voice))),
                    Err(e) => {
                        log::error!("call: no sound: {}", describe(&e));
                        None
                    }
                },
                Kind::Video => {
                    let view = View::new();
                    view.show(Some(&receiver.track()));
                    Some(Playing::Pictures(view))
                }
            };
        }
    }

    fn playing(lines: &Lines) -> impl Iterator<Item = (&Track, Playing<Voice>)> {
        lines.by_name.values().filter_map(|line| {
            let playing = match line.playing.as_ref()? {
                Playing::Sound(voice) => Playing::Sound(voice.clone()),
                Playing::Pictures(view) => Playing::Pictures(view.clone()),
            };
            Some((line.track.as_ref()?, playing))
        })
    }

    fn show(&self, people: People<Voice>) {
        self.shared.people.replace(people);
    }

    fn closed(&mut self, link: &mut Link<Self>) {
        // Before what the lines come from is gone.
        link.publisher = None;
        link.subscriber = None;
        let lines = &mut link.incoming;
        for (name, line) in lines.by_name.drain() {
            if let Some(frames) = &self.frames
                && line.track.is_some()
            {
                frames.set_sender(&format!("{}{name}", lines.prefix), None, &[]);
            }
        }
    }

    fn stop(&mut self) {
        self.shared.people.borrow_mut().clear();
        self.shared.own.show(None);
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
            peer::Event::Ended(why) => Self::Lost(why),
            other => Self::Other(other),
        }
    }
}
