# DP-SHADOW-EXECUTION-EVIDENCE-02B — Generation Flow 图与数据来源表

- 阶段：**第一阶段（实现前审查）**
- 日期：2026-12-14
- 性质：只读审查。本文件交付前**未修改任何源码**。
- 结论先行：**现有系统只有一个 generation id**（WebSocket 订阅代次）。Book generation 与
  asset generation **不存在**，需要新增派生，而不是把多个 id 合并。

---

## 0. 四类"generation/时间"概念的实际状态

任务要求区分四类。审查结果是：**只有第 1、2 类真实存在，且系统用同一个 id 表示它们；
第 3 类不存在；第 4 类是另一个维度（采样时刻），本来就不该合并。**

| # | 概念 | 现状 | 载体 | 取值来源 |
| --- | --- | --- | --- | --- |
| 1 | WebSocket connection generation | **存在** | `RxProbe::state.generation: u64` | `RxProbe::connect()` |
| 2 | Subscription generation | **存在，且与 #1 是同一个数** | 同上；`SubGen(u64)` 是它的能力令牌 | 同上 |
| 3 | Asset / token 对应的 Book generation | **不存在** | — | — |
| 4 | Execution sampling time | **存在，独立维度** | `TimeFacts::actual_sample_ms` | `clock::now_ms()` |

### 0.1 为什么 #1 与 #2 是同一个 id（不是缺陷）

`RxProbe::connect()` 的调用点在**订阅帧真正发出之后**（`shadow.rs:6625-6650`）：

```rust
let sub_frame = collector::subscribe_frame(&windows);
ws::send_json(&mut socket, &sub_frame).await?;   // 先发订阅
...
let subscription = rx_probe.connect();            // 再铸代次
```

代码注释写明理由：*"A socket that never carried a subscription is not a connection whose
silence would mean anything."* 因此**一个 generation 必然同时对应一个已订阅的连接**，
两者是同一个事件的两面，不存在"连上了但没订阅"的代次。

**这不违反任务 §3 的禁止项。** §3 禁止的是把**不同的** id 强行塞进一个整数；这里系统
本来就只有一张 id 表，新增的 Book generation 是对它的**派生**（见 §3），不是合并。

### 0.2 唯一的代次计数器是进程级单调

```rust
pub fn connect(&self) -> SubGen {
    state.generation = state.generation.wrapping_add(1);
    state.frames = 0;
    state.last_frame_ms = None;
    state.tokens.retain(|_, seen| seen.generation == generation);  // 旧代次令牌表清空
    SubGen(generation)
}
```

- 单调递增，不重置，进程内唯一。
- 重置的是 **socket 计数器**与 **token 表**，不是 id。
- 旧代次的 `SubGen` 仍可传递，但 `note_frame` 会返回 `false` 并**不记录**。

---

## 1. Generation Flow 图

