# Dansk

## Used in many places

cancel = Annuller
back = Tilbage
back-to-conversation = Tilbage til samtalen
delete = Slet
delete-ask = Slet…
save = Gem
reply = Svar
join = Deltag
leave = Forlad
accept = Acceptér
decline = Afvis
try-again = Prøv igen
close = Luk
settings = Indstillinger
sign-out = Log ud
sign-in-again = Log ind igen
threads = Tråde
notifications = Notifikationer
you = Du
members = { $count ->
    [one] { $count } medlem
   *[other] { $count } medlemmer
}
replies = { $count ->
    [one] { $count } svar
   *[other] { $count } svar
}
presence-online = Online
presence-away = Ikke til stede
presence-busy = Optaget
presence-offline = Offline

## Days

today = I dag
yesterday = I går
date-long = %A %-d. %B
date-long-year = %-d. %B %Y
date-short = %-d. %b
date-short-year = %b %Y

## The list of conversations

list-not-joined = Ikke medlem
list-requests = Anmodninger
list-favourites = Favoritter
list-direct = Direkte beskeder
list-rooms = Rum
list-group-chats = Gruppechats
list-low-priority = Lav prioritet
list-home = Hjem
list-all = Alle
list-only-unread = Ulæste
list-find = Find en samtale
list-clear-search = Ryd søgningen
list-new = Ny samtale
list-start-chat = Start en chat
list-add-contact = Tilføj en kontakt
list-join-room = Deltag i eller opret et rum
list-join-group-chat = Deltag i eller opret en gruppechat
list-no-matches = Ingen resultater
list-no-matches-about = Ingen samtale her hedder “{ $query }”.
list-all-read = Alt er læst
list-all-read-about = Ingen samtale her har ulæste beskeder.
list-low-empty = Intet med lav prioritet
list-low-empty-about = Giv en samtale lav prioritet i dens menu for at finde den her.
list-loading = Indlæser samtaler
list-loading-about = De vises her, efterhånden som serveren sender dem.
list-offline = Du er offline
list-offline-about = Dine samtaler vises her, når du har forbindelse.
list-signed-out-about = Log ind igen for at se dine samtaler.
list-empty = Ingen samtaler endnu
list-no-messages = Ingen beskeder endnu
list-wants-chat = Vil gerne chatte med dig
list-wants-contact = Vil gerne tilføje dig som kontakt
list-invited-by = { $name } har inviteret dig
list-invited = Du er inviteret
list-mentioned = { $name }, har nævnt dig
list-unread = { $name }, ulæst

## The menu of a conversation in the list

row-move-up = Flyt op
row-move-down = Flyt ned
row-add-favourite = Føj til favoritter
row-remove-favourite = Fjern fra favoritter
row-low-priority = Lav prioritet
row-normal-priority = Tilbage til normal prioritet
row-notifications = Notifikationer…
row-mark-read = Markér som læst
row-mark-unread = Markér som ulæst
notify-default = Standard
notify-all = Alle beskeder
notify-mentions = Kun omtaler
notify-off = Fra
leave-room = Forlad { $name }…
leave-chat = Forlad denne chat…
leave-room-ask = Forlad { $name }? Du får ikke længere beskeder derfra.
leave-chat-ask = Forlad din chat med { $name }? Du får ikke længere beskeder fra vedkommende.
leave-everywhere = Dine andre enheder forlader den også.
leave-forgotten = De tidligere forsvinder også, på alle dine enheder.

## Above the messages

header-thread = Tråd
header-identity-changed = Identiteten er ændret
header-call = Ring op
header-search = Søg i denne samtale
header-go-to-day = Gå til en dag
header-follow-thread = Giv mig besked om svar i denne tråd
header-unfollow-thread = Stop notifikationer for denne tråd
side-info = Info
side-members = Medlemmer
header-more = Mere
header-show-members = Vis medlemslisten
header-hide-members = Skjul medlemslisten
header-server-notices = Meddelelser fra din server
header-contact-requested = Kontaktanmodning sendt

## A conversation

