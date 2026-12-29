// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! Interface languages and their strings.
//!
//! Every language carries every string; [`t`] falls back to English
//! only for a language value that cannot exist, so a missing
//! translation is a compile-time shape error, not a runtime surprise.
//! Strings are short interface labels: settings pages and sections,
//! the picker tabs, message-menu actions, receipts, backup and the
//! sign-in page. Longer sentences stay in English until they are
//! worth translating properly.

/// A language the interface can be shown in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Language {
    /// Bosnian.
    Bs,
    /// Croatian.
    Hr,
    /// Macedonian.
    Mk,
    /// Serbian.
    Sr,
    /// Slovak.
    Sk,
    /// English.
    #[default]
    En,
    /// Japanese.
    Ja,
    /// Korean.
    Ko,
    /// Chinese.
    Zh,
    /// Hindi.
    Hi,
    /// French.
    Fr,
    /// Russian.
    Ru,
    /// Estonian.
    Et,
    /// Dutch.
    Nl,
    /// German.
    De,
    /// Finnish.
    Fi,
    /// Danish.
    Da,
    /// Spanish.
    Es,
    /// Bulgarian.
    Bg,
}

impl Language {
    /// Every language, in the order the picker offers them.
    pub const ALL: [Language; 19] = [
        Language::Bs,
        Language::Hr,
        Language::Mk,
        Language::Sr,
        Language::Sk,
        Language::En,
        Language::Ja,
        Language::Ko,
        Language::Zh,
        Language::Hi,
        Language::Fr,
        Language::Ru,
        Language::Et,
        Language::Nl,
        Language::De,
        Language::Fi,
        Language::Da,
        Language::Es,
        Language::Bg,
    ];

    /// The BCP 47 primary language subtag, as stored in display.json.
    pub fn code(self) -> &'static str {
        match self {
            Language::Bs => "bs",
            Language::Hr => "hr",
            Language::Mk => "mk",
            Language::Sr => "sr",
            Language::Sk => "sk",
            Language::En => "en",
            Language::Ja => "ja",
            Language::Ko => "ko",
            Language::Zh => "zh",
            Language::Hi => "hi",
            Language::Fr => "fr",
            Language::Ru => "ru",
            Language::Et => "et",
            Language::Nl => "nl",
            Language::De => "de",
            Language::Fi => "fi",
            Language::Da => "da",
            Language::Es => "es",
            Language::Bg => "bg",
        }
    }

    /// The language a stored code names; English for anything unknown,
    /// so an old or hand-edited display.json cannot break startup.
    pub fn from_code(code: &str) -> Language {
        match code.trim().to_ascii_lowercase().split(['-', '_']).next() {
            Some("bs") => Language::Bs,
            Some("hr") => Language::Hr,
            Some("mk") => Language::Mk,
            Some("sr") => Language::Sr,
            Some("sk") => Language::Sk,
            Some("en") => Language::En,
            Some("ja") => Language::Ja,
            Some("ko") => Language::Ko,
            Some("zh") => Language::Zh,
            Some("hi") => Language::Hi,
            Some("fr") => Language::Fr,
            Some("ru") => Language::Ru,
            Some("et") => Language::Et,
            Some("nl") => Language::Nl,
            Some("de") => Language::De,
            Some("fi") => Language::Fi,
            Some("da") => Language::Da,
            Some("es") => Language::Es,
            Some("bg") => Language::Bg,
            _ => Language::En,
        }
    }

    /// The language's name in English.
    pub fn name(self) -> &'static str {
        match self {
            Language::Bs => "Bosnian",
            Language::Hr => "Croatian",
            Language::Mk => "Macedonian",
            Language::Sr => "Serbian",
            Language::Sk => "Slovak",
            Language::En => "English",
            Language::Ja => "Japanese",
            Language::Ko => "Korean",
            Language::Zh => "Chinese",
            Language::Hi => "Hindi",
            Language::Fr => "French",
            Language::Ru => "Russian",
            Language::Et => "Estonian",
            Language::Nl => "Dutch",
            Language::De => "German",
            Language::Fi => "Finnish",
            Language::Da => "Danish",
            Language::Es => "Spanish",
            Language::Bg => "Bulgarian",
        }
    }

    /// The language's name in itself, for the picker.
    pub fn native_name(self) -> &'static str {
        match self {
            Language::Bs => "Bosanski",
            Language::Hr => "Hrvatski",
            Language::Mk => "Македонски",
            Language::Sr => "Српски",
            Language::Sk => "Slovenčina",
            Language::En => "English",
            Language::Ja => "日本語",
            Language::Ko => "한국어",
            Language::Zh => "中文",
            Language::Hi => "हिन्दी",
            Language::Fr => "Français",
            Language::Ru => "Русский",
            Language::Et => "Eesti",
            Language::Nl => "Nederlands",
            Language::De => "Deutsch",
            Language::Fi => "Suomi",
            Language::Da => "Dansk",
            Language::Es => "Español",
            Language::Bg => "Български",
        }
    }
}

/// One interface string, by what it labels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Str {
    Settings,
    Profile,
    Notifications,
    Privacy,
    Sessions,
    Account,
    App,
    SignIn,
    SignOut,
    Search,
    Translate,
    CopyText,
    SaveGif,
    RemoveSavedGif,
    Emoji,
    Gifs,
    Stickers,
    Saved,
    Trending,
    ReadReceipts,
    DeliveredReceipts,
    Language,
    Backup,
    ExportBackup,
    ImportBackup,
    RestoreBackup,
    Cancel,
    Save,
    Remove,
    Delete,
    Edit,
    Reply,
    Forward,
    React,
    Message,
    Send,
    Attach,
    Back,
    Done,
    Close,
    AddAccount,
    Password,
    Username,
    Server,
    SearchGifs,
    Translating,
    ShowOriginal,
    Appearance,
    Theme,
}

