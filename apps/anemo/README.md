<img src="icons/icon.svg" width="96" alt="">

# Anemo

A chat client for **[Matrix](https://matrix.org)** on Linux, macOS, Windows,
Android and the web. See [the repository's README](../../README.md) for what it
shares with its sibling [Vireo](../vireo/README.md), how to build and run it,
and what does not work yet.

## What it does on Matrix

[docs/MATRIX-COMPATIBILITY.md](../../docs/MATRIX-COMPATIBILITY.md) lists the
spec features and MSCs one by one.

- Password login, with your user ID, email address or phone number, or signing in
  with the browser on servers that use OAuth 2.0 (the Matrix Authentication
  Service, MSC3861) or have a legacy single sign-on page.
- **Create an account** on servers that take new ones, with a registration token
  or a link sent to your email address where the server asks for it.
- **Forgot your password?** sets a new one with the help of an email, on servers
  that send one.
- Signing in with a code (the OAuth 2.0 device authorization grant): choose
  **Other ways to sign in** and **Use a browser on another device**, open the
  page Anemo shows on any phone or computer, enter the code and approve the
  sign-in there. For devices whose own browser can't come back to Anemo.
- QR sign-in (MSC4108, MSC4388) on servers with OAuth device authorization, which also
  passes on your encryption keys. Either device shows the code: enter your
  homeserver and choose, under **Other ways to sign in**, **Show a QR code to
  scan** on the new device, or **Scan a QR code** there where it has a camera.
  The device that is signed in
  needs to be verified, with recovery set up, and offers both in **Encryption
  and recovery** from the key button. Type the two digits one device shows on
  the other, and approve the sign-in in the browser.
- On servers without OAuth 2.0 that give out sign-in tokens (MSC3882), a
  device that is signed in and verified shows a QR code there too, for your
  password. **Scan a QR code** in Anemo on the new device, which needs a camera
  for it, then signs that in. No encryption keys go with it, so verify the new
  device afterwards.
- Signing in again when the server ends a session: as the same device, with its
  messages and keys, where the server kept it. Anemo says when the server's
  administrators suspended or locked your account, and whom to contact about it
  where the server names someone (MSC1929), as do the **Account** settings.
- Simplified Sliding Sync (MSC4186) room list.
- Timelines with scroll-back. The **New messages** line stands where you
  stopped reading on any of your devices, in threads too.
- **Go to a day** in a room's menu or a thread's header shows its messages from
  that day on, however long ago it is.
- Who joined and left, and what changed about a room, among its messages.
  Several such changes in a row fold into one line.
- Start direct chats by user ID, join rooms by alias or ID, and accept or
  decline invitations. Before you join a room by its address, Anemo shows its
  name, topic, members and who can join. Joining a room that takes requests
  asks to join; its members let you in from the list of them. A room that
  anyone may read can be read first, without joining it.
- Keep strangers out: decline an invitation and block its sender or their whole
  server from inviting you again, with exceptions for those you want to hear
  from, or have your server turn all invitations down (MSC4155, MSC4380). Pictures in public rooms, or in all of them, can
  wait until you ask for them, custom emoji and people's profile pictures
  included; each room can differ (MSC4278).
- Follow lists of people, servers and rooms to keep away from, which others
  keep in a room (moderation policy lists). Those on them cannot invite or
  notify you, and their messages in rooms neither show nor count as unread.
- Links to people, rooms and messages (`matrix:` and `https://matrix.to`) open
  in Anemo, those of other apps too where the system knows `matrix:` links:
  on Linux after `scripts/install-linux.sh anemo`, and on Windows once Anemo
  ran, unless another app has them. **Copy link** makes one to a message, a
  room, a space or a person.
- Create group rooms, private and encrypted or public, and invite people. The
  panel beside a room says what it is about and who is in it, with the bots
  and bridges apart where the room names them (MSC4171), and invites someone
  where your power level allows. You can say why you invite someone, would like
  to join or leave.
- Markdown sending.
- Mention people in a group chat by typing @ and picking them from its
  members; their clients notify them (`m.mentions`). `@room` mentions
  everyone, where your power level allows.
- Coloured text and parts that unfold, in messages from others.
- Tables, which Markdown can write, and underlined, raised and lowered text
  (`<u>`, `<sup>` and `<sub>`).
- Images in the timeline, and sending files and images (encrypted in encrypted
  rooms), large pictures with a thumbnail, and videos with their first picture,
  size and length. A picture's blurred colours show while it loads (BlurHash).
  What you type goes with the file as its caption.
  Files can go as spoilers, which show the reason you give, if any, until their
  reader asks to see them, and several as one message.
  A large file's message goes ahead of the file (MSC2246), so that what you
  write next does not wait for it.
- Reactions (MSC2677), replies, and editing and deleting your own messages:
  tap or click a message for its actions. **Edit history** shows what an edited
  one said before.
- The emoji you pick lately come first in the picker on all of your devices
  (MSC4356).
- Spaces: the rail at the window's edge holds Home and your spaces, in the order
  you like: right-click one, or hold it, to move it up or down. A space's
  rooms show in the sidebar, those of the spaces inside it, however deep, under
  headings that open these spaces' pages, and the grid button beside its name opens the space's page, with
  all of its rooms, joined or not, to join them. Create spaces, and on their
  page create spaces inside them, invite people, change the name, topic and picture, and choose the
  rooms, the order of these and which to suggest. A room can let the members of a space join without an
  invitation.
- Locations: share a place from the attach button, by its coordinates or a
  link to a map, or, on Android and in the browser, where you are. A place
  someone shared opens on OpenStreetMap; a live location shows where they were
  last.
- Live locations (MSC3489): on Android and in the browser, share where you go
  for 15 minutes, an hour or eight. The conversation says so meanwhile, with a
  button to stop, and a pin marks it in the list. On Android it goes on while
  the app is in the background, whose notification then says so, and, if you
  allow that with **When closed too**, once you closed the app. The room has
  to let you: often only its moderators may, until **Share a live location**
  in its permissions is set to 0.
- Polls (MSC3381): start one from the attach button, vote, change your vote,
  and end your own polls, or change them until someone votes. The votes show
  once you have voted, or for some polls once they end.
- Stickers, as small pictures.
- Formulas (MSC2191) and pictures in the text of messages show as such. A
  formula copies as its TeX. Write `$x^2$` for one among the words, and
  `$$x^2$$` for one on a line of its own.
- Custom emoji and stickers from image packs: the room's, its spaces', and
  those you enabled everywhere. The emoji picker lists them after the recently
  used emoji, and typing `:` and the start of a name offers them too; a custom
  emoji goes in a message as its `:shortcode:`, which is sent as its picture,
  or as a reaction. The sticker button in the picker
  switches to the stickers, sent with a tap. A message of custom emoji alone
  shows their pictures large; among words they show a line tall, and copy as
  their shortcodes. In rooms where you may, the picker's + makes a pack and
  the pencil beside one changes it, its picture and whether it is for emoji,
  stickers or both; the globe beside a pack offers it in all your rooms.
- Search, on the device, of about the last three months of your rooms and
  whatever else it has loaded, encrypted rooms included, and with **Search
  older messages** back to the start of the room. A setting loads the whole
  history of all rooms in the background instead.
- Link previews come from your homeserver; in encrypted rooms only once you
  tap them, as the server learns the link, or with the message, if its sender
  added one (MSC4095). **Add a preview** over the text you write does that.
- Threads (MSC3440): replies in a thread stay out of the room's timeline, and
  the message that starts one shows how many replies it has and the latest.
  Tapping that, or a message's Thread action, opens the thread, where
  everything sent goes into it. The threads button (two speech bubbles) in the
  room header lists its threads. Unread replies count toward the room total,
  and a reply notification opens its thread. Where the server lets you follow
  threads (MSC4306), only replies in those you follow notify you: ones you
  wrote in, were mentioned in, or turned on with the bell in the thread's
  header.
- Read receipts, shown as the pictures of who has read up to a message, or kept
  private (`m.read.private`), and typing notifications.
- A status with an emoji, such as "🌴 On holiday", which stays in your profile
  until you change it (MSC4426), and your time zone if you choose to show it
  (MSC4175): your direct chats show what time it is for the other person.
  While you are in a call, your profile says so, unless you turn that off.
- **Settings** for the account: your name, picture, availability and status,
  private read receipts, your sessions (rename them, sign one out, or
  all at once), the people you ignore, the email addresses and phone numbers
  linked to the account, changing your password, and closing the account.
- Organize rooms: favourites, which have a section of their own, low priority
  and your own groups, with chips over the list to show only some, and **Mark
  as unread**. The server forgets the rooms you leave.
- Pinned messages, over the timeline and in a room's info.
- What your server has to say for now, say that it is full, over the list of
  conversations.
- **Browse public rooms**, under the pencil over the list, on your server or
  another one, and find people in the user directory as you type an address.
  Where your server is bridged to other networks, such as IRC, their rooms are
  listed there too.
- **Room settings**, from a room's menu or its info, where your power level
  allows: the name, topic and picture, addresses, the room directory, who can
  join and read the history, how long messages stay, turning on encryption and
  upgrading the room.
  **Permissions** there shows and sets the level that each thing takes, and
  which servers may take part. The list of members changes their roles, and
  removes and bans them; and others' messages can be deleted, with a reason. Report messages,
  rooms and people to your server.
- If you administer your server: the details of the people on it show from
  where their accounts were used, and suspend or lock an account on servers
  that can do that for apps (MSC4323), which Synapse 1.167 can't yet.
- End-to-end encrypted rooms through matrix-sdk, with an encrypted SQLite
  store.
- Device verification with another of your devices by QR code, which either
  side scans (Anemo does where there is a camera), by comparing emojis, or
  with your recovery key. Recovery setup and server-side key backup, so a new
  device can read your earlier encrypted messages, with a recovery key and, if
  you like, a passphrase of your own. A lost recovery key can be replaced from
  the key button, or, with no device left to unlock it, the encryption reset
  with your password or on your server's account page. With recovery set up,
  you can also read encrypted messages sent while you were signed out
  everywhere, where your server supports that (MSC3814); **Settings →
  Sessions** turns it off. **Settings** also saves the keys of your messages
  to a file under a passphrase, and reads such a file from another client.
- Verify the people you chat with by comparing emojis, from the shield in a
  direct chat's header. Anemo warns when someone in a chat resets their
  identity, and offers to verify again someone you had verified.
- A message from a device its owner has not verified has a warning beside it
  (MSC4153). **Settings → Privacy and security** can leave such devices out of
  your encrypted chats, so that only verified ones read what you send.
- **Group calls** in rooms (MatrixRTC, as in Element Call), where your
  homeserver has a media server. A bar over the conversation says who is in
  one, with a button to join. Starting one notifies the others, or rings for
  them all if you choose so and may mention `@room` there. What you say and
  show is encrypted for the others in the call, and the media server cannot
  hear it in an encrypted room. Your camera goes out in up to three sizes, so
  someone with a slow connection makes the picture smaller only for
  themselves.
- What notifies you follows the account's push rules, which your other clients
  share. **Settings → Notifications** changes their defaults and the keywords that
  notify you, whether mentions, invitations and bots notify, whether each kind
  of message makes a sound and is highlighted (servers start with rooms
  silent), or turns all of them off. All of one person's messages can notify
  you, or none but mentions; a person's details in a room say so too. macOS
  leaves the app no say in the sound.
- Voice messages (MSC3245), with their waveform.
- Pushes carry only the event's ID.

## Signing in, and push

- Enter a full ID like `@you:matrix.org`, or a username plus a homeserver. The
  homeserver must support Simplified Sliding Sync. On a server that signs in
  through the Matrix Authentication Service, such as matrix.org, choose "Sign
  in with the browser": only the homeserver (or your full ID) is needed, and
  the server's page opens in your browser. In the browser it opens in a new
  tab ("Sign in on the server's page"), which hands the result back to Anemo's
  tab when you are done.
- For push on Android, Anemo sets a pusher on the homeserver for the endpoint
  the UnifiedPush distributor gives it, through the Matrix gateway of the push
  server when it has one (ntfy does), or else UnifiedPush's public gateway at
  `matrix.gateway.unifiedpush.org`. In the browser, pushes come through a
  `caelum-push` server (see [Web](../../README.md#web)).

## Known limitations

- **Encryption:** in the browser, scanning a QR code needs a page served over
  HTTPS or from localhost. On Linux, the cameras of some newer laptops, made
  for libcamera, need PipeWire with its libcamera plugin.
- **Calls:** where your homeserver has a media server, calls between two go
  through it as well, as in Element X, so someone whose client has only the
  older calls (`m.call.invite`) does not ring. For them, and where there is no
  media server, one-to-one chats offer legacy calls as well, which Element X
  cannot answer. People who are in a call by a sticky event alone (MSC4354)
  are seen only if your homeserver supports those. Group calls in encrypted
  rooms need, on the web, a browser that lets pages encrypt what they send
  (`RTCRtpScriptTransform` or `createEncodedStreams`), as current ones do.
- **Live locations:** on Android, sharing yours goes on once you close the app
  only if you let Anemo know where you are "all the time". Otherwise, and in
  the browser, where the page has to stay open, closing it early leaves others
  with the last place, and sharing goes on when it opens again. On the
  desktop, Anemo does not know where you are.
- **Search** reaches back about three months, less in very busy rooms. Further
  back you start it for one room at a time, or let Anemo load the
  whole history of your rooms in the background, which takes data, space and
  maybe days. Of a room with more than 100,000 messages (20,000 on Android and
  in the browser) it loads the newest ones.
- **Notifications:** of the messages from while the phone was off, at most the
  last ten of each room notify.
