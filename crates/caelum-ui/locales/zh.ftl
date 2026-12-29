# 中文

## Used in many places

cancel = 取消
back = 返回
back-to-conversation = 返回对话
delete = 删除
delete-ask = 删除…
save = 保存
reply = 回复
join = 加入
leave = 离开
accept = 接受
decline = 拒绝
try-again = 重试
close = 关闭
settings = 设置
sign-out = 退出登录
sign-in-again = 重新登录
threads = 消息列
notifications = 通知
you = 你
members = { $count ->
   *[other] { $count } 位成员
}
replies = { $count ->
   *[other] { $count } 条回复
}
presence-online = 在线
presence-away = 离开
presence-busy = 忙碌
presence-offline = 离线

## Days

today = 今天
yesterday = 昨天
date-long = %B%-d日 %A
date-long-year = %Y年%B%-d日
date-short = %B%-d日
date-short-year = %Y年%B

## The list of conversations

list-not-joined = 未加入
list-requests = 请求
list-favourites = 收藏
list-direct = 私信
list-rooms = 聊天室
list-group-chats = 群聊
list-low-priority = 低优先级
list-home = 主页
list-all = 全部
list-only-unread = 未读
list-find = 查找对话
list-clear-search = 清除搜索
list-new = 新对话
list-start-chat = 开始聊天
list-add-contact = 添加联系人
list-join-room = 加入或创建聊天室
list-join-group-chat = 加入或创建群聊
list-no-matches = 没有结果
list-no-matches-about = 这里没有名为“{ $query }”的对话。
list-all-read = 全部已读
list-all-read-about = 这里没有含未读消息的对话。
list-low-empty = 没有低优先级的对话
list-low-empty-about = 在对话的菜单中将其设为低优先级，就能在这里找到。
list-loading = 正在加载对话
list-loading-about = 服务器发来后会显示在这里。
list-offline = 你已离线
list-offline-about = 连接后，你的对话会显示在这里。
list-signed-out-about = 重新登录即可查看你的对话。
list-empty = 还没有对话
list-no-messages = 还没有消息
list-wants-chat = 想和你聊天
list-wants-contact = 想添加你为联系人
list-invited-by = { $name } 邀请了你
list-invited = 你收到了邀请
list-mentioned = { $name }，提到了你
list-unread = { $name }，未读

## The menu of a conversation in the list

row-move-up = 上移
row-move-down = 下移
row-add-favourite = 添加到收藏
row-remove-favourite = 从收藏中移除
row-low-priority = 低优先级
row-normal-priority = 恢复普通优先级
row-notifications = 通知…
row-mark-read = 标为已读
row-mark-unread = 标为未读
notify-default = 默认
notify-all = 所有消息
notify-mentions = 仅提及
notify-off = 关闭
leave-room = 离开 { $name }…
leave-chat = 离开此聊天…
leave-room-ask = 要离开 { $name } 吗？你将不再收到其中的消息。
leave-chat-ask = 要离开与 { $name } 的聊天吗？你将不再收到对方的消息。
leave-everywhere = 你的其他设备也会离开。
leave-forgotten = 之前的消息也会从你的所有设备上消失。

## Above the messages

header-thread = 消息列
header-identity-changed = 身份已更改
header-call = 通话
header-search = 搜索此对话
header-go-to-day = 跳转到某天
header-follow-thread = 有人在此消息列中回复时通知我
header-unfollow-thread = 停止此消息列的通知
side-info = 信息
side-members = 成员
header-more = 更多
header-show-members = 显示成员列表
header-hide-members = 隐藏成员列表
header-server-notices = 来自服务器的通知
header-contact-requested = 已发送联系人请求

## A conversation

