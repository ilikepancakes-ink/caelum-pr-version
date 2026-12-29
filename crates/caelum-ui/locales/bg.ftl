# Български

## Used in many places

cancel = Отказ
back = Назад
back-to-conversation = Назад към разговора
delete = Изтриване
delete-ask = Изтриване…
save = Запазване
reply = Отговор
join = Присъединяване
leave = Напускане
accept = Приемане
decline = Отхвърляне
try-again = Нов опит
close = Затваряне
settings = Настройки
sign-out = Изход
sign-in-again = Влезте отново
threads = Нишки
notifications = Известия
you = Вие
members = { $count ->
    [one] { $count } член
   *[other] { $count } членове
}
replies = { $count ->
    [one] { $count } отговор
   *[other] { $count } отговора
}
presence-online = На линия
presence-away = Отсъства
presence-busy = Зает
presence-offline = Офлайн

## Days

today = Днес
yesterday = Вчера
date-long = %A, %-d %B
date-long-year = %-d %B %Y г.
date-short = %-d %b
date-short-year = %b %Y г.

## The list of conversations

list-not-joined = Без присъединяване
list-requests = Заявки
list-favourites = Любими
list-direct = Лични съобщения
list-rooms = Стаи
list-group-chats = Групови чатове
list-low-priority = Нисък приоритет
list-home = Начало
list-all = Всички
list-only-unread = Непрочетени
list-find = Търсене на разговор
list-clear-search = Изчистване на търсенето
list-new = Нов разговор
list-start-chat = Започване на чат
list-add-contact = Добавяне на контакт
list-join-room = Присъединяване към стая или създаване
list-join-group-chat = Присъединяване към групов чат или създаване
list-no-matches = Няма съвпадения
list-no-matches-about = Тук няма разговор с име „{ $query }“.
list-all-read = Всичко е прочетено
list-all-read-about = Тук няма разговори с непрочетени съобщения.
list-low-empty = Няма нищо с нисък приоритет
list-low-empty-about = Задайте нисък приоритет на разговор от менюто му, за да го намерите тук.
list-loading = Разговорите се зареждат
list-loading-about = Появяват се тук, докато сървърът ги изпраща.
list-offline = Вие сте офлайн
list-offline-about = Разговорите ви ще се появят тук, щом се свържете.
list-signed-out-about = Влезте отново, за да видите разговорите си.
list-empty = Още няма разговори
list-no-messages = Още няма съобщения
list-wants-chat = Иска да си пише с вас
list-wants-contact = Иска да ви добави като контакт
list-invited-by = { $name } ви покани
list-invited = Имате покана
list-mentioned = { $name }, споменава ви
list-unread = { $name }, непрочетено

## The menu of a conversation in the list

row-move-up = Преместване нагоре
row-move-down = Преместване надолу
row-add-favourite = Добавяне към любими
row-remove-favourite = Премахване от любими
row-low-priority = Нисък приоритет
row-normal-priority = Връщане към нормален приоритет
row-notifications = Известия…
row-mark-read = Отбелязване като прочетено
row-mark-unread = Отбелязване като непрочетено
notify-default = По подразбиране
notify-all = Всички съобщения
notify-mentions = Само споменавания
notify-off = Изключени
leave-room = Напускане на { $name }…
leave-chat = Напускане на този чат…
leave-room-ask = Да напуснете ли { $name }? Вече няма да получавате съобщения оттам.
leave-chat-ask = Да напуснете ли чата с { $name }? Вече няма да получавате съобщения от този човек.
leave-everywhere = Другите ви устройства също го напускат.
leave-forgotten = По-ранните също изчезват от всичките ви устройства.

## Above the messages

header-thread = Нишка
header-identity-changed = Самоличността е променена
header-call = Обаждане
header-search = Търсене в този разговор
header-go-to-day = Към определен ден
header-follow-thread = Известия за отговори в тази нишка
header-unfollow-thread = Без известия за тази нишка
side-info = Информация
side-members = Членове
header-more = Още
header-show-members = Показване на списъка с членове
header-hide-members = Скриване на списъка с членове
header-server-notices = Съобщения от вашия сървър
header-contact-requested = Заявката за контакт е изпратена

## A conversation

