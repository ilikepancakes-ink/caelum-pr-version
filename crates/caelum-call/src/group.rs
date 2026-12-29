// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! A group call: this device's sound and pictures go to one LiveKit server,
//! and everyone else's come from the servers they send to.
//!
//! What goes on between this device and the servers is here, for the app and
//! the browser alike. They differ in their devices and connections, which
//! are [`Local`].

use std::collections::BTreeMap;
use std::sync::Arc;

use async_channel::Sender;
use caelum_core::rt::{self, MaybeSend};
use tokio::sync::mpsc;
use web_time::{Duration, Instant};

#[cfg(not(target_family = "wasm"))]
use crate::livekit::socket;
#[cfg(not(target_family = "wasm"))]
use crate::local::{Asked, Here, Shared, ask_for_screen};
#[cfg(target_family = "wasm")]
use crate::web::local::{Asked, Here, Shared, ask_for_screen};
#[cfg(target_family = "wasm")]
use crate::web::socket;

use crate::livekit::room::{self, Room, Side, Track};
use crate::{
    CallKey, Devices, Event, GroupSetup, IceCandidate, IceServer, Layer, MediaRoom, Participant,
    SdpKind, Source, View,
};

/// How often to look for a server that cannot be reached, before the call
/// started and after.
const FIRST_TRIES: u32 = 3;
const TRIES: u32 = 8;

/// What the user asks of the call.
enum Do {
    Join(MediaRoom),
    Key(CallKey),
    Sound(bool),
    Camera(bool),
    /// The question which, or none to share no longer.
    Screen(Option<Asked>),
}

/// A group call, which this device leaves when this is dropped.
pub struct Group {
    tasks: mpsc::UnboundedSender<Do>,
    shared: Shared,
}

impl Group {
    /// The call, and what runs it: on tokio, or in the browser.
    pub fn new(
        devices: Devices,
        setup: GroupSetup,
        events: Sender<Event>,
    ) -> (Self, impl Future<Output = ()> + MaybeSend + 'static) {
        let (tasks, todo) = mpsc::unbounded_channel();
        let shared = Shared::default();
        let running = run(devices, setup, events, shared.clone(), todo);
        (Self { tasks, shared }, running)
    }

    /// A server someone sends to, or a new way into one.
    pub fn join(&self, room: MediaRoom) {
        self.send(Do::Join(room));
    }

    pub fn set_key(&self, key: CallKey) {
        self.send(Do::Key(key));
    }

    pub fn set_sound(&self, on: bool) {
        self.send(Do::Sound(on));
    }

    /// Turns the camera on or off, answered by [`Event::Camera`].
    pub fn set_camera(&self, on: bool) {
        self.send(Do::Camera(on));
    }

    /// Shares a screen the user chooses, besides the camera's pictures, or
    /// no longer, answered by [`Event::Screen`].
    pub fn set_screen(&self, on: bool) {
        // Browsers let a page ask only right after a click.
        self.send(Do::Screen(on.then(ask_for_screen)));
    }

    /// What the user shows: their screen, or what the camera sees.
    pub fn own(&self) -> &Arc<View> {
        &self.shared.own
    }

    /// The others whom the servers know.
    pub fn people(&self) -> Vec<Participant> {
        self.shared.people()
    }

    /// What does not work with the microphone or the speakers, for the user.
    pub fn problem(&self) -> Option<String> {
        self.shared.problem()
    }

    fn send(&self, task: Do) {
        // Once it has ended nothing is to do.
        let _ = self.tasks.send(task);
    }
}

/// Someone else in the call, with their `voices` as the platform knows them.
pub(crate) struct Person<V> {
    voices: Vec<V>,
    muted: bool,
    /// What their camera sees, and the screen they share.
    view: Option<Arc<View>>,
    screen: Option<Arc<View>>,
}

/// The others by what the servers call them.
pub(crate) type People<V> = BTreeMap<String, Person<V>>;

