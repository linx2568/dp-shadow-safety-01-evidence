# DP-SHADOW-GENERATION-SAFETY-01 — Rotation and Stale Generation Safety

- 日期：2026-12-14
- 仓库：`D:\dev\projects\deep-prediction`，HEAD `af7eaa08c3b99247fe9927ec971bd3ed86daee04`（未变）
- 性质：**本地源码 + 测试**。未部署、未 SSH、未访问 VPS、未重启 `dp-shadow`、未启动 `dp-live`、未改动 Kill Switch、未加载真实凭据、未修改 DP-RESEARCH-02 预注册、未提交或推送主项目、未执行全仓库 `cargo fmt`。
- 授权：主控批准本地源码修复 R-1 与 R-2，允许改变"已确认旧代次 / 无效旧 Book"场景下的 Shadow 决策行为；**不允许生产部署**。
- 本报告同时覆盖两件事，并分开陈述：
  - **DP-SHADOW-EXECUTION-EVIDENCE-02B Evidence Finalization**（§A）——证据评级完整性，**不改决策**；
  - **R-1 / R-2 Generation Safety**（§B–§D）——**改决策行为**的本地修复。
- 关联前序：`DP-SHADOW-EXECUTION-EVIDENCE-02B-GENERATION-FLOW.md` §2.1/§2.2 记录的 R-1/R-2 既有结构风险。

---

## 0. 结论

| 项 | 结果 | 证据等级 |
| --- | --- | --- |
| Core 测试（串行） | **818 passed / 0 failed / 7 ignored**，182.52 s（`--test-threads=1`） | [已实测] |
| Desktop 测试（串行） | **150 passed / 0 failed / 1 ignored**，5.28 s | [已实测] |
| 本轮新增测试 | **10**（4 tracker/引擎对抗 + 4 `execute_due_tracks` 全路径 + 2 writer 闸门）；SAFETY-01 累计 17 | [已实测] |
| 60 例成交对拍 | **3084 B，逐字节相同**，SHA256 `17BB1821F66EE7F1F62890AAC3D6A9E3048A39FF1A48918EB4EFBCCA27DD1BC4` | [已实测] |
| SAMPLE 重建 | 由 `build()` 重新生成，**1926 B 逐字节相同** | [已实测] |
| Schema 校验 | meta-valid；SAMPLE 通过；v1 记录被 `const` 拒绝；required==emitted 全部一致 | [已实测] |
| A1 粘性 | 已实现；反向序列测试通过（含全路径） | [已实测] |
| A2 active generation 缺失 | 强制 E1（`active_generation_missing`）；`generation_source` 已进入 E1 布尔条件 | [已实测] |
| R-1 轮换立即失效 | 已实现；含"旧代次完整 Snapshot 不得重建旧 Book"的下限保护 | [已实测] |
| R-2 旧代次帧 | enqueue 拒绝 + consume 拒绝；被拒帧不改 Book，保留诊断 | [已实测] |
| `cargo run -- gate` | **未运行**：未触碰 read/write/compact/storage/reader 谓词 | [未验证] |
| `doctor --network` / fidelity / backtest / sweep 全量对拍 | **未运行**（§G.3） | [未验证] |

一句话：**新代次一旦确立，旧 Book 立刻失效且不会被旧帧重建；来源污染粘性保持，只有新的完整 Snapshot 能恢复可信基线；E2 缺 active 或来源通道则强制 E1；正常同代次输入的成交结果零变化。**

---

## A. 02B Evidence Finalization（不改决策）

### A.1 A1 —— `generation_status` 粘性（已实现，并补强一处漏口）

规则：状态表示**自最近一次完整 Snapshot 重建 Book 以来的整个来源完整性**，不是最后一条 Delta 的关系。

实现（`strategy.rs`）：

```rust
pub fn note_delta_generation(&mut self, generation: BookGeneration) {
    let verdict = self.book_generation.relation_to(generation);
    if self.generation_status.supports_e2() {   // 只有 Matched 才接受新 verdict
        self.generation_status = verdict;
    }
}
```

`note_rejected_delta_generation` 同构：被拒帧只写降级 verdict，已降级状态不会被覆盖。

**本轮补强**：Event 入口 `apply_with_generation` 的 Snapshot 分支原来只在
`snapshot_ms` 前进时才重置来源字段，因此**同一接收毫秒内的完整 Snapshot** 可能
清不掉 `Superseded`。现在改为"凡被 `admit_snapshot` 接纳的 Snapshot 都重置来源
状态"，并用 `pending_generation` 兜住旧代次 Snapshot（§B.2）。测试：
`a_snapshot_in_the_same_millisecond_clears_pollution`。

