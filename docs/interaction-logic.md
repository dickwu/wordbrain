# WordBrain 交互逻辑

> 本文保留修复前的走查记录和行号，方便复现。第 3 部分的每项下方列有处理结果和本地提交号。

以仓库 `0b3e36e` 的桌面端为准。先读 `CLAUDE.md`、`AGENTS.md`、`README.md`，再从 `src/app/page.tsx` 追到各组件、store、IPC 包装、`src-tauri/src/lib.rs` 注册表及对应 Rust 命令和 SQL。下文是静态代码走查，未实际连接词典、运行 AI、安装更新或操作用户数据库。问题按影响排序，涉及异步时序的推断单独标明。

共 **55 个流程**、**4 幅 Mermaid 图**、**48 项问题**。

[启动与导航](#启动与导航) · [阅读与导入](#阅读材料与词网) · [查词](#词典采集与查词记录) · [词表](#词表与档案) · [每日复习](#每日学习与复习) · [练习](#故事与写作) · [设置](#设置与更新) · [快捷键](#快捷键速查) · [问题](#问题清单按严重程度排序)

**阅读方法**　带字母和两位数字编号的三级标题代表一个用户流程。按入口、前端状态、持久化、反馈顺序阅读。命令用 Rust 注册名，省略共同前缀 `src-tauri/src/commands/`。快捷键索引和问题清单不重复计数。

## 导航与数据边界

```mermaid
flowchart TD
  Boot["Tauri 启动"] --> Gate{"DatabaseGate"}
  Gate -->|失败| Error["错误详情，修复后重启"]
  Gate -->|就绪| Home["ReadyHome / AppSidebar"]
  Home -.首次.-> Wizard["FirstLaunchWizard"]
  Wizard --> Learn
  Home --> Read["Read"]
  Read --> Lib["Library"]
  Read --> Reader["Reader"]
  Lib -->|文章或选章| Reader
  Home --> Practice["Practice"]
  Practice --> Learn["Learning · 默认"]
  Practice --> Review{"Review 有会话且加载完毕？"}
  Review -->|否| Learn
  Review -->|是| Session["ReviewSession"]
  Learn -->|开始或继续| Review
  Practice --> Story["Story"]
  Practice --> Writing["Writing"]
  Home --> Vocab["Vocabulary"]
  Vocab --> Words["Words"]
  Vocab --> Net["Network"]
  Vocab --> Hist["Searches"]
  Net --> Reader
  Home --> Settings["App / Settings"]
  Home -.全局浮钮.-> Dict["WordLookupModal"]
  Hist --> Dict
  Reader --> Dict
  Story --> Dict
  Writing --> Dict
  Words --> Profile["WordProfileDrawer"]
  Dict -->|Linked docs| Profile
  Profile -->|来源| Reader
  Profile -->|AI 来源| Story
  Profile --> Dict
  Dict -->|采集目标，留在弹窗| Queue[("srs_schedule")]
  Queue -.下次组卷.-> Learn
```

- **词汇分类**由 `words.state` 表示。Reader 用 `useWordStore` 的集合即时着色，专名另有白名单。未入库的陌生词也会高亮，因此屏幕上的陌生词数与 Words 中的 unknown 行数可以不同。
- **排程**按词和方向保存在 `srs_schedule`。设置 learning、采集带释义的卡、把卡选进 `learning_sessions.plan_json` 是三个不同动作。阅读曝光、答题记录和熟练度分类各有写入路径。
- **界面寿命**由 `ReadyHome` 决定。切页通常卸载当前组件，顶层保留阅读种子、材料 ID、每日会话及独立弹层。Zustand 集合、React Query 列表、组件局部查询和 SQLite 没有统一的自动同步机制。下文标出各自刷新时机。

## 启动与导航

### A01 启动、迁移和失败阻断

打开应用 → Rust `run` 注册插件、同步初始化 `KeyVault`、预热 CLI 探测、异步执行 `db::init`。已有旧库按迁移路径准备 `wordbrain-v2.db`，保留原库。前端 `RootLayout → Providers` 建立主题、AntD App 和 QueryClient（默认新鲜期 60 秒，聚焦不自动刷新）。`DatabaseGate` 显示准备中 → `wait_for_database` 等待就绪，读取或在 `settings` 创建 `recovery_storage_identity` → `setRecoveryDatabaseIdentity` 隔离各库的恢复数据，挂载 `ReadyHome`。等待失败显示原因并要求修复后重启。浏览器预览直接 ready，恢复命名空间为 preview，不能据此验证桌面写入。

### A02 首次设定已知词量

挂载后 `useSettingsStore.hydrate` 并行 `get_setting` 读取自动更新、AI 默认项、预算、反向回忆和时区。缺时区时以系统时区（兜底 UTC）调用 `set_setting`。桌面端 `needsFirstLaunchWizard` 发现 `freq_seed_cutoff` 为空 → `FirstLaunchWizard` 打开，默认 3000，滑块 200–30000、步长 100 → `frequency_preview` 返回分界附近词，百分比来自前端预设估计。Seed → `seed_known_from_frequency` 按词频表上限取词，以 `INSERT OR IGNORE` 写 `words`（已有行不改分类），另存 cutoff → 回读词集、显示插入数、关闭，失败留窗提示。Skip 只关闭并回读，未记完成状态。

### A03 恢复词集和刷新侧栏

无需向导或向导结束 → `hydrateFromDb` 并行 `get_all_known_lemmas`、`get_all_known_names`、`list_words(learning)` → `wordStore.hydrateFrom` 替换种子、更新版本，侧栏去掉 fallback 提示。启动读失败记录 console。独立 effect 在挂载、`libraryRefresh` 变化及每 30 秒运行 → `list_materials` 统计未读 ai_story，`count_due_srs` 和 `list_words` 分别更新 `srsStore`、`learningStore` 的数值及 version。非零才显示角标，`StatusBar` 常显 known、due、版本按钮。启动还用 `recent_practice_words(14, 50)` 写 `usageStore`，首行生成 Writing 悬停提示。以上查询不改词的状态。

### A04 切换页面和跨页返回

点四组共十个菜单 → `AppSidebar.onChange → setView`，`AppToolbar` 仅显示面包屑，`renderView` 切组件，无 URL 路由或历史栈写入。底部 Known、Learning、Due today 分别去 Words、Learning、Review，未附加筛选。Review 加载中或没有会话时仍标 Review，正文为 Learning。Reader、Library 才有导入按钮。档案点来源先关闭抽屉，ai_story 用 `storyToOpen` 进 Story 并在消费后清空，其他用 `load_material` 读到正文再切 Reader。查词或档案关闭通常回到原页面，顶层弹层的开关独立于 view。

## 阅读、材料与词网

### R01 在 Reader 临时阅读或编辑

切到 Reader → `ReadyHome.readerSeed` 首次为示例文章，之后保留最近载入的原文 → `ReaderPane` 把字符串传给 Tiptap，直接粘贴、输入或删除只更新编辑器和 `dirty`，不调用 IPC → 文本不同于初始字符串时出现 **Unsaved reader edits**。换正文时 `setContent` 重置标志。切走会卸载编辑器，重新进入取原文。需要归档的文章应从 R02 导入。

### R02 粘贴文章并归档

Reader 的 **Paste material** 或 Library 的 **Import** → `importOpen` 打开 `MaterialImportModal`，默认 Paste text。非空即可 **Load into reader**，100 字符只是建议。取消清空输入与错误 → 提交后关闭弹窗、更新 `readerSeed`，首个非空行截 80 字符作标题，`source_kind=paste` → 桌面端执行下述保存，成功更新 `activeMaterialId`、递增 `libraryRefresh`，提示去重词数和生词数。失败提示错误，正文已替换。浏览器仅提示载入字符数。两处入口均保留原视图。

**共用保存逻辑**（`src/app/lib/material-builder.ts`、`src-tauri/src/db/materials.rs:138`）　`buildMaterialInput` 分词、过滤已识别的人名，按 lemma 汇总次数、首次位置及句子预览。总词数取过滤前数量，去重数取过滤后数量。每次 `save_material` 独立事务插入 `materials`（原文、Tiptap JSON、来源等），给缺失的词插入 `words(state='unknown', state_source='import')`，保留已有状态，写 `word_materials`，回填排除 `known_names` 后状态严格为 `unknown` 的去重数。失败回滚本次事务。**导入不会自动建卡**。

### R03 选取或拖放本地文件

弹窗内点 **Open file…**（Tauri dialog 单选）或弹窗打开时拖入窗口 → `onDragDropEvent` 只取第一个支持的文件，`ingestPath` 置 `busy` 并按扩展名分流 → `.txt/.md/.markdown/.srt` 由 fs 插件 `readTextFile` 读取。SRT 后缀或前 4096 字符命中时间轴时，`stripSrt` 去时间轴、块号和字幕标签。其余直接用原文。以去扩展名文件名作标题、保留路径，按 R02 保存为 `file` → 提示文件名和统计。无支持文件、读取失败显示错误。取消选取不写入。EPUB 走 R04。

### R04 解析 EPUB 并分章保存

选取 `.epub` → `parse_epub` 在 Rust 阻塞线程读 ZIP、按 OPF spine 顺序抽取段落、标题、纯文本和 Tiptap JSON。缺少引用、无法读取或正文不足 200 字节的项跳过，剩余章节从 0 编号。没有可读章节则报错 → `saveEpubWithChapters` 先保存合并全文的 `epub` 父材料，再逐章保存带 `parent_material_id` 与 `chapter_index` 的 `epub_chapter`，父子各自建立词关联 → `list_child_materials` 回查，设置 `pickerChapters/pickerSaved` 并刷新 Library。父材料失败中止，单章失败继续，提示保存比例及最多三个失败章节。存在可选章节即弹出抽屉。

```mermaid
sequenceDiagram
    actor U as 读者
    participant M as MaterialImportModal
    participant H as ReadyHome
    participant T as Rust 命令
    participant D as Turso
    U->>M: 选择或拖入 EPUB
    M->>T: parse_epub(path)
    T-->>M: 可读章节
    M->>H: onEpubPicked
    H->>T: save_material(整书)
    T->>D: 提交父材料和词关联
    T-->>H: bookId
    loop 每个解析成功的章节
        H->>T: save_material(章节, bookId, index)
        alt 本章保存成功
            T->>D: 提交章节和词关联
            T-->>H: material_id
        else 本章保存失败
            T-->>H: 收集错误并继续
        end
    end
    H->>T: list_child_materials(bookId)
    T-->>H: 已保存章节摘要
    H-->>U: 保存结果和可选章节
    U->>H: 选章
    H-->>U: 从内存原文打开 Reader
```

### R05 选章或重开电子书

导入后或 Library 点书 → 重开时 `onOpenFromLibrary` 只取 `list_child_materials`，清空内存章节 → `EpubChapterPicker` 优先用内存原文按 `wordStore.version` 重算比例，否则读摘要的 `unknown_count / unique_tokens`。≤5% 绿色，≥12% 红色，其余橙色。点击行或 Open → 新导入时用内存原文及同位置摘要 ID，重开时用 `load_material` 读原文，更新 `readerSeed/activeMaterialId`、切 Reader、关闭抽屉。找不到章则报错，取消不加载。选章本身不写库。

### R06 点词、双击和查看相关文章

文档改变或 `wordStore.version` 改变 → `WordHighlightExtension` 重建装饰。按 Unicode 字母切词，保留内部撇号、拆开连字符，转小写去所有格后按动词、名词、形容词顺序尝试还原。命中熟词或符合人名拼写且已收录时无装饰，其次分别标记 `learning`、`unknown`。这一步无 IPC。

单击两种高亮之一，或双击选中文字（含熟词） → `ReaderPane.lookup` 保留词形和 lemma，打开 `WordLookupModal` 自动查词，后续走词典流程。选中文字点工具栏 **Related docs** 则取首个小写片段直接设 `wordDrawerLemma`，无选择时无动作 → `WordProfileDrawer` 调 `word_profile` 只读展示档案和来源。

### R07 在阅读中处理生词、熟词和人名

- **Mark known** → `wordStore.markKnown` 乐观加入 `known`、移出 `learning` → `mark_known` 写 `words` 状态、来源及时间 → 立即提示成功、关窗、重绘。写失败时恢复集合快照并记控制台。
- 符合人名大小写时点 **Ignore name** → `markKnownName` 更新 `knownNames` → `mark_known_name` 写 `known_names` → 人名高亮消失、提示并关窗，普通词状态不改。
- 想学习该词时填目标义点 **Add to Learning** → `LearningCaptureContext` 转给 `useDailyLearning.captureTarget` → `capture_learning_target` 新建或将未知词转成学习中，保留熟词分类，新增或复用释义卡 → 弹窗提示新增或沿用，刷新计数。熟词可从 **Linked docs** 的档案点 **Back to learning** 转为学习中，想改回未知则在 Words 选 `unknown`，走 `set_word_state`。

### R08 更换材料时记录阅读

`activeMaterialId` 从非空旧值变成不同值 → `ReadyHome` 比对 `prevMaterialRef`，异步调用旧材料的 `record_material_close` → 同一事务更新 `materials.read_at`，对关联且未命中人名表的每个词将 `words.exposure_count` 加一并更新时间，出现多次仍只加一。没有自动升级或排程 → 成功递增 `libraryRefresh`，失败提示进度未保存。只切侧栏、重开相同 ID 或直接退出都不触发这段逻辑。

### R09 查阅、筛选和排序材料库

进入 Library 或 `refreshKey` 改变 → `LibraryView` 并发请求 `list_materials`（根材料、当前生词数）和 `recommend_next(0.035, 5)`（所有未读材料按生词率与 3.5% 的绝对差加长度惩罚排序，理想 1000 词，惩罚最高 0.01）→ 第一名能匹配根材料时单列推荐卡，其余进虚拟列表。推荐失败降级为空，列表失败显示警告。空库提示导入。

切换 All、Comfortable（低于 2%）、i+1（2% 至 5% 含两端）、Stretch（超过 5%）或按上次打开时间、生词比例、长度、标题排序 → 本地 `filter/sort` 重算列表，不改推荐卡、不访问 DB。估读时长按每分钟 200 词，至少 1 分钟。

### R10 打开材料或从书架删除故事

点推荐卡、点击列表行或聚焦行按 Enter / 空格 → `onOpenFromLibrary` 对书走 R05，其余含 AI 故事均 `load_material` → 更新正文、ID 和视图，显示 Reader。Learning 推荐、Network 及档案普通来源使用 `openMaterialById` 直接载入，档案中的 AI 故事另转 Story。加载失败保留当前视图并提示。

普通列表的 AI 故事行点删除并确认 → `deletingId` 锁定按钮 → `delete_story` 归档快照并删除词关联和材料 → 从本地 `materials/recs` 移除并提示，已删除则警告，失败保留。其他材料行没有删除按钮。

### R11 浏览与筛选词网

进入 Network、点击 Refresh 或 `refreshKey` 改变 → `NetworkView` 并发只读 `build_network(500)`、`list_materials` → Rust 按同材料共现的不同邻词数、接触次数及 ID 取至多 500 个节点，以共同材料数为边权。Cytoscape 用 fcose 布局，颜色表示分类，大小表示接触量，透明度表示边权。无共现显示空态，图查询失败显示警告，材料列表失败仍可看图。

切分类、最少邻词数或多选材料 → `NetworkFilters` 更新 `filter`，按原始度数及是否命中任一材料过滤节点，剔除端点缺失的边，不重算权重，不发 IPC → 重排并更新可见数量。清空分类不显示节点，清空材料解除限制。

### R12 沿共现词追到原文

点节点 → `activeLemma` 高亮该词并打开 `ClusterDrillDown` → `cluster_for_word(lemma, 20)` 只读查询每层最多 20 个邻词。一跳显示共享材料及邻词的句子预览（同材料不保证同句），二跳显示标签 → 点击邻词或聚焦一跳行按 Enter / 空格换中心词，再触发查询。点共享材料标题通过 R10 回 Reader，关闭抽屉清空选中词。

## 词典、采集与查词记录

### D01 从任意视图打开词典

点右下浮钮 → `DictionaryFloat.openModal` 先取当前选区，为空才在桌面端尝试剪贴板插件 `readText`。读取失败照常开窗。普通页面双击则由 document 捕获选区，跳过输入框、按钮、链接、弹窗内容、ProseMirror 和故事查词区 → `normalizeLookupQuery` 接受以英文字母开头且只含字母、撇号或连字符的单词，转小写，不做词形还原。有效种子自动查，无效时浮钮开空窗，双击无动作。此步无 DB 写入。Reader、Story、Writing 可传原词形，Searches 与档案通过 `historyLookup.word + nonce` 重建弹窗。

### D02 查询、切词典和处理失败

`WordLookupModal` 挂载 → `list_remote_dictionaries` 拉选项，默认 All，同时按 `actionLemma` 调 `is_in_srs` 检查词义方向是否已存在。自动搜索、改字后停顿 450 ms、Enter 或 Search → `runLookup` 先按 D05 记录，再发 `lookup_remote_dictionary(query, dictionarySlug, limit=4)`。下拉切换本身仅改 slug。Rust 读 settings 与 KeyVault，向配置服务器的 `/api/v1/lookup` 查询 → 选中首条，展示词头、来源、耗时及释义。禁用或少地址、密钥时普通查询返回空，浏览器显示预览提示。列表为空时优先显示未配置，其他错误显示警告或无结果。有 Settings 回调的浮钮、历史弹窗可先关窗再去设置。

### D03 切词条、跟随链接和返回

点左列结果 → `activeEntryIndex` 改变，`DictionaryEntryFrame` 优先显示完整页面 HTML，再选片段，补资源基址并在 sandbox iframe 呈现，无 HTML 时显示文本。点内链 → 处理来自该 frame 的消息，把查询、词典、结果和索引压入最多 20 条的 `entryHistory`，走 D02 再查。Back 从内存恢复快照，不重复写历史。Linked docs 在提供回调时关闭词典并按当前词打开档案。关闭弹窗丢弃导航栈。

### D04 选定目标义加入学习

未排词义卡且检查完成 → 填 Focus sense，选填逗号分隔的 Accepted answers → Add to Learning。缺目标义则警告。弹窗经 `LearningCaptureContext → ReadyHome.captureLearningTarget → useDailyLearning.captureTarget` 传词形、词典、词头、HTML/文本快照，转换为 `accepted_forms`，带操作 ID、指纹、时间调用 `capture_learning_target`。Rust 组装 `meaning_recall` 提示，初始 context 为空，事务写 `learning_operations`、补建词或把 unknown 改为 learning、按词与方向插入到期为当前时间的 `srs_schedule`。已有 known 不改分类，同方向已有卡保留原目标。

成功 → 提示新增或已在学习，隐藏按钮，刷新 due 和 learning 数，不重排当前会话。失败 → 提示并允许重试。此处允许手填目标义，未要求远程查词成功。仅缺失上下文和显式回调时才走旧 `add_to_srs` 分支，当前主页面已提供上下文。Mark known、Ignore name 见 R07，入队后评分见 L04–L08。

### D05 查看、重查和清理历史

每次查询先在 localStorage 的 `wordbrain.dictionary.lookupHistory.v1` 更新去重列表，合法单词另由 `record_lookup_history` 在 `lookup_history` 插入或累加次数和最近时间，查询失败也可留下记录。进入 Searches 或监听到 `wordbrain:lookup-history-changed` → `SearchHistoryView` 调 `list_lookup_history(20)`，非空则同步本地，空或异常回退本地。输入框做不区分大小写的子串筛选，按结果位置分三组。点行或 Enter / 空格再查。× 或 Clear history → 先改本地，再调 `remove_lookup_history_word` 或 `clear_lookup_history` 删单词或整表，更新列表，失败只记 console。

### D06 需要 AI 帮助时

普通查词弹窗没有 AI 释义按钮，复习揭示读取已缓存的提示。要看 AI 解释，在故事填错并提交后由 `StoryView` 触发 `generate_mcq_explanation` 和 `save_story_explanation`，见 P05。要看用法批改和改写，通过 Writing 的 `submit_writing` 获取反馈，见 P08–P09。两者不会回填词典词条或自动修改目标义。

## 词表与档案

`words.state` 表示用户分类，`srs_schedule` 按词和方向单独排程。选 Learning 不会自动建卡，改 Known 或 Unknown 也不会停卡。每日选题检查 `enabled`、到期时间等条件，不要求 `words.state = 'learning'`（`src-tauri/src/db/learning.rs:429`）。因此词表人数与待复习卡数不能互推。

### W01 浏览、筛选和排序

进入 Words → `WordsView` 默认 All，可单选三态、多选来源。⌘/Ctrl+F 聚焦并选中搜索框，输入后 `useDebouncedValue` 等 300 ms，去空格、转小写 → `useWordsQuery` 以 `['words', filter]` 缓存 30 秒，调用 `list_words` 按状态、来源和 `lemma LIKE 前缀%` 查询 `words` 并统计 `word_materials`，无写入 → `usageStore.setMany` 同步练习次数，`WordsTable` 虚拟滚动、不分页，可按词、熟词标记日期、曝光或练习次数排序。无匹配提示清空结果，无任何词时可 Open Reader，错误显示 Alert。浏览器预览返回空列表并提示需要桌面端。

### W02 手动添加熟词

Add 或回车 → `AddWordInput` 去空格、转小写，要求首字符为英文字母，其余只允许英文字母、撇号、连字符。非法则警告。合法时进入 busy，`WordsView.onAdd` 查当前结果，命中就提示已知 → 否则 `useMarkKnownMutation` 调用 `mark_known`，向 `words` 插入或覆盖为 known、来源 `manual_list` 并记录时间 → 成功更新 `wordStore`、提示添加成功，失败报错。两种结果都使词表查询失效，父组件捕获错误后输入也会清空。

### W03 切换分类或单词设为未知

`WordStateCell` 下拉 → `useSetStateMutation` 调 `set_word_state`，Known 写 `manual` 和 `marked_known_at`，Learning / Unknown 清除来源和熟词时间。行末 Set unknown → `useUnmarkMutation` 调 `unmark_known`，同样更新已有行，成功后额外取消该行勾选。两路均保留笔记、历史和卡片 → 成功后 `wordStore.setState` 互斥维护 known / learning 集合，未知词从两者移除，变化时递增 version。查询失效后当前筛选可能移走此行。失败弹错，Learning 计数由独立轮询更新。

### W04 批量设为未知

勾选行或表头全选 → `WordsView.selection` 按 lemma 存 Set，切换状态或来源清空，改变前缀保留。非输入区 Esc 先清选择，无选择再清搜索。点 Unmark Selected 或在非输入区按 Delete / Backspace → `requestBulkUnmark` 按选择数量二次确认，取消不写 → `useBulkUnmarkMutation` 调 `bulk_unmark_known`，在一个事务内将匹配行统一置 unknown、清来源和熟词时间，不删除记录 → 成功后 `wordStore.bulkUnmark` 更新两集合、清勾选、按提交数量提示并刷新列表。失败回滚并提示，保留选择。没有批量标熟、建卡或物理删除入口。

### W05 编辑笔记

点击 Note → `WordNoteCell` 从原值建立 draft。Shift+Enter 换行，Esc 取消，失焦或 Enter 提交有变化的内容 → `useSetNoteMutation` 调 `set_user_note` 更新 `words.user_note` 和 `updated_at`，空白存 NULL → 立即退出编辑，重查后最多显示 40 字符，失败提示保存错误。

### W06 查看档案与返回出处

点词表 lemma，或由阅读、词典等入口传入词 → `ReadyHome.wordDrawerLemma` 打开 `WordProfileDrawer`，`reload` 用 `loadIdRef` 区分请求 → `word_profile` 按词查询 `words`、各方向 `srs_schedule`、最近各 10 条 `srs_review_log` 与 `practice_attempts`、`lookup_history`、`word_usage_log` 和关联材料，无写入 → 显示分类、笔记、复习前后稳定度、辅助情况、来源句和次数。无词行可查词或入队，失败展示错误。Dictionary 设置 `historyLookup` 自动查词。点文档或故事先关抽屉，再分别打开 Reader 或给 Story 传 `storyToOpen`，写作条目只读。

### W07 从档案改状态或直接入队

已有词点 Mark known / Back to learning → `onSetState` 锁定按钮，直接调 `set_word_state`，写入同 W03 → 同步 `wordStore`、刷新学习数、提示并重载档案。未跟踪的词或没有卡片的非熟词可点 Add to review queue → `onAddToSrs` 调 `add_to_srs`，事务内补建词行、新建立即到期的 `meaning_recall` 卡，已有同向卡则原样返回，新建时将 unknown 改为 learning → 提示新增或已在队列，本地设 learning、刷新到期和学习数、重载档案。失败弹错并解锁。此入口未采集目标义。

### W08 修订卡片或更换目标义

在某方向点 Edit prompt → `editingCard` 载入当前提示，必填 Focus sense，可改释义、逗号分隔的答案、词性、上下文和出处。Correction 直接保存，Replace focus 需再次确认 → `update_learning_card_prompt` 校验操作标识、指纹、revision 和 schedule_epoch，事务更新 `srs_schedule` 并在 `learning_operations` 留前后快照。两者都增加 revision。更换目标义还增加 epoch，重置 FSRS 状态及次数，标记 `pending_new_epoch`，保留原 due 与历史 → 成功关闭弹窗并重载，版本冲突警告并重查档案，其他失败显示错误。

## 每日学习与复习

入口见 `src/app/page.tsx:418`，状态由页面级 `useDailyLearning` 持有，`useSrsStore` 只保存侧栏计数和版本。计划与证据命令集中在 `src-tauri/src/commands/learning.rs`，排程计算在 `src/app/lib/srs.ts`。词的熟悉度、卡片记忆状态、会话题目的完成状态是三套独立数据。

### L01 查看学习概览并跳转

进入 Learning、Refresh 或 Retry → `LearningView.load` 进入 loading，并发读 `learning_stats`（14 天，按当前设备时差分日）、`recommend_next`（目标生词率 3.5%，最多 3 篇）、`recent_practice_words`（14 天，最多 12 词），无业务写入 → 展示今日复习、词汇分布、阅读推荐、练习池及累计活动。统计失败显示 Retry，其余两项失败分别回退为空列表，浏览器提示使用桌面端。点击分布跳 Words（不带状态筛选），推荐打开阅读器，词芯片打开档案，练习与历史入口切换对应视图。Refresh 只重拉这三项。

### L02 恢复计划与进入 Review

页面挂载 → `useDailyLearning.reload` 通过 `get_setting` 读取学习时区，调用 `resume_learning_session` → 按指定 ID 或优先 active、其次 paused、同状态最近更新的顺序读取 `learning_sessions.plan_json`，不新建任务 → `toSessionViewModel` 和 `toPlanSummary` 派生预算、剩余量和下一词。侧栏 Review 与概览 Start review 都只切视图。加载中或没有会话时显示 Learning，需要从 Today 卡片开始。侧栏另由 `refreshDueCount` 调 `count_due_srs`，页面约每 30 秒轮询。

### L03 选择时长与词形方向

在 Today 选 5、10、15 分钟或切换 Word form recall → `DailyPlanCard` 乐观更新 `useSettingsStore.dailyLearningBudgetMinutes/formRecallEnabled` → `set_setting` 写 `settings`，失败恢复原值并提示 → 控件反映选择。开关决定新计划是否纳入已有词形卡，不批量建卡，也不重排当前计划。

### L04 建立今日计划

点 Start today 或 Start anyway → `useDailyLearning.start` 用学习时区算出 `learning_day`，附预算、词形开关、每日上限 5 和操作 ID → `start_learning_session` 在事务中读取 `srs_schedule`、`words`、`known_names`、既有会话和作答耗时，写 `settings` 日历锚点、`learning_sessions` 快照与 `learning_operations` → 页面切 Review，空计划显示 Session finished，失败时可在 Learning 看到计划错误。

- 选题见 `src-tauri/src/db/learning.rs:396`。启用的卡排除已知人名，学习中或重学中的卡优先（可包含尚未到时的卡），再取到期复习与新目标。按活动耗时中位数估算，缺省词义 30 秒、词形 45 秒、语境 60 秒。预算约束题目选择，不是倒计时强制交卷。
- 新卡与需重新建立基线的旧卡共享每日额度，选题先扣其他计划预留的新目标，实际首次排程才消耗额度。每 5 个非新目标可穿插 1 个旧弱词，最多 2 个，候选包括低稳定性、长时间未练或曾失败的非重复词。
- 计划是生成时的快照。后加的卡不会自动插入。已生成会话恢复时直接读快照。

### L05 作答、揭示与查看轨迹

`DailyReviewSession` 取首个可做的 pending 项 → 词义题展示 lemma，词形题展示释义，语境题尝试挖空上下文。输入仅保存在 `answerText`，不自动比对，也没有专用数字评分或空格翻面快捷键 → Show answer 立即置 `assisted/revealed`，写本地恢复标记并调用 `record_session_item_event(reveal)`，在计划内记录揭示时间、暂时隐藏其他方向的相关题 → 展示缓存答案、焦点义、可接受答案和 Full trail 档案入口。揭示无需联网查词，缺少答案时警告并禁用正常评分。语境题实际字段不匹配，见问题清单。

### L06 单独增加词形卡

已揭示且有释义的词义题 → 点击 Add word form recall → `enableFormRecallForItem` 用释义作为提示、lemma 作为可接受答案 → `add_learning_card` 按 `word_id + card_kind` 去重，新建 `form_recall` 排程，与词义卡独立 → 重读原计划，失败显示错误。没有单独的成功提示。后续建计划还需启用词形方向。

### L07 评分并更新 FSRS

有答案和持久卡片快照的回忆题 → `previewSchedule` 用 ts-fsrs 的 `repeat` 给四个按钮显示预计间隔。用户未揭示时点击 Again / Hard / Good / Easy（日志值 1–4）或选择 Independent correct 再点 Save result（等价 Good）→ `buildSubmission` 用提交时刻调用 `schedule` 的 `next` 计算到期时间、状态、稳定性、难度、步数和复习次数等。新卡和需重新建立基线的卡从空卡计算。

`cardFromPersisted` 还原 New、Learning、Review、Relearning 四种排程状态，使用卡片的 `params_json`，默认关闭随机扰动。预览与提交共用同一套算法，取时点分别是构造视图和点击提交。间隔随卡片数据变化，按钮没有固定天数。前端另从上次复习和本次时间计算 `elapsed_days`，将日期转为毫秒传回 Rust。

`submit_learning_review` 校验活动会话、题目、快照版本、辅助状态、时间与同词干扰 → 事务内按旧 revision 更新 `srs_schedule`，追加 `srs_review_log`、`practice_attempts`，更新会话和操作回执。首次实际复习更新 `settings` 配额，旧卡重新建立基线时增加 `schedule_epoch`。成功评分可隐藏同词其他方向题，Again 若 30 分钟内再到期且预算未耗尽则尝试追加一道题 → 前端重读会话切至下一题，不自动把词标为 known。

### L08 自评、辅助答案、跳过与未答

选择下表操作 → `baseAttempt` 附输入和耗时，`submitAttempt` 或 `skipAttempt` 分流 → 下列仅记证据的路径调用 `record_practice_attempt`，写 `practice_attempts`、`learning_operations` 和会话题状态，不写 FSRS 日志、不扣首次复习额度 → 重读计划，推进到下一题。

| 用户操作                                      | 保存结果                          | 对当前题的影响                                |
| --------------------------------------------- | --------------------------------- | --------------------------------------------- |
| Skip                                          | `skipped`                         | 标记 skipped，不算完成预算                    |
| No answer                                     | `unanswered`                      | 标记 completed，计入预算                      |
| Incorrect / forgot 或 Ambiguous + Save result | `again` 或 `ambiguous`，无 rating | 标记 completed，与直接按 Again 的排程效果不同 |
| 揭示后按 Hard / Good / Easy                   | 辅助 `correct`                    | 标记 completed，三个按钮不产生各自预览的排程  |
| 语境题独立答对并保存                          | `correct`                         | 只记练习结果                                  |

揭示后 Independent correct 不可选。此时按 Again 仍进入 L07，但在揭示事件已落库时会被拒绝。

### L09 暂停、继续与等待

在计划卡或复习页点 Pause → `useDailyLearning.pause` 通过 `pause_learning_session` 将会话写为 paused，停止该 hook 的自动刷新 → 回 Learning 点 Resume session 时，`record_session_item_event(resume)` 将状态改回 active，继续原计划。正常 Continue session 只读 `resume_learning_session`。切换侧栏视图本身不暂停。

没有可立即回答的题时，`DailyReviewSession` 查找未来到期的 pending 回忆题 → 有则显示 Next review ready soon 和等待时间，定时重算。没有则显示 Session finished、已处理数和剩余数。页面级 hook 在非暂停时按最近到期时间、最长约 60 秒重读会话。完成画面本身不写会话终态。

### L10 提交失败与重试

点击评分或保存 → `useDailyLearning.submitAttempt` 先按 `operation_id` 将完整请求写入 localStorage，同一操作重试复用原请求 → Rust 以 `learning_operations` 核对请求指纹，相同请求可重放，不同内容复用 ID 会被拒绝 → 成功清除本地提交与揭示标记。版本冲突返回 `stale_revision`，标记过期题并重读，不重复写日志。异常保留请求并显示 Review update failed。这里依靠再次点击相同操作触发重试。

```mermaid
sequenceDiagram
    actor U as 学习者
    participant D as WordLookupModal
    participant H as useDailyLearning
    participant V as ReviewSession
    participant R as Rust commands
    participant DB as Turso
    U->>D: 选定焦点义并加入学习
    D->>H: captureTarget
    H->>R: capture_learning_target
    R->>DB: 确认词条并按方向去重新建排程
    R-->>H: already_scheduled
    U->>H: 开始今日计划
    H->>R: start_learning_session
    R->>DB: 按预算与配额写计划快照
    R-->>H: LearningSessionPlan
    H-->>V: 当前题与间隔预览
    alt 独立评分
        U->>V: 选择四档之一
        V->>H: submitAttempt
        H->>H: ts-fsrs 计算更新
        H->>R: submit_learning_review
        R->>DB: 版本校验通过后写排程、日志、证据和进度
    else 跳过
        U->>V: Skip
        V->>H: skipAttempt
        H->>R: record_practice_attempt
        R->>DB: 写证据及 skipped 状态
    end
    H->>R: resume_learning_session
    R-->>H: 更新后的计划
    H-->>V: 下一题、等待或结束画面
```

## 故事与写作

两页都从 `recent_practice_words` 取 `words.state='learning'` 的词，按练习次数、首次出现时间（空值按 0）、ID 升序。调用传入的天数目前不参与 SQL 筛选。练习写入证据和次数，不改熟悉度或 FSRS 排程。恢复数据用 `recoveryStorageKey` 按数据库身份隔离在 localStorage。

故事生成、错题解释和写作批改共用 Rust 的 `ai::ai_call`。先运行 `claude -p`，调用层报错再尝试 `codex exec`，每个进程等待输出的超时为 30 秒。命令层仍会校验结果。这里的“本地”指启动 CLI，应用会把相应的词、答案或原文交给 CLI，不能据此推断模型离线运行。

### P01 打开故事并选词

点 Story → `StoryView` 进入 `loading_seed` → 并发调用 `recent_practice_words(14, 5)`、`list_story_history`，只读词和按创建时间倒序的 AI 材料 → `idle` 默认全选并显示次数与历史。点击标签、移除图标或聚焦后按 Enter / 空格切换 `selectedWordIds`，不写库。无选择时禁用生成，无候选时仍可看历史。非 Tauri 环境或加载失败显示警告。

### P02 生成故事或另起一篇

点 Generate story → `generatingNew` 置位，按去重排序的词 ID 集合暂存操作 ID → `generate_story` 在 `learning_operations` 登记，调用 CLI 请求 120–180 词短文，检查空位数与题目数、四选项和正确下标。成功事务写 `materials`（`ai_story`、原文、Tiptap 占位符、`mcq_payload`）、`word_materials` 和操作结果 → 清临时 ID，`applyStory` 切到 `ready`，内联显示填空并刷新历史。生成失败提示错误，同一选词可复用 ID 重试，已完成的操作可回放。Generate new story 只回选词页并重新全选，不删原故事。

### P03 打开历史、查词与恢复进度

点击 History 中的故事，或从词档案经 `ReadyHome.storyToOpen` 跳转 → `onLoadHistory` 调用只读的 `load_story`，找不到时警告并刷新历史 → `makeBlankState` 从 `storyReview:<material_id>` 还原各空答案、提示和解释。有未答题时隐藏历史栏。双击正文选词经 `normalizeLookupQuery`、`lemmatize` 打开 `WordLookupModal` 自动查词，可经 `onDrillLemma` 看档案。Library 打开同一材料走 Reader，展示下划线原文。

### P04 自由填空、提示与提交

输入改 `blanks[i].picked`，Show choices 改为下拉框并置 `assisted`、`choicesVisible`，这两步只存本地。自由输入按 Enter 或点击 Check → 空值警告，否则前端去首尾空白、忽略大小写比较正确选项，置 `savingAnswer` → `submit_story_answer` 以操作 ID 去重，事务写 `learning_operations`、`practice_attempts`（`story_cloze`、对错与辅助标记），增加目标词 `usage_count` 并写 `word_usage_log`，答错也记一次 → 显示对错标签，错题附正确答案，全部答完恢复历史。提交失败保留输入并提示重试。

### P05 错题解释与重做

错答保存成功且无解释 → `loadingExplanation` 展示转圈，`generate_mcq_explanation` 接收错答、正答及 `useWordStore.known`（Rust 取前 800 项再排序去重），再用 `save_story_explanation` 更新该次 `practice_attempts.feedback_json` → 显示解释。失败弹错，答案仍已保存。Redo 清该空本地状态、生成新的尝试和操作 ID，旧证据保留，再提交另计一次。

### P06 覆盖或删除故事

- 点 Regenerate and overwrite → `regenerating` 置位 → `regenerate_story` 读取原词关联，先生成并校验，再事务覆盖同一材料及词关联 → 重载题目和历史，提示已覆盖。生成失败保留原故事。
- 历史栏点删除并确认 → `deletingStoryId` 标记该行 → `delete_story` 先把材料、词关联和作答快照存进 `learning_operations`，再删关联和材料 → 清成功删除项的本地进度，刷新列表。当前篇被删则回选词页，已不存在则警告。

### P07 进入写作、换词与草稿恢复

打开 Writing → `WritingView.fetchRecent` 调用 `recent_practice_words(14, 50)`，只读，默认首词。点侧栏词或聚焦后按 Enter / 空格切换 `activeIdx`，Next word 最多到末项 → Tiptap 按词 ID 恢复 `writingDraft:<wordId>`，待批改原文优先，其次草稿，否则预填 `lemma: ` 并聚焦末尾。无候选显示空态，加载失败弹错。每次编辑在本地保存原文和 JSON，不写 Turso。`wordStore.version` 变化触发重绘。点高亮词、方括号同义词或双击选词可自动查词。

### P08 提交写作与重试

点 Submit for grading → `onSubmit` 检查去空白后长度至少 5，冻结文本、JSON、操作与尝试 ID 到本地，显示等待反馈 → `submit_writing` 校验目标和长度，先事务写 `learning_operations`、`materials`（`writing_submission` 原稿）、`word_materials`、`practice_attempts`（`unassessed`）。剔除预填前缀后按整词匹配目标及最多 200 个练习候选，命中词各加一次使用次数并写日志。

事务外把原稿、目标及最多 2,000 个有频率排名的熟词交给 CLI → 成功后更新材料反馈、练习结果和操作响应，`useUsageStore` 与 `recent` 更新目标词次数。调用失败时页面保留 `pendingSubmission`，显示 Retry feedback。点击复用冻结输入，后端按操作指纹复用已有记录。只有首个事务成功后才有数据库原稿。

```mermaid
stateDiagram-v2
    [*] --> Draft
    Draft --> Frozen: 提交并本地冻结
    Frozen --> LocalOnly: 入库前校验失败
    LocalOnly --> Frozen: 按原输入重试
    Frozen --> Pending: 原稿和尝试提交成功
    Pending --> Pending: 批改失败后复用操作重试
    Pending --> Completed: 保存反馈
    Completed --> Draft: 接受改写或保留原句
```

### P09 处理写作反馈

`WritingFeedbackPanel` 按 `usage_verdict` 显示正确、错误或不确定，有 `diff_spans` 时标示增删，否则展示改写全文，非正确且有解释时显示 Why。点 Accept rewrite → 编辑器替换为 `corrected_text` 并聚焦，`SynonymSpanExtension` 从文本识别 `[a, b]`。Keep mine 保留现有编辑内容。两者都关闭反馈并清本地草稿，不发 IPC，数据库原稿及批改记录不变。

## 设置与更新

### S01 主题与学习偏好

点侧栏太阳或月亮 → `themeStore.toggleMode` 按当前实际主题切换并固定浅色或深色。Settings → General 可重新选 System → Zustand persist 仅把 mode 存到 localStorage 的 `theme-storage`。系统外观变化由 `startSystemThemeListener` 收到，`Providers` 同步 html 属性、配色和 AntD 算法。无 IPC。Learning policy 的预算和词形开关复用 L03，分别写 `learning.policy.session_minutes`、`learning.policy.form_recall_enabled`。时区来自 `learning.policy.timezone`，此面板没有手动选择器。

### S02 配置、测试或清除词典密钥

进入 Settings → `DictionaryApiSettingsPanel` 用 `get_dictionary_api_config` 获取开关、地址、是否有密钥。改值只影响表单，Save 或任一输入框 Enter → `save_dictionary_api_config` 规范化 URL，Rust 把开关和地址写 `settings.dictionary_api_config`，新密钥经 KeyVault 存 macOS Keychain 或 Stronghold。留空保留，Clear key 显式发空串删除。成功清输入并刷新标签，失败弹错。Test **先保存**再调 `test_dictionary_api_config` 拉字典列表，即使开关关闭也能测试，显示数量或原因。测试失败不还原原配置。

### S03 查看 CLI 和模型可用性

`AiPanel` 挂载并行调用 `ai_provider_status`、`codex_auth_status`、`list_configured_providers` → 显示 CLI 状态、缺失时的安装提示、授权和已配置标签。检测到可用凭据或点 Reload Codex models → `list_codex_models_from_auth` 经 Rust 请求远端模型目录，显示来源或错误。OpenAI 有目录时优先用目录并禁选不支持的项，否则用静态候选。当前型号不在目录中可自动切换并保存。仅查看状态不执行练习。

### S04 管理 AI 凭据和默认项

`ProviderKeyRows` 中 OpenAI、Anthropic、Ollama 的 Save / Clear → `AiPanel` 设 busy，`save_api_key` 写入或删除 KeyVault 项，重读配置标签，消息提示结果。Ollama 行只是配置标记。有 Codex 授权文件时点使用按钮 → `import_openai_key_from_codex_auth` 有可导入 API key 才保存，只有 OAuth 时返回状态提示，随后刷新授权和模型。选 Default API model 的提供商或型号 → `settingsStore` 立即更新下拉框，`set_setting` 保存 `ai.default_provider`、`ai.default_models`。故事和写作调用本地 CLI 链，未消费这两个偏好。

### S05 自动检查和手动检查更新

General 开关 → `setAutoUpdate` 更新 `autoUpdateEnabled`，桌面端 `set_setting` 写 `phase9.auto_update_enabled`，界面提示启用或暂停。`StatusBar` 常驻的 `UpdateChecker` 用 `getVersion` 读版本，默认开启，启用 3 秒后及每 30 分钟用 updater 插件 `check`，禁用或卸载清定时器。点版本按钮不看开关，显示忙碌、最新或失败消息，自动检查无更新或失败时静默。浏览器点击提示需打包应用。发布清单仅提供 macOS 更新包，Windows / Linux 有独立安装包，组件仅判断 Tauri 环境。

### S06 安装、延后与重启

发现更新 → `hasUpdate` 显示红点，`promptedVersionRef` 对同版本去重，弹出版本和说明。Later 清去重标记，下次检查可再提示。Update & Restart → 插件 `downloadAndInstall` 后 process 插件 `relaunch`，依次显示下载、安装、重启消息，失败提示原因。此流程没有业务表写入。

## 快捷键速查

| 生效位置                                 | 按键                              | 结果                                                               |
| ---------------------------------------- | --------------------------------- | ------------------------------------------------------------------ |
| Words                                    | ⌘/Ctrl+F、Esc、Delete / Backspace | 聚焦搜索、依次取消选择或清搜索、请求批量确认。后两项受输入焦点限制 |
| 添加熟词、笔记                           | Enter，笔记另有 Shift+Enter、Esc  | 提交、换行、放弃，笔记失焦也提交                                   |
| Library 行、Searches 行、词网一跳行      | Enter / 空格                      | 打开材料、重查、切中心词                                           |
| Story 词标签、Writing 候选词             | Enter / 空格                      | 切换选中或当前练习词                                               |
| Story 自由填空、词典搜索、词典设置输入框 | Enter                             | 交答案、搜索、保存配置                                             |
| Review                                   | 未绑定专用评分键                  | 用页面按钮操作。未发现全局切页或全局系统热键注册                   |

## 命令覆盖与旧入口

按 `src-tauri/src/lib.rs:58` 的注册表核对，共 70 个命令。上文涉及 62 个，另有以下 8 个未找到当前主界面的直接调用链。Tauri 插件提供的文件、剪贴板、更新和重启接口单独计算。

| 注册命令                           | 作用与实际替代路径                                                  |
| ---------------------------------- | ------------------------------------------------------------------- |
| `ping`、`count_known`              | 返回 pong 或查询熟词数。底栏直接取集合大小，Local 文案没有心跳探测  |
| `materials_for_word`               | 按词读来源。抽屉用聚合的 `word_profile`                             |
| `undo_auto_exposure`               | 仅回退来源为 auto_exposure 的旧分类。当前关文只记曝光               |
| `add_card_to_srs`                  | 旧按方向入队接口。档案用 `add_to_srs`，词典及词形卡走 learning 命令 |
| `list_due_srs`、`apply_srs_rating` | 旧到期列表、提交排程接口。当前用会话计划和 `submit_learning_review` |
| `register_word_use`                | 独立写练习次数和日志。故事和写作提交在各自事务内计次                |

## 问题清单（按严重程度排序）

**复核结果**　48 项均已修复（P1 13 项、P2 23 项、P3 12 项），无误判或暂缓。以下原始描述对应修复前的代码。

P1 会阻断核心操作、丢失内容或写错数据，P2 有替代路径或导致局部状态失真，P3 为提示、可维护性及次要体验问题。编号前五项建议优先复现。标有“可能”的现象取决于数据、操作顺序或请求时序。

**优先复现路径**

| 对应问题 | 操作顺序                                                              | 应检查的结果                                                                   |
| -------- | --------------------------------------------------------------------- | ------------------------------------------------------------------------------ |
| 1        | 无到期卡时 Start anyway，随后从词典加目标，回 Learning 再继续         | 是否仍恢复相同 session_id 和空 items，跨日后能否新建                           |
| 2        | 用词典新建卡，在预算充足时独立选 Again，到期再评                      | 比较第二题的 expected_revision、card_snapshot.revision 与 prompt.card_revision |
| 3        | 用含旧弱词的真实计划打开 context_cloze，点 Show answer                | 题面是否有原句，揭示是否能列出答案                                             |
| 4        | 提交 A 的写作，在反馈返回前切 B 并输入，收到 A 的反馈后选择 Keep mine | B 的内容应能重新打开，不能被 A 的操作清掉                                      |
| 5        | 查 A 并填目标义，不关闭弹窗改查 B，再看加入学习表单                   | B 的原词形、目标义、答案与词条快照应属于同一个词                               |

### P1 · 优先修复（13）

1. **空计划和做完的计划都可能锁住后续学习** `src-tauri/src/db/learning.rs:340`、`src-tauri/src/db/learning.rs:1662`、`src-tauri/src/db/learning.rs:375`、`src/app/components/learning/LearningView.tsx:478`。空队列仍建 active，处理完只改计数，恢复不筛学习日。Today 对 active/paused 只给继续路径。用户先点 Start anyway 再加词，或次日再开，可能一直看到旧的 Session finished。建议在追加 Again 后统一判断终态，处理空计划与跨日恢复，允许显式新建计划。

   **已修复**　`90f2ac9`、`0bde1c9`、`bd72d87`　按学习日恢复，空计划与末题完成后结束，追加 Again 后再判定。

2. **首次评分后同卡可能无法再评分** `src-tauri/src/commands/learning.rs:32`、`src-tauri/src/db/learning.rs:980`、`src-tauri/src/db/learning.rs:1889`、`src-tauri/src/db/learning.rs:2201`、`src-tauri/src/db/learning.rs:1435`。捕获时写入 `prompt.card_revision=0`，评分只递增排程版本。Again 追加题复制旧提示，跨计划重新读提示时也只补缺失字段。新版本与提示版本不等会报 prompt revision is stale。建议统一按当前排程版本生成提示快照，补测同轮 Again 与下轮首次再评。

   **已修复**　`90f2ac9`　新计划与同轮 Again 均按当前排程版本生成提示。

3. **旧弱词填空缺提示，揭示时可能中断渲染** `src-tauri/src/db/learning_selector.rs:321`、`src/app/components/srs/ReviewSession.tsx:332`、`src/app/components/srs/ReviewSession.tsx:444`。后端给 `cloze_text` 和嵌套的 `answer_snapshot.accepted_forms`，界面读 `context`，揭示再对缺失的顶层 `accepted_forms` 调用 filter。建议为填空题单独定义并适配 IPC 类型，用实际计划数据测试揭示。

   **已修复**　`0bde1c9`、`b3786a4`　单独适配填空题的题面与嵌套答案。

4. **写作换词后可能覆盖另一词的草稿** 在 A 等待批改时切到 B，A 返回后无条件替换当前反馈，接受或保留操作会清 B 草稿，接受还会改写 B 编辑器。见 `src/app/components/writing/WritingView.tsx:251`、`src/app/components/writing/WritingView.tsx:294`、`src/app/components/writing/WritingView.tsx:423`。建议按词和操作 ID 接收结果，清草稿前核对编辑版本。

   **已修复**　`3954681`、`6ef7cc8`　按词、操作和编辑内容校验反馈，保护后续草稿。

5. **改查另一个词后可能保存错义** `src/app/components/dictionary/WordLookupModal.tsx:147`、`src/app/components/dictionary/WordLookupModal.tsx:240`、`src/app/components/dictionary/WordLookupModal.tsx:307`。查 A 填写目标义，再改查 B，表单未重置，原 surface 仍优先。失败、响应乱序或加载中还可能取到 A 的词条。建议按词和词典隔离草稿，丢弃过期响应，快照只取匹配结果，保留手填路径。

   **已修复**　`a624eb0`　切词或切词典时清空旧表单与结果，丢弃过期响应。

6. **看答案后按 Again 会被拒绝** `src/app/components/srs/ReviewSession.tsx:236`、`src-tauri/src/db/learning.rs:1972`、`src-tauri/src/db/learning.rs:1412`。揭示落库后题已标为辅助，前端保留 Again 的 FSRS rating，Rust 拒绝所有辅助评分。建议两端统一辅助失败规则，禁用无效的间隔预览并给出可保存的失败路径。

   **已修复**　`0bde1c9`、`90f2ac9`　辅助 Again 仅记失败证据，不计算排程。

7. **写作超长后无法通过修改重试** Rust 在入库前拒绝超过 4,000 字节的原文，前端将所有失败标为已保存并冻结旧输入，缩短后重试仍发送旧文，重新打开也优先恢复旧文。见 `src-tauri/src/commands/writing.rs:78`、`src/app/components/writing/WritingView.tsx:143`、`src/app/components/writing/WritingView.tsx:189`、`src/app/components/writing/WritingView.tsx:274`。建议前端按相同单位校验，区分未入库和待批改，允许解冻另交。

   **已修复**　`3954681`　按 UTF-8 字节校验，区分未确认与已存待批改，编辑后可新交。

8. **覆盖故事后新题沿用旧答案** 原地更新保留材料 ID，`applyStory` 仍按相同 ID 和空位下标恢复旧答案、对错和解释，已完成的旧篇可让新篇直接显示答完。见 `src-tauri/src/db/story.rs:540`、`src/app/components/story/StoryView.tsx:259`、`src/app/components/story/StoryView.tsx:997`。建议按内容版本隔离恢复数据，覆盖成功后生成全新作答状态。

   **已修复**　`d2eacb7`　覆盖成功清空进度，按内容版本恢复并检查异步作答 ID。

9. **档案直接入队会生成无答案的复习卡** `src/app/components/words/WordProfileDrawer.tsx:178`、`src-tauri/src/db/srs.rs:236`、`src-tauri/src/db/learning.rs:2204`、`src/app/components/srs/ReviewSession.tsx:502`。立即到期的空提示卡能进入每日计划，用户只能选 No answer、跳过或另行编辑。建议入队前复用词典的目标义采集流程。

   **已修复**　`a624eb0`　档案通过词典采集目标义。

10. **Reader 编辑内容会丢失** `src/app/components/reader/ReaderPane.tsx:51`、`src/app/components/reader/ReaderPane.tsx:60`、`src/app/page.tsx:458`。输入只更新 dirty，切页卸载或载入新文本即丢稿，提示旁没有保存入口。建议按材料暂存草稿，换文前提供另存或放弃。

    **已修复**　`7a661c9`　分材料保留草稿，支持恢复、另存和放弃。

11. **词网可能持续重排** `src/app/components/network/NetworkView.tsx:190`、`src/app/components/network/WordNetworkGraph.tsx:137`、`src/app/components/network/WordNetworkGraph.tsx:145`。每轮布局结束回传耗时，耗时变化触发父组件重渲染，新的内联回调又触发布局 effect，可能反复随机移动并占用 CPU。建议直接传稳定的 `setLayoutMs` 并验证静置时布局次数。

    **已修复**　`b29c4d8`　稳定布局回调，回传耗时不再引起新布局。

12. **阅读记录可能漏记或误记** `src/app/page.tsx:195`、`src/app/page.tsx:214`、`src/app/page.tsx:242`、`src-tauri/src/db/materials.rs:450`。只在 ID 变化时记录，读完最后一篇直接退出不会落库。从 Library 连续导入两篇而未进 Reader，第一篇也会被算作已读。建议将导入和实际阅读分开，以 Reader 可见会话为单位幂等记录。

    **已修复**　`7a661c9`　Reader 实际显示材料时记一次曝光，避免依赖退出事件。

13. **加入学习后阅读器仍显示生词** `src-tauri/src/db/learning.rs:774`、`src/app/components/learning/useDailyLearning.ts:287`、`src/app/page.tsx:433`、`src/app/components/reader/ReaderPane.tsx:31`。数据库把未知词改成学习中，成功回调只刷新计数，没有同步 `wordStore.learning/version`。建议返回实际分类并同步词集合和词表缓存，保留已知词原分类。

    **已修复**　`90f2ac9`、`0bde1c9`　采集返回数据库实际分类，同步词集合与词表缓存。

### P2 · 交互与一致性（23）

14. **揭示或后台刷新可能清空输入** `src/app/components/srs/ReviewSession.tsx:197`、`src/app/components/learning/useDailyLearning.ts:162`、`src/app/page.tsx:462`。辅助标志改变触发清空答案与计时，定时 reload 置 loading 又可能让整张复习页卸载。建议按题目 ID 保留草稿和计时，区分首次加载与后台更新。

    **已修复**　`d9b9e88`、`9a5d3e2`、`b3786a4`　按题目保留输入与计时，后台刷新保留组件。

15. **暂停后仍能操作题目** `src/app/page.tsx:462`、`src/app/components/srs/ReviewSession.tsx:175`、`src-tauri/src/db/learning.rs:1310`、`src-tauri/src/db/learning.rs:1372`。复习页暂停后仍有会话和 pending 题，提交时后端要求 active。建议显示暂停页并提供原地恢复。

    **已修复**　`43b20da`、`d9b9e88`、`9a5d3e2`　暂停时仅提供恢复，服务端也校验会话状态。

16. **同词其他方向题过了 30 分钟仍被隐藏** `src-tauri/src/db/learning.rs:1758`、`src-tauri/src/db/learning.rs:368`、`src/app/components/srs/ReviewSession.tsx:171`。后端写 `buried_until` 后恢复时直接返回原计划，前端只取 pending，未见到时解封逻辑。建议恢复时按时钟和卡片版本重新判定可用性并更新计数。

    **已修复**　`43b20da`、`d9b9e88`、`b099774`　到时按启用状态和版本解封，等待页显示时间。

17. **到期数在不同页面和同一轮内口径漂移** `src-tauri/src/db/stats.rs:119`、`src-tauri/src/db/srs.rs:344`、`src-tauri/src/db/learning.rs:607`、`src-tauri/src/db/learning.rs:1660`。概览只按到期时间，侧栏还要求启用。计划排除新卡等但包含尚未到时的学习中卡，首题完成后又改按计划内题数重算。建议区分全库到期、本轮剩余和待引入新卡，复用各自统一的查询。

    **已修复**　`43b20da`、`d9b9e88`、`9a5d3e2`　区分全库已到期、其中的新卡和本轮复习剩余。

18. **故事未读角标无法靠做题消除** 侧栏按 `read_at` 统计，Story 打开和提交都未更新该列，Reader 记录关闭才写。见 `src/app/page.tsx:144`、`src-tauri/src/db/story.rs:631`、`src-tauri/src/db/materials.rs:450`。建议统一 Library、档案、Story 的打开方式或明确标注阅读与做题的区别，并在约定节点刷新角标。

    **已修复**　`1c626e9`、`9a5d3e2`　首次保存作答标记已读并刷新角标，覆盖重置未读。

19. **写作重试入口可能消失** 重新进入时只能从练习队列恢复，提交增加次数后该词可能跌出前 50，改为熟词也会离队。见 `src/app/components/writing/WritingView.tsx:79`、`src/app/components/writing/WritingView.tsx:141`、`src-tauri/src/db/usage.rs:135`。建议用独立的待批改列表恢复操作。

    **已修复**　`8dbe79b`　按当前库的待批改草稿补回离队词。

20. **AI 返回空内容时可能跳过备用 CLI** 空输出或无法解析成结构的 Claude 文本仍可返回成功，调用链提前结束，随后业务层才报错。见 `src-tauri/src/ai/cli_provider.rs:463`、`src-tauri/src/ai/cli_provider.rs:487`、`src-tauri/src/ai/chain.rs:74`。建议在决定是否回退之前校验结构化响应。

    **已修复**　`c3f65ff`　调用链选定提供方前校验结构化响应。

21. **故事选词可能与计次对象不符** 校验只比较正文空位和返回题数，目标词不匹配时还可按位置套用原词 ID。见 `src-tauri/src/commands/story.rs:259`、`src-tauri/src/commands/story.rs:280`。建议核对每个选词恰好出现一次且与正确选项相符。

    **已修复**　`1c626e9`　每个目标恰好命中一次并校验正确选项。

22. **熟词和人名可能显示虚假成功** `src/app/components/dictionary/WordLookupModal.tsx:284`、`src/app/stores/wordStore.ts:67`、`src/app/stores/wordStore.ts:87`。未等待 IPC 就关窗报成功，熟词失败回滚整套集合可能覆盖并发操作，人名失败甚至没有回滚。建议等待确认后报成功，仅回退当前词或重新同步。

    **已修复**　`56fd60d`　持久化成功后才更新词集合、关闭弹窗。

23. **查词历史清空后可能重现** `src/app/lib/lookup-history.ts:54`、`src/app/lib/lookup-history.ts:113`、`src/app/components/dictionary/SearchHistoryView.tsx:126`。先广播本地删除，订阅者可能把删除前的 DB 值写回来，DB 返回空又回退本地。失败也会显示已清空。建议以成功返回的空数组为准，完成后再通知，缓存按数据库隔离。

    **已修复**　`c18a914`　按库隔离，数据库空结果有效，写成功再广播，旧读取失效。

24. **安装失败后同版本重试无弹窗** `src/app/components/common/UpdateChecker.tsx:25`、`src/app/components/common/UpdateChecker.tsx:39`、`src/app/components/common/UpdateChecker.tsx:45`。仅 Later 清除版本标记，安装失败后再次检查仍被去重。建议失败释放标记，已安装但重启失败时单独提供重启。

    **已修复**　`865c5c1`　安装失败允许同版重试，重启失败单独重试重启。

25. **自动更新与 AI 偏好可能未保存** `src/app/stores/settingsStore.ts:55`、`src/app/stores/settingsStore.ts:103`、`src/app/components/settings/GeneralSettingsPanel.tsx:52`。写失败只记日志，开关仍提示成功。建议与学习策略共用失败回滚及抛错逻辑，并等设置加载完成再安排自动检查。

    **已修复**　`865c5c1`　偏好写入成功才更新，自动检查等设置加载完成。

26. **词典 Test 会覆盖可用配置** `src/app/components/settings/DictionaryApiSettingsPanel.tsx:85`、`src-tauri/src/commands/dict.rs:134`、`src-tauri/src/commands/dict.rs:354`。测试前已持久化，测试时又不检查 enabled，可能连通却查不到词。建议用临时参数测试，或明确标为保存并测试，分别展示连通与启用状态。

    **已修复**　`2cdd633`、`3a367e7`　临时参数测试，不写配置，更换服务器需另填密钥。

27. **词典请求存在重复和错误隐藏** `src/app/components/dictionary/WordLookupModal.tsx:269`、`src/app/components/dictionary/WordLookupModal.tsx:418`、`src/app/components/dictionary/WordLookupModal.tsx:548`。输入后立即回车未取消计时器，可能重复记次。切换词典不刷新，列表请求失败先显示未配置。建议统一以词和 slug 调度请求，手动查时取消延迟任务，优先显示错误。

    **已修复**　`56fd60d`　手动查取消延迟任务，切词典重新查询，优先显示错误。

28. **批量取消可能波及隐藏行** `src/app/components/words/WordsTable.tsx:154`、`src/app/components/words/WordsView.tsx:193`、`src/app/components/words/WordsView.tsx:59`。改变搜索前缀后，确认仍提交整个选择集，可将屏幕外的学习中词一并改成未知。建议清除选择或在确认框列出隐藏词数量及预览。

    **已修复**　`56fd60d`　搜索变化清除选择，批量动作限定可见行。

29. **档案与词表可能显示不同分类** `src/app/components/words/WordProfileDrawer.tsx:206`、`src/app/lib/words/useWords.ts:22`。从 Words 打开抽屉改状态只重载档案和 Zustand，原表仍读 React Query 旧行，缓存到期本身不会触发刷新。建议档案和词典写入后统一使 `['words']` 失效。

    **已修复**　`56fd60d`　档案与词典写入后使词表查询失效。

30. **添加熟词的结果受当前筛选影响** `src/app/components/words/WordsView.tsx:107`、`src-tauri/src/db/words.rs:131`。All 下已有 unknown / learning 也提示已知，筛掉同一行又能覆盖分类及来源。建议按全局 known 集合判重，明确提示是否转为熟词。

    **已修复**　`56fd60d`　全局熟词集合判重，学习中词转熟前确认。

31. **卡片冲突后再次保存仍可能失败** `src/app/components/words/WordProfileDrawer.tsx:256`、`src/app/components/words/WordProfileDrawer.tsx:272`。冲突后只更新 profile，弹窗仍拿旧 editingCard 的 revision 和 epoch。建议保留草稿并让用户对照最新卡片重新确认，或关闭编辑器提示重开。

    **已修复**　`56fd60d`　冲突后关闭过期编辑器并提示重新打开。

32. **新正文与原材料 ID 可能错配** `src/app/page.tsx:205`、`src/app/page.tsx:229`、`src/app/lib/epub-import.ts:87`、`src/app/page.tsx:299`。普通导入保存失败或 EPUB 回查失败仍可切到新正文而沿用旧 ID。Library 的 Load into reader 也未切视图。建议统一提交正文、ID 和视图，临时正文显式置空 ID，章节直接保留保存返回的 ID。

    **已修复**　`6a566dd`、`9a5d3e2`　统一打开正文与 ID，临时正文置空 ID，章节沿用保存回执。

33. **EPUB 生词率重开后变化** `src/app/components/reader/EpubChapterPicker.tsx:170`、`src-tauri/src/db/materials.rs:320`。导入时把所有非熟词含 learning 都算作生词，重开只算 unknown。建议两条路径共用三态口径，补一组含学习中词的对照测试。

    **已修复**　`6a566dd`　新导入和重开均仅统计 unknown。

34. **EPUB 推荐和词网筛选断开** `src-tauri/src/db/materials.rs:276`、`src-tauri/src/db/materials.rs:585`、`src/app/components/library/LibraryView.tsx:71`、`src/app/components/network/NetworkFilters.tsx:131`。推荐第一名若为子章节，根材料表找不到它且不尝试后续推荐。筛选器又把仅有的书籍父行过滤掉。建议提供包含章节的选择列表，推荐按 ID 直接打开或回退到可显示项。

    **已修复**　`6a566dd`、`9a5d3e2`、`398ef0f`　词网加载子章节，推荐可解析章节。

35. **缺失章节可能被静默跳过** `src-tauri/src/parsers/epub.rs:65`、`src-tauri/src/parsers/epub.rs:77`、`src/app/page.tsx:274`。解析阶段直接跳过无法读取的章节，前端只报告保存失败，可能显示整本成功。建议区分过滤短页与解析异常并返回章节诊断。

    **已修复**　`6a566dd`、`9a5d3e2`　分开报告短页、解析错误和保存失败。

36. **直接邻词可能误列为二跳** `src-tauri/src/db/network.rs:268`、`src-tauri/src/db/network.rs:326`。二跳只排除了已显示的前 20 个直接邻词，同文有更多词时其余直接邻词仍可进入二跳。建议按全部直接关联排除后再限量。

    **已修复**　`398ef0f`　先排除所有和中心词共现的词，再对二跳结果限量。

### P3 · 文案、重复入口与维护（12）

37. **前端保留另一套未接入的计划与复习逻辑** `src/app/lib/learning.ts:112`、`src/app/lib/learning.ts:152`、`src/app/lib/ipc.ts:238`、`src/app/components/srs/DueQueueBadge.tsx:19`。未找到生产界面调用 `isFsrsEligible`、`buildLearningPlan`、`listDueSrs`、`applySrsRating` 或挂载此徽标，实际走 Rust 计划、学习命令与页面轮询。建议标明兼容用途或移除冗余实现，优先测试生产调用链。

    **已修复**　`1edbdd1`、`95592fe`　生产提交共用评分资格判断，旧计划和 IPC 标注兼容用途，移除闲置徽标。

38. **排程器记录版本与依赖不符** `package.json:48`、`src-tauri/src/db/learning.rs:798`。依赖为 ts-fsrs 6.x，新卡写死 5.4.2，影响排程追溯。建议由实际执行计算的前端传递版本并验证入库。

    **已修复**　`1edbdd1`　新卡和评分日志使用实际运行的 ts-fsrs 版本，不改变计算方式。

39. **练习队列的时间参数与空态提示误导** SQL 忽略天数且只选学习中词，Story 却建议多导入或阅读。见 `src-tauri/src/db/usage.rs:123`、`src/app/components/story/StoryView.tsx:709`。建议移除无效参数，空态直达添加学习目标。

    **已修复**　`95592fe`　移除无效天数参数，练习空态直达目标义采集。

40. **练习旧入口残留** `src/app/components/story/StoryUnreadBadge.tsx:21` 与 `src/app/page.tsx:136` 重复轮询逻辑，实际挂载的是后者。`src/app/stores/usageStore.ts:65` 的独立计次也未被两页调用。建议合并角标逻辑并清理未用入口，保留提交事务内的计次。

    **已修复**　`95592fe`　只保留页面角标和提交事务计次，旧 Rust 命令保留兼容。

41. **历史日期分组不真实** `src/app/components/dictionary/SearchHistoryView.tsx:42`、`src/app/lib/lookup-history.ts:60`。丢弃时间戳后把筛选结果前五条当今天、接着两条当昨天，搜索会改变所属日期。建议保留 lastLookedUpAt 按本地日期分组，缺时间时只写最近。

    **已修复**　`7badb49`　按本地日历日分组，无时间记录显示 Recent。

42. **首次向导重复出现和重复读取** `src/app/components/onboarding/FirstLaunchWizard.tsx:70`、`src/app/components/onboarding/FirstLaunchWizard.tsx:136`、`src/app/components/onboarding/FirstLaunchWizard.tsx:152`、`src/app/page.tsx:570`。Skip 未设完成标记，重启再问，Seed 后父子各回读一次。建议区分稍后与永久跳过，集中一次回读。

    **已修复**　`c306b16`　区分稍后与永久跳过，父组件统一回读。

43. **模型默认值对当前练习无效** `src/app/components/settings/AiPanel.tsx:318`、`src-tauri/src/ai/chain.rs:74`。用户能保存 API 型号，但生成链按 CLI 顺序运行。建议标出影响范围，或在有消费方后再展示默认选择。

    **已修复**　`2638933`　在选择器旁明确提示本地 CLI 练习不读取默认 API 型号。

44. **浏览器预览也会提示入队成功** `src/app/components/learning/useDailyLearning.ts:275`、`src/app/components/dictionary/WordLookupModal.tsx:300`、`src/app/components/dictionary/WordLookupModal.tsx:329`。预览有上下文却直接返回空值，弹窗按新增成功处理。建议禁用写按钮并说明桌面端限制。

    **已修复**　`ff713c9`、`1edbdd1`　浏览器禁用写入并说明桌面限制，采集方法也拒绝无宿主调用。

45. **词频来源筛选值不匹配** `src/app/components/words/WordsToolbar.tsx:33`、`src-tauri/src/db/words.rs:68`、`src-tauri/src/db/words.rs:246`。下拉传 frequency_seed，初始化写 seed_freq，精确匹配会漏掉初始化词。建议共用来源枚举。

    **已修复**　`ff713c9`　词频来源筛选使用实际入库值 seed_freq。

46. **搜索命中数分母恒等于分子** `src/app/components/words/WordsView.tsx:197`。两项都传筛选后行数，建议单列命中数或独立获取搜索前总数。

    **已修复**　`ff713c9`　搜索完成后只显示命中数。

47. **相关文章查词口径不同** `src/app/page.tsx:397`、`src-tauri/src/db/profile.rs:122`。工具栏只转小写并取首个片段，选中 running 可能查不到按 run 存储的档案。建议与点词共用分词和词形还原逻辑，未选词时禁用按钮。

    **已修复**　`39744d2`、`95592fe`　仅启用阅读区内的单词选区，与点词共用分词和词形还原。

48. **阅读兼容入口闲置** `src/app/components/reader/WordCardPopover.tsx:19`、`src/app/components/reader/EpubChapterPicker.tsx:179`、`src/app/lib/ipc.ts:186`。主流程直接挂载词典和订阅版本，未调用旧弹层、刷新 hook 或自动升级撤销接口。建议确认兼容要求后清理，并同步修正 `src-tauri/src/commands/materials.rs:13` 的自动升级注释。

    **已修复**　`39744d2`、`95592fe`　清除未调用的前端入口，保留历史撤销命令并修正注释。
