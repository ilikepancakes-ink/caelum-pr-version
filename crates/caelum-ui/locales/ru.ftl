# Русский

## Used in many places

cancel = Отмена
back = Назад
back-to-conversation = Назад к беседе
delete = Удалить
delete-ask = Удалить…
save = Сохранить
reply = Ответить
join = Войти
leave = Выйти
accept = Принять
decline = Отклонить
try-again = Повторить
close = Закрыть
settings = Настройки
sign-out = Выйти из аккаунта
sign-in-again = Войти снова
threads = Ветки
notifications = Уведомления
you = Вы
members = { $count ->
    [one] { $count } участник
    [few] { $count } участника
    [many] { $count } участников
   *[other] { $count } участника
}
replies = { $count ->
    [one] { $count } ответ
    [few] { $count } ответа
    [many] { $count } ответов
   *[other] { $count } ответа
}
presence-online = В сети
presence-away = Нет на месте
presence-busy = Не беспокоить
presence-offline = Не в сети

## Days

today = Сегодня
yesterday = Вчера
date-long = %A, %-d %B
date-long-year = %-d %B %Y
date-short = %-d %b
date-short-year = %b %Y

## The list of conversations

list-not-joined = Без входа
list-requests = Запросы
list-favourites = Избранное
list-direct = Личные сообщения
list-rooms = Комнаты
list-group-chats = Групповые чаты
list-low-priority = Низкий приоритет
list-home = Главная
list-all = Все
list-only-unread = Непрочитанные
list-find = Найти беседу
list-clear-search = Очистить поиск
list-new = Новая беседа
list-start-chat = Начать чат
list-add-contact = Добавить контакт
list-join-room = Войти в комнату или создать её
list-join-group-chat = Войти в групповой чат или создать его
list-no-matches = Ничего не найдено
list-no-matches-about = Здесь нет беседы с названием «{ $query }».
list-all-read = Всё прочитано
list-all-read-about = В беседах здесь нет непрочитанных сообщений.
list-low-empty = Нет бесед с низким приоритетом
list-low-empty-about = Задайте беседе низкий приоритет в её меню, чтобы найти её здесь.
list-loading = Загрузка бесед
list-loading-about = Они появляются здесь по мере того, как их присылает сервер.
list-offline = Вы не в сети
list-offline-about = Ваши беседы появятся здесь, когда установится соединение.
list-signed-out-about = Войдите снова, чтобы увидеть свои беседы.
list-empty = Бесед пока нет
list-no-messages = Сообщений пока нет
list-wants-chat = Хочет начать с вами чат
list-wants-contact = Хочет добавить вас в контакты
list-invited-by = Вас приглашает { $name }
list-invited = У вас приглашение
list-mentioned = { $name }, есть упоминание о вас
list-unread = { $name }, не прочитано

## The menu of a conversation in the list

row-move-up = Переместить вверх
row-move-down = Переместить вниз
row-add-favourite = Добавить в избранное
row-remove-favourite = Убрать из избранного
row-low-priority = Низкий приоритет
row-normal-priority = Вернуть обычный приоритет
row-notifications = Уведомления…
row-mark-read = Отметить как прочитанное
row-mark-unread = Отметить как непрочитанное
notify-default = По умолчанию
notify-all = Все сообщения
notify-mentions = Только упоминания
notify-off = Выключены
leave-room = Выйти: { $name }…
leave-chat = Выйти из этого чата…
leave-room-ask = Выйти: { $name }? Вы больше не будете получать оттуда сообщения.
leave-chat-ask = Выйти из чата ({ $name })? Вы больше не будете получать сообщения этого человека.
leave-everywhere = Другие ваши устройства тоже выйдут.
leave-forgotten = Прежние сообщения тоже исчезнут на всех ваших устройствах.

## Above the messages

header-thread = Ветка
header-identity-changed = Личность изменилась
header-call = Позвонить
header-search = Искать в этой беседе
header-go-to-day = Перейти к дате
header-follow-thread = Уведомлять об ответах в этой ветке
header-unfollow-thread = Не уведомлять об этой ветке
side-info = Сведения
side-members = Участники
header-more = Ещё
header-show-members = Показать список участников
header-hide-members = Скрыть список участников
header-server-notices = Уведомления вашего сервера
header-contact-requested = Запрос на добавление отправлен

## A conversation