### A.2 A2 —— active generation 缺失必须 E1，且 writer 与 schema 一致

`shadow_evidence.rs` 的 E2 逐条闸门现在是：

```text
generation_status.supports_e2()
book.book_generation.is_some()
book.generation_id == book.book_generation
book.generation_source == GenerationSource::RxBatch.as_str()   // 本轮补入
active_generation_at_sample.is_some() 且 == book_generation      // None => E1
```

其中 `generation_source == rx_batch` 此前**只写降级标签、没有进入 E1 布尔条件**，
因此"数值全对、但来源是 `not_supplied`"的记录仍可能拿到 E2，与 schema 语义
（非 `rx_batch` 不可 E2）矛盾。本轮把它补成硬条件，并新增测试
`a_not_supplied_generation_source_cannot_be_e2`、
`every_generation_condition_is_individually_required_for_e2`（六项条件逐项单独移除，
每项都必须降为 E1）。

Schema 侧同步修正两处**描述**（结构未改）：

- `book.generation` 从"Always null in this stage … forces E1 until generation
  propagation is approved"改为"仅 v1 别名，writer 不输出，不参与评级"；
- `time.anomaly` 的 enum 说明不再声称"覆盖所有降级标签"，明确 generation 标签
  写在自由格式的 `degradations` 中。

### A.3 A3 —— 对抗性测试（含全路径）

| 测试 | 断言 |
| --- | --- |
| `degraded_provenance_stays_degraded_until_a_fresh_snapshot` | gen5 Snapshot → gen4 Delta → gen5 Delta 仍 `Superseded`；仅新 Snapshot 恢复 `Matched` |
| `evidence_safety_end_to_end_sticky_superseded_until_a_fresh_snapshot` | 同上序列走 `execute_due_tracks`，读引擎自己存的证据：污染运行 **E1**，新 Snapshot 运行 **E2**，两次 fill/price/shares 完全相同 |
| `evidence_safety_end_to_end_active_generation_missing_is_e1` | 引擎无 `rx_probe`（active 确实未知）⇒ 存档证据 E1 + `active_generation_missing`，仍照常 filled |
| `evidence_safety_end_to_end_active_generation_mismatch_is_e1` | probe 铸新代次而引擎未获通知 ⇒ active=book+1 ⇒ E1 + `active_generation_mismatch` |
| `a_not_supplied_generation_source_cannot_be_e2` | 五字段一致但来源 `not_supplied` ⇒ E1 + `generation_source_not_supplied` |
| `every_generation_condition_is_individually_required_for_e2` | 六项条件逐项单独破坏，各自降 E1 |

### A.4 A4 —— 统一数字、SAMPLE、schema、MANIFEST

- Core：**818 passed / 0 failed / 7 ignored**（串行）。算术链：
  `763 + 41 − 3 = 801`（02B）→ `801 + 7 = 808`（SAFETY-01 第一轮）→ `808 + 10 = 818`（本轮）。
  报告中不再存在 `798`：那是"3 个端到端测试加入之前的单线程中间结果"。
- Desktop：**150 passed / 0 failed / 1 ignored**（串行）。
- SAMPLE：由 `ExecutionEvidence::build` 重新 dump，与交付文件逐字节相同
  （1926 B，SHA256 `77630AB2…`）。
- Schema validation：meta-valid；SAMPLE valid；v1 SAMPLE 被 `const` 拒绝；
  顶层/`book`/`time`/`walk`/`recomputation` 的 `required` 与实际输出键集**完全相等**。
- MANIFEST / VERIFICATION：字节数与 SHA256 已按重算结果更新（§I）。

---

## B. R-1：轮换立即失效旧 Book

### B.1 控制消息

全仓库只有一处铸代次站点 `RxProbe::connect()`（`shadow.rs:6811`）。bootstrap、
watchdog rebuild、普通重连、订阅轮换都回到这一处。`connect()` 之后、任何新帧
入队之前，发送 `BookMsg::Generation(u64)`：

```rust
let subscription = rx_probe.connect();
send_ctrl_with_timeout(&tx, BookMsg::Generation(subscription.generation()), …).await
```

### B.2 引擎失效入口