/// The others as the UI shows them, where `level` is how loud a voice is.
pub(crate) fn participants<V>(people: &People<V>, level: impl Fn(&V) -> f32) -> Vec<Participant> {
    let participant = |(identity, person): (&String, &Person<V>)| Participant {
        identity: identity.clone(),
        muted: person.muted,
        level: person.voices.iter().map(&level).fold(0., f32::max),
        view: person.view.clone(),
        screen: person.screen.clone(),
    };
    people.iter().map(participant).collect()
}

/// What plays of a track of someone else's.
pub(crate) enum Playing<V> {
    Sound(V),
    Pictures(Arc<View>),
}

/// What a connection for media brings.
pub(crate) enum Heard<E> {
    Description {
        kind: SdpKind,
        sdp: String,
    },
    Candidate(IceCandidate),
    Connected,
    Interrupted,
    /// Why it is gone.
    Lost(String),
    /// What is the platform's own matter.
    Other(E),
}

/// What a group call has of the device it runs on: its microphone, camera
/// and screen, and connections for media.
pub(crate) trait Local: Sized {
    /// A connection for media, which is closed when this is dropped or in
    /// [`Self::closed`].
    type Peer;
    type Event: Into<Heard<Self::Event>> + MaybeSend + 'static;
    /// The tracks that arrive from a server.
    type Incoming: Default;
    type Voice;
    /// What the devices say.
    type News;

    /// The call starts, with the camera on or not.
    fn begin(session: &mut Session<Self>, pictures: bool);

    /// Before a server is joined, or why it cannot be, for the user.
    fn joins(&mut self, media: &MediaRoom) -> Result<(), String>;

    fn set_key(&mut self, key: CallKey);

    /// Turns the microphone on or off.
    fn set_sound(&mut self, on: bool);

    fn set_camera(session: &mut Session<Self>, on: bool);

    fn set_screen(session: &mut Session<Self>, asked: Option<Asked>);

    fn news(session: &mut Session<Self>, news: Self::News);

    /// What this device sends now, and whether that is muted.
    fn sending(&self) -> Vec<(Source, bool)>;

    /// Before the connections of `link` start.
    fn opens(&mut self, link: &mut Link<Self>);

    fn start(
        &self,
        link: &Link<Self>,
        servers: Vec<IceServer>,
    ) -> (Self::Peer, mpsc::UnboundedReceiver<Self::Event>);

    /// Has a new publisher send what there is.
    fn supplies(&self, publisher: &Self::Peer);

    /// Offers another track, of this name.
    fn offer(&self, publisher: &Self::Peer, source: Source, name: String);

    /// Someone looks at these sizes of the camera's pictures only.
    fn wanted(&self, publisher: Option<&Self::Peer>, layers: Vec<Layer>);

    fn describe(peer: &Self::Peer, kind: SdpKind, sdp: String);

    fn candidate(peer: &Self::Peer, candidate: IceCandidate);

    fn connected(&mut self, side: Side);

    /// One of its own [events](Heard::Other).
    fn heard(session: &mut Session<Self>, link: usize, side: Side, event: Self::Event);

    /// Finds out whose track arrives in which line.
    fn sort_out(&mut self, link: &mut Link<Self>);

    fn playing(incoming: &Self::Incoming) -> impl Iterator<Item = (&Track, Playing<Self::Voice>)>;

    fn show(&self, people: People<Self::Voice>);

    /// Closes the connections of `link` and lets go of what arrived.
    fn closed(&mut self, link: &mut Link<Self>);

    /// The call is over.
    fn stop(&mut self);
}

/// A connection to one server.
pub(crate) struct Link<L: Local> {
    pub media: MediaRoom,
    /// Counts the attempts, as what an earlier one brings is of no use.
    attempt: u64,
    pub room: Room,
    /// Dropping it closes the socket.
    to_say: Option<mpsc::UnboundedSender<Vec<u8>>>,
    pub publisher: Option<L::Peer>,
    pub subscriber: Option<L::Peer>,
    pub incoming: L::Incoming,
    /// It worked before.
    worked: bool,
    tries: u32,
    again: Option<Instant>,
}