offline = Вы не в сети.
offline-because = Вы не в сети: { $reason }.
typing-one = { $a } печатает…
typing-two = { $a } и { $b } печатают…
typing-three = { $a }, { $b } и { $c } печатают…
typing-many = Несколько человек печатают…
new-messages = { $count ->
    [one] { $count } новое сообщение
    [few] { $count } новых сообщения
    [many] { $count } новых сообщений
   *[other] { $count } нового сообщения
}
new-messages-many = Более 999 новых сообщений
new-messages-go = { $messages }. Перейти к первому
jump-to-newest = Перейти к последнему сообщению
invite-chat = { $name } хочет начать с вами чат.
invite-room-by = { $name } приглашает вас: { $room }.
invite-room = Вас пригласили: { $room }.
invite-block = Заблокировать…
contact-asks = { $address } хочет добавить вас в контакты. Если вы согласитесь, этот человек будет видеть, когда вы в сети.
contact-missing = { $name } нет в ваших контактах.
contact-add = Добавить контакт
knock-waiting = Вы попросили разрешения войти: { $room }. Вы сможете читать и писать здесь, когда кто-нибудь из участников вас впустит.
knock-cancel = Отменить запрос
visit-ask = Попросить разрешения войти
visit-reading = Вы читаете эту комнату, не входя в неё.
read-only = Здесь можно только читать.
history-loading = Загрузка истории…
messages-loading = Загрузка сообщений
messages-loading-about = Они появятся здесь через мгновение.
messages-empty = Сообщений пока нет
messages-empty-request = Ответьте на запрос выше ({ $name }) или сначала поздоровайтесь.
messages-start = Это начало: { $name }
messages-start-room = Поздоровайтесь или поделитесь чем-нибудь со всеми.
messages-start-chat = Здесь появляются ваши сообщения. Их получает { $name }.
threads-loading = Загрузка веток…
threads-empty = Веток пока нет
threads-empty-about = Чтобы начать ветку, выберите «Ответить в ветке» в меню сообщения.
threads-failed = Не удалось загрузить ветки.
threads-more = Загрузить ещё ветки
pick-conversation = Выберите беседу
pick-conversation-about = Выберите беседу слева или нажмите { $shortcut }, чтобы найти её по названию. Alt+↑ и Alt+↓ перемещают по списку.
pick-find = Найти ({ $shortcut })
no-account = Аккаунтов пока нет
no-account-about = Добавьте аккаунт, чтобы начать общение.

## A message

message-new = Новые сообщения
message-not-sent = Не отправлено
message-retry = Не отправлено. Повторить
message-delivered = Доставлено
message-read-by = Прочитали: { $names }
message-not-encrypted = Не зашифровано
message-in-thread = В ветке
message-open-thread = Открыть ветку, { $replies }
message-locked = Не удалось расшифровать это сообщение.
message-locked-help = Показать справку о расшифровке
message-locked-help-hide = Скрыть справку о расшифровке
message-locked-about = Ключ ещё может прийти. Если сообщение останется закрытым, попросите отправителя прислать его снова.
message-verify = Подтвердить это устройство
message-edited = Изменено. Показать историю изменений
message-history = История изменений
message-edited-mark = (изменено)
message-uploading = Загрузка на сервер…
message-downloading = Скачивание… { $progress }
image-load = Загрузить изображение
image-loading = Загрузка изображения…
image-broken = Не удаётся показать изображение
show-sticker = Показать стикер
show-picture = Показать изображение
show-video = Показать видео
show-audio = Показать аудио
show-file = Показать файл
spoiler = Спойлер
spoiler-because = Спойлер: { $reason }
names-and = { $names } и { $last }
names-more = { $names } и ещё { $count }
reacted-with = { $names }: реакция { $emoji }

## The menu of a message

menu-delete-ask = Удалить это сообщение у всех?
menu-more-reactions = Другие реакции
menu-react = Отреагировать: { $emoji }
menu-reply-thread = Ответить в ветке
menu-who-reacted = Кто отреагировал
menu-edit = Изменить
menu-copy-text = Копировать текст
menu-copy-link = Копировать ссылку
menu-show-pictures = Показать изображения
menu-show-emoji = Показать свои эмодзи
menu-forward = Переслать
menu-add-stickers = Добавить набор стикеров
menu-save-file = Сохранить { $name }
menu-pin = Закрепить
menu-unpin = Открепить
menu-report = Пожаловаться
menu-translate = Перевести

## Translating a message

translating = Перевод…
translation-downloading = Скачивание данных для этого языка, { $megabytes } МБ…
translation-from = Переведено, язык оригинала: { $language }
translation-hide = Скрыть
translation-hide-label = Скрыть перевод
translation-unknown = Не удалось определить язык этого сообщения.
translation-same = Это сообщение уже на вашем языке.
translation-none = Перевода на ваш язык пока нет.
translation-download-failed = Не удалось скачать данные для этого языка. Проверьте соединение и повторите попытку.
translation-failed = Не удалось перевести это сообщение.