`ShadowEngine::on_generation_established(generation, now_ms)` 对**所有活跃窗口
的双腿**执行 `invalidate_on_replacement_generation(new_gen)`：

- 丢弃 ladder、`snapshot_ms`、`last_price_ms`、`last_event_recv_ms`、best bid/ask、
  `events_since_baseline`；
- `book_generation = Unknown`、`generation_source = NotSupplied`；
- `generation_status = WaitingForFreshSnapshot`（代次已知）；
- **新增** `pending_generation = new_gen` —— Book 必须达到的代次下限；
- 两条腿 admission 经 `note_generation_rotation` 清理 streak / blocked / silence 参考点。

已持有**同代次** Book 的 tracker 直接返回（`if self.book_generation == new_gen`），
重复通知不会清掉新基线。

### B.3 为什么需要 `pending_generation`（本轮发现并堵住的洞）

失效后 `book_generation == Unknown`，`admit_snapshot` 原本走 `_ => true`：
**旧代次在途的完整 Snapshot** 可以把刚丢弃的旧 ladder 重建并标 `Matched`。
这不是理论问题——控制消息与旧 socket 的在途帧在 FIFO 通道里可以交错。
现在：

```rust
(Unknown, Known(frame)) if status == WaitingForFreshSnapshot => frame >= pending_generation
```

旧代次 Snapshot 计入 `superseded_snapshots`，新代次 Snapshot 落地后清空
`pending_generation`。测试 `a_stale_snapshot_after_rotation_cannot_rebuild_the_old_book`。

### B.4 失效路径覆盖

| 路径 | 是否经过 `connect()` | 失效时机 |
| --- | --- | --- |
| Bootstrap rotation | 是 | 新代次确立后、首帧前 |
| Watchdog rebuild | 是 | 同上（与普通轮换同一控制路径） |
| Normal reconnect | 是 | 同上 |
| Subscription rotation（resubscribe） | 是 | 同上（同一 socket 代次，不重复铸号） |
| 其他重连 | 是 | 同上 |

[已实测] `rotation_invalidates_both_legs_old_books_immediately`；
[已实测] `evidence_safety_end_to_end_rotation_blocks_the_stale_book_and_recovers`
（决策级：失效后 `advance_time` 不产生信号、无 intent；新 Snapshot 后同一窗口正常
决策并达到 E2）。

---

## C. R-2：Stale Frame 防御

### C.1 Enqueue 侧

`RxProbe::note_frame` 返回 `recorded == false`（帧属于已废弃 socket 代次）时：

- 事件**不入队**，`DiagEnqueue::RefusedStaleGeneration`；
- 原始帧元数据仍经诊断线输出，JSON 标 `"enqueue": "refused_stale_generation"`。

### C.2 Consume 侧（防御性保留）

```text
Snapshot: admit_snapshot(generation) ? 重建 : { superseded_snapshots += 1; 只记 verdict }
Delta:    admit_delta(generation):
            Apply                        -> note_delta_generation + apply_price_change
            RejectSuperseded             -> superseded_delta_rejections += 1 + verdict only
            RejectAwaitingFreshSnapshot  -> awaiting_snapshot_delta_rejections += 1 + verdict only
```

保留原因：未来读取并发化、消息重排、或控制消息与数据帧错序时，生产者过滤不足
以证明"到达引擎的帧属于当前代次"。

### C.3 准入规则表（含轮换等待态）

| Book | 帧 | Delta | Snapshot |
| --- | --- | --- | --- |
| Unknown（初始 / replay） | Unknown | Apply（既有宽容） | Apply |
| Known(b) | Known(b) | Apply | Apply |
| Known(b) | Known(f<b) | RejectSuperseded | 拒绝（不改写新 Book） |
| Known(b) | Known(f>b) | RejectAwaitingFreshSnapshot | Apply（它就是等待的基线） |
| Unknown + Waiting（轮换后） | Known(f<pending) | RejectSuperseded | 拒绝 |
| Unknown + Waiting（轮换后） | Known(f>=pending) | RejectAwaitingFreshSnapshot | Apply（恢复基线） |

### C.4 多 Asset / 多腿隔离

- 代次是**连接级**的：一次轮换合法地影响所有资产——这是设计，不是缺陷。
- tracker 级状态是独立的：`different_assets_hold_independent_generations`
  证明不同 token 的 `book_generation` 互不影响。