impl<L: Local> Link<L> {
    fn new(media: MediaRoom, now: Instant) -> Self {
        Self {
            room: Room::new(media.encrypted, now),
            media,
            attempt: 0,
            to_say: None,
            publisher: None,
            subscriber: None,
            incoming: Default::default(),
            worked: false,
            tries: 0,
            again: None,
        }
    }

    /// Forgets what the last attempt brought, also what still comes from it.
    fn renew(&mut self, now: Instant) {
        self.attempt += 1;
        self.room = Room::new(self.media.encrypted, now);
        self.to_say = None;
        self.again = None;
    }

    fn peer(&self, side: Side) -> Option<&L::Peer> {
        match side {
            Side::Publisher => self.publisher.as_ref(),
            Side::Subscriber => self.subscriber.as_ref(),
        }
    }
}

/// What a connection to a server brings.
enum Came<E> {
    Said(Vec<u8>),
    Closed(String),
    Peer(Side, E),
}

/// By the link that brings it, and the attempt it is from.
type Comes<E> = (usize, u64, Came<E>);

/// The call as it goes on.
pub(crate) struct Session<L: Local> {
    pub local: L,
    events: Sender<Event>,
    links: Vec<Link<L>>,
    came: mpsc::UnboundedSender<Comes<L::Event>>,
    over: bool,
}

async fn run(
    devices: Devices,
    setup: GroupSetup,
    events: Sender<Event>,
    shared: Shared,
    mut todo: mpsc::UnboundedReceiver<Do>,
) {
    let (local, mut news) = Here::new(devices, setup.sound, shared);
    let (mut session, mut comes) = Session::new(local, events);
    Here::begin(&mut session, setup.pictures);
    while !session.over {
        let deadline = session.deadline();
        tokio::select! {
            task = todo.recv() => match task {
                Some(task) => session.carry_out(task),
                None => break,
            },
            Some(came) = comes.recv() => session.came(came, Instant::now()),
            Some(news) = news.recv() => Here::news(&mut session, news),
            () = async {
                match deadline {
                    Some(at) => {
                        let left = at.saturating_duration_since(Instant::now());
                        rt::time::sleep(left).await;
                    }
                    None => std::future::pending().await,
                }
            } => session.on_time(Instant::now()),
        }
    }
    session.leave();
}

impl<L: Local> Session<L> {
    fn new(local: L, events: Sender<Event>) -> (Self, mpsc::UnboundedReceiver<Comes<L::Event>>) {
        let (came, comes) = mpsc::unbounded_channel();
        let session = Self {
            local,
            events,
            links: Vec::new(),
            came,
            over: false,
        };
        (session, comes)
    }

    pub fn emit(&self, event: Event) {
        // The UI is gone if this fails, and the call ends with it.
        let _ = self.events.try_send(event);
    }

    fn carry_out(&mut self, task: Do) {
        match task {
            Do::Join(media) => self.join(media, Instant::now()),
            Do::Key(key) => self.local.set_key(key),
            Do::Sound(on) => {
                self.local.set_sound(on);
                self.publish(Source::Microphone, !on);
            }
            Do::Camera(on) => L::set_camera(self, on),
            Do::Screen(asked) => L::set_screen(self, asked),
        }
    }

    /// Tells the server this device sends to what it sends.
    pub fn publish(&mut self, source: Source, muted: bool) {
        for ix in 0..self.links.len() {
            if self.links[ix].media.sends {
                self.links[ix].room.publish(source, muted);
                self.do_all(ix);
            }
        }
    }

    /// The connections that this device sends in.
    pub fn publishers(&self) -> impl Iterator<Item = &L::Peer> {
        self.links.iter().filter_map(|link| link.publisher.as_ref())
    }

    pub fn link(&mut self, ix: usize) -> (&mut L, &mut Link<L>) {
        (&mut self.local, &mut self.links[ix])
    }

    fn join(&mut self, media: MediaRoom, now: Instant) {
        if let Err(why) = self.local.joins(&media) {
            return self.end(Some(why));
        }
        // A new token for a server is for the next attempt.
        if let Some(link) = self.links.iter_mut().find(|l| l.media.id == media.id) {
            link.media.token = media.token;
            return;
        }
        self.links.push(Link::new(media, now));
        self.connect(self.links.len() - 1, now);
    }

