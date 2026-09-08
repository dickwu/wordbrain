# WordBrain 完整运行逻辑与记忆链路审查

分析日期：2026-09-04。基线：v0.3.0 / HEAD `0442eef`，按当前工作树检查；运行环境 `ts-fsrs 5.4.2`。本文描述**当前实现**，重构目标见 [记忆方案](wordbrain-memory-redesign.md)，验收见 [测试与评估规范](wordbrain-memory-test-spec.md)。Evidence 表示代码或运行结果直接证明，Inference 表示推论，Unknown 表示尚未验证。

## 1. 整体结论

WordBrain 已具备“个人材料 → 查词 → 收词 → 间隔复习 → 故事/写作 → 单词档案”的主要模块，Learning 页面也已经把这些入口汇总。它目前是以 lemma 为中心的材料管理与练习工具：阅读曝光、SRS 评级、练习次数分别更新数据，尚无统一的每日训练计划和可查询的独立回忆/运用证据。

最优先的问题是调度状态保存不完整，其次是后台状态与前端镜像的写入边界、练习结果持久化，以及“known/Level”的学习含义。单纯增加练习入口或更换 AI 提示词无法解决这些基础问题。

| 排名 | 结论                                                       | 类型 / 置信度             | 依据                                                                                                                                          |
| ---- | ---------------------------------------------------------- | ------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| 1    | FSRS 卡片恢复丢失 state/learning_steps，改变第二次起的调度 | Evidence / 高             | `src/app/lib/srs.ts:44,86`；下文运行复现                                                                                                      |
| 2    | 后台晋级后的 UI 同步还会发送默认 manual 标熟，覆盖来源     | Evidence / 高             | `src/app/components/srs/ReviewSession.tsx:128` → `src/app/stores/wordStore.ts:43` → `src/app/lib/ipc.ts:20` → `src-tauri/src/db/words.rs:120` |
| 3    | 曝光、SRS、usage 分别计数，不能等价解释为长期记住          | Evidence + Inference / 高 | `src-tauri/src/db/materials.rs:435`、`src-tauri/src/db/srs.rs:270`、`src-tauri/src/db/usage.rs:39`                                            |
| 4    | 故事/写作没有统一答题事件和恢复事务，无法可靠追踪对错变化  | Evidence / 高             | `src/app/components/story/StoryView.tsx:258`、`src-tauri/src/commands/writing.rs:165`                                                         |
| 5    | 学习主页有汇总与跳转，没有根据薄弱/到期证据安排整次学习    | Evidence / 高             | `src/app/components/learning/LearningView.tsx:67`、`src-tauri/src/db/usage.rs:124`                                                            |

## 2. 进程与运行边界

```mermaid
flowchart LR
  User[用户] --> UI[Next 静态页面 / Tauri WebView]
  UI --> State[Zustand + React Query + 组件状态]
  UI --> IPC[Tauri IPC]
  IPC --> Rust[Rust commands]
  Rust --> DB[(本地 Turso / SQLite)]
  Rust --> Dict[私有 Dictionary API]
  Rust --> CLI[Claude CLI → Codex CLI]
  Rust --> Vault[KeyVault]
  DB --> Read[Learning / Profile / 推荐 / 图谱读模型]
  Read --> UI
```

- 前端入口为 `src/app/layout.tsx:33` → `src/app/providers.tsx:53` → `src/app/page.tsx:67`。这是静态导出单页应用；主视图由 React `view` 切换，默认 Learning；不是按后端网页路由组织功能。`src/app/page.tsx:471` 列出 Reader、Library、Learning、Review、Story、Writing、Network、Words、Searches、Settings。
- Rust `src-tauri/src/lib.rs:17` 注册系统插件；`:39` 同步初始化 KeyVault，预热 AI 状态缓存，`:50` 异步初始化数据库；`:57` 注册所有 IPC。
- `src-tauri/src/db/mod.rs:41` 打开应用数据目录的 `wordbrain.db`，应用 schema，`:70` 将连接放入 `OnceLock<Mutex<Connection>>`。DB 操作通过 Rust 串行持有连接锁；时间戳主要为 epoch 毫秒。
- **Inference / 中置信**：异步 DB 初始化与前端首次 IPC 存在就绪竞争可能。初始化失败记录日志，前端 hydrate 捕获后继续；尚未用慢磁盘/失败启动注入证明用户可见症状（`src-tauri/src/lib.rs:50`，`src/app/page.tsx:100`）。
- 普通浏览器开发模式无法替代桌面验证：使用演示词集、部分 localStorage 回退，多个页面在非 Tauri 状态显示占位；IPC 数据与真实持久化仍需桌面或后端集成测试。
- 本地优先指词表、材料和记录保存在本机。词典请求、CLI 所连接的模型服务、GitHub 更新检查仍是外部依赖；不能将 README 的“Everything runs locally”解释为完整离线功能或模型推理也在本机。