```
 ┌──────────────────────────────────────────────────────────────────────────┐
 │  ① CLOB WebSocket 读循环（每连接一个任务，顺序执行，不并发）              │
 │                                                                          │
 │   ws::next_text(&mut socket)                                             │
 │        │ text                                                            │
 │        ├─→ collector::parse_frame(&text) ──────────────→ Vec<Event>      │
 │        ├─→ raw_frame_identity / raw_frame_type ────────→ asset_ids 等    │
 │        │                                                                 │
 │   subscription: SubGen  ←── rx_probe.connect()（订阅帧发出后才铸）        │
 │        │                                                                 │
 │        ├─→ rx_probe.note_frame(subscription, recv_ms, …) → recorded      │
 │        │      └─ recorded=false 表示"旧代次帧"，但【只影响诊断计数】      │
 │        │                                                                 │
 │        └─→ send_book_with_diag(BookMsg::Events(BookEvents {              │
 │                   recv_ms, events, diag }))    ← ★★ LOSS POINT ①         │
 │                   generation 没有随行                                    │
 └────────────────────────────────┬─────────────────────────────────────────┘
                                  │ mpsc（FIFO，背压有上限）
 ┌────────────────────────────────▼─────────────────────────────────────────┐
 │  ② 引擎 select 循环                                                       │
 │                                                                          │
 │   BookMsg::Disconnected(recv_ms, reason) → engine.on_book_disconnected() │
 │        └─→ 对每个 tracker 施加 kind=gap 事件（清空 book / snapshot_ms）   │
 │                                                                          │
 │   BookMsg::Events(batch)                                                 │
 │        └─→ engine.on_book_events(batch.events, batch.recv_ms)  ← ★★ LOSS │
 │                   generation 仍然缺失                                    │
 └────────────────────────────────┬─────────────────────────────────────────┘
                                  │
 ┌────────────────────────────────▼─────────────────────────────────────────┐
 │  ③ on_book_events：把事件分派到 per-window tracker                       │
 │                                                                          │
 │   Event::Book{bids,asks}                                                 │
 │        └─→ tracker.apply_snapshot_levels(snap_ms, bids, asks)  ← ★★ LOSS │
 │                └─→ book.reset_snapshot(Some(snap_ms))                    │
 │                    snapshot_ms ← recv_ms（本地接收域）                   │
 │                                                                          │
 │   Event::Prices{changes}                                                 │
 │        └─→ tracker.apply_price_change(recv_ms, …)              ← ★★ LOSS │
 │                └─→ book.apply(side, price, size)                         │
 │                                                                          │
 │   Event::TickSizeChange → tick_size_*（与代次无关）                       │
 │   Event::Trade → 忽略                                                     │
 └────────────────────────────────┬─────────────────────────────────────────┘
                                  │
 ┌────────────────────────────────▼─────────────────────────────────────────┐
 │  ④ execute_due_tracks（在 advance_time 内，采样时刻 now_ms）             │
 │                                                                          │
 │   fill = simulate_buy_usdc_exact(&target_tracker.book, …)                │
 │   book_evidence = book_evidence_at(target_tracker, now_ms, fid)          │
 │        └─→ BookEvidence { generation: None,                             │
 │                           generation_status: "NOT_CAPTURED_IN_STEP_1" }  │
 │   ExecutionEvidence::build(time, book, walk, …)                          │
 │        └─→ if book.generation.is_some() { degrade }  // 目前永远不触发   │
 └──────────────────────────────────────────────────────────────────────────┘
```

### 1.1 四个 ★★ 断点（generation 丢失处）

| 断点 | 位置 | 丢失内容 |
| --- | --- | --- |
| ① | `BookEvents` 构造 | `subscription` 的 u64 未写入批次 |
| ② | `on_book_events(events, recv_ms)` | 签名无 generation 参数 |
| ③ | `apply_snapshot_levels` / `apply_price_change` | tracker 不接收、不保存代次 |
| ④ | `book_evidence_at` | 硬编码 `generation: None` |

修复顺序必须 ①→②→③→④，否则 ④ 只能靠"执行时刻查 `rx_probe.generation()`"，
而那正是任务 §4.4 明确禁止的做法（见 §2 的风险实测）。

---

## 2. 审查发现的两个既有风险（现有行为，本轮不改决策）

### 2.1 R-1：轮换/看门狗重建**不产生** Disconnected

`Disconnected` 只在**错误路径**发送（连接失败 6604/6634、读错误 6804/6808、
流结束 6812、空闲超时 6824、重订阅失败 6898、心跳写失败 6947）。

**看门狗重建（7041-7090）与引导轮换（6962-6991）只 `break` 内层循环**，
`connect_path = rebuild.unwrap_or(SubPath::Reconnect)` 后直接重拨下一个代次
（7129-7135）。**没有 `BookMsg::Disconnected` 入队。**

后果：

- `on_book_disconnected` 不被调用 ⇒ `tracker.apply(gap)` 不执行 ⇒
  `snapshot_ms` **不被清空**，`book` **不被重置**；
- 新代次连上后，**旧代次的 Book 仍是可交易的那个 Book**，直到新代次的
  第一帧 `book`（snapshot）到达并 `apply_snapshot_levels` 覆盖它；
- 这段窗口内 `rx_probe.generation()` 已是 **N+1**，而 tracker 的 Book 来自 **N**。

**这是既有行为。本轮不改变它**（任务 §4：不得为使证据通过而偷偷改变模拟器决策）。

### 2.2 R-2：`note_frame` 的拒绝不影响入队

```rust
let recorded = rx_probe.note_frame(subscription, recv_ms, &frame_type, &asset_ids);
...
let enqueue = if events.is_empty() { SkippedEmpty } else {
    send_book_with_diag(&tx, BookMsg::Events(...))   // 与 recorded 无关
};
```