    fn connect(&mut self, ix: usize, now: Instant) {
        let link = &mut self.links[ix];
        link.renew(now);
        if link.media.sends {
            for (source, muted) in self.local.sending() {
                link.room.publish(source, muted);
            }
            // The server has yet to say who looks at what.
            self.local
                .wanted(link.publisher.as_ref(), Layer::ALL.to_vec());
        }
        let (to_say, saying) = mpsc::unbounded_channel();
        link.to_say = Some(to_say);
        let (url, token) = (link.media.url.clone(), link.media.token.clone());
        let (came, attempt) = (self.came.clone(), link.attempt);
        rt::spawn(async move {
            let heard = |message| {
                let _ = came.send((ix, attempt, Came::Said(message)));
            };
            let closed = socket::run(&url, &token, saying, heard).await;
            let why = closed.err().map_or_else(String::new, |e| format!("{e:#}"));
            let _ = came.send((ix, attempt, Came::Closed(why)));
        });
    }

    fn close(&mut self, ix: usize, now: Instant) {
        let link = &mut self.links[ix];
        link.renew(now);
        self.local.closed(link);
        link.publisher = None;
        link.subscriber = None;
    }

    /// The connection to a server is gone.
    fn lost(&mut self, ix: usize, why: String) {
        log::warn!("call: {why}");
        let now = Instant::now();
        self.close(ix, now);
        self.show_people();
        let link = &mut self.links[ix];
        link.tries += 1;
        let most = if link.worked { TRIES } else { FIRST_TRIES };
        if link.tries < most {
            let wait = Duration::from_millis(500 << link.tries.min(4));
            link.again = Some(now + wait);
            if link.media.sends && link.worked {
                self.emit(Event::Interrupted);
            }
        } else if link.media.sends {
            self.end(Some(format!("Cannot connect to the call: {why}")));
        }
    }

    fn end(&mut self, why: Option<String>) {
        self.over = true;
        self.emit(Event::Ended(why));
    }

    fn leave(&mut self) {
        for ix in 0..self.links.len() {
            self.links[ix].room.leave();
            self.do_all(ix);
            self.close(ix, Instant::now());
        }
        self.local.stop();
    }

    fn deadline(&self) -> Option<Instant> {
        self.links
            .iter()
            .flat_map(|link| [link.again, link.room.deadline()])
            .flatten()
            .min()
    }

    fn on_time(&mut self, now: Instant) {
        for ix in 0..self.links.len() {
            if self.links[ix].again.is_some_and(|at| at <= now) {
                self.connect(ix, now);
            }
            self.links[ix].room.on_time(now, caelum_core::now_ms());
            self.do_all(ix);
        }
    }

    fn came(&mut self, (ix, attempt, came): Comes<L::Event>, now: Instant) {
        if self.links[ix].attempt != attempt {
            return;
        }
        match came {
            Came::Said(message) => self.links[ix].room.hear(&message, now),
            Came::Closed(why) => return self.lost(ix, why),
            Came::Peer(side, event) => return self.heard(ix, side, event.into()),
        }
        self.do_all(ix);
    }

    fn heard(&mut self, ix: usize, side: Side, heard: Heard<L::Event>) {
        let link = &mut self.links[ix];
        match heard {
            Heard::Description { kind, sdp } => {
                // Only one of the two ever comes from each.
                let ours = match side {
                    Side::Publisher => SdpKind::Offer,
                    Side::Subscriber => SdpKind::Answer,
                };
                if kind == ours {
                    link.room.described(side, sdp);
                    self.do_all(ix);
                }
            }
            Heard::Candidate(candidate) => {
                link.room.found(side, &candidate);
                self.do_all(ix);
            }
            Heard::Connected => {
                let sends = link.media.sends;
                if side == Side::Subscriber {
                    link.worked = true;
                    link.tries = 0;
                }
                self.local.connected(side);
                if side == Side::Subscriber && sends {
                    self.emit(Event::Connected);
                }
            }
            Heard::Interrupted => {
                if link.media.sends {
                    self.emit(Event::Interrupted);
                }
            }
            Heard::Lost(why) => self.lost(ix, why),
            Heard::Other(event) => L::heard(self, ix, side, event),
        }
    }