- 本轮新增 `rotation_invalidates_only_the_legs_that_are_stale`：Up 腿持 gen4、
  Down 腿持 gen5，轮换到 5 时**只清 Up**，Down 的 Book 与 `Matched` 原样保留；
  随后 Up 的 gen5 Snapshot 恢复，Down 仍不被"错误恢复/失效"。

---

## D. 粘性状态机

```text
无 Snapshot ───────────────► Unknown
                                  │
        匹配 Snapshot(gen G)      ▼
                              Matched ── 同代次 Delta ──► Matched
                                  │
                                  ├─ 旧代次帧（拒绝）────► Superseded         ┐
                                  ├─ 新代次 Delta 先到 ──► Waiting…           ├ 粘性
                                  ├─ 代次不可比 / 未知 ──► Mismatch / Unknown ┘
                                  └─ 数据 gap ───────────► Unknown

任意降级状态 ── 新的完整 Snapshot（被 admit_snapshot 接纳）──► Matched
```

- 粘性的实现点：`note_delta_generation` / `note_rejected_delta_generation`
  只在 `supports_e2()` 时写入；
- 唯一的重置点：`apply_snapshot_levels_with_generation` /
  `apply_with_generation` 的 Snapshot 分支；
- **不在执行时刻读全局 active generation**：`active_generation_at_sample`
  只做对照，不写回 `book_generation`。

---

## E. 关键代码差异

| 文件 | 位置 / 锚点 | 改动 |
| --- | --- | --- |
| `strategy.rs` | `pub pending_generation` | 轮换后的代次下限；`new()` 显式 `Unknown` |
| `strategy.rs` | `invalidate_on_replacement_generation` | 清空 Book + 置 `Waiting` + 记录下限 |
| `strategy.rs` | `admit_delta` | 未知基线时按 `pending_generation` 区分 Superseded / Waiting |
| `strategy.rs` | `admit_snapshot` | 拒绝低于下限的旧代次完整 Snapshot |
| `strategy.rs` | `note_delta_generation` / `note_rejected_…` | 粘性：仅 `supports_e2()` 时写入 |
| `strategy.rs` | `apply_with_generation` | 被接纳的 Snapshot 无条件重置来源；Delta 先准入 |
| `strategy.rs` | `apply_snapshot_levels_with_generation` | 重建即重置来源；清空 `pending_generation` |
| `admission.rs` | `note_generation_rotation` | 轮换清 admission streak / block / silence 参考 |
| `shadow.rs` | `BookMsg::Generation(u64)` | 新控制消息（唯一 `connect()` 站点之后发送） |
| `shadow.rs` | `on_generation_established` | 双腿立即失效入口 |
| `shadow.rs` | `generation_rejections()` | 三个拒绝计数器（纯诊断） |
| `shadow.rs` | `on_book_events_from` | Snapshot / Delta 消费侧准入前置检查 |
| `shadow.rs` | enqueue 分支 + `RefusedStaleGeneration` | 旧代次帧不入队，原始帧留诊断 |
| `shadow_evidence.rs` | E2 闸门 | `generation_source` 进入 E1 布尔条件；active 缺失 E1 |
| `docs/…02B-schema.json` | 两处 description | 与 writer 行为对齐（结构未改） |
| `docs/…02B-data-dictionary.md` | 新增 §15 | 粘性、轮换、准入、E2 条件、标签、行为边界 |
| `docs/…02B-code-delta.rs` | 新增 §S1–S7 | 本轮行为修复的代码差异 |

> `shadow.rs` / `strategy.rs` / `admission.rs` 在本轮开始前已存在主控或前序批次的
> 未提交修改；本报告只陈述本轮新增/修改的部分，未回写、未覆盖既有改动。
> 完整片段见 `DP-SHADOW-EXECUTION-EVIDENCE-02B-code-delta.rs`（脱敏、锚点自检）。

---

## F. 行为变化与测试矩阵

### F.1 允许改变（已确认旧代次 / 无效旧 Book）

1. 轮换确立新代次后、新 Snapshot 前：旧 ladder / 锚点 / best 报价被清空，
   **不再产生信号、不参与模拟成交**；Fidelity 退化为 Blind/Degraded。
2. 旧代次迟到 Delta：不写入新 Book。
3. 旧代次迟到**完整 Snapshot**：不再重建 Book（`pending_generation` 下限）。
4. 新代次 Delta 早于其 Fresh Snapshot：不写入被清空的 Book。
5. 已降级状态不被同代次 Delta 恢复（记录维持 E1）。
6. 证据：active 缺失 ⇒ E1；`generation_source != rx_batch` ⇒ E1（此前可能 E2）。