`recorded == false`（旧代次帧）时**仍然入队、仍然被引擎应用**。

当前**不可达**：读循环是单任务顺序执行，旧 socket 在新代次铸出前已 drop，
不存在并发读取；且通道 FIFO 保证旧批次先于 `Disconnected` 被消费。

**但它是"代次丢失"结构上的直接后果**：一旦将来引入并发 socket 或批量重排，
它就会变成真实的污染路径。本轮把它标记为**结构风险**并在证据侧兜底
（旧代次 delta ⇒ `GENERATION_SUPERSEDED` ⇒ E1），不改入队逻辑。

### 2.3 由此得出的核心设计约束

> **绝对不能在执行时刻读 `rx_probe.generation()` 来标注 Book。**

R-1 使这个值在轮换后立刻领先于 Book 的实际代次。若按它标注，就会把
gen-N 的 Book 贴上 gen-(N+1) 的标签——正是任务开头点名禁止的
"用执行时刻的全局 current_generation 冒充 Book 自身的 generation"。

**唯一正确做法：代次随帧进入通道（①），在 snapshot 建立 Book 时写入 tracker（③），
证据只读 tracker 记录的值（④）。`rx_probe` 的当前值只作为
`active_generation_at_sample` 对照项，永不取代 `book_generation`。**

---

## 3. 数据来源表

| 字段 | 类型 | 权威来源 | 谁写入 | 何时失效 | 备注 |
| --- | --- | --- | --- | --- | --- |
| `RxProbe.generation` | `u64` | `RxProbe::connect()` | socket 任务 | 进程结束 | 订阅帧发出后才 +1 |
| `SubGen(u64)` | newtype | `connect()` 返回 | socket 任务 | 该 socket drop 后 | 传错则 `note_frame` 返回 false |
| `BookEvents.generation` | `u64`（**新增**） | `subscription.generation()` | socket 任务，入队时 | — | 断点①的修复 |
| `IncrementalBookTracker.book_generation` | `BookGeneration`（**新增**） | snapshot 到达时的批次代次 | `apply_snapshot_levels` | gap / 新 snapshot / 未知 | 断点③的修复 |
| `IncrementalBookTracker.generation_verdict` | `GenerationVerdict`（**新增**） | 最近一次 snapshot/delta 比对 | 同上 | 同上 | 五态之一 |
| `BookEvidence.book_generation` | `Option<u64>`（**新增**） | 上面的 tracker 字段 | `book_evidence_at` | — | 断点④的修复 |
| `BookEvidence.active_generation_at_sample` | `Option<u64>`（**新增**） | `rx_probe.generation()` | `book_evidence_at` | — | **仅对照**，不参与归属 |
| `BookEvidence.generation_status` | `String` | verdict → 字符串 | `build()` | — | 五态 + `NOT_CAPTURED_IN_STEP_1`（仅旧 Schema） |
| `BookEvidence.generation_source` | `String`（**新增**） | 枚举 | `book_evidence_at` | — | `rx_batch` / `not_supplied` |
| `TimeFacts.actual_sample_ms` | `i64` | `clock::now_ms()` | `execute_due_tracks` | — | 采样时刻，#4 维度 |
| `tracker.book.snapshot_ms` | `Option<i64>` | 帧 `recv_ms` | `apply_snapshot_levels` | gap / 新 snapshot | **本地接收域** |
| `tracker.last_event_recv_ms` | `Option<i64>` | 帧 `recv_ms` | snapshot **和** delta 都写 | gap | **混合语义，见 §4** |

---

## 4. `book_received_ms` 语义澄清（任务 §11）

审查结论：**现有两个字段语义确实不同，且 `last_event_recv_ms` 是混合的。**

| 字段 | 写入者 | 实际含义 |
| --- | --- | --- |
| `tracker.book.snapshot_ms` | 仅 `apply_snapshot_levels`（及 `Book::reset_snapshot`） | **建立当前 Book 锚点那一帧** 的接收时刻 |
| `tracker.last_event_recv_ms` | `apply_snapshot_levels` **与** `apply_price_change` **都写** | **最近一次改变过 Book 的任何事件**（snapshot 或 delta）的接收时刻 |