offline = Du er offline.
offline-because = Du er offline: { $reason }.
typing-one = { $a } skriver…
typing-two = { $a } og { $b } skriver…
typing-three = { $a }, { $b } og { $c } skriver…
typing-many = Flere personer skriver…
new-messages = { $count ->
    [one] { $count } ny besked
   *[other] { $count } nye beskeder
}
new-messages-many = Over 999 nye beskeder
new-messages-go = { $messages }. Gå til den første
jump-to-newest = Hop til den nyeste besked
invite-chat = { $name } vil gerne chatte med dig.
invite-room-by = { $name } har inviteret dig til { $room }.
invite-room = Du er inviteret til { $room }.
invite-block = Blokér…
contact-asks = { $address } vil gerne tilføje dig som kontakt. Hvis du accepterer, kan vedkommende se, hvornår du er online.
contact-missing = { $name } er ikke blandt dine kontakter.
contact-add = Tilføj kontakt
knock-waiting = Du har bedt om at deltage i { $room }. Du kan læse og skrive her, når et medlem lukker dig ind.
knock-cancel = Annuller anmodning
visit-ask = Bed om at deltage
visit-reading = Du læser dette rum uden at være med i det.
read-only = Du kan kun læse her.
history-loading = Indlæser historik…
messages-loading = Indlæser beskeder
messages-loading-about = De vises her om et øjeblik.
messages-empty = Ingen beskeder endnu
messages-empty-request = Besvar anmodningen fra { $name } ovenfor, eller sig hej først.
messages-start = Her begynder { $name }
messages-start-room = Sig hej, eller del noget med alle.
messages-start-chat = Beskeder, du sender til { $name }, vises her.
threads-loading = Indlæser tråde…
threads-empty = Ingen tråde endnu
threads-empty-about = Vælg “Svar i en tråd” i en beskeds menu for at starte en.
threads-failed = Trådene kunne ikke indlæses.
threads-more = Indlæs flere tråde
pick-conversation = Vælg en samtale
pick-conversation-about = Vælg en til venstre, eller tryk på { $shortcut } for at finde en efter navn. Alt+↑ og Alt+↓ går gennem listen.
pick-find = Find ({ $shortcut })
no-account = Ingen konto endnu
no-account-about = Tilføj en konto for at begynde at chatte.

## A message

message-new = Nye beskeder
message-not-sent = Ikke sendt
message-retry = Ikke sendt. Prøv igen
message-delivered = Leveret
message-read-by = Læst af { $names }
message-not-encrypted = Ikke krypteret
message-in-thread = I en tråd
message-open-thread = Åbn tråden, { $replies }
message-locked = Beskeden kunne ikke dekrypteres.
message-locked-help = Vis hjælp til dekryptering
message-locked-help-hide = Skjul hjælp til dekryptering
message-locked-about = Nøglen kan stadig nå frem. Hvis beskeden forbliver låst, så bed afsenderen om at sende den igen.
message-verify = Verificér denne enhed
message-edited = Redigeret. Vis redigeringshistorikken
message-history = Redigeringshistorik
message-edited-mark = (redigeret)
message-uploading = Uploader…
message-downloading = Downloader… { $progress }
image-load = Indlæs billede
image-loading = Indlæser billede…
image-broken = Billedet kan ikke vises
show-sticker = Vis klistermærke
show-picture = Vis billede
show-video = Vis video
show-audio = Vis lyd
show-file = Vis fil
spoiler = Spoiler
spoiler-because = Spoiler: { $reason }
names-and = { $names } og { $last }
names-more = { $names } og { $count } mere
reacted-with = { $names }: reagerede med { $emoji }

## The menu of a message

menu-delete-ask = Slet denne besked for alle?
menu-more-reactions = Flere reaktioner
menu-react = Reagér med { $emoji }
menu-reply-thread = Svar i en tråd
menu-who-reacted = Hvem har reageret
menu-edit = Redigér
menu-copy-text = Kopiér tekst
menu-copy-link = Kopiér link
menu-show-pictures = Vis billeder
menu-show-emoji = Vis egne emojier
menu-forward = Videresend
menu-add-stickers = Tilføj klistermærkepakke
menu-save-file = Gem { $name }
menu-pin = Fastgør
menu-unpin = Frigør
menu-report = Anmeld
menu-translate = Oversæt

## Translating a message

translating = Oversætter…
translation-downloading = Downloader det, sproget kræver, { $megabytes } MB…
translation-from = Oversat fra { $language }
translation-hide = Skjul
translation-hide-label = Skjul oversættelsen
translation-unknown = Beskedens sprog kunne ikke genkendes.
translation-same = Beskeden er allerede på dit sprog.
translation-none = Der er endnu ingen oversættelse til dit sprog.
translation-download-failed = Det, sproget kræver, kunne ikke downloades. Tjek din forbindelse, og prøv igen.
translation-failed = Beskeden kunne ikke oversættes.

