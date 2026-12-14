# DP-SHADOW-EXECUTION-EVIDENCE-02B — Generation Provenance Propagation

- 日期：2026-12-14
- 仓库：`<REPO_ROOT>`，HEAD `af7eaa08c3b99247fe9927ec971bd3ed86daee04`（未变）
- 性质：**本地源码实施**。未部署、未 SSH、未访问 VPS、未重启 `dp-shadow`
- 授权：主控已验收关闭 02A Stage 1，批准 Generation Stage 2 本地实施
- 范围：Generation 传播 + 证据侧评级。**成交算法零改动**

---

## 0. 结论

| 项 | 结果 |
| --- | --- |
| Core 测试 | **818 passed / 0 failed / 7 ignored**（`--test-threads=1`，182.52 s；02B 交付时 801，SAFETY-01 第一轮 +7 = 808，本轮 +10 = 818） |
| Desktop 测试 | **150 passed / 0 failed / 1 ignored**（`--test-threads=1`，5.28 s） |
| 成交行为对拍 | **60 例逐字节相同**（SHA256 `17BB1821…` 与 R1 基线一致，本轮重跑复核） |
| Tracker 初始化 | **零结构体字面量、无 `Default`**；全部经 `new()` 显式 `Unknown` |
| 新增降级标签 | 9 个（generation 相关；本轮新增 `active_generation_missing` 的硬闸门与 `generation_source_not_supplied` 的 E1 门） |
| Schema | **v2**，v1 记录被 `const` 拒绝；SAMPLE 重新由 `build()` 生成并校验 |
| 旧账本 | 不迁移、不回填；571 条记录 0 条带 evidence |

一句话：**执行证据现在能说明 Book 来自哪一次订阅，且旧代次的迟到消息无法冒充新代次。**

---

## 1. 第一阶段：现有 Generation 语义审查

完整交付见 **`DP-SHADOW-EXECUTION-EVIDENCE-02B-GENERATION-FLOW.md`**（Flow 图 + 数据来源表）。

### 1.1 四类概念的实测状态

| # | 概念 | 现状 |
| --- | --- | --- |
| 1 | WebSocket connection generation | 存在：`RxProbe.generation` |
| 2 | Subscription generation | 存在，**与 #1 同一个数** |
| 3 | Asset/Token Book generation | **不存在**（本轮新增） |
| 4 | Execution sampling time | 存在，独立维度 |

**#1 与 #2 是同一个 id 不是缺陷**：`RxProbe::connect()` 在**订阅帧真正发出之后**才调用
（`shadow.rs:6625-6650`），所以一个代次必然对应一个已订阅连接。这没有违反 §3 的
"不得强行合并"——系统本来只有一张 id 表，新增的 Book generation 是对它的**派生**。

### 1.2 四个断点（代次丢失处）

| 断点 | 位置 | 丢失内容 |
| --- | --- | --- |
| ① | `BookEvents` 构造 | 批次不携带代次 |
| ② | `on_book_events(events, recv_ms)` | 签名无代次参数 |
| ③ | `apply_snapshot_levels` / `apply_price_change` | tracker 不接收、不保存 |
| ④ | `book_evidence_at` | 硬编码 `generation: None` |

### 1.3 审查发现的两个既有风险（**本轮不改决策**）

**R-1：轮换 / 看门狗重建不产生 `Disconnected`。**
`Disconnected` 只在错误路径发送（连接失败、读错误、流结束、空闲超时、重订阅失败、
心跳写失败）。**看门狗重建（7041-7090）与引导轮换（6962-6991）只 `break` 内层循环**，
不调用 `on_book_disconnected`。后果：`tracker.apply(gap)` 不执行 ⇒ `snapshot_ms` 不清空、
`book` 不重置 ⇒ **旧代次的 Book 仍可交易**，直到新代次第一个 snapshot 覆盖它。