## 3. 启动、首次使用与设置

1. `src/app/page.tsx:100` hydrate Settings；`needsFirstLaunchWizard()` 检查频率初始化设置，未完成则打开 `FirstLaunchWizard`。
2. 用户选择词频 cutoff，Rust 从内置 SUBTLEX 插入前 N 个词为 `known / seed_freq`，记录 `freq_seed_cutoff`。这是初始化假定，不是逐词测试（`src-tauri/src/commands/words.rs:23`；`src-tauri/src/db/words.rs:46`）。
3. `wordStore.hydrateFromDb()` 读取 known lemmas 和 known names，替换前端 Set；due 与 learning 数量单独加载（`src/app/stores/wordStore.ts:151`；`src/app/page.tsx:104`）。人名白名单单独存储。
4. `src/app/page.tsx:123` 每 30 秒重读 materials 计算未读故事，同时刷新 due/learning 数量；写作 tooltip 在挂载时用 `recentPracticeWordsIpc(14,50)` 取一次。
5. 主题由 themeStore/Providers 管理；Settings 的自动更新、AI 选择、HTTP fallback 等字段通过 settings IPC 保存 JSON（`src/app/stores/settingsStore.ts:12,44,88`）。部分设置先改 UI，保存失败只记录日志。
6. 词典 URL/启用状态与密钥分开；密钥不返回 renderer。KeyVault 实际按平台实现：macOS Keychain，非 macOS Stronghold snapshot（`src-tauri/src/keys.rs:1,55,154`）。
7. **Evidence / 高**：AI 设置仍展示 HTTP fallback 相关文案和开关，但 `src-tauri/src/ai/chain.rs` 只实现 Claude→Codex CLI。不能把这些字段当作第三路调用已经存在（`src/app/components/settings/AiPanel.tsx:381`，`src/app/stores/settingsStore.ts:13`）。

## 4. 阅读材料链路

### 导入与建立词关联

- 导入入口：粘贴、txt/md/srt、epub（`src/app/components/reader/MaterialImportModal.tsx:27,72,144`）。SRT 在前端解析，EPUB 经 Rust blocking parser 解析 OPF spine，拆章节（`src/app/lib/parsers/srt.ts`；`src-tauri/src/commands/materials.rs:45`；`src-tauri/src/parsers/epub.rs:48`）。
- `src/app/lib/material-builder.ts:44` 调 tokenizer / lemmatizer，按 lemma 聚合次数、首次位置、句子 preview，排除 known names，再生成 `SaveMaterialInput`。
- `src-tauri/src/db/materials.rs:126` 在事务中插入 material、补齐 unknown word、插入 word_materials。导入建立的是内容关联，不是每次看到词的认知记录。
- EPUB 先保存书，再逐章独立保存（`src/app/page.tsx:276`）。每个保存事务可靠，但整本书并非一次原子导入；中途失败可能留下部分书/章节（Inference，由顺序调用推得，未注入失败）。

### 阅读与查词

- Library 取 materials、打开完整材料进入 Reader；Profile 根据 source_kind 跳 Reader 或 Story（`src/app/page.tsx:471`、`src/app/components/words/WordProfileDrawer.tsx:328`）。
- Reader 使用 Tiptap；`src/app/components/reader/WordHighlightExtension.ts:26` 对非 known token 增加 unknown decoration，点击打开词典。known set version 更新会重建装饰（`src/app/components/reader/ReaderPane.tsx:33,51`）。
- **Evidence / 高**：实际高亮为 known / 非 known 二分；learning 没有独立 Set，属于非 known。文档提到的三色状态不等于已经实现三态阅读高亮（`src/app/stores/wordStore.ts:13`、`src/app/stores/learningStore.ts:1`）。
- **Evidence / 高**：Reader 可编辑，但 `src/app/components/reader/ReaderPane.tsx:59` 的 update handler 只测绘制时间，没有保存内容 IPC；直接在 Reader 临时输入/编辑不等价于通过导入保存材料。持久化入口目前是 import/saveMaterial。