### F.2 必须不变（正常同代次输入）

- 同代次 Snapshot → Delta 序列：ladder、Fidelity、walk 结果一致。
- replay / backtest / fidelity（`Unknown` 代次入口）：保持既有宽容应用。
- 成交算法：`simulate_buy_usdc_exact`、价格、份额、notional、PnL、fees 零改动。
- 60 例对拍逐字节相同（§H）。

### F.3 测试矩阵（任务 §6 / §A3 / §C）

| 要求 | 测试 |
| --- | --- |
| 每种轮换路径立即使旧 Book 失效 | `rotation_invalidates_both_legs_old_books_immediately`；所有路径共用唯一 `connect()` 站点 |
| 旧 Book 不再产生有效策略输入 | 同上；`evidence_safety_end_to_end_rotation_blocks_the_stale_book_and_recovers` |
| 新 Snapshot 后正确恢复 | `pre_snapshot_delta_on_new_generation_is_rejected`、`evidence_safety_…_recovers` |
| 轮换期间新 Delta 不污染 Book | `pre_snapshot_delta_on_new_generation_is_rejected` |
| 旧代次延迟 Delta 不污染新 Book | `late_old_generation_delta_is_rejected_by_the_engine`、`a_late_older_generation_delta_is_superseded` |
| 旧代次 Snapshot 不重建旧 Book | `a_stale_snapshot_after_rotation_cannot_rebuild_the_old_book`、`stale_snapshot_is_rejected_by_the_engine` |
| 轮换等待态下旧 Delta 记 Superseded | `a_stale_delta_after_rotation_is_graded_superseded` |
| 旧代次 rejection 保留诊断 | `generation_rejections()` 三计数 + `refused_stale_generation` 诊断线 |
| 新 Delta 不能清除来源污染 | `degraded_provenance_stays_degraded_until_a_fresh_snapshot`、`evidence_safety_…_sticky_…` |
| Fresh Snapshot 重建可信基线 | 同上末段 |
| 同一毫秒 Snapshot 也能清除污染 | `a_snapshot_in_the_same_millisecond_clears_pollution` |
| 两条腿 / 两 Asset 独立 | `rotation_invalidates_only_the_legs_that_are_stale`、`different_assets_hold_independent_generations` |
| 重复轮换通知不清新基线 | `rotation_notice_keeps_a_newer_baseline` |
| Active Generation None 强制 E1 | `b2b_a_missing_active_generation_forces_e1`、`evidence_safety_…_active_generation_missing_is_e1` |
| Active generation 不匹配 E1（全路径） | `evidence_safety_…_active_generation_mismatch_is_e1` |
| E2 六条件逐项必需 | `every_generation_condition_is_individually_required_for_e2` |
| 来源通道非 rx_batch 不可 E2 | `a_not_supplied_generation_source_cannot_be_e2` |
| 正常同代次 Delta 不误降级 | `generation_1_snapshot_and_deltas_match`、`a_repeated_snapshot_keeps_the_match`、`evidence_02b_end_to_end_execute_due_tracks_carries_the_generation` |
| 成交结果不随代次变化 | `evidence_02b_end_to_end_generation_changes_only_the_evidence`、`evidence_safety_…_sticky_…` |

被**更新**（不是删除）的两条 02B 契约测试：
`a_newer_generation_delta_waits_for_a_fresh_snapshot`、
`a_late_older_generation_delta_is_superseded` —— 它们原断言"帧照常应用、只改证据"，
SAFETY-01 后断言语义相反（帧被拒、ladder 不变），与新授权一致。

---

## G. 测试与回归

### G.1 已实测（原始输出）

```text
cargo test -p deep-prediction --lib -- --test-threads=1
test result: ok. 818 passed; 0 failed; 7 ignored; 0 measured; 0 filtered out
finished in 182.52s

cd desktop && cargo test --bin deep-prediction-desktop -- --test-threads=1
test result: ok. 150 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
finished in 5.28s
```

完整原始日志：`%TEMP%\dp-r2r1\core_test_serial.txt`、`desktop_test_serial.txt`
（同内容摘录见 `DP-SHADOW-GENERATION-SAFETY-01-VERIFICATION.json`）。

### G.2 基线对比