impl Str {
    /// Every string, for tests and for completeness checks.
    pub const ALL: [Str; 49] = [
        Str::Settings,
        Str::Profile,
        Str::Notifications,
        Str::Privacy,
        Str::Sessions,
        Str::Account,
        Str::App,
        Str::SignIn,
        Str::SignOut,
        Str::Search,
        Str::Translate,
        Str::CopyText,
        Str::SaveGif,
        Str::RemoveSavedGif,
        Str::Emoji,
        Str::Gifs,
        Str::Stickers,
        Str::Saved,
        Str::Trending,
        Str::ReadReceipts,
        Str::DeliveredReceipts,
        Str::Language,
        Str::Backup,
        Str::ExportBackup,
        Str::ImportBackup,
        Str::RestoreBackup,
        Str::Cancel,
        Str::Save,
        Str::Remove,
        Str::Delete,
        Str::Edit,
        Str::Reply,
        Str::Forward,
        Str::React,
        Str::Message,
        Str::Send,
        Str::Attach,
        Str::Back,
        Str::Done,
        Str::Close,
        Str::AddAccount,
        Str::Password,
        Str::Username,
        Str::Server,
        Str::SearchGifs,
        Str::Translating,
        Str::ShowOriginal,
        Str::Appearance,
        Str::Theme,
    ];
}

/// The string `key` in `lang`.
pub fn t(lang: Language, key: Str) -> &'static str {
    strings(lang)[key as usize]
}

