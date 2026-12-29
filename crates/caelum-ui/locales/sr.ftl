# Српски

## Used in many places

cancel = Откажи
back = Назад
back-to-conversation = Назад на разговор
delete = Избриши
delete-ask = Избриши…
save = Сачувај
reply = Одговори
join = Придружи се
leave = Напусти
accept = Прихвати
decline = Одбиј
try-again = Покушај поново
close = Затвори
settings = Подешавања
sign-out = Одјава
sign-in-again = Пријави се поново
threads = Нити
notifications = Обавештења
you = Ти
members = { $count ->
    [one] { $count } члан
    [few] { $count } члана
   *[other] { $count } чланова
}
replies = { $count ->
    [one] { $count } одговор
    [few] { $count } одговора
   *[other] { $count } одговора
}
presence-online = На мрежи
presence-away = Одсутно
presence-busy = Заузето
presence-offline = Ван мреже

## Days

today = Данас
yesterday = Јуче
date-long = %A, %-d. %B
date-long-year = %-d. %B %Y.
date-short = %-d. %b
date-short-year = %b %Y.

## The list of conversations

list-not-joined = Без придруживања
list-requests = Захтеви
list-favourites = Омиљено
list-direct = Директне поруке
list-rooms = Собе
list-group-chats = Групна ћаскања
list-low-priority = Низак приоритет
list-home = Почетна
list-all = Сви
list-only-unread = Непрочитани
list-find = Пронађи разговор
list-clear-search = Обриши претрагу
list-new = Нови разговор
list-start-chat = Започни ћаскање
list-add-contact = Додај контакт
list-join-room = Придружи се соби или је направи
list-join-group-chat = Придружи се групном ћаскању или га направи
list-no-matches = Нема резултата
list-no-matches-about = Ниједан разговор овде се не зове „{ $query }“.
list-all-read = Све је прочитано
list-all-read-about = Ниједан разговор овде нема непрочитаних порука.
list-low-empty = Ништа са ниским приоритетом
list-low-empty-about = Дај разговору низак приоритет у његовом менију да га нађеш овде.
list-loading = Учитавање разговора
list-loading-about = Појављују се овде како их сервер шаље.
list-offline = Ниси на мрежи
list-offline-about = Твоји разговори ће се појавити овде кад се успостави веза.
list-signed-out-about = Пријави се поново да видиш своје разговоре.
list-empty = Још нема разговора
list-no-messages = Још нема порука
list-wants-chat = Жели да ћаска са тобом
list-wants-contact = Жели да те дода у контакте
list-invited-by = Позивницу шаље { $name }
list-invited = Имаш позивницу
list-mentioned = { $name }, помиње те
list-unread = { $name }, непрочитано

## The menu of a conversation in the list

row-move-up = Помери горе
row-move-down = Помери доле
row-add-favourite = Додај у омиљено
row-remove-favourite = Уклони из омиљеног
row-low-priority = Низак приоритет
row-normal-priority = Врати на уобичајен приоритет
row-notifications = Обавештења…
row-mark-read = Означи као прочитано
row-mark-unread = Означи као непрочитано
notify-default = Подразумевано
notify-all = Све поруке
notify-mentions = Само помињања
notify-off = Искључено
leave-room = Напусти: { $name }…
leave-chat = Напусти ово ћаскање…
leave-room-ask = Напустити: { $name }? Више нећеш примати поруке одатле.
leave-chat-ask = Напустити ћаскање ({ $name })? Више нећеш примати поруке те особе.
leave-everywhere = Напуштају га и твоји други уређаји.
leave-forgotten = Нестају и раније поруке, на свим твојим уређајима.

## Above the messages

header-thread = Нит
header-identity-changed = Идентитет је промењен
header-call = Позови
header-search = Претражи овај разговор
header-go-to-day = Иди на дан
header-follow-thread = Обавести ме о одговорима у овој нити
header-unfollow-thread = Прекини обавештења за ову нит
side-info = Информације
side-members = Чланови
header-more = Више
header-show-members = Прикажи списак чланова
header-hide-members = Сакриј списак чланова
header-server-notices = Обавештења твог сервера
header-contact-requested = Захтев за контакт је послат

## A conversation