**R-2：`note_frame` 的拒绝不影响入队。**
`recorded == false`（旧代次帧）时**仍然入队、仍然被引擎应用**。当前**不可达**（读循环
单任务顺序，旧 socket 在新代次铸出前已 drop，通道 FIFO），但它是代次丢失的结构后果。

**结论性设计约束：绝不能在执行时刻读 `rx_probe.generation()` 来标注 Book。**
R-1 使该值在轮换后立刻领先于 Book 的实际代次；按它标注就会把 gen-N 的 Book 贴上
gen-(N+1) 的标签——正是任务点名禁止的行为。**本轮以测试钉死了这一点**（§4.2）。

---

## 2. 第二阶段：Generation 传播

### 2.1 新增中性模块 `generation.rs`

**为什么不放进 `shadow_evidence`**：`shadow_evidence → strategy_late → strategy`，
若把类型放进 `shadow_evidence`，`strategy` 就需要反向依赖它，形成**依赖环**。
新建中性模块让依赖单向。

```rust
pub enum BookGeneration { Unknown, Known(u64) }   // 只有两种形态，Unknown 必须显式写
pub enum GenerationStatus { Matched, Unknown, Mismatch, Superseded, WaitingForFreshSnapshot }
pub enum GenerationSource { RxBatch, NotSupplied }
```

`relation_to` 是纯函数：同代次 → `Matched`；帧更旧 → `Superseded`；
帧更新 → `WaitingForFreshSnapshot`；任一侧未知 → `Unknown`。

### 2.2 断点①：批次随行代次

```rust
struct BookEvents {
    recv_ms: i64,
    events: Vec<collector::Event>,
    diag: DiagRawFrame,
    generation: u64,   // 新增：读这一帧的那个 socket 的代次
}
```

在 socket 读循环入队处填充 `generation: subscription.generation()`。

### 2.3 断点②③：引擎接收并写入 tracker

```rust
pub fn on_book_events(&mut self, events, recv_ms) {
    self.on_book_events_from(events, recv_ms, BookGeneration::Unknown);
}
pub fn on_book_events_from(&mut self, events, recv_ms, generation: BookGeneration)
```

- **snapshot**：`apply_snapshot_levels_with_generation(..)` 把代次写入
  `book_generation` 与 `generation_source`，状态置 `Matched`（或 `Unknown`）。
- **delta**：`note_delta_generation(generation)` 在**应用前**评估关系，只记录裁决。
- **gap**：`book_generation` 与状态一并清为 `Unknown`——Book 没了，来源也没了。

**代次只被记录，从不用于过滤**：代次不匹配的 delta 仍然照常应用。
这是"零行为变化"的结构保证。

### 2.4 断点④：证据读 tracker，活跃代次仅对照

```rust
generation_id: book_generation,          // 来自 tracker
book_generation,                          // 来自 tracker（权威）
active_generation_at_sample: active,      // 来自 rx_probe，仅对照
generation_status: tracker.generation_status,
generation_source: tracker.generation_source,
```

**没有任何一条赋值路径读取 `rx_probe` 写入 `book_generation`**（已 grep 验证）。

---

## 3. §6 Tracker 改动防止静默 None（主控重点关注项）

### 3.1 审查结果

| 检查项 | 结果 |
| --- | --- |
| 结构体字面量 `IncrementalBookTracker { .. }` | **0 处**（5 个 grep 命中全是声明/返回类型） |
| `impl Default` | **不存在** |
| `#[derive(Default)]` | **未派生** |
| 构造点 | **全部**经 `new()`（24 处，含 5 个测试文件位置） |
| `Clone` 路径 | `#[derive(Clone)]`，代次字段随结构体一起复制（`clone_preserves_provenance` 断言） |
| `Reset`（gap） | 显式置 `Unknown`，不是留旧值 |
| `Snapshot` 路径 | 显式写入，不是保留默认 |
| `Delta` 路径 | 显式评估，不是跳过 |
| 测试夹具 | 新增 3 个 helper，全部走 `new()` |

### 3.2 三个字段的显式初始化