因此：

1. 两者**不保证**先后关系。刚建立 snapshot 后两者相等；随后 delta 到达则
   `last_event_recv_ms > snapshot_ms`；而 `last_event_recv_ms` **绝不会**
   早于 `snapshot_ms`（除非 gap 清了 snapshot，见下）。
2. `last_event_recv_ms` **不是** "snapshot 接收时间"，也**不是**纯 "delta 接收时间"，
   而是"最近一次写 Book 的时间"。证据里把它命名为 `book_received_ms` 并当作
   "Book 的接收时刻上界"是**正确**的，但若有人读成"snapshot 到达时间"就会错。
3. **gap 路径会把两者都置 `None`**（`apply` 的 `is_data_gap` 分支），
   所以 `None` 表示"上一次 gap 之后还没有任何 Book 事件"，不是"字段缺失"。

**本轮处理：**

- 不改字段名（改名会动到序列化/桌面解析路径，超出本阶段范围）；
- 在 `BookEvidence` 的文档注释与数据字典中**明确标注混合语义**；
- **不人为排序、不修正时间戳**，保持原始值；
- 证据的 `book_snapshot_ms <= actual_sample_ms` 与
  `book_received_ms <= actual_sample_ms` 两条界仍然成立（两者都来自
  已发生的事件），02A-R2-R1 的检查无需放宽。

---

## 5. 状态机（任务 §5）

```
                    ┌─────────────────────┐
   无 snapshot ────→│ GENERATION_UNKNOWN  │←──── 未提供代次（replay/测试）
                    └──────────┬──────────┘
                               │ snapshot 到达且带代次 G
                               ▼
                    ┌─────────────────────┐
               ┌───→│ GENERATION_MATCHED  │←───┐
               │    └──────────┬──────────┘    │
               │               │ delta 代次 D  │ snapshot 代次 == D
               │               ▼               │
               │   ┌───────────────────────┐   │
               │   │ D < book_gen          │───┤ SUPERSEDED
               │   │ D > book_gen          │───┤ WAITING_FOR_FRESH_SNAPSHOT
               │   │ D 与 book_gen 不可比  │───┘ UNKNOWN
               │   └───────────────────────┘
               │
               │ gap / 轮换后旧 Book 保留
               └───────────────► book_generation 保持旧值，
                                 active_generation 已新 ⇒ SUPERSEDED
```

| 状态 | 含义 | E2 |
| --- | --- | --- |
| `GENERATION_MATCHED` | delta 与 Book 同代次，或 snapshot 刚建立且带代次 | 允许（仍需其他条件） |
| `GENERATION_UNKNOWN` | 无 snapshot，或调用者未提供代次 | **禁止** |
| `GENERATION_MISMATCH` | 代次不可比 / 关系异常（兜底） | **禁止** |
| `GENERATION_SUPERSEDED` | delta 来自**更旧**代次，或 Book 代次已落后于 active | **禁止** |
| `WAITING_FOR_FRESH_SNAPSHOT` | delta 来自**更新**代次，Book 仍是旧代次的 | **禁止** |

---

## 6. 实施计划（第二阶段，本文件之后）

1. `BookEvents` 增加 `generation: u64`（断点①）。
2. `on_book_events_from(events, recv_ms, generation)`；保留 2 参重载委托为
   `Generation::Unknown`，使既有 replay/测试调用点语义显式为"未知"而非静默。
3. `IncrementalBookTracker` 增加 `book_generation` + `generation_verdict`，
   在 `new()` 中**显式**初始化为 `Unknown`（不是 `None` 默认），
   在 snapshot/delta/gap 三条路径更新。
4. `book_evidence_at` 读 tracker 的 `book_generation`，另取
   `rx_probe.generation()` 作 `active_generation_at_sample` 对照。
5. `ExecutionEvidence::build` 把 generation 五态纳入 E2 门；`NOT_CAPTURED_IN_STEP_1`
   只在旧 Schema 文档中保留为历史状态。
6. 全套测试 + 新旧行为对拍（信号/成交/entry/shares/notional/PnL 必须逐项一致）。

**明确不做：** 不改变事件入队逻辑、不改变 gap/轮换行为、不改变成交判定、
不修改 `simulate_buy_usdc_exact`、不迁移旧账本。
