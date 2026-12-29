# The texts of the interface, in English. The other files here are its
# translations: see README.md beside them.

## Used in many places

cancel = Cancel
back = Back
back-to-conversation = Back to the conversation
delete = Delete
delete-ask = Delete…
save = Save
reply = Reply
join = Join
leave = Leave
accept = Accept
decline = Decline
try-again = Try again
close = Close
settings = Settings
sign-out = Sign out
sign-in-again = Sign in again
threads = Threads
notifications = Notifications
you = You
members = { $count ->
    [one] 1 member
   *[other] { $count } members
}
replies = { $count ->
    [one] 1 reply
   *[other] { $count } replies
}
presence-online = Online
presence-away = Away
presence-busy = Busy
presence-offline = Offline

## Days. The signs that start with % stand for: %A the day of the week, %a the
## same in short, %B the month, %b the same in short, %-d the day of the month,
## %Y the year.

today = Today
yesterday = Yesterday
date-long = %A, %B %-d
date-long-year = %B %-d, %Y
date-short = %b %-d
date-short-year = %b %Y

## The list of conversations

list-not-joined = Not joined
list-requests = Requests
list-favourites = Favourites
list-direct = Direct messages
list-rooms = Rooms
# What Matrix calls a room is a group chat on XMPP.
list-group-chats = Group chats
list-low-priority = Low priority
list-home = Home
list-all = All
list-only-unread = Unread
list-find = Find a conversation
list-clear-search = Clear the search
list-new = New conversation
list-start-chat = Start a chat
list-add-contact = Add a contact
list-join-room = Join or create a room
list-join-group-chat = Join or create a group chat
list-no-matches = No matches
list-no-matches-about = No conversation here is called “{ $query }”.
list-all-read = All read
list-all-read-about = No conversation here has unread messages.
list-low-empty = Nothing in low priority
list-low-empty-about = Give a conversation low priority from its menu to find it here.
list-loading = Loading conversations
list-loading-about = They show here as the server sends them.
list-offline = You are offline
list-offline-about = Your conversations show here once you are connected.
list-signed-out-about = Sign in again to see your conversations.
list-empty = No conversations yet
list-no-messages = No messages yet
list-wants-chat = Wants to chat with you
list-wants-contact = Wants to add you as a contact
list-invited-by = { $name } invited you
list-invited = You are invited
list-mentioned = { $name }, mentioned you
list-unread = { $name }, unread

## The menu of a conversation in the list

row-move-up = Move up
row-move-down = Move down
row-add-favourite = Add to favourites
row-remove-favourite = Remove from favourites
row-low-priority = Low priority
row-normal-priority = Back to normal priority
row-notifications = Notifications…
row-mark-read = Mark as read
row-mark-unread = Mark as unread
notify-default = Default
notify-all = All messages
notify-mentions = Mentions only
notify-off = Off
leave-room = Leave { $name }…
leave-chat = Leave this chat…
leave-room-ask = Leave { $name }? You will stop getting its messages.
leave-chat-ask = Leave your chat with { $name }? You will stop getting their messages.
leave-everywhere = Your other devices leave it too.
leave-forgotten = The earlier ones go too, on all your devices.

## Above the messages

header-thread = Thread
header-identity-changed = Identity changed
header-call = Call
header-search = Search this conversation
header-go-to-day = Go to a day
header-follow-thread = Notify me of replies in this thread
header-unfollow-thread = Stop notifications for this thread
side-info = Info
side-members = Members
header-more = More
header-show-members = Show the member list
header-hide-members = Hide the member list
header-server-notices = Notices from your server
header-contact-requested = Contact request sent

## A conversation

offline = You are offline.
offline-because = You are offline: { $reason }.
typing-one = { $a } is typing…
typing-two = { $a } and { $b } are typing…
typing-three = { $a }, { $b } and { $c } are typing…
typing-many = Several people are typing…
new-messages = { $count ->
    [one] 1 new message
   *[other] { $count } new messages
}
new-messages-many = 999+ new messages
new-messages-go = { $messages }. Go to the first
jump-to-newest = Jump to the newest message
invite-chat = { $name } wants to chat with you.
invite-room-by = { $name } invited you to join { $room }.
invite-room = You are invited to join { $room }.
invite-block = Block…
contact-asks = { $address } wants to add you as a contact. If you accept, they can see when you’re online.
contact-missing = { $name } is not in your contacts.
contact-add = Add contact
knock-waiting = You asked to join { $room }. You can read and write here once a member lets you in.
knock-cancel = Cancel request
visit-ask = Ask to join
visit-reading = You are reading this room without being in it.
read-only = You can only read here.
history-loading = Loading history…
messages-loading = Loading messages
messages-loading-about = They show here in a moment.
messages-empty = No messages yet
messages-empty-request = Answer { $name }'s request above, or say hello first.
messages-start = This is the start of { $name }
messages-start-room = Say hello, or share something with everyone.
messages-start-chat = Messages you send to { $name } show here.
threads-loading = Loading threads…
threads-empty = No threads yet
threads-empty-about = Choose “Reply in a thread” in a message’s menu to start one.
threads-failed = Couldn’t load threads.
threads-more = Load more threads
pick-conversation = Pick a conversation
pick-conversation-about = Choose one on the left, or press { $shortcut } to find one by name. Alt+↑ and Alt+↓ move through the list.
pick-find = Find ({ $shortcut })
no-account = No account yet
no-account-about = Add an account to start chatting.

## A message