```rust
book_generation: BookGeneration::Unknown,   // 显式写，不是 derive
generation_status: GenerationStatus::Unknown,
generation_source: GenerationSource::NotSupplied,
```

### 3.3 要求的专项测试

`a_full_book_without_provenance_stays_unknown`（tracker 层）与
`b1_a_complete_book_without_provenance_is_e1`（证据层）共同断言：
**Book 完整但代次未正确传播 ⇒ E1，不能因为其他字段完整而达到 E2。**

---

## 4. 测试（§10 十四项覆盖）

### 4.1 覆盖矩阵

| §10 要求 | 测试 |
| --- | --- |
| 1 Snapshot 与 Delta 代次匹配 | `generation_1_snapshot_and_deltas_match` |
| 2 Generation 缺失 | `default_tracker_reports_unknown_and_never_matched`、`b1` |
| 3 Generation 不匹配 | `b4_every_non_matched_status_is_e1`、`b5` |
| 4 重连后旧 Book 未更新 | `a_newer_generation_delta_waits_for_a_fresh_snapshot` |
| 5 新 Snapshot 后恢复匹配 | 同上（后半段） |
| 6 旧代次迟到消息 | `a_late_older_generation_delta_is_superseded`、`evidence_02b_a_superseded_delta_cannot_reach_e2` |
| 7 多 Asset 隔离 | `different_assets_hold_independent_generations`、`evidence_02b_the_two_legs_keep_independent_generations` |
| 8 Watchdog recovery | `a_gap_clears_the_book_generation`（gap 路径）+ 既有 dp08r/dp08s 全套 |
| 9 新旧代次并发边界 | `a_rotation_never_relabels_the_old_book`、`the_same_asset_keeps_the_generation_that_built_its_book` |
| 10 Default 不产生可信代次 | §3.3 两个测试 |
| 11 采样时一致性 | `b2_an_active_generation_that_differs_from_the_book_is_e1` |
| 12 序列化/反序列化 | `b7_generation_survives_serialisation_round_trip` |
| 13 旧 JSON 兼容 | `b8_a_stage_1_record_parses_and_stays_e1` |
| 14 UNKNOWN 永远 E1 | `b4`、`b1` |
| 15 MISMATCH 永远 E1 | `b4`、`b5` |

### 4.2 关键测试：轮换陷阱

`evidence_02b_a_rotation_never_relabels_the_old_book` 直接构造"probe 说 5、
tracker 的 Book 来自 4"的局面，断言：

```rust
assert_eq!(ev.book_generation, Some(4));              // Book 自己的代次赢
assert_eq!(ev.active_generation_at_sample, Some(5));  // 分歧被记录
```

这正是任务最终目标的直接验证。

### 4.2b 全路径验证（`execute_due_tracks`，不只是 `book_evidence_at`）

上面多数测试直接调用 `book_evidence_at`，那只证明了记录构造器，**没有**证明任务
点名的那个跳点：

```text
RxProbe → batch → tracker → execute_due_tracks → ExecutionEvidence
```

三个 `evidence_02b_end_to_end_*` 测试走 `GateHarness` 驱动**真实被采纳的信号**：
喂盘口 → 轮询 → `advance_time(eval)` 产生信号 → `advance_time(eval+1000)`
让 1000 ms 轨道执行，然后读取**引擎自己存下的** `DelayExecState::Done.evidence`。

| 测试 | 断言 |
| --- | --- |
| `..._execute_due_tracks_carries_the_generation` | 带代次的盘口 ⇒ 记录命名该代次，**E2**，无降级 |
| `..._unattributed_book_is_e1_not_e2` | 不带代次 ⇒ **E1** + `generation_unknown`，仍照常成交 |
| `..._generation_changes_only_the_evidence` | 两者 fill/price/shares/notional **完全相同**，只有等级不同 |