- 本轮开始前（上一轮报告）：808 passed / 7 ignored。
- 本轮：818 passed / 7 ignored，净增 **10**，0 失败。
- 无既有测试回归；`dp08hb_…` 的 mock-venue 时序 flake 在串行全量运行中未复现。

### G.3 未运行（[未验证]）

- `cargo run -- gate`：未触碰 Parquet 读写 / compact / reader 谓词；Windows 调试态 CLI
  有栈溢出陷阱（AGENTS「Current traps」），需 release 二进制。
- `doctor --network`：需要外网端点，与本轮无关。
- `fidelity` / `backtest` / `sweep` 全量对拍：走 `Unknown` 代次入口，准入规则对其
  保持宽容；未重跑，按 §F.2 的既有测试与 60 例对拍作为替代证据。
- Desktop 之外的前端/服务：未改。

---

## H. 60 例成交行为对拍

命令（确定性 dump，无时间戳）：

```text
$env:DP_R2R1_COMPARISON_OUT = "$env:TEMP\dp-r2r1\comparison_safety01.tsv"
cargo test --lib -- --test-threads=1 r2r1_comparison_dump_is_deterministic
```

| 项 | 基线 `DP-SHADOW-EXECUTION-EVIDENCE-02A-R1-comparison.tsv` | 本轮重跑 |
| --- | --- | --- |
| 字节 | 3084 | 3084 |
| 行数 | 61（表头 + 60 例） | 61 |
| SHA256 | `17BB1821F66EE7F1F62890AAC3D6A9E3048A39FF1A48918EB4EFBCCA27DD1BC4` | 相同 |

**应保持一致的场景（全部 60 例）**：10 种 ladder × 3 个 cap × 2 个 signal，
覆盖 filled / no_match / unhealthy / 薄盘不足 / 超价 / 空盘。全部走
`simulate_buy_usdc_exact`，与代次无关，**逐字节相同**。

**因安全失效而有意改变的场景（不在这 60 例里，因为它们不再产生成交）**：

1. 轮换后、新 Snapshot 前：`try_trigger_signal` 读不到完整 Book ⇒ 不产生信号，
   因此没有 fill / entry / shares / notional 可对拍；这是 R-1 的预期结果。
2. 旧代次迟到帧：被拒，不改变 ladder ⇒ 后续成交与"没有这条帧"相同。
3. 当信号仍然发生时（如 §A.3 的 sticky 全路径测试），fill 数值与未污染运行
   **完全相同**，只有证据等级从 E2 降为 E1。这条由
   `evidence_safety_end_to_end_sticky_superseded_until_a_fresh_snapshot` 直接断言。

---

## I. Schema / SAMPLE / MANIFEST / VERIFICATION

### I.1 Schema 校验（safe-python，small profile）

```text
schema meta-valid (Draft 2020-12): OK
SAMPLE valid: True
v1 record accepted by v2 schema: False (expected False)   # schema_version const
required == emitted: top/book/time/walk/recomputation 全部 True
negative mutations:
  book_generation null            schema-accepts=False
  generation_id != book_generation schema-accepts=True  (numeric: writer-only)
  active != book                  schema-accepts=True   (numeric: writer-only)
  active missing (null)           schema-accepts=False
  status not MATCHED              schema-accepts=False  # E2 if/then: const GENERATION_MATCHED
  source not rx_batch             schema-accepts=False  # E2 if/then: const rx_batch
  missing generation_source       schema-accepts=False  # required
  unknown status value            schema-accepts=False
  schema_version v1               schema-accepts=False
```

说明：Schema 有一个 `if evidence_level == "E2" then …` 的结构化分支（`schema.json`
第 437 行起），它强制 `generation_status == "GENERATION_MATCHED"`、
`generation_source == "rx_batch"`、`active_generation_at_sample` 为整数、
`book_generation` / `generation_id` 为整数、`generation`（v1 别名）必须为 null。
因此"status / source / active 缺失"的拒绝是**结构性**的，不是数值等值约束；
两条**数值等值**（`generation_id == book_generation`、`active == book`）无法用
JSON Schema 表达，由 **writer** 强制
（`every_generation_condition_is_individually_required_for_e2`）。这正是 MANIFEST
里 `numeric_equalities_in_schema: false` 的含义，也说明"writer 输出 E2、schema 拒绝"
不会发生：writer 的 E2 条件集是 schema E2 分支的超集。

### I.2 SAMPLE