    /// Does what a room asks for.
    fn do_all(&mut self, ix: usize) {
        for one in self.links[ix].room.take() {
            let link = &mut self.links[ix];
            match one {
                room::Do::Say(message) => {
                    if let Some(to_say) = &link.to_say {
                        let _ = to_say.send(message);
                    }
                }
                room::Do::Open(servers) => self.open(ix, servers),
                room::Do::Wanted(layers) => self.local.wanted(link.publisher.as_ref(), layers),
                room::Do::Offer { source, name } => {
                    if let Some(publisher) = &link.publisher {
                        self.local.offer(publisher, source, name);
                    }
                }
                room::Do::Describe { side, kind, sdp } => {
                    if let Some(peer) = link.peer(side) {
                        L::describe(peer, kind, sdp);
                    }
                }
                room::Do::Candidate { side, candidate } => {
                    if let Some(peer) = link.peer(side) {
                        L::candidate(peer, candidate);
                    }
                }
                room::Do::Changed => self.sort_out(ix),
                room::Do::Token(token) => link.media.token = token,
                room::Do::Lost(why) => return self.lost(ix, why),
                room::Do::Over(why) => {
                    if link.media.sends {
                        self.end(why);
                    } else {
                        self.close(ix, Instant::now());
                        self.show_people();
                    }
                    return;
                }
            }
        }
    }

    /// Starts the connections for media.
    fn open(&mut self, ix: usize, servers: Vec<IceServer>) {
        let link = &mut self.links[ix];
        self.local.opens(link);
        let start = |side| {
            let (peer, mut events) = self.local.start(link, servers.clone());
            let (came, attempt) = (self.came.clone(), link.attempt);
            rt::spawn(async move {
                while let Some(event) = events.recv().await {
                    if came.send((ix, attempt, Came::Peer(side, event))).is_err() {
                        break;
                    }
                }
            });
            peer
        };
        let subscriber = start(Side::Subscriber);
        let publisher = link.media.sends.then(|| start(Side::Publisher));
        if let Some(publisher) = &publisher {
            self.local.supplies(publisher);
        }
        link.subscriber = Some(subscriber);
        link.publisher = publisher;
    }

    /// Finds out whose track arrives in which line, and shows it.
    pub fn sort_out(&mut self, ix: usize) {
        self.local.sort_out(&mut self.links[ix]);
        self.show_people();
    }

    fn show_people(&mut self) {
        self.local.show(self.people());
        self.emit(Event::People);
    }