**这些测试暴露了一个真实的夹具问题（不是代码问题）**：`DP09_START_S` 是固定过去
时间戳，其时间戳全部早于进程时钟 anchor，于是 02A-R2-R1 的 `eval_before_clock_anchor`
规则**正确地**把它们判为 E1。修法是把窗口起点从**实时 anchor** 派生
（`anchored_start_s()`），而不是放宽那条规则。

### 4.3 全套结果（本轮重新运行，串行确定性）

```text
cargo test -p deep-prediction --lib -- --test-threads=1
test result: ok. 818 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out
finished in 182.52s

cd desktop && cargo test --bin deep-prediction-desktop -- --test-threads=1
test result: ok. 150 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
finished in 5.28s
```

**02B 自身算术**：02A-R2-R1 基线 763 + 新增 41 − 替换/移除 3 = **801**。
**SAFETY-01 之后**：801 + 7（第一轮 SAFETY-01 新增）= **808**；本轮再加 10
（4 个 tracker/引擎对抗 + 4 个 `execute_due_tracks` 全路径 + 2 个 writer 闸门）
= **818**。三个数逐级可核对，均来自真实运行输出。

此前 §4.3 曾引用的 `798 passed` 是**加入 3 个端到端测试之前的单线程中间结果**，
已被本次 818 的完整运行取代，不再并存。

| 位置 | 新增 | 说明 |
| --- | --- | --- |
| `generation.rs` | 5 | 词汇模块自身 |
| `shadow.rs` tracker 层 | 14 | §5 十场景 + §6 初始化 |
| `shadow.rs` 引擎层 | 10 | 端到端传播（含 3 个 `execute_due_tracks` 全路径） |
| `shadow_evidence.rs` | 12 | `a_captured_generation`、`the_historical_step_1`、`b1`–`b10` |
| **02B 小计** | **41** | |

SAFETY-01 的 17 个新增测试见
`DP-SHADOW-GENERATION-SAFETY-01-REPORT.md` §F.3（第一轮 7 个 + 本轮 10 个）。

移除的 3 个是**语义已被取代**的旧断言（不是删除覆盖）：
`generation_is_null_and_marked_not_captured`、`a_generation_in_stage_1_degrades`、
`evidence_02a_generation_is_never_auto_produced` —— 它们断言"代次必须为 null"，
而 02B 的契约恰好相反。替代它们的是
`a_captured_generation_is_recorded_and_reaches_e2`、
`the_historical_step_1_status_cannot_reach_e2`、
`evidence_02b_an_unattributed_tracker_reports_unknown`。

---

## 5. §9 模拟行为零变化

### 5.1 最强证据：60 例对拍逐字节相同

```
baseline (R1)  3084 B  sha256 17bb1821f66ee7f1f62890aac3d6a9e3048a39ff1a48918eb4efbcca27dd1bc4
02B now        3084 B  sha256 17bb1821f66ee7f1f62890aac3d6a9e3048a39ff1a48918eb4efbcca27dd1bc4
BYTE-IDENTICAL: True
```

`r2r1_render_comparison_tsv()` 在当前代码上重新生成 10 形状 × 6 组合的成交结果
（status / entry / gross / notional / net / levels），与 R1 基线**逐字节一致**。

### 5.2 逐项确认

| 项 | 状态 | 依据 |
| --- | --- | --- |
| Signal | 不变 | 未改 Gate / 评估路径 |
| Filled / NoMatch / Unhealthy / Stale | 不变 | 60 例 status 全部一致 |
| entry_price | 不变 | 60 例 entry 全部一致 |
| gross_shares | 不变 | 60 例 gross 全部一致 |
| notional | 不变 | 60 例 notional 全部一致 |
| PnL | 不变 | 60 例 net 全部一致 |

### 5.3 引擎级独立验证

`evidence_02b_generation_never_changes_the_simulated_fill` 用**同一组事件**分别走
带代次与不带代次两条路径，断言 depth / snapshot_ms / last_event_recv_ms /
best_ask / fidelity class **全部相同**，只有 provenance 不同。

`the_verdict_never_changes_what_the_book_contains` 在 tracker 层断言：
`Matched` 与 `Superseded` 两条路径产生**完全相同的盘口**。