offline = Вие сте офлайн.
offline-because = Вие сте офлайн: { $reason }.
typing-one = { $a } пише…
typing-two = { $a } и { $b } пишат…
typing-three = { $a }, { $b } и { $c } пишат…
typing-many = Няколко души пишат…
new-messages = { $count ->
    [one] { $count } ново съобщение
   *[other] { $count } нови съобщения
}
new-messages-many = Над 999 нови съобщения
new-messages-go = { $messages }. Към първото
jump-to-newest = Към най-новото съобщение
invite-chat = { $name } иска да си пише с вас.
invite-room-by = { $name } ви покани в { $room }.
invite-room = Поканени сте в { $room }.
invite-block = Блокиране…
contact-asks = { $address } иска да ви добави като контакт. Ако приемете, този човек ще вижда кога сте на линия.
contact-missing = { $name } не е сред контактите ви.
contact-add = Добавяне на контакт
knock-waiting = Поискахте да се присъедините към { $room }. Ще можете да четете и пишете тук, щом някой член ви пусне.
knock-cancel = Отказ от заявката
visit-ask = Искане за присъединяване
visit-reading = Четете тази стая, без да сте в нея.
read-only = Тук можете само да четете.
history-loading = Историята се зарежда…
messages-loading = Съобщенията се зареждат
messages-loading-about = Ще се появят тук след малко.
messages-empty = Още няма съобщения
messages-empty-request = Отговорете на заявката на { $name } по-горе или първо поздравете.
messages-start = Това е началото на { $name }
messages-start-room = Поздравете или споделете нещо с всички.
messages-start-chat = Тук се показват съобщенията, които изпращате на { $name }.
threads-loading = Нишките се зареждат…
threads-empty = Още няма нишки
threads-empty-about = Изберете „Отговор в нишка“ от менюто на съобщение, за да започнете.
threads-failed = Нишките не можаха да се заредят.
threads-more = Зареждане на още нишки
pick-conversation = Изберете разговор
pick-conversation-about = Изберете разговор вляво или натиснете { $shortcut }, за да го намерите по име. Alt+↑ и Alt+↓ се движат по списъка.
pick-find = Търсене ({ $shortcut })
no-account = Още няма профил
no-account-about = Добавете профил, за да започнете да си пишете.

## A message

message-new = Нови съобщения
message-not-sent = Не е изпратено
message-retry = Не е изпратено. Нов опит
message-delivered = Доставено
message-read-by = Прочетено от { $names }
message-not-encrypted = Не е шифровано
message-in-thread = В нишка
message-open-thread = Отваряне на нишката, { $replies }
message-locked = Това съобщение не можа да се дешифрира.
message-locked-help = Показване на помощ за дешифрирането
message-locked-help-hide = Скриване на помощта за дешифрирането
message-locked-about = Ключът може още да пристигне. Ако съобщението остане заключено, помолете подателя да го изпрати отново.
message-verify = Потвърждаване на това устройство
message-edited = Редактирано. Показване на историята на редакциите
message-history = История на редакциите
message-edited-mark = (редактирано)
message-uploading = Качване…
message-downloading = Изтегляне… { $progress }
image-load = Зареждане на изображението
image-loading = Изображението се зарежда…
image-broken = Изображението не може да се покаже
show-sticker = Показване на стикера
show-picture = Показване на изображението
show-video = Показване на видеото
show-audio = Показване на звука
show-file = Показване на файла
spoiler = Спойлер
spoiler-because = Спойлер: { $reason }
names-and = { $names } и { $last }
names-more = { $names } и още { $count }
reacted-with = { $names }: реакция { $emoji }

## The menu of a message

menu-delete-ask = Да се изтрие ли това съобщение за всички?
menu-more-reactions = Още реакции
menu-react = Реакция с { $emoji }
menu-reply-thread = Отговор в нишка
menu-who-reacted = Кой е реагирал
menu-edit = Редактиране
menu-copy-text = Копиране на текста
menu-copy-link = Копиране на връзката
menu-show-pictures = Показване на изображенията
menu-show-emoji = Показване на персонализираните емоджита
menu-forward = Препращане
menu-add-stickers = Добавяне на пакета стикери
menu-save-file = Запазване на { $name }
menu-pin = Закачане
menu-unpin = Откачане
menu-report = Докладване
menu-translate = Превод

## Translating a message

translating = Превежда се…
translation-downloading = Изтегля се нужното за този език, { $megabytes } MB…
translation-from = Преведено, език на оригинала: { $language }
translation-hide = Скриване
translation-hide-label = Скриване на превода
translation-unknown = Езикът на това съобщение не можа да се разпознае.
translation-same = Това съобщение вече е на вашия език.
translation-none = Още няма превод на вашия език.
translation-download-failed = Нужното за този език не можа да се изтегли. Проверете връзката си и опитайте отново.
translation-failed = Това съобщение не можа да се преведе.