    fn people(&self) -> People<L::Voice> {
        let mut people = People::new();
        for link in self.links.iter().filter(|link| link.to_say.is_some()) {
            for identity in link.room.others() {
                let person = people.entry(identity.to_owned()).or_insert(Person {
                    voices: Vec::new(),
                    muted: true,
                    view: None,
                    screen: None,
                });
                for (track, playing) in L::playing(&link.incoming) {
                    if track.identity != identity || track.muted {
                        continue;
                    }
                    match playing {
                        Playing::Sound(voice) => {
                            person.voices.push(voice);
                            // What their screen plays is not their voice.
                            person.muted &= track.screen;
                        }
                        Playing::Pictures(view) => {
                            let place = match track.screen {
                                true => &mut person.screen,
                                false => &mut person.view,
                            };
                            *place = Some(view);
                        }
                    }
                }
            }
        }
        people
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;
    use crate::livekit::proto;
    use crate::livekit::room::tests::{person, track, welcome};

    /// A device whose connections only say what was asked of them.
    #[derive(Default)]
    struct Pretend {
        /// Why no server can be joined.
        refuses: Option<String>,
        stopped: bool,
    }

    impl From<()> for Heard<()> {
        fn from((): ()) -> Self {
            Self::Other(())
        }
    }

    impl Local for Pretend {
        type Peer = Side;
        type Event = ();
        type Incoming = Vec<Track>;
        type Voice = String;
        type News = ();

        fn begin(_: &mut Session<Self>, _: bool) {}

        fn joins(&mut self, _: &MediaRoom) -> Result<(), String> {
            self.refuses.clone().map_or(Ok(()), Err)
        }

        fn set_key(&mut self, _: CallKey) {}

        fn set_sound(&mut self, _: bool) {}

        fn set_camera(_: &mut Session<Self>, _: bool) {}

        fn set_screen(_: &mut Session<Self>, _: Option<Asked>) {}

        fn news(_: &mut Session<Self>, (): ()) {}

        fn sending(&self) -> Vec<(Source, bool)> {
            vec![(Source::Microphone, false)]
        }

        fn opens(&mut self, _: &mut Link<Self>) {}

        fn start(
            &self,
            link: &Link<Self>,
            _: Vec<IceServer>,
        ) -> (Side, mpsc::UnboundedReceiver<()>) {
            let side = match link.subscriber {
                None => Side::Subscriber,
                Some(_) => Side::Publisher,
            };
            (side, mpsc::unbounded_channel().1)
        }

        fn supplies(&self, _: &Side) {}

        fn offer(&self, _: &Side, _: Source, _: String) {}

        fn wanted(&self, _: Option<&Side>, _: Vec<Layer>) {}

        fn describe(_: &Side, _: SdpKind, _: String) {}

        fn candidate(_: &Side, _: IceCandidate) {}

        fn connected(&mut self, _: Side) {}

        fn heard(_: &mut Session<Self>, _: usize, _: Side, (): ()) {}

        fn sort_out(&mut self, link: &mut Link<Self>) {
            link.incoming = link.room.tracks().collect();
        }

        fn playing(incoming: &Vec<Track>) -> impl Iterator<Item = (&Track, Playing<String>)> {
            incoming.iter().map(|track| {
                let playing = match track.kind {
                    Kind::Audio => Playing::Sound(track.sid.clone()),
                    Kind::Video => Playing::Pictures(View::new()),
                };
                (track, playing)
            })
        }

        fn show(&self, _: People<String>) {}

        fn closed(&mut self, link: &mut Link<Self>) {
            link.incoming.clear();
        }

        fn stop(&mut self) {
            self.stopped = true;
        }
    }

    /// A call, with what comes from its servers and what the UI is told.
    struct Call {
        session: Session<Pretend>,
        comes: mpsc::UnboundedReceiver<Comes<()>>,
        told: async_channel::Receiver<Event>,
    }

    impl Call {
        fn new() -> Self {
            let (events, told) = async_channel::unbounded();
            let (session, comes) = Session::new(Pretend::default(), events);
            Self {
                session,
                comes,
                told,
            }
        }

        /// Joins a server that nothing answers for.
        fn join(&mut self, id: &str, sends: bool) {
            let media = MediaRoom {
                id: id.into(),
                url: String::new(),
                token: "one".into(),
                sends,
                encrypted: true,
            };
            self.session.join(media, Instant::now());
        }

        /// What the server of the link `ix` says, in its present attempt.
        fn says(&mut self, ix: usize, message: Vec<u8>) {
            let attempt = self.session.links[ix].attempt;
            let came = (ix, attempt, Came::Said(message));
            self.session.came(came, Instant::now());
        }

        /// Lets every attempt fail until there are no more, and returns how
        /// long it waited before each of the later ones.
        async fn fail(&mut self) -> Vec<Duration> {
            let mut waits = Vec::new();
            loop {
                let came = self.comes.recv().await.expect("an attempt ends");
                let before = Instant::now();
                self.session.came(came, before);
                let Some(again) = self.session.links[0].again else {
                    return waits;
                };
                assert_eq!(self.session.deadline(), Some(again));
                let wait = again - before;
                waits.push(Duration::from_millis(wait.as_millis() as u64 / 100 * 100));
                self.session.on_time(again);
            }
        }

        fn told(&self) -> Vec<Event> {
            let told = std::iter::from_fn(|| self.told.try_recv().ok());
            told.filter(|event| *event != Event::People).collect()
        }
    }

    #[tokio::test]
    async fn a_server_that_never_answers_ends_the_call_soon() {
        let mut call = Call::new();
        call.join("ours", true);
        assert_eq!(call.fail().await, [1, 2].map(Duration::from_secs));
        assert!(call.session.over);
        let why = "Cannot connect to the call: the media server's address is not one";
        assert_eq!(call.told(), [Event::Ended(Some(why.into()))]);
    }

    #[tokio::test]
    async fn a_call_goes_on_without_a_server_others_send_to() {
        let mut call = Call::new();
        call.join("theirs", false);
        assert_eq!(call.fail().await.len(), 2);
        assert!(!call.session.over);
        assert_eq!(call.told(), []);
    }

    #[tokio::test]
    async fn a_server_that_worked_gets_more_time() {
        let mut call = Call::new();
        call.join("ours", true);
        call.session.heard(0, Side::Subscriber, Heard::Connected);
        assert_eq!(call.told(), [Event::Connected]);

        let waits = call.fail().await;
        assert_eq!(waits, [1, 2, 4, 8, 8, 8, 8].map(Duration::from_secs));
        let told = call.told();
        assert_eq!(told[..7], [const { Event::Interrupted }; 7]);
        assert!(matches!(&told[7..], [Event::Ended(Some(_))]));
    }

    #[tokio::test]
    async fn what_an_earlier_attempt_brings_is_dropped() {
        let mut call = Call::new();
        call.join("ours", true);
        let now = Instant::now();
        call.session.came((0, 1, Came::Closed("gone".into())), now);
        call.session.on_time(now + Duration::from_secs(60));
        let attempt = call.session.links[0].attempt;
        assert!(attempt > 1);
        call.session.came((0, 1, Came::Closed("gone".into())), now);
        assert_eq!(call.session.links[0].tries, 1);
        assert_eq!(call.session.links[0].attempt, attempt);
    }

    #[tokio::test]
    async fn a_new_token_is_for_the_next_attempt() {
        let mut call = Call::new();
        call.join("ours", true);
        let mut media = call.session.links[0].media.clone();
        media.token = "two".into();
        call.session.join(media, Instant::now());
        let [link] = &call.session.links[..] else {
            panic!("the server is there twice");
        };
        assert_eq!((link.media.token.as_str(), link.attempt), ("two", 1));
    }

    #[tokio::test]
    async fn a_call_that_cannot_be_joined_says_why() {
        let mut call = Call::new();
        call.session.local.refuses = Some("No encryption.".into());
        call.join("ours", true);
        assert!(call.session.over && call.session.links.is_empty());
        assert_eq!(call.told(), [Event::Ended(Some("No encryption.".into()))]);
    }

    #[tokio::test]
    async fn others_show_with_what_they_send() {
        let mut call = Call::new();
        call.join("ours", true);
        let microphone = track("voice", proto::AUDIO, 2);
        let screen = track("screen", proto::VIDEO, proto::SCREEN);
        let sound = track("film", proto::AUDIO, proto::SCREEN_SOUND);
        let there = vec![
            person("ann", vec![microphone]),
            person("bob", vec![screen, sound]),
            person("eve", Vec::new()),
        ];
        call.says(0, welcome(there));
        let link = &call.session.links[0];
        assert_eq!(link.subscriber, Some(Side::Subscriber));
        assert!(link.publisher.is_some());

        call.session.sort_out(0);
        let people = call.session.people();
        let shown: Vec<_> = participants(&people, |_| 0.5)
            .into_iter()
            .map(|p| {
                (
                    p.identity,
                    p.muted,
                    p.level,
                    p.view.is_some(),
                    p.screen.is_some(),
                )
            })
            .collect();
        let of = |name: &str| format!("@{name}:example.org:DEV");
        // What a screen plays is heard, but it is nobody's voice.
        assert_eq!(
            shown,
            [
                (of("ann"), false, 0.5, false, false),
                (of("bob"), true, 0.5, false, true),
                (of("eve"), true, 0., false, false),
            ]
        );

        // Nobody shows of a server that is gone.
        call.session.lost(0, "gone".into());
        assert!(call.session.people().is_empty());
        call.session.leave();
        assert!(call.session.local.stopped);
    }
}