### 5.4 为什么必然不变

代次在 tracker 中**只写不读**：`book_generation` / `generation_status` /
`generation_source` 三个字段没有任何一个被 `simulate_buy_usdc_exact`、
`tracker_is_fresh`、`point_fidelity`、`is_twap_fair_book_healthy` 或信号 Gate 读取。
`note_delta_generation` 只赋值状态字段，不触碰 `book`。

---

## 6. ExecutionEvidence 更新（§7）

### 6.1 字段

| 字段 | 说明 |
| --- | --- |
| `generation_id` | 本记录声称的来源代次；E2 要求 `== book_generation` |
| `generation_status` | 五态之一，或历史 `NOT_CAPTURED_IN_STEP_1` |
| `generation_source` | `rx_batch` / `not_supplied` |
| `book_generation` | **权威**：产生 Book 的代次 |
| `active_generation_at_sample` | 采样时活跃代次，**仅对照** |

### 6.2 E2 的 generation 条件（全部必需）

```text
generation_status == GENERATION_MATCHED
book_generation != null
generation_id == book_generation
active_generation_at_sample == book_generation
generation_source == rx_batch
```

### 6.3 Schema v2 与旧数据隔离

- `schema_version` = **`shadow-execution-evidence-v2`**。
- v1 记录被 v2 Schema 的 `const` **直接拒绝**（实测：02A-R2-R1 SAMPLE 不通过）。
- `NOT_CAPTURED_IN_STEP_1` **仅作为历史状态保留**：仍能解析，但仍判 E1。
- 旧账本**不迁移、不回填**；571 条记录中 **0 条**带 evidence，无需处理。

### 6.4 向后兼容实测

`b8_a_stage_1_record_parses_and_stays_e1` 构造完整的 stage-1 JSON（含旧键名
`generation: null`），断言：能解析 → 不臆造来源 → **重新评级为 E1**。
为此新增字段全部 `#[serde(default)]`，`generation_source` 缺省为 `not_supplied`
（不是 `rx_batch`，否则旧记录会冒充已验证）。

### 6.5 未知状态字符串的兜底

`parse_generation_status`：未识别值 → `GENERATION_MISMATCH`，**永不**提升为
`MATCHED`。实测覆盖 `""`、`"MATCHED"`、`"generation_matched"`、`"SOMETHING_NEW"`。

---

## 7. §8 E2 / E3 边界

### 7.0 Book Generation 与 Active Generation 对照案例（§13 交付项）

下表是本轮的核心语义表。**`book_generation` 永远来自 tracker，`active_generation_at_sample`
永远来自 `rx_probe`**；两者不同时记录降级，**不重贴标签**。

| 场景 | `book_generation` | `active_generation_at_sample` | `generation_status` | 等级 | 说明 |
| --- | --- | --- | --- | --- | --- |
| A. 稳态 | 4 | 4 | `GENERATION_MATCHED` | **E2** | 当前连接建立的 Book，且仍是最新 |
| B. 轮换后、新 snapshot 未到 | 4 | 5 | `GENERATION_MATCHED`（tracker 最后一帧仍是 4 的） | **E1** | `active_generation_mismatch`：Book 属于已被替换的连接 |
| C. 新 snapshot 已到 | 5 | 5 | `GENERATION_MATCHED` | **E2** | 新代次重建了 Book，来源恢复一致 |
| D. 旧代次迟到 delta | 5 | 5 | `GENERATION_SUPERSEDED` | **E1** | 帧来自 4，Book 是 5 的；帧仍被应用，但来源不可信 |
| E. 新代次 delta、旧 Book | 4 | 5 | `WAITING_FOR_FRESH_SNAPSHOT` | **E1** | 新连接已说话，但还没送 snapshot |
| F. 无来源（replay/测试） | `null` | `null` | `GENERATION_UNKNOWN` | **E1** | 调用方没提供代次 |
| G. 旧账本（v1） | `null` | `null` | `NOT_CAPTURED_IN_STEP_1` | **E1** | 历史状态，永不被读成已验证 |