## Writing a message

write-message = Сообщение
write-message-to = Сообщение для: { $name }
write-thread = Ответить в ветке
write-attach = Прикрепить
write-emoji = Эмодзи
write-record = Записать голосовое сообщение
write-send = Отправить
write-nothing = Напишите сообщение, чтобы отправить его
write-everyone = Все присутствующие
write-mention = Упомянуть: { $name }
write-replying = Ответ: { $name }
write-cancel-reply = Отменить ответ
write-editing = Вы изменяете своё сообщение
write-cancel-edit = Отменить изменение
write-remove-file = Убрать файл
write-spoiler = Отправить как спойлер
write-spoiler-reason = Причина спойлера
write-together = Отправить одним сообщением
preview = Предпросмотр
preview-add = Добавить предпросмотр { $site }
preview-loading = Загрузка предпросмотра { $site }…
preview-none = У { $site } нет предпросмотра
preview-remove = Убрать предпросмотр

## Settings: the pages

page-profile = Профиль
page-privacy = Конфиденциальность и безопасность
page-sessions = Сеансы
page-account = Аккаунт
page-device = Это устройство
page-app = Это приложение

## Settings: the parts of the pages

part-profile = Как вас видят другие
part-notifies = О чём вас уведомлять
part-closed = Когда приложение закрыто
part-read-receipts = Отчёты о прочтении
part-delivered-receipts = Отчёты о доставке
part-encryption = Шифрование и восстановление
part-key-recipients = Кто может читать зашифрованные сообщения
part-keys = Ключи сообщений
part-invitations = Приглашения
part-pictures = Изображения и видео
part-ignored = Игнорируемые люди
part-blocked = Заблокированные люди
part-lists = Списки людей, которых стоит избегать
part-sessions = Где вы вошли в аккаунт
part-signed-out = Когда вы вышли везде
part-sign-out-everywhere = Выйти везде
part-addresses = Почта и телефон
part-password = Пароль
part-support = Помощь вашего сервера
part-delete = Удалить аккаунт
part-theme = Тема
part-size = Размер
part-messages = Сообщения
part-list = Список бесед
part-clock = Часы
part-avatar = Картинка аккаунта на этом устройстве
part-search = Поиск сообщений
part-passphrase = Парольная фраза
part-language = Язык
part-backup = Резервная копия
part-about = О приложении

## Settings: receipts

read-receipts-send = Отправлять отчёты о прочтении
read-receipts-send-about = Другие видят по галочкам у своих сообщений, докуда вы дочитали
read-receipts-private = Не показывать отчёты о прочтении другим
read-receipts-private-about = Другие ваши устройства по-прежнему знают, что вы прочитали, а другие люди нет
read-receipts-off = Не отправлять отчёты о прочтении
read-receipts-off-about = Другие не видят, что вы прочитали
delivered-receipts-send = Отправлять отчёты о доставке
delivered-receipts-send-about = Другие видят, когда их сообщения приходят на это устройство
delivered-receipts-off = Не отправлять отчёты о доставке
delivered-receipts-off-about = Другие не узнают, когда приходят их сообщения

## Settings: this app

theme-system = Как в системе
theme-light = Светлая
theme-dark = Тёмная
messages-roomy = Просторно
messages-compact = Компактно
list-names = Имена
list-pictures = Картинки и последние сообщения
clock-24 = 24 часа
clock-12 = 12 часов
size-smaller = Меньше
size-larger = Больше
size-reset = Сбросить
language-about = То, что ещё не переведено, показано на английском. Сообщения, которые вы переводите через их меню, тоже будут на этом языке.
backup-about-matrix = Сохраняет ваши аккаунты, настройки и черновики в одном файле, защищённом парольной фразой не короче 8 символов. Ключей шифрования в нём нет: при восстановлении появится новое устройство, на котором вы войдёте в аккаунт и которое прочитает прежние сообщения с вашим ключом восстановления.
backup-about-xmpp = Сохраняет ваши аккаунты с паролями, настройки и черновики в одном файле, защищённом парольной фразой не короче 8 символов. Ключей шифрования в нём нет: при восстановлении появится новое устройство, которое не сможет прочитать прежние зашифрованные сообщения.
backup-passphrase = Парольная фраза резервной копии
backup-export = Экспортировать копию
backup-restore = Восстановить копию