## Writing a message

write-message = Besked
write-message-to = Besked til { $name }
write-thread = Svar i tråden
write-attach = Vedhæft
write-emoji = Emoji
write-record = Optag en talebesked
write-send = Send
write-nothing = Skriv en besked for at sende den
write-everyone = Alle her
write-mention = Nævn { $name }
write-replying = Svarer { $name }
write-cancel-reply = Annuller svar
write-editing = Du redigerer din besked
write-cancel-edit = Annuller redigering
write-remove-file = Fjern fil
write-spoiler = Send som spoiler
write-spoiler-reason = Årsag til spoileren
write-together = Send som én besked
preview = Forhåndsvisning
preview-add = Tilføj en forhåndsvisning af { $site }
preview-loading = Indlæser forhåndsvisning af { $site }…
preview-none = { $site } har ingen forhåndsvisning
preview-remove = Fjern forhåndsvisning

## Settings: the pages

page-profile = Profil
page-privacy = Privatliv og sikkerhed
page-sessions = Sessioner
page-account = Konto
page-device = Denne enhed
page-app = Denne app

## Settings: the parts of the pages

part-profile = Sådan ser andre dig
part-notifies = Hvad du får besked om
part-closed = Mens appen er lukket
part-read-receipts = Læsekvitteringer
part-delivered-receipts = Leveringskvitteringer
part-encryption = Kryptering og gendannelse
part-key-recipients = Hvem kan læse krypterede beskeder
part-keys = Beskednøgler
part-invitations = Invitationer
part-pictures = Billeder og videoer
part-ignored = Ignorerede personer
part-blocked = Blokerede personer
part-lists = Lister over personer, der skal holdes væk
part-sessions = Hvor du er logget ind
part-signed-out = Mens du er logget ud overalt
part-sign-out-everywhere = Log ud overalt
part-addresses = E-mail og telefon
part-password = Adgangskode
part-support = Hjælp fra din server
part-delete = Slet konto
part-theme = Tema
part-size = Størrelse
part-messages = Beskeder
part-list = Samtaleliste
part-clock = Ur
part-avatar = Kontoens avatar på denne enhed
part-search = Søgning i beskeder
part-passphrase = Adgangssætning
part-language = Sprog
part-backup = Sikkerhedskopi
part-about = Om

## Settings: receipts

read-receipts-send = Send læsekvitteringer
read-receipts-send-about = Andre ser med flueben ved deres beskeder, hvor langt du har læst
read-receipts-private = Hold læsekvitteringer private
read-receipts-private-about = Dine andre enheder ved stadig, hvad du har læst; andre gør ikke
read-receipts-off = Send ikke læsekvitteringer
read-receipts-off-about = Andre ser ikke, hvad du har læst
delivered-receipts-send = Send leveringskvitteringer
delivered-receipts-send-about = Andre ser, hvornår deres beskeder når denne enhed
delivered-receipts-off = Send ikke leveringskvitteringer
delivered-receipts-off-about = Andre får ikke at vide, hvornår deres beskeder når frem

## Settings: this app

theme-system = Som systemet
theme-light = Lyst
theme-dark = Mørkt
messages-roomy = Luftig
messages-compact = Kompakt
list-names = Navne
list-pictures = Billeder og seneste beskeder
clock-24 = 24 timer
clock-12 = 12 timer
size-smaller = Mindre
size-larger = Større
size-reset = Nulstil
language-about = Det, der endnu ikke er oversat, står på engelsk. Beskeder, du oversætter fra deres menu, kommer også på dette sprog.
backup-about-matrix = Gemmer dine konti, indstillinger og kladder i én fil, beskyttet med en adgangssætning på mindst 8 tegn. Krypteringsnøgler er ikke med: Dér, hvor du gendanner den, bliver det en ny enhed, som du logger ind på, og som læser tidligere beskeder med din gendannelsesnøgle.
backup-about-xmpp = Gemmer dine konti med deres adgangskoder, indstillinger og kladder i én fil, beskyttet med en adgangssætning på mindst 8 tegn. Krypteringsnøgler er ikke med: Dér, hvor du gendanner den, bliver det en ny enhed, som ikke kan læse tidligere krypterede beskeder.
backup-passphrase = Sikkerhedskopiens adgangssætning
backup-export = Eksportér sikkerhedskopi
backup-restore = Gendan sikkerhedskopi