对应测试：A=`..._carries_the_generation`；B=`a_rotation_never_relabels_the_old_book`、
`b2`；C/D=`a_late_older_generation_delta_is_superseded`、
`..._a_superseded_delta_cannot_reach_e2`；E=`a_newer_generation_delta_waits_for_a_fresh_snapshot`；
F=`..._unattributed_book_is_e1_not_e2`、`b1`；G=`b8`。

**B 行是整轮设计的存在理由**：如果按"执行时刻的全局 current_generation"标注，
B 会被错标成 5 并升到 E2——那就是把新连接的身份贴到旧 Book 上。

Generation 匹配**只是** E2 的一个前置条件：

- `b6_generation_never_upgrades_to_e3` 断言：完美记录 + 匹配代次 = **E2**，不是 E3/E4；
- `real_filled_shares` 恒 `NOT_AVAILABLE`（无真实订单）；
- `generation` 仍为 `null` 的旧概念已由真实代次取代，但**外部佐证仍缺失**。

Generation 证明的是"这个 Book 来自哪次订阅"，**不是**"这个盘口在外部市场真实存在"，
更**不是**"真实 FOK 会成交"。

---

## 8. §11 `book_received_ms` 语义澄清

| 字段 | 写入者 | 含义 |
| --- | --- | --- |
| `book_snapshot_ms` | 仅 snapshot | 建立 Book 锚点那一帧的接收时刻 |
| `book_received_ms` | snapshot **与** delta 都写 | **最近一次改变 Book 的任何事件**的接收时刻 |

**两者不保证先后关系。** `book_received_ms` 是混合语义，**不是**"snapshot 到达时间"。

本轮处理：
- **不改名**（会动到序列化/桌面解析，超出本阶段）；
- 在字段文档与数据字典中**明确标注混合语义**；
- **不排序、不修正**，保持原始时间戳；
- 02A-R2-R1 的两条时间界仍然成立（两者都来自已发生事件），无需放宽。

---

## 9. 生产部署风险说明

| 风险 | 评估 | 处置 |
| --- | --- | --- |
| 轮换后旧 Book 仍可交易（R-1） | 02B 交付时既有行为；**SAFETY-01 已修** | 轮换即清空旧 Book（`pending_generation` 下限）；证据侧仍会判 `GENERATION_SUPERSEDED` / `active_generation_mismatch` |
| 旧代次帧仍入队（R-2） | 02B 交付时标注为结构风险；**SAFETY-01 已修** | enqueue 侧 `refused_stale_generation` + consume 侧 admission 双拒绝 |
| 记录体积增加 | 约 +120 B/条（5 个字段） | 可忽略 |
| 旧账本解析 | 已验证兼容 | 无迁移 |
| 证据等级下降 | 轮换窗口内的记录会从 E2 降到 E1 | **这是正确的**：那段窗口的 Book 确实不是当前连接建立的 |

**部署前须由主控决定**：R-1 / R-2 的修复已按 SAFETY-01 授权落地在本地源码，
但其**生产部署**仍需主控另行批准；02B 本身仍是 evidence-only。

---

## 10. Git 状态与工作区保护

```text
HEAD        af7eaa08c3b99247fe9927ec971bd3ed86daee04   (未变)
branch      main, ahead 34
未提交      全部改动留在工作区
未推送      主项目
```

本轮修改文件：

| 文件 | 变更 |
| --- | --- |
| `crates/core/src/generation.rs` | **新增**（中性词汇模块，5 个测试） |
| `crates/core/src/lib.rs` | +1 行 `pub mod generation;` |
| `crates/core/src/strategy.rs` | tracker 3 个字段 + 3 条更新路径 + 2 个 with_generation 方法 |
| `crates/core/src/shadow.rs` | 4 个生产断点 + 7 引擎测试 + 15 tracker 测试 |
| `crates/core/src/shadow_evidence.rs` | BookEvidence 5 字段 + E2 门 + 10 测试 |