### 关闭材料、曝光与推荐

- 切换/关闭当前材料调用 `recordMaterialClose`（`src/app/page.tsx:166`）。`src-tauri/src/db/materials.rs:435` 更新 read_at，并对关联词 exposure_count +1；同一材料反复 close 也累计，不检查阅读时长或独立阅读日。
- 默认阈值 5：先处理已 learning 的 known 晋级，再处理 unknown→learning，防止同一次连升两级。因此同一词连续关闭同一材料达到阈值再关闭一次，可能走完两级（`src-tauri/src/commands/materials.rs:13`；`src-tauri/src/db/materials.rs:472,505`；`src-tauri/tests/materials_test.rs:157`）。
- 页面提示晋级并提供 Undo；自动晋级后的 `wordStore.markKnown` 又写 manual 来源，可能影响按来源限定的撤销（见第 10 节）。
- 推荐按当前词状态重新计算材料 unknown ratio，偏好接近 target=0.035，展示 i+1（`src-tauri/src/commands/materials.rs:87`，`src/app/components/learning/LearningView.tsx:74`）。**Inference**：这是以词表推算的材料难度代理，不能证明用户实际理解率或精确最佳学习难度。

## 5. 查词、词表、单词档案和图谱

| 功能         | 当前输入 → 输出 / 写入                                                                        | 代码依据                                                                                                                              |
| ------------ | --------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------- |
| 查词         | Reader 点击、全局双击/选词/剪贴板或搜索；先记查询历史，再请求字典条目                         | `src/app/components/dictionary/DictionaryFloat.tsx:51`；`src/app/components/dictionary/WordLookupModal.tsx:168`                       |
| 词典服务     | Rust 发 bearer 请求 `/api/v1/lookup`，另取 `/api/v1/dictionaries`；renderer 收条目，不收密钥  | `src-tauri/src/commands/dict.rs:179,376`                                                                                              |
| 历史         | 规范化单词、查询次数、最后查询时间；Tauri IPC + 浏览器 localStorage fallback；页面最近 20 个  | `src-tauri/src/db/lookup_history.rs:19`；`src/app/lib/lookup-history.ts:53`；`src/app/components/dictionary/SearchHistoryView.tsx:29` |
| 标熟         | markKnown 乐观更新 Set，再 fire-and-forget IPC；失败只日志，不回滚                            | `src/app/stores/wordStore.ts:43`                                                                                                      |
| 加复习       | `add_to_srs` 幂等建 schedule；unknown→learning，已有 known 不降级                             | `src-tauri/src/db/srs.rs:82`                                                                                                          |
| Words        | React Query 查询，按来源/状态/前缀筛选；修改状态/笔记，批量取消 known                         | `src/app/lib/words/useWords.ts:10,26`；`src/app/components/words/WordsView.tsx:35`                                                    |
| Words 范围   | DB 显式过滤 unknown，即使传入该状态也丢弃；Learning unknown chip 仅跳 Words，不能查看相同集合 | `src-tauri/src/db/words.rs:183`；`src/app/components/learning/LearningView.tsx:195`                                                   |
| Profile      | 聚合词状态、SRS、最近 10 条 review、查词、usage、原文/故事/写作材料                           | `src-tauri/src/db/profile.rs:78`；`src/app/components/words/WordProfileDrawer.tsx:77`                                                 |
| Profile 操作 | 查词、入 SRS、标熟、回 learning；材料按类型跳转。写作材料当前不支持点击恢复写作               | `src/app/components/words/WordProfileDrawer.tsx:246,369`                                                                              |
| Network      | 最多取 500 词构建共现图，前端筛 state/material/degree；点击显示一/二跳邻居与共现材料          | `src/app/components/network/NetworkView.tsx:52`；`src/app/components/network/ClusterDrillDown.tsx:38`；`src-tauri/src/db/network.rs`  |

图谱边来自材料共现，不自动代表近义、反义、词根或语义关系。查询历史也不等于学习完成；二者都是可用于回顾的线索。

## 6. FSRS 复习链路与复现