message-new = New messages
message-not-sent = Not sent
message-retry = Not sent. Try again
message-delivered = Delivered
message-read-by = Read by { $names }
message-not-encrypted = Not encrypted
message-in-thread = In a thread
message-open-thread = Open the thread, { $replies }
message-locked = Couldn’t decrypt this message.
message-locked-help = Show decryption help
message-locked-help-hide = Hide decryption help
message-locked-about = The key may still arrive. If the message stays locked, ask the sender to send it again.
message-verify = Verify this device
message-edited = Edited. Show the edit history
message-history = Edit history
message-edited-mark = (edited)
message-uploading = Uploading…
message-downloading = Downloading… { $progress }
image-load = Load image
image-loading = Loading image…
image-broken = Cannot display image
show-sticker = Show sticker
show-picture = Show picture
show-video = Show video
show-audio = Show audio
show-file = Show file
spoiler = Spoiler
spoiler-because = Spoiler: { $reason }
# Names, such as "Ann, Bo and Cleo".
names-and = { $names } and { $last }
# Names that do not all fit, such as "Ann, Bo and 5 more".
names-more = { $names } and { $count } more
reacted-with = { $names } reacted with { $emoji }

## The menu of a message

menu-delete-ask = Delete this message for everyone?
menu-more-reactions = More reactions
menu-react = React { $emoji }
menu-reply-thread = Reply in a thread
menu-who-reacted = Who reacted
menu-edit = Edit
menu-copy-text = Copy text
menu-copy-link = Copy link
menu-show-pictures = Show pictures
menu-show-emoji = Show custom emoji
menu-forward = Forward
menu-add-stickers = Add sticker pack
menu-save-file = Save { $name }
menu-pin = Pin
menu-unpin = Unpin
menu-report = Report
menu-translate = Translate

## Translating a message

translating = Translating…
translation-downloading = Downloading what this language needs, { $megabytes } MB…
translation-from = Translated from { $language }
translation-hide = Hide
translation-hide-label = Hide the translation
translation-unknown = Couldn’t tell which language this message is in.
translation-same = This message is in your language already.
translation-none = There is no translation into your language yet.
translation-download-failed = Couldn’t download what this language needs. Check your connection and try again.
translation-failed = Couldn’t translate this message.

## Writing a message

write-message = Message
write-message-to = Message { $name }
write-thread = Reply in the thread
write-attach = Attach
write-emoji = Emoji
write-record = Record a voice message
write-send = Send
write-nothing = Write a message to send
write-everyone = Everyone here
write-mention = Mention { $name }
write-replying = Replying to { $name }
write-cancel-reply = Cancel reply
write-editing = Editing your message
write-cancel-edit = Cancel editing
write-remove-file = Remove file
write-spoiler = Send as spoiler
write-spoiler-reason = Reason for the spoiler
write-together = Send as one message
preview = Preview
preview-add = Add a preview of { $site }
preview-loading = Loading the preview of { $site }…
preview-none = { $site } has no preview
preview-remove = Remove preview

## Settings: the pages

page-profile = Profile
page-privacy = Privacy and security
page-sessions = Sessions
page-account = Account
page-device = This device
page-app = This app

## Settings: the parts of the pages

part-profile = How others see you
part-notifies = What notifies you
part-closed = While the app is closed
part-read-receipts = Read receipts
part-delivered-receipts = Delivered receipts
part-encryption = Encryption and recovery
part-key-recipients = Who can read encrypted messages
part-keys = Message keys
part-invitations = Invitations
part-pictures = Pictures and videos
part-ignored = Ignored people
part-blocked = Blocked people
part-lists = Lists of people to keep away from
part-sessions = Where you are signed in
part-signed-out = While you are signed out everywhere
part-sign-out-everywhere = Sign out everywhere
part-addresses = Email and phone
part-password = Password
part-support = Help from your server
part-delete = Delete account
part-theme = Theme
part-size = Size
part-messages = Messages
part-list = Conversation list
part-clock = Clock
part-avatar = Account avatar on this device
part-search = Message search
part-passphrase = Passphrase
part-language = Language
part-backup = Backup
part-about = About

## Settings: receipts

read-receipts-send = Send read receipts
read-receipts-send-about = People see how far you read, with ticks on their messages
read-receipts-private = Keep read receipts private
read-receipts-private-about = Your other devices still know what you read; others do not
read-receipts-off = Do not send read receipts
read-receipts-off-about = Others do not see what you read
delivered-receipts-send = Send delivered receipts
delivered-receipts-send-about = People see when their messages reach this device
delivered-receipts-off = Do not send delivered receipts
delivered-receipts-off-about = People are not told when their messages arrive

## Settings: this app

theme-system = Like the system
theme-light = Light
theme-dark = Dark
messages-roomy = Roomy
messages-compact = Compact
list-names = Names
list-pictures = Pictures and last messages
clock-24 = 24 hours
clock-12 = 12 hours
size-smaller = Smaller
size-larger = Larger
size-reset = Reset
language-about = What has no translation yet is in English. Messages you translate from their menu come in this language too.
backup-about-matrix = Saves your accounts, settings and drafts in one file, sealed with a passphrase of at least 8 characters. Encryption keys are not in it: where you restore it becomes a new device, which you sign in to and which reads earlier messages with your recovery key.
backup-about-xmpp = Saves your accounts with their passwords, settings and drafts in one file, sealed with a passphrase of at least 8 characters. Encryption keys are not in it: where you restore it becomes a new device, which cannot read encrypted messages from before.
backup-passphrase = Passphrase of the backup
backup-export = Export backup
backup-restore = Restore backup