**未触及（02B 范围）**：`simulate_buy_usdc_exact`、信号 Gate、成交判定、`RxProbe` 代次铸造、
事件入队逻辑、gap/轮换/看门狗行为、`fees.rs`、`money.rs`、`replay.rs`。

**后续 SAFETY-01 增量**：`strategy.rs`（`pending_generation` + 准入）、
`shadow.rs`（`BookMsg::Generation`、消费侧准入、入队拒绝、8 个新测试）、
`shadow_evidence.rs`（`generation_source` 进入 E2 闸门 + 2 个测试）——
这是**行为修复**，不属于 02B 的 evidence-only 范围；详见 §13。

**未执行**：SSH、VPS 访问、部署、`dp-shadow` 重启、`dp-live`、Kill Switch 变更、
凭据加载、真实订单、策略/Gate 行为变更、DP-RESEARCH-02 预注册变更、
全仓库 `cargo fmt`、覆盖用户未提交变更、add/commit/push 主项目。

---

## 11. 一个需要主控注意的测试现象

`shadow::tests::dp08hb_a_heartbeat_on_a_closed_socket_takes_the_disconnect_path`
在**全量并行**运行时偶发失败（`venue.subscribe_on(1)` 超时），在**单独运行**时
8/8 通过。

- 它是 mock venue 的**时序**断言，不是逻辑断言；
- 02B 对该路径**零改动**（已 grep 验证：生产改动只有 4 处，均不在
  heartbeat / reconnect / backoff 逻辑内）；
- **本轮复核**：`--test-threads=1` 全量运行 **818 passed / 0 failed**，
  Desktop `150 passed / 0 failed`，该 flake 未复现；
- 结论：**既有 flake，非本轮引入**。未修改该测试（改它会掩盖真实信号）。
  报告中不再把 `798` 作为结果数字引用（§4.3 仅在说明中标注它已作废）。


---

## 12. 等待

02B 完成，**停止等待主控审查**。

本任务结束不代表批准生产部署。

待主控决定：
1. R-1 / R-2 的 SAFETY-01 修复已在本地源码落地（见 §13），其**生产部署**需另行批准。
2. 上述 flake 是否需要单独立项处理。

---

## 13. 与 DP-SHADOW-GENERATION-SAFETY-01 的边界

本报告描述的是 **evidence-only** 的 02B 交付。之后的
`DP-SHADOW-GENERATION-SAFETY-01` 在同一工作区按主控授权改了**决策面行为**，
两者必须分开验收，不能把 R-1/R-2 说成 evidence-only 的一部分。

| 项目 | 02B（本报告） | SAFETY-01 |
| --- | --- | --- |
| 轮换时旧 Book | 记录为 `SUPERSEDED` / `active_generation_mismatch`，仍可能被策略读到 | 立即失效，不进入策略输入（R-1） |
| 旧代次帧 | 照常入队、照常应用，只在证据里标降级 | enqueue 拒绝 + consume 拒绝（R-2） |
| `generation_status` | 每条 Delta 的关系 | 自最近 Snapshot 起的**粘性**完整性 |
| E2 条件 | 五条生成条件（其中 `generation_source` 仅写标签） | 补 `active_generation_missing` 硬闸门；`generation_source` 进入 E1 布尔条件 |
| 成交公式 | 零改动 | 零改动 |

SAFETY-01 的完整交付：
`DP-SHADOW-GENERATION-SAFETY-01-REPORT.md`、
`DP-SHADOW-GENERATION-SAFETY-01-VERIFICATION.json`、
`DP-SHADOW-GENERATION-SAFETY-01-MANIFEST.json`。
本报告 §5.1 的 60 例对拍在 SAFETY-01 之后重跑，SHA256 仍为
`17BB1821F66EE7F1F62890AAC3D6A9E3048A39FF1A48918EB4EFBCCA27DD1BC4`。