offline = Ниси на мрежи.
offline-because = Ниси на мрежи: { $reason }.
typing-one = { $a } пише…
typing-two = { $a } и { $b } пишу…
typing-three = { $a }, { $b } и { $c } пишу…
typing-many = Више особа пише…
new-messages = { $count ->
    [one] { $count } нова порука
    [few] { $count } нове поруке
   *[other] { $count } нових порука
}
new-messages-many = Више од 999 нових порука
new-messages-go = { $messages }. Иди на прву
jump-to-newest = Скочи на најновију поруку
invite-chat = { $name } жели да ћаска са тобом.
invite-room-by = { $name } те позива у: { $room }.
invite-room = Имаш позивницу за: { $room }.
invite-block = Блокирај…
contact-asks = { $address } жели да те дода у контакте. Ако прихватиш, та особа ће видети кад си на мрежи.
contact-missing = { $name } није међу твојим контактима.
contact-add = Додај контакт
knock-waiting = Затражено је придруживање: { $room }. Моћи ћеш да читаш и пишеш овде кад те неки члан пусти унутра.
knock-cancel = Откажи захтев
visit-ask = Затражи придруживање
visit-reading = Читаш ову собу, а ниси у њој.
read-only = Овде можеш само да читаш.
history-loading = Учитавање историје…
messages-loading = Учитавање порука
messages-loading-about = Ускоро ће се појавити овде.
messages-empty = Још нема порука
messages-empty-request = Одговори на захтев изнад ({ $name }) или прво поздрави.
messages-start = Ово је почетак: { $name }
messages-start-room = Поздрави или подели нешто са свима.
messages-start-chat = Овде се приказују поруке које шаљеш. Прима их { $name }.
threads-loading = Учитавање нити…
threads-empty = Још нема нити
threads-empty-about = За почетак изабери „Одговори у нити“ у менију поруке.
threads-failed = Учитавање нити није успело.
threads-more = Учитај још нити
pick-conversation = Изабери разговор
pick-conversation-about = Изабери разговор лево или притисни { $shortcut } да га нађеш по имену. Alt+↑ и Alt+↓ крећу се кроз списак.
pick-find = Пронађи ({ $shortcut })
no-account = Још нема налога
no-account-about = Додај налог да започнеш ћаскање.

## A message

message-new = Нове поруке
message-not-sent = Није послато
message-retry = Није послато. Покушај поново
message-delivered = Испоручено
message-read-by = Прочитали: { $names }
message-not-encrypted = Није шифровано
message-in-thread = У нити
message-open-thread = Отвори нит, { $replies }
message-locked = Ову поруку није могуће дешифровати.
message-locked-help = Прикажи помоћ за дешифровање
message-locked-help-hide = Сакриј помоћ за дешифровање
message-locked-about = Кључ још може да стигне. Ако порука остане закључана, замоли пошиљаоца да је пошаље поново.
message-verify = Потврди овај уређај
message-edited = Измењено. Прикажи историју измена
message-history = Историја измена
message-edited-mark = (измењено)
message-uploading = Отпремање…
message-downloading = Преузимање… { $progress }
image-load = Учитај слику
image-loading = Учитавање слике…
image-broken = Слику није могуће приказати
show-sticker = Прикажи налепницу
show-picture = Прикажи слику
show-video = Прикажи видео
show-audio = Прикажи звук
show-file = Прикажи датотеку
spoiler = Спојлер
spoiler-because = Спојлер: { $reason }
names-and = { $names } и { $last }
names-more = { $names } и још { $count }
reacted-with = { $names }: реакција { $emoji }

## The menu of a message

menu-delete-ask = Избрисати ову поруку за све?
menu-more-reactions = Још реакција
menu-react = Реагуј: { $emoji }
menu-reply-thread = Одговори у нити
menu-who-reacted = Ко је реаговао
menu-edit = Измени
menu-copy-text = Копирај текст
menu-copy-link = Копирај везу
menu-show-pictures = Прикажи слике
menu-show-emoji = Прикажи прилагођене емоџије
menu-forward = Проследи
menu-add-stickers = Додај пакет налепница
menu-save-file = Сачувај { $name }
menu-pin = Закачи
menu-unpin = Откачи
menu-report = Пријави
menu-translate = Преведи

## Translating a message