offline = 你已离线。
offline-because = 你已离线：{ $reason }。
typing-one = { $a } 正在输入…
typing-two = { $a } 和 { $b } 正在输入…
typing-three = { $a }、{ $b } 和 { $c } 正在输入…
typing-many = 多人正在输入…
new-messages = { $count ->
   *[other] { $count } 条新消息
}
new-messages-many = 超过 999 条新消息
new-messages-go = { $messages }。跳转到第一条
jump-to-newest = 跳转到最新消息
invite-chat = { $name } 想和你聊天。
invite-room-by = { $name } 邀请你加入 { $room }。
invite-room = 你被邀请加入 { $room }。
invite-block = 屏蔽…
contact-asks = { $address } 想添加你为联系人。接受后，对方可以看到你何时在线。
contact-missing = { $name } 不在你的联系人中。
contact-add = 添加联系人
knock-waiting = 你已申请加入 { $room }。有成员允许后，你就可以在这里读写消息。
knock-cancel = 取消申请
visit-ask = 申请加入
visit-reading = 你正在浏览此聊天室，但尚未加入。
read-only = 你在这里只能阅读。
history-loading = 正在加载历史记录…
messages-loading = 正在加载消息
messages-loading-about = 稍后会显示在这里。
messages-empty = 还没有消息
messages-empty-request = 请回应上方 { $name } 的请求，或者先打个招呼。
messages-start = 这是 { $name } 的开始
messages-start-room = 打个招呼，或与大家分享些什么。
messages-start-chat = 你发给 { $name } 的消息会显示在这里。
threads-loading = 正在加载消息列…
threads-empty = 还没有消息列
threads-empty-about = 在消息的菜单中选择“在消息列中回复”即可开始。
threads-failed = 无法加载消息列。
threads-more = 加载更多消息列
pick-conversation = 选择一个对话
pick-conversation-about = 在左侧选择一个对话，或按 { $shortcut } 按名称查找。Alt+↑ 和 Alt+↓ 可在列表中移动。
pick-find = 查找（{ $shortcut }）
no-account = 还没有账号
no-account-about = 添加账号即可开始聊天。

## A message

message-new = 新消息
message-not-sent = 未发送
message-retry = 未发送。重试
message-delivered = 已送达
message-read-by = 已读：{ $names }
message-not-encrypted = 未加密
message-in-thread = 在消息列中
message-open-thread = 打开消息列，{ $replies }
message-locked = 无法解密此消息。
message-locked-help = 显示解密帮助
message-locked-help-hide = 隐藏解密帮助
message-locked-about = 密钥可能稍后才到。如果消息仍无法解密，请让发送者重新发送。
message-verify = 验证此设备
message-edited = 已编辑。显示编辑历史
message-history = 编辑历史
message-edited-mark = （已编辑）
message-uploading = 正在上传…
message-downloading = 正在下载… { $progress }
image-load = 加载图片
image-loading = 正在加载图片…
image-broken = 无法显示图片
show-sticker = 显示贴纸
show-picture = 显示图片
show-video = 显示视频
show-audio = 显示音频
show-file = 显示文件
spoiler = 剧透
spoiler-because = 剧透：{ $reason }
names-and = { $names }和{ $last }
names-more = { $names }等，另有 { $count } 人
reacted-with = { $names } 回应了 { $emoji }

## The menu of a message

menu-delete-ask = 要为所有人删除此消息吗？
menu-more-reactions = 更多回应
menu-react = 用 { $emoji } 回应
menu-reply-thread = 在消息列中回复
menu-who-reacted = 谁回应了
menu-edit = 编辑
menu-copy-text = 复制文本
menu-copy-link = 复制链接
menu-show-pictures = 显示图片
menu-show-emoji = 显示自定义表情
menu-forward = 转发
menu-add-stickers = 添加贴纸包
menu-save-file = 保存 { $name }
menu-pin = 置顶
menu-unpin = 取消置顶
menu-report = 举报
menu-translate = 翻译

## Translating a message

translating = 正在翻译…
translation-downloading = 正在下载此语言所需的数据，{ $megabytes } MB…
translation-from = 已翻译，原文语言：{ $language }
translation-hide = 隐藏
translation-hide-label = 隐藏译文
translation-unknown = 无法识别此消息的语言。
translation-same = 此消息已经是你的语言。
translation-none = 暂时还不能翻译成你的语言。
translation-download-failed = 无法下载此语言所需的数据。请检查网络连接后重试。
translation-failed = 无法翻译此消息。