```mermaid
sequenceDiagram
  participant UI as ReviewSession
  participant DB as Rust / DB
  participant FSRS as ts-fsrs
  UI->>DB: list_due_srs(now)
  DB-->>UI: due 排序的一次性队列
  UI->>DB: 预取字典 + materialsForWord
  Note over UI: 用户先回忆，再 reveal，选择评级
  UI->>FSRS: schedule(persistedCard, rating, now)
  FSRS-->>UI: SchedulingUpdate（当前丢失部分状态）
  UI->>DB: apply_srs_rating
  DB->>DB: 更新 schedule + review log + 晋级判断
  DB-->>UI: 结果
  UI->>UI: 下一张 / 完成本次队列
```

- 当前提示为英文 lemma，揭示后显示完整词典和个人原文句子，用户用 Again/Hard/Good/Easy 自评（`src/app/components/srs/ReviewSession.tsx:288`）。没有强制书面答案；它可以支持主动回忆，但无法核实是否在 reveal 前独立完成。
- 按钮 `<1m / 8m / 2d / 9d` 是固定文本，不是该卡实时预估（`:22`）。
- due queue 只在 loadQueue 时读一次；每次评完增加 index，Again/Hard 仅加入薄弱词总结；没有本次短间隔自动重排（`:61,115,139,143`）。
- DB 计数规则是每次 rating 都 reps+1，Again 才 lapses+1；reps>=3 且 14 天无 Again 即可晋级 known。Hard 也计入、无跨日门槛（`src-tauri/src/db/srs.rs:301,342`）。
- known 与 schedule 可共存，毕业不删除 schedule；这可以服务长期维护，本身不是缺陷。需要在产品上明确“熟悉”和“仍需复习”并不冲突（`src-tauri/src/db/srs.rs:208,365`）。

### 已执行的 FSRS 对照

固定时钟与 `enable_fuzz:false`，从空卡连续选择 Good；直接保留 ts-fsrs 完整 Card，与通过当前 `schedule/cardFromPersisted` 保存/恢复后的路径比较。当前安装版本 5.4.2：

| 轮次 | 原库完整 Card 的下一间隔 | 当前持久化封装的下一间隔 | 恢复前后差异                        |
| ---- | ------------------------ | ------------------------ | ----------------------------------- |
| 1    | 10 分钟                  | 10 分钟                  | 起始均 New                          |
| 2    | 2 天                     | 10 分钟                  | 正常输入为 Learning，封装恢复为 New |
| 3    | 11 天                    | 10 分钟                  | 正常输入为 Review，封装仍恢复为 New |

证据位置：`src/app/lib/srs.ts:44` 缺 state/learning_steps，`:86` spread createEmptyCard 后没有覆盖这些字段；IPC 和 `src-tauri/src/db/schema.rs:140` 同样未存。上述数值是此版本/参数/序列的复现，不是未来算法应硬编码的间隔。正确验收应比较完整 Card 与 DB 往返后的状态轨迹。

现有 `src/app/lib/__tests__/srs.test.ts:27` 仅要求间隔/稳定性不减，因此恒定 10 分钟也会通过；`:49` 还用下一 due 作为 last_review，不能代表真实评级时刻。

## 7. 故事、写作与 AI

### Story

- `src/app/components/story/StoryView.tsx:120` 取近期低 usage 词（默认 14 天，最多 5 个），交给 Rust AI chain。
- 提示词要求短故事、每词一个空、四选一；Rust 校验下划线空位和题目数量，转换为 `{{N}}`，保存 `ai_story` material、mcq_payload 与关联词（`src-tauri/src/commands/story.rs:117,219`；`src-tauri/src/db/story.rs:66`）。
- 答题在组件状态中标记完成，不论对错注册一次使用。错误再请求解释；使用记录失败只 warn（`src/app/components/story/StoryView.tsx:258,286,292`）。
- `word_usage_log` 只有 word_id/surface/time，没有 answer/outcome/material_id/idempotency key；重开历史故事无法从它恢复每个空的作答状态，也不能推算历史正确率（`src-tauri/src/db/schema.rs:201`）。

### Writing