translating = Превођење…
translation-downloading = Преузимање података за овај језик, { $megabytes } MB…
translation-from = Преведено, изворни језик: { $language }
translation-hide = Сакриј
translation-hide-label = Сакриј превод
translation-unknown = Језик ове поруке није препознат.
translation-same = Ова порука је већ на твом језику.
translation-none = Превод на твој језик још није доступан.
translation-download-failed = Преузимање података за овај језик није успело. Провери везу и покушај поново.
translation-failed = Ову поруку није могуће превести.

## Writing a message

write-message = Порука
write-message-to = Порука за: { $name }
write-thread = Одговори у нити
write-attach = Приложи
write-emoji = Емоџи
write-record = Сними гласовну поруку
write-send = Пошаљи
write-nothing = Напиши поруку за слање
write-everyone = Сви овде
write-mention = Помени: { $name }
write-replying = Одговараш: { $name }
write-cancel-reply = Одустани од одговора
write-editing = Мењаш своју поруку
write-cancel-edit = Одустани од измене
write-remove-file = Уклони датотеку
write-spoiler = Пошаљи као спојлер
write-spoiler-reason = Разлог спојлера
write-together = Пошаљи као једну поруку
preview = Преглед
preview-add = Додај преглед: { $site }
preview-loading = Учитавање прегледа: { $site }…
preview-none = { $site } нема преглед
preview-remove = Уклони преглед

## Settings: the pages

page-profile = Профил
page-privacy = Приватност и безбедност
page-sessions = Сесије
page-account = Налог
page-device = Овај уређај
page-app = Ова апликација

## Settings: the parts of the pages

part-profile = Како те други виде
part-notifies = О чему добијаш обавештења
part-closed = Док је апликација затворена
part-read-receipts = Потврде о читању
part-delivered-receipts = Потврде о испоруци
part-encryption = Шифровање и опоравак
part-key-recipients = Ко може да чита шифроване поруке
part-keys = Кључеви порука
part-invitations = Позивнице
part-pictures = Слике и видео снимци
part-ignored = Игнорисане особе
part-blocked = Блокиране особе
part-lists = Спискови особа које треба избегавати
part-sessions = Где имаш отворену пријаву
part-signed-out = Док нигде немаш отворену пријаву
part-sign-out-everywhere = Одјави се свуда
part-addresses = Е-пошта и телефон
part-password = Лозинка
part-support = Помоћ твог сервера
part-delete = Избриши налог
part-theme = Тема
part-size = Величина
part-messages = Поруке
part-list = Списак разговора
part-clock = Сат
part-avatar = Слика налога на овом уређају
part-search = Претрага порука
part-passphrase = Приступна фраза
part-language = Језик
part-backup = Резервна копија
part-about = О апликацији

## Settings: receipts

read-receipts-send = Шаљи потврде о читању
read-receipts-send-about = Други по квачицама на својим порукама виде докле читаш
read-receipts-private = Задржи потврде о читању приватним
read-receipts-private-about = Твоји други уређаји и даље знају шта је прочитано, а други људи не
read-receipts-off = Не шаљи потврде о читању
read-receipts-off-about = Други не виде шта је прочитано
delivered-receipts-send = Шаљи потврде о испоруци
delivered-receipts-send-about = Други виде кад њихове поруке стигну на овај уређај
delivered-receipts-off = Не шаљи потврде о испоруци
delivered-receipts-off-about = Други не сазнају кад њихове поруке стигну

## Settings: this app

theme-system = Као систем
theme-light = Светла
theme-dark = Тамна
messages-roomy = Пространо
messages-compact = Збијено
list-names = Имена
list-pictures = Слике и последње поруке
clock-24 = 24 сата
clock-12 = 12 сати
size-smaller = Мање
size-larger = Веће
size-reset = Врати
language-about = Што још није преведено, приказује се на енглеском. И поруке које преведеш из њиховог менија биће на овом језику.
backup-about-matrix = Чува твоје налоге, подешавања и нацрте у једној датотеци, заштићеној приступном фразом од најмање 8 знакова. Кључеви шифровања нису у њој: враћањем настаје нов уређај, на којем се пријављујеш и који раније поруке чита помоћу твог кључа за опоравак.
backup-about-xmpp = Чува твоје налоге са лозинкама, подешавања и нацрте у једној датотеци, заштићеној приступном фразом од најмање 8 знакова. Кључеви шифровања нису у њој: враћањем настаје нов уређај, који не може да чита раније шифроване поруке.
backup-passphrase = Приступна фраза резервне копије
backup-export = Извези резервну копију
backup-restore = Врати резервну копију