## Writing a message

write-message = 消息
write-message-to = 发消息给 { $name }
write-thread = 在消息列中回复
write-attach = 附件
write-emoji = 表情
write-record = 录制语音消息
write-send = 发送
write-nothing = 请先写一条消息
write-everyone = 这里的所有人
write-mention = 提及 { $name }
write-replying = 正在回复 { $name }
write-cancel-reply = 取消回复
write-editing = 正在编辑你的消息
write-cancel-edit = 取消编辑
write-remove-file = 移除文件
write-spoiler = 作为剧透发送
write-spoiler-reason = 剧透原因
write-together = 合并为一条消息发送
preview = 预览
preview-add = 添加 { $site } 的预览
preview-loading = 正在加载 { $site } 的预览…
preview-none = { $site } 没有预览
preview-remove = 移除预览

## Settings: the pages

page-profile = 个人资料
page-privacy = 隐私与安全
page-sessions = 会话
page-account = 账号
page-device = 此设备
page-app = 此应用

## Settings: the parts of the pages

part-profile = 他人看到的你
part-notifies = 哪些内容会通知你
part-closed = 应用关闭时
part-read-receipts = 已读回执
part-delivered-receipts = 送达回执
part-encryption = 加密与恢复
part-key-recipients = 谁能阅读加密消息
part-keys = 消息密钥
part-invitations = 邀请
part-pictures = 图片和视频
part-ignored = 已忽略的人
part-blocked = 已屏蔽的人
part-lists = 需要远离的人员名单
part-sessions = 你的登录位置
part-signed-out = 在所有设备上退出登录期间
part-sign-out-everywhere = 在所有设备上退出登录
part-addresses = 邮箱和电话
part-password = 密码
part-support = 服务器提供的帮助
part-delete = 删除账号
part-theme = 主题
part-size = 大小
part-messages = 消息
part-list = 对话列表
part-clock = 时钟
part-avatar = 此设备上的账号头像
part-search = 消息搜索
part-passphrase = 密码短语
part-language = 语言
part-backup = 备份
part-about = 关于

## Settings: receipts

read-receipts-send = 发送已读回执
read-receipts-send-about = 别人可以通过其消息上的对勾看到你读到了哪里
read-receipts-private = 不公开已读回执
read-receipts-private-about = 你的其他设备仍知道你读过什么，其他人则不知道
read-receipts-off = 不发送已读回执
read-receipts-off-about = 别人看不到你读过什么
delivered-receipts-send = 发送送达回执
delivered-receipts-send-about = 别人可以看到其消息何时到达此设备
delivered-receipts-off = 不发送送达回执
delivered-receipts-off-about = 别人不会得知其消息何时到达

## Settings: this app

theme-system = 跟随系统
theme-light = 浅色
theme-dark = 深色
messages-roomy = 宽松
messages-compact = 紧凑
list-names = 名称
list-pictures = 图片和最近消息
clock-24 = 24 小时制
clock-12 = 12 小时制
size-smaller = 缩小
size-larger = 放大
size-reset = 重置
language-about = 尚未翻译的内容显示为英文。你从菜单中翻译的消息也会译成此语言。
backup-about-matrix = 将你的账号、设置和草稿保存到一个文件中，并用至少 8 个字符的密码短语保护。其中不含加密密钥：在哪里恢复，哪里就成为一台新设备，你需要在上面登录，并用恢复密钥阅读以前的消息。
backup-about-xmpp = 将你的账号及其密码、设置和草稿保存到一个文件中，并用至少 8 个字符的密码短语保护。其中不含加密密钥：在哪里恢复，哪里就成为一台新设备，它无法阅读以前的加密消息。
backup-passphrase = 备份的密码短语
backup-export = 导出备份
backup-restore = 恢复备份