- 侧栏同样取近期低 usage 词；选择 target，在 Tiptap 写句子，提交文本与 JSON（`src/app/components/writing/WritingView.tsx:51,129`）。
- Rust 验证输入，调用 AI 生成 corrected_text、用词 verdict、解释、synonym spans；寻找文本中的其他近期词，保存 `writing_submission`，随后逐词注册 usage（`src-tauri/src/commands/writing.rs:67,113,165,178`）。
- 原文、反馈、关联保存到 material；diff 和可接受改写在前端展示（`src/app/components/writing/WritingFeedbackPanel.tsx`）。写作材料与 usage 各自事务，整体不是一个事务；中途失败可能出现“已保存但报错”，重试需防重复。
- usage_count 每 use +1，Level=min(10,usage_count)；对错都可以增加。它保留了努力信号，不能当作运用能力分数（`src-tauri/src/db/usage.rs:39,146`）。

### AI 依赖与降级

- 统一 `ai_call` 依次调用 claude-p、codex-cli；二者失败返回结构化失败信息（`src-tauri/src/ai/chain.rs:1`）。可用性探测有缓存，并支持 binary env override（`src-tauri/src/ai/cli_provider.rs:241`）。
- 子进程用临时工作目录、受限环境、JSON/schema 解析及超时控制（`src-tauri/src/ai/cli_provider.rs:132,208,327`）。CLI 可用不代表账号登录或生成质量可用。
- 当前 Story/写作新内容与评阅依赖真实模型调用。测试主要用假 CLI/固定结果，不能证明真实模型输出质量；“仅用已知词解释”主要是提示词约束，不能宣称严格执行。
- Story/Writing 选词只看 `first_seen_at`、unknown/learning、usage；旧于窗口、first_seen 为 NULL 或 known 的词不在池中，也未关联近期 Again/Hard 或反复查词（`src-tauri/src/db/usage.rs:124`）。

## 8. 数据模型与谁能改写它

```mermaid
erDiagram
  words ||--o{ word_materials : appears_in
  materials ||--o{ word_materials : contains
  words ||--o{ word_surfaces : has
  words ||--o| srs_schedule : scheduled
  words ||--o{ srs_review_log : rated
  words ||--o{ word_usage_log : practiced
```

| 表 / 状态      | 事实含义                                                             | 主要写入者                             |
| -------------- | -------------------------------------------------------------------- | -------------------------------------- |
| words          | lemma 身份、known/learning/unknown、来源、频率、累计曝光/usage、笔记 | seed、材料保存/关闭、Words、SRS、usage |
| known_names    | 姓名白名单，与真正词汇分开                                           | schema seed、手工名字标记              |
| materials      | 原文、Tiptap JSON、source_kind、父子章节、read_at、MCQ/写作内容      | import、Story、Writing                 |
| word_materials | 词与材料多对多；出现次数、首次位置、句子摘要                         | 材料/故事/写作保存                     |
| word_surfaces  | lemma 的表面词形                                                     | schema 提供该表；不是掌握证据          |
| srs_schedule   | 现有每词一条调度快照，部分 FSRS 字段                                 | add_to_srs / apply_srs_rating          |
| srs_review_log | 评级、时刻、前后 stability                                           | apply_srs_rating                       |
| word_usage_log | 哪个词在哪个练习界面被使用                                           | register_word_use                      |
| lookup_history | 规范化查询词、次数、时间；按 lemma 关联而非每次事件表                | record_lookup_history                  |
| settings       | JSON 设置                                                            | 各设置 IPC                             |
| 前端 stores    | UI 镜像/计数、主题与偏好；不是持久化事实库                           | hydrate、各组件与 mutation hooks       |

schema 定义见 `src-tauri/src/db/schema.rs:15,41,75,86,123,140,153,168,182,201`。现有迁移主要为 `CREATE IF NOT EXISTS` 与列存在判断，不是带版本和失败恢复记录的完整迁移流水线。

## 9. 统计、更新与恢复能力

- Learning 取词汇状态漏斗、来源细分、due/scheduled、近 7 天新词、按本地日分桶的复习次数、材料/故事/写作总数（`src-tauri/src/db/stats.rs:63`）。这描述活动量与分类，不验证长期保留率。
- Profile 是现成的跨模块读模型，适合承接下一阶段的证据呈现，避免新建另一套词详情（`src-tauri/src/db/profile.rs:78`）。
- UpdateChecker 启动 3 秒后及每 30 分钟查更新；可关闭自动检查，仍可手动检查、下载安装并重启（`src/app/components/common/UpdateChecker.tsx:12,93`；`src-tauri/tauri.conf.json:40`）。
- IPC 清单与源码未发现 DB 备份/导出/恢复功能；README 描述手工拷贝本地文件。重构迁移不能假定已有可靠的一键回滚功能。WAL 活跃时不能随意只复制主 DB 文件并声称备份完整。