## Writing a message

write-message = Съобщение
write-message-to = Съобщение до { $name }
write-thread = Отговор в нишката
write-attach = Прикачване
write-emoji = Емоджи
write-record = Записване на гласово съобщение
write-send = Изпращане
write-nothing = Напишете съобщение, за да го изпратите
write-everyone = Всички тук
write-mention = Споменаване на { $name }
write-replying = Отговор на { $name }
write-cancel-reply = Отказ от отговора
write-editing = Редактирате съобщението си
write-cancel-edit = Отказ от редактирането
write-remove-file = Премахване на файла
write-spoiler = Изпращане като спойлер
write-spoiler-reason = Причина за спойлера
write-together = Изпращане като едно съобщение
preview = Преглед
preview-add = Добавяне на преглед на { $site }
preview-loading = Прегледът на { $site } се зарежда…
preview-none = { $site } няма преглед
preview-remove = Премахване на прегледа

## Settings: the pages

page-profile = Лични данни
page-privacy = Поверителност и сигурност
page-sessions = Сесии
page-account = Профил
page-device = Това устройство
page-app = Това приложение

## Settings: the parts of the pages

part-profile = Как ви виждат другите
part-notifies = За какво получавате известия
part-closed = Докато приложението е затворено
part-read-receipts = Потвърждения за прочитане
part-delivered-receipts = Потвърждения за доставка
part-encryption = Шифроване и възстановяване
part-key-recipients = Кой може да чете шифрованите съобщения
part-keys = Ключове за съобщенията
part-invitations = Покани
part-pictures = Изображения и видеа
part-ignored = Игнорирани хора
part-blocked = Блокирани хора
part-lists = Списъци с хора, които да се избягват
part-sessions = Къде сте влезли
part-signed-out = Докато сте излезли отвсякъде
part-sign-out-everywhere = Изход отвсякъде
part-addresses = Имейл и телефон
part-password = Парола
part-support = Помощ от вашия сървър
part-delete = Изтриване на профила
part-theme = Тема
part-size = Размер
part-messages = Съобщения
part-list = Списък с разговори
part-clock = Часовник
part-avatar = Картинка на профила на това устройство
part-search = Търсене на съобщения
part-passphrase = Парола фраза
part-language = Език
part-backup = Резервно копие
part-about = Относно

## Settings: receipts

read-receipts-send = Изпращане на потвърждения за прочитане
read-receipts-send-about = Другите виждат докъде сте прочели по отметките на съобщенията си
read-receipts-private = Потвържденията за прочитане остават лични
read-receipts-private-about = Другите ви устройства пак знаят какво сте прочели, но другите хора не
read-receipts-off = Без потвърждения за прочитане
read-receipts-off-about = Другите не виждат какво сте прочели
delivered-receipts-send = Изпращане на потвърждения за доставка
delivered-receipts-send-about = Другите виждат кога съобщенията им стигат до това устройство
delivered-receipts-off = Без потвърждения за доставка
delivered-receipts-off-about = Другите не научават кога пристигат съобщенията им

## Settings: this app

theme-system = Като системата
theme-light = Светла
theme-dark = Тъмна
messages-roomy = Просторно
messages-compact = Сбито
list-names = Имена
list-pictures = Картинки и последни съобщения
clock-24 = 24 часа
clock-12 = 12 часа
size-smaller = По-малко
size-larger = По-голямо
size-reset = Нулиране
language-about = Което още не е преведено, е на английски. Съобщенията, които превеждате от менюто им, също ще са на този език.
backup-about-matrix = Запазва профилите, настройките и черновите ви в един файл, защитен с парола фраза от поне 8 знака. Ключовете за шифроване не са в него: където го възстановите, се появява ново устройство, на което влизате и което чете по-ранните съобщения с вашия ключ за възстановяване.
backup-about-xmpp = Запазва профилите ви с паролите им, настройките и черновите ви в един файл, защитен с парола фраза от поне 8 знака. Ключовете за шифроване не са в него: където го възстановите, се появява ново устройство, което не може да чете по-ранните шифровани съобщения.
backup-passphrase = Парола фраза на резервното копие
backup-export = Експортиране на копието
backup-restore = Възстановяване от копие