fn strings(lang: Language) -> &'static [&'static str; 49] {
    match lang {
        Language::Bs => &[
            "Postavke",                    // Settings
            "Profil",                      // Profile
            "Obavijesti",                  // Notifications
            "Privatnost",                  // Privacy
            "Sesije",                      // Sessions
            "Račun",                       // Account
            "Aplikacija",                  // App
            "Prijava",                     // SignIn
            "Odjava",                      // SignOut
            "Pretraži",                    // Search
            "Prevedi",                     // Translate
            "Kopiraj tekst",               // CopyText
            "Sačuvaj GIF",                 // SaveGif
            "Ukloni iz sačuvanih GIF-ova", // RemoveSavedGif
            "Emodžiji",                    // Emoji
            "GIF-ovi",                     // Gifs
            "Naljepnice",                  // Stickers
            "Sačuvano",                    // Saved
            "U trendu",                    // Trending
            "Potvrde o čitanju",           // ReadReceipts
            "Potvrde o isporuci",          // DeliveredReceipts
            "Jezik",                       // Language
            "Sigurnosna kopija",           // Backup
            "Izvezi sigurnosnu kopiju",    // ExportBackup
            "Uvezi sigurnosnu kopiju",     // ImportBackup
            "Vrati sigurnosnu kopiju",     // RestoreBackup
            "Otkaži",                      // Cancel
            "Sačuvaj",                     // Save
            "Ukloni",                      // Remove
            "Obriši",                      // Delete
            "Uredi",                       // Edit
            "Odgovori",                    // Reply
            "Proslijedi",                  // Forward
            "Reaguj",                      // React
            "Poruka",                      // Message
            "Pošalji",                     // Send
            "Priloži",                     // Attach
            "Nazad",                       // Back
            "Gotovo",                      // Done
            "Zatvori",                     // Close
            "Dodaj račun",                 // AddAccount
            "Lozinka",                     // Password
            "Korisničko ime",              // Username
            "Server",                      // Server
            "Pretraži GIF-ove",            // SearchGifs
            "Prevodim…",                   // Translating
            "Prikaži original",            // ShowOriginal
            "Izgled",                      // Appearance
            "Tema",                        // Theme
        ],
        Language::Hr => &[
            "Postavke",                      // Settings
            "Profil",                        // Profile
            "Obavijesti",                    // Notifications
            "Privatnost",                    // Privacy
            "Sesije",                        // Sessions
            "Račun",                         // Account
            "Aplikacija",                    // App
            "Prijava",                       // SignIn
            "Odjava",                        // SignOut
            "Pretraži",                      // Search
            "Prevedi",                       // Translate
            "Kopiraj tekst",                 // CopyText
            "Spremi GIF",                    // SaveGif
            "Ukloni iz spremljenih GIF-ova", // RemoveSavedGif
            "Emotikoni",                     // Emoji
            "GIF-ovi",                       // Gifs
            "Naljepnice",                    // Stickers
            "Spremljeno",                    // Saved
            "U trendu",                      // Trending
            "Potvrde o čitanju",             // ReadReceipts
            "Potvrde o dostavi",             // DeliveredReceipts
            "Jezik",                         // Language
            "Sigurnosna kopija",             // Backup
            "Izvezi sigurnosnu kopiju",      // ExportBackup
            "Uvezi sigurnosnu kopiju",       // ImportBackup
            "Vrati sigurnosnu kopiju",       // RestoreBackup
            "Odustani",                      // Cancel
            "Spremi",                        // Save
            "Ukloni",                        // Remove
            "Izbriši",                       // Delete
            "Uredi",                         // Edit
            "Odgovori",                      // Reply
            "Proslijedi",                    // Forward
            "Reagiraj",                      // React
            "Poruka",                        // Message
            "Pošalji",                       // Send
            "Priloži",                       // Attach
            "Natrag",                        // Back
            "Gotovo",                        // Done
            "Zatvori",                       // Close
            "Dodaj račun",                   // AddAccount
            "Lozinka",                       // Password
            "Korisničko ime",                // Username
            "Poslužitelj",                   // Server
            "Pretraži GIF-ove",              // SearchGifs
            "Prevodim…",                     // Translating
            "Prikaži izvornik",              // ShowOriginal
            "Izgled",                        // Appearance
            "Tema",                          // Theme
        ],
        Language::Mk => &[
            "Поставки",                       // Settings
            "Профил",                         // Profile
            "Известувања",                    // Notifications
            "Приватност",                     // Privacy
            "Сесии",                          // Sessions
            "Сметка",                         // Account
            "Апликација",                     // App
            "Најава",                         // SignIn
            "Одјава",                         // SignOut
            "Барај",                          // Search
            "Преведи",                        // Translate
            "Копирај текст",                  // CopyText
            "Зачувај GIF",                    // SaveGif
            "Отстрани од зачуваните GIF-ови", // RemoveSavedGif
            "Емоџи",                          // Emoji
            "GIF-ови",                        // Gifs
            "Стикери",                        // Stickers
            "Зачувани",                       // Saved
            "Во тренд",                       // Trending
            "Потврди за читање",              // ReadReceipts
            "Потврди за испорака",            // DeliveredReceipts
            "Јазик",                          // Language
            "Резервна копија",                // Backup
            "Извези резервна копија",         // ExportBackup
            "Увези резервна копија",          // ImportBackup
            "Врати резервна копија",          // RestoreBackup
            "Откажи",                         // Cancel
            "Зачувај",                        // Save
            "Отстрани",                       // Remove
            "Избриши",                        // Delete
            "Уреди",                          // Edit
            "Одговори",                       // Reply
            "Проследи",                       // Forward
            "Реагирај",                       // React
            "Порака",                         // Message
            "Испрати",                        // Send
            "Прикачи",                        // Attach
            "Назад",                          // Back
            "Готово",                         // Done
            "Затвори",                        // Close
            "Додај сметка",                   // AddAccount
            "Лозинка",                        // Password
            "Корисничко име",                 // Username
            "Сервер",                         // Server
            "Барај GIF-ови",                  // SearchGifs
            "Се преведува…",                  // Translating
            "Прикажи оригинал",               // ShowOriginal
            "Изглед",                         // Appearance
            "Тема",                           // Theme
        ],
        Language::Sr => &[
            "Подешавања",                  // Settings
            "Профил",                      // Profile
            "Обавештења",                  // Notifications
            "Приватност",                  // Privacy
            "Сесије",                      // Sessions
            "Налог",                       // Account
            "Апликација",                  // App
            "Пријава",                     // SignIn
            "Одјава",                      // SignOut
            "Претражи",                    // Search
            "Преведи",                     // Translate
            "Копирај текст",               // CopyText
            "Сачувај GIF",                 // SaveGif
            "Уклони из сачуваних GIF-ова", // RemoveSavedGif
            "Емоџији",                     // Emoji
            "GIF-ови",                     // Gifs
            "Стикери",                     // Stickers
            "Сачувано",                    // Saved
            "У тренду",                    // Trending
            "Потврде о читању",            // ReadReceipts
            "Потврде о испоруци",          // DeliveredReceipts
            "Језик",                       // Language
            "Резервна копија",             // Backup
            "Извези резервну копију",      // ExportBackup
            "Увези резервну копију",       // ImportBackup
            "Врати резервну копију",       // RestoreBackup
            "Откажи",                      // Cancel
            "Сачувај",                     // Save
            "Уклони",                      // Remove
            "Обриши",                      // Delete
            "Уреди",                       // Edit
            "Одговори",                    // Reply
            "Проследи",                    // Forward
            "Реагуј",                      // React
            "Порука",                      // Message
            "Пошаљи",                      // Send
            "Приложи",                     // Attach
            "Назад",                       // Back
            "Готово",                      // Done
            "Затвори",                     // Close
            "Додај налог",                 // AddAccount
            "Лозинка",                     // Password
            "Корисничко име",              // Username
            "Сервер",                      // Server
            "Претражи GIF-ове",            // SearchGifs
            "Преводим…",                   // Translating
            "Прикажи оригинал",            // ShowOriginal
            "Изглед",                      // Appearance
            "Тема",                        // Theme
        ],
        Language::Sk => &[
            "Nastavenia",                   // Settings
            "Profil",                       // Profile
            "Upozornenia",                  // Notifications
            "Súkromie",                     // Privacy
            "Relácie",                      // Sessions
            "Účet",                         // Account
            "Aplikácia",                    // App
            "Prihlásiť sa",                 // SignIn
            "Odhlásiť sa",                  // SignOut
            "Hľadať",                       // Search
            "Preložiť",                     // Translate
            "Kopírovať text",               // CopyText
            "Uložiť GIF",                   // SaveGif
            "Odstrániť z uložených GIF-ov", // RemoveSavedGif
            "Emoji",                        // Emoji
            "GIF-y",                        // Gifs
            "Nálepky",                      // Stickers
            "Uložené",                      // Saved
            "Trendy",                       // Trending
            "Potvrdenia o prečítaní",       // ReadReceipts
            "Potvrdenia o doručení",        // DeliveredReceipts
            "Jazyk",                        // Language
            "Záloha",                       // Backup
            "Exportovať zálohu",            // ExportBackup
            "Importovať zálohu",            // ImportBackup
            "Obnoviť zálohu",               // RestoreBackup
            "Zrušiť",                       // Cancel
            "Uložiť",                       // Save
            "Odstrániť",                    // Remove
            "Zmazať",                       // Delete
            "Upraviť",                      // Edit
            "Odpovedať",                    // Reply
            "Preposlať",                    // Forward
            "Reagovať",                     // React
            "Správa",                       // Message
            "Odoslať",                      // Send
            "Priložiť",                     // Attach
            "Späť",                         // Back
            "Hotovo",                       // Done
            "Zavrieť",                      // Close
            "Pridať účet",                  // AddAccount
            "Heslo",                        // Password
            "Používateľské meno",           // Username
            "Server",                       // Server
            "Hľadať GIF-y",                 // SearchGifs
            "Prekladá sa…",                 // Translating
            "Zobraziť originál",            // ShowOriginal
            "Vzhľad",                       // Appearance
            "Motív",                        // Theme
        ],
        Language::En => &[
            "Settings",               // Settings
            "Profile",                // Profile
            "Notifications",          // Notifications
            "Privacy",                // Privacy
            "Sessions",               // Sessions
            "Account",                // Account
            "App",                    // App
            "Sign in",                // SignIn
            "Sign out",               // SignOut
            "Search",                 // Search
            "Translate",              // Translate
            "Copy text",              // CopyText
            "Save GIF",               // SaveGif
            "Remove from saved GIFs", // RemoveSavedGif
            "Emoji",                  // Emoji
            "GIFs",                   // Gifs
            "Stickers",               // Stickers
            "Saved",                  // Saved
            "Trending",               // Trending
            "Read receipts",          // ReadReceipts
            "Delivered receipts",     // DeliveredReceipts
            "Language",               // Language
            "Backup",                 // Backup
            "Export backup",          // ExportBackup
            "Import backup",          // ImportBackup
            "Restore backup",         // RestoreBackup
            "Cancel",                 // Cancel
            "Save",                   // Save
            "Remove",                 // Remove
            "Delete",                 // Delete
            "Edit",                   // Edit
            "Reply",                  // Reply
            "Forward",                // Forward
            "React",                  // React
            "Message",                // Message
            "Send",                   // Send
            "Attach",                 // Attach
            "Back",                   // Back
            "Done",                   // Done
            "Close",                  // Close
            "Add account",            // AddAccount
            "Password",               // Password
            "Username",               // Username
            "Server",                 // Server
            "Search GIFs",            // SearchGifs
            "Translating…",           // Translating
            "Show original",          // ShowOriginal
            "Appearance",             // Appearance
            "Theme",                  // Theme
        ],
        Language::Ja => &[
            "設定",                   // Settings
            "プロフィール",           // Profile
            "通知",                   // Notifications
            "プライバシー",           // Privacy
            "セッション",             // Sessions
            "アカウント",             // Account
            "アプリ",                 // App
            "サインイン",             // SignIn
            "サインアウト",           // SignOut
            "検索",                   // Search
            "翻訳",                   // Translate
            "テキストをコピー",       // CopyText
            "GIFを保存",              // SaveGif
            "保存したGIFから削除",    // RemoveSavedGif
            "絵文字",                 // Emoji
            "GIF",                    // Gifs
            "スタンプ",               // Stickers
            "保存済み",               // Saved
            "トレンド",               // Trending
            "既読通知",               // ReadReceipts
            "配信通知",               // DeliveredReceipts
            "言語",                   // Language
            "バックアップ",           // Backup
            "バックアップを書き出す", // ExportBackup
            "バックアップを読み込む", // ImportBackup
            "バックアップを復元",     // RestoreBackup
            "キャンセル",             // Cancel
            "保存",                   // Save
            "削除",                   // Remove
            "削除",                   // Delete
            "編集",                   // Edit
            "返信",                   // Reply
            "転送",                   // Forward
            "リアクション",           // React
            "メッセージ",             // Message
            "送信",                   // Send
            "添付",                   // Attach
            "戻る",                   // Back
            "完了",                   // Done
            "閉じる",                 // Close
            "アカウントを追加",       // AddAccount
            "パスワード",             // Password
            "ユーザー名",             // Username
            "サーバー",               // Server
            "GIFを検索",              // SearchGifs
            "翻訳中…",                // Translating
            "原文を表示",             // ShowOriginal
            "外観",                   // Appearance
            "テーマ",                 // Theme
        ],
        Language::Ko => &[
            "설정",                // Settings
            "프로필",              // Profile
            "알림",                // Notifications
            "개인정보",            // Privacy
            "세션",                // Sessions
            "계정",                // Account
            "앱",                  // App
            "로그인",              // SignIn
            "로그아웃",            // SignOut
            "검색",                // Search
            "번역",                // Translate
            "텍스트 복사",         // CopyText
            "GIF 저장",            // SaveGif
            "저장한 GIF에서 제거", // RemoveSavedGif
            "이모지",              // Emoji
            "GIF",                 // Gifs
            "스티커",              // Stickers
            "저장됨",              // Saved
            "인기",                // Trending
            "읽음 확인",           // ReadReceipts
            "전달 확인",           // DeliveredReceipts
            "언어",                // Language
            "백업",                // Backup
            "백업 내보내기",       // ExportBackup
            "백업 가져오기",       // ImportBackup
            "백업 복원",           // RestoreBackup
            "취소",                // Cancel
            "저장",                // Save
            "제거",                // Remove
            "삭제",                // Delete
            "편집",                // Edit
            "답장",                // Reply
            "전달",                // Forward
            "반응",                // React
            "메시지",              // Message
            "보내기",              // Send
            "첨부",                // Attach
            "뒤로",                // Back
            "완료",                // Done
            "닫기",                // Close
            "계정 추가",           // AddAccount
            "비밀번호",            // Password
            "사용자 이름",         // Username
            "서버",                // Server
            "GIF 검색",            // SearchGifs
            "번역 중…",            // Translating
            "원본 보기",           // ShowOriginal
            "모양",                // Appearance
            "테마",                // Theme
        ],
        Language::Zh => &[
            "设置",                  // Settings
            "个人资料",              // Profile
            "通知",                  // Notifications
            "隐私",                  // Privacy
            "会话",                  // Sessions
            "账户",                  // Account
            "应用",                  // App
            "登录",                  // SignIn
            "退出登录",              // SignOut
            "搜索",                  // Search
            "翻译",                  // Translate
            "复制文本",              // CopyText
            "保存 GIF",              // SaveGif
            "从已保存的 GIF 中移除", // RemoveSavedGif
            "表情",                  // Emoji
            "GIF",                   // Gifs
            "贴纸",                  // Stickers
            "已保存",                // Saved
            "热门",                  // Trending
            "已读回执",              // ReadReceipts
            "送达回执",              // DeliveredReceipts
            "语言",                  // Language
            "备份",                  // Backup
            "导出备份",              // ExportBackup
            "导入备份",              // ImportBackup
            "恢复备份",              // RestoreBackup
            "取消",                  // Cancel
            "保存",                  // Save
            "移除",                  // Remove
            "删除",                  // Delete
            "编辑",                  // Edit
            "回复",                  // Reply
            "转发",                  // Forward
            "回应",                  // React
            "消息",                  // Message
            "发送",                  // Send
            "附件",                  // Attach
            "返回",                  // Back
            "完成",                  // Done
            "关闭",                  // Close
            "添加账户",              // AddAccount
            "密码",                  // Password
            "用户名",                // Username
            "服务器",                // Server
            "搜索 GIF",              // SearchGifs
            "正在翻译…",             // Translating
            "显示原文",              // ShowOriginal
            "外观",                  // Appearance
            "主题",                  // Theme
        ],
        Language::Hi => &[
            "सेटिंग्स",             // Settings
            "प्रोफ़ाइल",           // Profile
            "सूचनाएँ",             // Notifications
            "गोपनीयता",          // Privacy
            "सत्र",               // Sessions
            "खाता",              // Account
            "ऐप",                // App
            "साइन इन करें",        // SignIn
            "साइन आउट करें",       // SignOut
            "खोजें",               // Search
            "अनुवाद करें",          // Translate
            "टेक्स्ट कॉपी करें",      // CopyText
            "GIF सहेजें",           // SaveGif
            "सहेजे गए GIF से हटाएँ", // RemoveSavedGif
            "इमोजी",             // Emoji
            "GIF",               // Gifs
            "स्टिकर",             // Stickers
            "सहेजे गए",            // Saved
            "ट्रेंडिंग",             // Trending
            "पढ़ने की रसीदें",       // ReadReceipts
            "डिलीवर की रसीदें",    // DeliveredReceipts
            "भाषा",              // Language
            "बैकअप",              // Backup
            "बैकअप निर्यात करें",    // ExportBackup
            "बैकअप आयात करें",      // ImportBackup
            "बैकअप पुनर्स्थापित करें", // RestoreBackup
            "रद्द करें",            // Cancel
            "सहेजें",               // Save
            "हटाएँ",              // Remove
            "मिटाएँ",             // Delete
            "बदलें",               // Edit
            "जवाब दें",            // Reply
            "आगे भेजें",             // Forward
            "प्रतिक्रिया दें",       // React
            "संदेश",               // Message
            "भेजें",                // Send
            "संलग्न करें",           // Attach
            "वापस",              // Back
            "हो गया",            // Done
            "बंद करें",             // Close
            "खाता जोड़ें",          // AddAccount
            "पासवर्ड",            // Password
            "उपयोगकर्ता नाम",     // Username
            "सर्वर",              // Server
            "GIF खोजें",           // SearchGifs
            "अनुवाद हो रहा है…",   // Translating
            "मूल दिखाएँ",          // ShowOriginal
            "रूप",                // Appearance
            "थीम",               // Theme
        ],
        Language::Fr => &[
            "Paramètres",                  // Settings
            "Profil",                      // Profile
            "Notifications",               // Notifications
            "Confidentialité",             // Privacy
            "Sessions",                    // Sessions
            "Compte",                      // Account
            "Application",                 // App
            "Se connecter",                // SignIn
            "Se déconnecter",              // SignOut
            "Rechercher",                  // Search
            "Traduire",                    // Translate
            "Copier le texte",             // CopyText
            "Enregistrer le GIF",          // SaveGif
            "Retirer des GIF enregistrés", // RemoveSavedGif
            "Émojis",                      // Emoji
            "GIF",                         // Gifs
            "Autocollants",                // Stickers
            "Enregistrés",                 // Saved
            "Tendances",                   // Trending
            "Accusés de lecture",          // ReadReceipts
            "Accusés de réception",        // DeliveredReceipts
            "Langue",                      // Language
            "Sauvegarde",                  // Backup
            "Exporter la sauvegarde",      // ExportBackup
            "Importer une sauvegarde",     // ImportBackup
            "Restaurer la sauvegarde",     // RestoreBackup
            "Annuler",                     // Cancel
            "Enregistrer",                 // Save
            "Retirer",                     // Remove
            "Supprimer",                   // Delete
            "Modifier",                    // Edit
            "Répondre",                    // Reply
            "Transférer",                  // Forward
            "Réagir",                      // React
            "Message",                     // Message
            "Envoyer",                     // Send
            "Joindre",                     // Attach
            "Retour",                      // Back
            "Terminé",                     // Done
            "Fermer",                      // Close
            "Ajouter un compte",           // AddAccount
            "Mot de passe",                // Password
            "Nom d'utilisateur",           // Username
            "Serveur",                     // Server
            "Rechercher des GIF",          // SearchGifs
            "Traduction…",                 // Translating
            "Afficher l'original",         // ShowOriginal
            "Apparence",                   // Appearance
            "Thème",                       // Theme
        ],
        Language::Ru => &[
            "Настройки",                       // Settings
            "Профиль",                         // Profile
            "Уведомления",                     // Notifications
            "Конфиденциальность",              // Privacy
            "Сеансы",                          // Sessions
            "Учётная запись",                  // Account
            "Приложение",                      // App
            "Войти",                           // SignIn
            "Выйти",                           // SignOut
            "Поиск",                           // Search
            "Перевести",                       // Translate
            "Копировать текст",                // CopyText
            "Сохранить GIF",                   // SaveGif
            "Убрать из сохранённых GIF",       // RemoveSavedGif
            "Эмодзи",                          // Emoji
            "GIF",                             // Gifs
            "Стикеры",                         // Stickers
            "Сохранённые",                     // Saved
            "В тренде",                        // Trending
            "Отчёты о прочтении",              // ReadReceipts
            "Отчёты о доставке",               // DeliveredReceipts
            "Язык",                            // Language
            "Резервная копия",                 // Backup
            "Экспорт резервной копии",         // ExportBackup
            "Импорт резервной копии",          // ImportBackup
            "Восстановить из резервной копии", // RestoreBackup
            "Отмена",                          // Cancel
            "Сохранить",                       // Save
            "Убрать",                          // Remove
            "Удалить",                         // Delete
            "Изменить",                        // Edit
            "Ответить",                        // Reply
            "Переслать",                       // Forward
            "Реагировать",                     // React
            "Сообщение",                       // Message
            "Отправить",                       // Send
            "Прикрепить",                      // Attach
            "Назад",                           // Back
            "Готово",                          // Done
            "Закрыть",                         // Close
            "Добавить учётную запись",         // AddAccount
            "Пароль",                          // Password
            "Имя пользователя",                // Username
            "Сервер",                          // Server
            "Поиск GIF",                       // SearchGifs
            "Перевод…",                        // Translating
            "Показать оригинал",               // ShowOriginal
            "Внешний вид",                     // Appearance
            "Тема",                            // Theme
        ],
        Language::Et => &[
            "Seaded",                        // Settings
            "Profiil",                       // Profile
            "Teavitused",                    // Notifications
            "Privaatsus",                    // Privacy
            "Seansid",                       // Sessions
            "Konto",                         // Account
            "Rakendus",                      // App
            "Logi sisse",                    // SignIn
            "Logi välja",                    // SignOut
            "Otsi",                          // Search
            "Tõlgi",                         // Translate
            "Kopeeri tekst",                 // CopyText
            "Salvesta GIF",                  // SaveGif
            "Eemalda salvestatud GIF-idest", // RemoveSavedGif
            "Emodžid",                       // Emoji
            "GIF-id",                        // Gifs
            "Kleebised",                     // Stickers
            "Salvestatud",                   // Saved
            "Populaarne",                    // Trending
            "Lugemiskinnitused",             // ReadReceipts
            "Kohaletoimetamise kinnitused",  // DeliveredReceipts
            "Keel",                          // Language
            "Varukoopia",                    // Backup
            "Ekspordi varukoopia",           // ExportBackup
            "Impordi varukoopia",            // ImportBackup
            "Taasta varukoopia",             // RestoreBackup
            "Tühista",                       // Cancel
            "Salvesta",                      // Save
            "Eemalda",                       // Remove
            "Kustuta",                       // Delete
            "Muuda",                         // Edit
            "Vasta",                         // Reply
            "Edasta",                        // Forward
            "Reageeri",                      // React
            "Sõnum",                         // Message
            "Saada",                         // Send
            "Lisa",                          // Attach
            "Tagasi",                        // Back
            "Valmis",                        // Done
            "Sulge",                         // Close
            "Lisa konto",                    // AddAccount
            "Parool",                        // Password
            "Kasutajanimi",                  // Username
            "Server",                        // Server
            "Otsi GIF-e",                    // SearchGifs
            "Tõlgin…",                       // Translating
            "Näita originaali",              // ShowOriginal
            "Välimus",                       // Appearance
            "Teema",                         // Theme
        ],
        Language::Nl => &[
            "Instellingen",                     // Settings
            "Profiel",                          // Profile
            "Meldingen",                        // Notifications
            "Privacy",                          // Privacy
            "Sessies",                          // Sessions
            "Account",                          // Account
            "App",                              // App
            "Inloggen",                         // SignIn
            "Uitloggen",                        // SignOut
            "Zoeken",                           // Search
            "Vertalen",                         // Translate
            "Tekst kopiëren",                   // CopyText
            "GIF opslaan",                      // SaveGif
            "Verwijderen uit opgeslagen GIF's", // RemoveSavedGif
            "Emoji",                            // Emoji
            "GIF's",                            // Gifs
            "Stickers",                         // Stickers
            "Opgeslagen",                       // Saved
            "Trending",                         // Trending
            "Leesbevestigingen",                // ReadReceipts
            "Afleverbevestigingen",             // DeliveredReceipts
            "Taal",                             // Language
            "Back-up",                          // Backup
            "Back-up exporteren",               // ExportBackup
            "Back-up importeren",               // ImportBackup
            "Back-up herstellen",               // RestoreBackup
            "Annuleren",                        // Cancel
            "Opslaan",                          // Save
            "Verwijderen",                      // Remove
            "Verwijderen",                      // Delete
            "Bewerken",                         // Edit
            "Beantwoorden",                     // Reply
            "Doorsturen",                       // Forward
            "Reageren",                         // React
            "Bericht",                          // Message
            "Verzenden",                        // Send
            "Bijvoegen",                        // Attach
            "Terug",                            // Back
            "Klaar",                            // Done
            "Sluiten",                          // Close
            "Account toevoegen",                // AddAccount
            "Wachtwoord",                       // Password
            "Gebruikersnaam",                   // Username
            "Server",                           // Server
            "GIF's zoeken",                     // SearchGifs
            "Vertalen…",                        // Translating
            "Origineel tonen",                  // ShowOriginal
            "Uiterlijk",                        // Appearance
            "Thema",                            // Theme
        ],
        Language::De => &[
            "Einstellungen",                    // Settings
            "Profil",                           // Profile
            "Benachrichtigungen",               // Notifications
            "Datenschutz",                      // Privacy
            "Sitzungen",                        // Sessions
            "Konto",                            // Account
            "App",                              // App
            "Anmelden",                         // SignIn
            "Abmelden",                         // SignOut
            "Suchen",                           // Search
            "Übersetzen",                       // Translate
            "Text kopieren",                    // CopyText
            "GIF speichern",                    // SaveGif
            "Aus gespeicherten GIFs entfernen", // RemoveSavedGif
            "Emojis",                           // Emoji
            "GIFs",                             // Gifs
            "Sticker",                          // Stickers
            "Gespeichert",                      // Saved
            "Im Trend",                         // Trending
            "Lesebestätigungen",                // ReadReceipts
            "Zustellbestätigungen",             // DeliveredReceipts
            "Sprache",                          // Language
            "Sicherung",                        // Backup
            "Sicherung exportieren",            // ExportBackup
            "Sicherung importieren",            // ImportBackup
            "Sicherung wiederherstellen",       // RestoreBackup
            "Abbrechen",                        // Cancel
            "Speichern",                        // Save
            "Entfernen",                        // Remove
            "Löschen",                          // Delete
            "Bearbeiten",                       // Edit
            "Antworten",                        // Reply
            "Weiterleiten",                     // Forward
            "Reagieren",                        // React
            "Nachricht",                        // Message
            "Senden",                           // Send
            "Anhängen",                         // Attach
            "Zurück",                           // Back
            "Fertig",                           // Done
            "Schließen",                        // Close
            "Konto hinzufügen",                 // AddAccount
            "Passwort",                         // Password
            "Benutzername",                     // Username
            "Server",                           // Server
            "GIFs suchen",                      // SearchGifs
            "Übersetzen…",                      // Translating
            "Original anzeigen",                // ShowOriginal
            "Erscheinungsbild",                 // Appearance
            "Design",                           // Theme
        ],
        Language::Fi => &[
            "Asetukset",                      // Settings
            "Profiili",                       // Profile
            "Ilmoitukset",                    // Notifications
            "Yksityisyys",                    // Privacy
            "Istunnot",                       // Sessions
            "Tili",                           // Account
            "Sovellus",                       // App
            "Kirjaudu sisään",                // SignIn
            "Kirjaudu ulos",                  // SignOut
            "Hae",                            // Search
            "Käännä",                         // Translate
            "Kopioi teksti",                  // CopyText
            "Tallenna GIF",                   // SaveGif
            "Poista tallennetuista GIFeistä", // RemoveSavedGif
            "Emojit",                         // Emoji
            "GIFit",                          // Gifs
            "Tarrat",                         // Stickers
            "Tallennetut",                    // Saved
            "Trendaavat",                     // Trending
            "Lukukuittaukset",                // ReadReceipts
            "Toimituskuittaukset",            // DeliveredReceipts
            "Kieli",                          // Language
            "Varmuuskopio",                   // Backup
            "Vie varmuuskopio",               // ExportBackup
            "Tuo varmuuskopio",               // ImportBackup
            "Palauta varmuuskopio",           // RestoreBackup
            "Peruuta",                        // Cancel
            "Tallenna",                       // Save
            "Poista",                         // Remove
            "Poista",                         // Delete
            "Muokkaa",                        // Edit
            "Vastaa",                         // Reply
            "Välitä",                         // Forward
            "Reagoi",                         // React
            "Viesti",                         // Message
            "Lähetä",                         // Send
            "Liitä",                          // Attach
            "Takaisin",                       // Back
            "Valmis",                         // Done
            "Sulje",                          // Close
            "Lisää tili",                     // AddAccount
            "Salasana",                       // Password
            "Käyttäjänimi",                   // Username
            "Palvelin",                       // Server
            "Hae GIFejä",                     // SearchGifs
            "Käännetään…",                    // Translating
            "Näytä alkuperäinen",             // ShowOriginal
            "Ulkoasu",                        // Appearance
            "Teema",                          // Theme
        ],
        Language::Da => &[
            "Indstillinger",            // Settings
            "Profil",                   // Profile
            "Notifikationer",           // Notifications
            "Privatliv",                // Privacy
            "Sessioner",                // Sessions
            "Konto",                    // Account
            "App",                      // App
            "Log ind",                  // SignIn
            "Log ud",                   // SignOut
            "Søg",                      // Search
            "Oversæt",                  // Translate
            "Kopiér tekst",             // CopyText
            "Gem GIF",                  // SaveGif
            "Fjern fra gemte GIF'er",   // RemoveSavedGif
            "Emojis",                   // Emoji
            "GIF'er",                   // Gifs
            "Klistermærker",            // Stickers
            "Gemt",                     // Saved
            "Populært",                 // Trending
            "Læsekvitteringer",         // ReadReceipts
            "Leveringskvitteringer",    // DeliveredReceipts
            "Sprog",                    // Language
            "Sikkerhedskopi",           // Backup
            "Eksportér sikkerhedskopi", // ExportBackup
            "Importér sikkerhedskopi",  // ImportBackup
            "Gendan sikkerhedskopi",    // RestoreBackup
            "Annullér",                 // Cancel
            "Gem",                      // Save
            "Fjern",                    // Remove
            "Slet",                     // Delete
            "Redigér",                  // Edit
            "Svar",                     // Reply
            "Videresend",               // Forward
            "Reagér",                   // React
            "Besked",                   // Message
            "Send",                     // Send
            "Vedhæft",                  // Attach
            "Tilbage",                  // Back
            "Færdig",                   // Done
            "Luk",                      // Close
            "Tilføj konto",             // AddAccount
            "Adgangskode",              // Password
            "Brugernavn",               // Username
            "Server",                   // Server
            "Søg efter GIF'er",         // SearchGifs
            "Oversætter…",              // Translating
            "Vis original",             // ShowOriginal
            "Udseende",                 // Appearance
            "Tema",                     // Theme
        ],
        Language::Es => &[
            "Ajustes",                      // Settings
            "Perfil",                       // Profile
            "Notificaciones",               // Notifications
            "Privacidad",                   // Privacy
            "Sesiones",                     // Sessions
            "Cuenta",                       // Account
            "Aplicación",                   // App
            "Iniciar sesión",               // SignIn
            "Cerrar sesión",                // SignOut
            "Buscar",                       // Search
            "Traducir",                     // Translate
            "Copiar texto",                 // CopyText
            "Guardar GIF",                  // SaveGif
            "Quitar de GIF guardados",      // RemoveSavedGif
            "Emojis",                       // Emoji
            "GIF",                          // Gifs
            "Pegatinas",                    // Stickers
            "Guardados",                    // Saved
            "Tendencias",                   // Trending
            "Confirmaciones de lectura",    // ReadReceipts
            "Confirmaciones de entrega",    // DeliveredReceipts
            "Idioma",                       // Language
            "Copia de seguridad",           // Backup
            "Exportar copia de seguridad",  // ExportBackup
            "Importar copia de seguridad",  // ImportBackup
            "Restaurar copia de seguridad", // RestoreBackup
            "Cancelar",                     // Cancel
            "Guardar",                      // Save
            "Quitar",                       // Remove
            "Eliminar",                     // Delete
            "Editar",                       // Edit
            "Responder",                    // Reply
            "Reenviar",                     // Forward
            "Reaccionar",                   // React
            "Mensaje",                      // Message
            "Enviar",                       // Send
            "Adjuntar",                     // Attach
            "Atrás",                        // Back
            "Listo",                        // Done
            "Cerrar",                       // Close
            "Añadir cuenta",                // AddAccount
            "Contraseña",                   // Password
            "Nombre de usuario",            // Username
            "Servidor",                     // Server
            "Buscar GIF",                   // SearchGifs
            "Traduciendo…",                 // Translating
            "Mostrar original",             // ShowOriginal
            "Apariencia",                   // Appearance
            "Tema",                         // Theme
        ],
        Language::Bg => &[
            "Настройки",                      // Settings
            "Профил",                         // Profile
            "Известия",                       // Notifications
            "Поверителност",                  // Privacy
            "Сесии",                          // Sessions
            "Акаунт",                         // Account
            "Приложение",                     // App
            "Вход",                           // SignIn
            "Изход",                          // SignOut
            "Търсене",                        // Search
            "Преведи",                        // Translate
            "Копирай текста",                 // CopyText
            "Запази GIF",                     // SaveGif
            "Премахни от запазените GIF-ове", // RemoveSavedGif
            "Емоджита",                       // Emoji
            "GIF-ове",                        // Gifs
            "Стикери",                        // Stickers
            "Запазени",                       // Saved
            "В тренд",                        // Trending
            "Потвърждения за прочитане",      // ReadReceipts
            "Потвърждения за доставка",       // DeliveredReceipts
            "Език",                           // Language
            "Архив",                          // Backup
            "Експорт на архив",               // ExportBackup
            "Импорт на архив",                // ImportBackup
            "Възстанови архив",               // RestoreBackup
            "Отказ",                          // Cancel
            "Запази",                         // Save
            "Премахни",                       // Remove
            "Изтрий",                         // Delete
            "Редактирай",                     // Edit
            "Отговори",                       // Reply
            "Препрати",                       // Forward
            "Реагирай",                       // React
            "Съобщение",                      // Message
            "Изпрати",                        // Send
            "Прикачи",                        // Attach
            "Назад",                          // Back
            "Готово",                         // Done
            "Затвори",                        // Close
            "Добави акаунт",                  // AddAccount
            "Парола",                         // Password
            "Потребителско име",              // Username
            "Сървър",                         // Server
            "Търси GIF-ове",                  // SearchGifs
            "Превежда се…",                   // Translating
            "Покажи оригинала",               // ShowOriginal
            "Външен вид",                     // Appearance
            "Тема",                           // Theme
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_every_string() {
        for lang in Language::ALL {
            for key in Str::ALL {
                assert!(
                    !t(lang, key).trim().is_empty(),
                    "{lang:?} is missing {key:?}"
                );
            }
        }
    }

    #[test]
    fn codes_round_trip() {
        for lang in Language::ALL {
            assert_eq!(Language::from_code(lang.code()), lang);
            assert!(!lang.name().is_empty());
            assert!(!lang.native_name().is_empty());
        }
        assert_eq!(Language::from_code("en-US"), Language::En);
        assert_eq!(Language::from_code("pt"), Language::En);
        assert_eq!(Language::from_code(""), Language::En);
    }

    #[test]
    fn codes_are_unique() {
        let mut codes: Vec<_> = Language::ALL.iter().map(|l| l.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), Language::ALL.len());
    }
}