## 10. 问题优先级及实质影响

| 优先级 | 当前事实 / 影响                                          | 方案所需结果                                        |
| ------ | -------------------------------------------------------- | --------------------------------------------------- |
| P0     | FSRS 恢复为新卡；实际间隔退化                            | 全量算法字段往返，旧数据显式标记不确定性            |
| P0     | 后台晋级后 markKnown 再写 manual，且 IPC 失败不回滚      | DB mutation 与 UI mirror 分离；保留来源；失败可恢复 |
| P0     | Story 答题写入可丢，Writing 事务分段                     | 提交幂等、结果/usage/关联原子提交、崩溃恢复         |
| P1     | 曝光关闭次数能自动晋级 known；reps+无 Again 被解释为毕业 | 接触量与回忆证据分开；不自动宣称真正掌握            |
| P1     | 固定 due 快照不接回短间隔词；提示间隔固定                | 动态短期队列、暂停/恢复、真实间隔预览               |
| P1     | 近期窗口排除旧薄弱词；各入口各选词                       | 共享每日计划与候选策略，保障旧词覆盖                |
| P1     | known/unknown/learning、Level、SRS 字段含义容易混淆      | 显示来源、熟悉度、回忆与运用证据，保留人名隔离      |
| P1     | 字典失败时仍可 reveal/rate，缺持久化的自足题目答案       | 卡片本地提示/答案快照；缺答案允许跳过、不计失败     |
| P2     | Reader 编辑无保存、导入部分成功、启动就绪可能竞争        | 明确草稿/保存契约，迁移先加就绪/错误状态测试        |
| P2     | i+1、图谱共现、活动总量可能被过度解释                    | 作为内容与活动线索，避免包装成记忆效果指标          |

来源覆盖详细链路：`src/app/components/srs/ReviewSession.tsx:129` / `src/app/page.tsx:178` → `src/app/stores/wordStore.ts:53` → `src/app/lib/ipc.ts:20` 默认 manual → `src-tauri/src/db/words.rs:131` 覆写 state_source。这是确定的调用语义；未在真实用户 DB 试写。方案需增加集成测试确认后端返回后只更新镜像、不发生第二次持久化。

## 11. 验证记录与边界

| 检查                               | 本轮结果                    | 能证明 / 不能证明                          |
| ---------------------------------- | --------------------------- | ------------------------------------------ |
| `bun run test`                     | 18 文件，106 测试通过       | 现有前端断言通过；不覆盖上述完整 SRS 轨迹  |
| `bunx tsc --noEmit`                | 退出 0                      | 当前 TS 类型检查通过                       |
| `cargo test --locked`（src-tauri） | 66 单元 + 20 集成 = 86 通过 | 真实 Turso 单元/文件数据库集成测试通过     |
| ts-fsrs 对照执行                   | 证实第二次起轨迹偏离        | 当前 5.4.2 封装缺字段的可重复行为          |
| 桌面整条学习路径                   | 未执行                      | 不声称生产 UI 全流程验收通过               |
| 真字典 / 真实 Claude 与 Codex      | 未执行                      | 不声称远程服务/真实模型输出已验证          |
| 长期记忆提升                       | 未评估                      | 方案需独立设计延迟测试，不能由工程测试推断 |

当前出现 package.json、bun.lock、Cargo.lock 的并行依赖升级差异，不属于本报告修改；验证基于当时已安装依赖及当前 lock，不能泛化为未测试的其他版本。测试出现 Vite 配置加载弃用提醒与 jsdom pseudo-element 提示，未导致失败。

历史核对：已定向检索 Nowledge，命中“usage counter + Level 与 FSRS 独立”“Story/Writing 新入口”“14 天低 usage 轮换”等决定，并与本地旧 spec 对照。旧 spec/README 中的 HTTP fallback、三态高亮、自动保存或已完成标准均不能代替当前代码证据。

独立事实核对：`verifier` 于 2026-09-04 返回 APPROVE，并独立复现 FSRS 差异。核对记录保存在 `.omx/context/wordbrain-runtime-verification-20260904.md`。