由 `b9_sample_dump_is_the_real_build_output` 重新 dump，交付文件与重新生成
逐字节相同（1926 B，`77630AB2…`）。

### I.3 MANIFEST / VERIFICATION

- `DP-SHADOW-EXECUTION-EVIDENCE-02B-MANIFEST.json`：交付物与源文件的字节/SHA256
  全部重算；测试数字改为 818/150；R-1/R-2 状态改为"fixed_by_safety01"。
- `DP-SHADOW-GENERATION-SAFETY-01-MANIFEST.json`：本轮报告、code-delta、
  verification、schema/SAMPLE/dictionary 的哈希。
- `DP-SHADOW-GENERATION-SAFETY-01-VERIFICATION.json`：原始命令、计数、对拍哈希、
  schema 校验结果、工作区文件哈希（可脚本复核）。

---

## J. Git 状态与生产部署风险

### J.1 Git

```text
HEAD        af7eaa08c3b99247fe9927ec971bd3ed86daee04   (未变)
branch      main, ahead 34, behind 0
committed   false
pushed      false
```

- 未 `add` / `commit` / `push` / `amend` / `force-push` 主项目。
- 工作区大量前序批次/主控的未提交修改与未跟踪文档未被覆盖。
- 本轮触碰（工作区 SHA256 为准，见 VERIFICATION，因为报告自身写完后不再变）：

| 文件 | 本轮动作 |
| --- | --- |
| `crates/core/src/strategy.rs` | `pending_generation` + 准入 + 粘性 |
| `crates/core/src/shadow.rs` | 控制消息、失效入口、消费准入、10 个测试 |
| `crates/core/src/shadow_evidence.rs` | E2 闸门 + 2 个测试 |
| `crates/core/src/admission.rs` | 未再改（沿用第一轮 `note_generation_rotation`） |
| `docs/…02B-schema.json` | 2 处 description |
| `docs/…02B-data-dictionary.md` | 新增 §15 |
| `docs/…02B-code-delta.rs` | 新增 §S1–S7 + 头部修正 |
| `docs/…02B-REPORT.md` | §0/§4.3/§9/§10/§11 + 新增 §13 |
| `docs/DP-SHADOW-GENERATION-SAFETY-01-REPORT.md` | 本文件（重写） |

### J.2 部署风险（本轮不部署，仅记录）

| 风险 | 评估 | 处置 |
| --- | --- | --- |
| 轮换后到新 Snapshot 之间的拒单率上升 | 预期行为：不可信行情不产生信号 | 影子环境先观察该窗口的拒绝率与时长分布 |
| 新 Snapshot 迟迟不到 | 窗口持续无基线，信号全拒 | Fail-Closed 即设计目标；观察 `WAITING_FOR_FRESH_SNAPSHOT` 持续时间 |
| 诊断计数噪声 | 三个计数器纯诊断，不参与决策 | 可观测，不改变结果 |
| 旧账本兼容 | 无新字段、无迁移 | 旧记录按原 `generation_*` 解析，缺省即 E1 |
| 性能 | 准入是纯内存比较，被拒帧不写 ladder | 无额外 IO |
| 未触碰 | Kill Switch、凭据、session key、`exec`/提交路径、`PM_LIVE_*`、DP-RESEARCH-02 | — |

### J.3 明确未做

- 未 SSH、未访问 HK VPS、未部署/重启任何 unit。
- 未启动 `dp-live`，未加载真实凭据，未提交订单。
- 未改策略参数、金额约束、实盘开关。
- 未执行全仓库 `cargo fmt`，未做无关重构。
- 未修改 `simulate_buy_usdc_exact` 及手续费 / PnL / notional / shares 公式。

---

## K. 待主控验收

1. **R-1 语义**：轮换即清空两条腿的旧 Book，并新增"旧代次完整 Snapshot 不得重建"
   的下限（`pending_generation`）——请确认这是预期强度。
2. **R-2 语义**：enqueue 拒绝 + consume 拒绝；被拒帧只留诊断与降级 verdict。
3. **粘性与 E2**：`generation_status` 粘性、`generation_source` 进入 E1 条件、
   active 缺失强制 E1 —— 请确认与 02B 的评级契约一致。
4. **数字**：818 / 150 / 60 例 / SAMPLE / schema 校验均可脚本复核（VERIFICATION）。
5. **部署**：仍需主控另行批准；本轮产物仅为本地源码、测试与文档。
