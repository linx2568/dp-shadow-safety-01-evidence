# DP-SHADOW-EXECUTION-EVIDENCE-02A-R2-R1 — Data Dictionary

Implementation-accurate reference for the execution-evidence record after the
R2-R1 consistency fixes. §13 is this round's addition; §1–§12 carry over from
R2-Finalization and remain accurate.

Source of truth: `crates/core/src/shadow_evidence.rs`, `crates/core/src/clock.rs`,
and the capture in `crates/core/src/shadow.rs`.

---

## 1. What R1 changed against 02A

| Area | 02A | R1 |
| --- | --- | --- |
| Clock epoch | always `null`, forcing E1 | real `instance_id` + `anchor_utc_ms` from the process clock |
| Epoch gate | trusted caller's `anomaly` | writer re-derives from `clock_epoch_id` / `clock_anchor_utc_ms` |
| Per-level field | `consumed_shares` (= whole available size — mislabelled) | removed; `level_capacity_notional_raw` + `walked_capacity_notional_raw` |
| Consumption model | implied | explicitly `NOT_MODELED` |
| Re-derivation | entry price only | `Recomputation` block: entry, gross shares, capacity, model notional, real fill |
| Divergence check | entry price | entry price **and** gross shares **and** walked capacity |

---

## 2. `time` — four instants, three domains

| Field | Type | Source | Meaning |
| --- | --- | --- | --- |
| `eval_ms` | i64 | `signal.signal_ts_ms` | signal instant |
| `due_ms` | i64 | `eval_ms + delay_ms` | when the track became eligible |
| `actual_sample_ms` | i64 | `now_ms` of the executing poll | when the book was really read |
| `sampling_overshoot_ms` | i64 | `actual_sample_ms − due_ms` | **negative preserved**, never saturated |
| `clock_epoch_id` | string? | `Clock::instance_id()` hex | clock-instance identity |
| `clock_anchor_utc_ms` | i64? | `Clock::anchor_utc_ms()` | anchor the sample was extrapolated from |
| `clock_domain` | enum | `monotonic_anchored` | which clock produced the sample |
| `source_ms` | i64? | not carried | **venue domain**, never mixed |
| `anomaly` | enum? | caller summary only | first failing check |

**Invariant (added in R2-R1).** On `monotonic_anchored`, the anchor is a hard
lower bound on *every* instant the clock reports — see §13.1.

### 2.1 The epoch is now real

`Clock::global()` is initialised once per process. Two records are comparable
only when their `clock_epoch_id` values match: same id ⇒ same `anchor_ms` +
`Instant` origin. Different ids mean two unrelated extrapolations that happen to
share the Unix-ms numeric domain.

`instance_id` is derived from the anchor's nanos/micros via FNV-1a, so it is
stable within a process and distinguishes processes started at different times.
It is **not** random and carries no secrets.

### 2.2 E2 requires the epoch, checked by the writer

```rust
let clock_epoch_present = time.clock_epoch_id.is_some();
if !clock_epoch_present {
    degradations.push("clock_epoch_missing".to_string());
}
if time.clock_anchor_utc_ms.is_none() {
    degradations.push("clock_anchor_missing".to_string());
}
```

The E2 branch requires `clock_epoch_present` **and** a non-null anchor. Because
this is evaluated from the data, a caller that hand-builds a `TimeFacts` with
`anomaly: None` and no epoch still lands at E1.

---

## 3. `walk` — capacity, not consumption

### 3.1 The corrected level shape

| Field | Type | Meaning |
| --- | --- | --- |
| `price` | string | level price |
| `available_shares` | string | size standing on the book at that level |
| `level_capacity_notional_raw` | string | **whole** level capacity, `available_shares × price`, unclamped |
| `walked_capacity_notional_raw` | string | capacity the running total walked through on this level, unclamped |

**There is no `consumed_shares`.** The simulator walks whole levels and stops on
the level that crosses the stake; it has no partial-consumption model, so
"shares taken from this level" is not a quantity it produces. The 02A field of
that name was the whole available size, which was a mislabel, not a measurement.

### 3.2 Walk-level fields

| Field | Meaning |
| --- | --- |
| `observed_best_ask` | cheapest ask when the walk began |
| `book_level_count` | ask levels the book held (`ask_levels().len()`) |
| `levels_examined` | levels the walk actually examined |
| `levels[]` | per-level capacities (≤ `MAX_RECORDED_LEVELS = 8`) |
| `levels_truncated` | recording hit the cap; blocks E2 |
| `stake_usdc` | target notional |
| `walked_capacity_notional_raw` | total walked capacity; must equal the sum over levels |
| `gross_shares` | must equal `stake_usdc / entry_price` @ 6 dp half-even |
| `worst_price` | deepest level touched |
| `remaining_notional` | `stake − walked_capacity`, floored at 0 |
| `per_level_consumption` | **`"NOT_MODELED"`** |
| `real_filled_shares` | **`null`** — no order was placed |
| `fill_status` | `filled` / `no_match` / `unhealthy` / `stale` |

### 3.3 Capacity vs notional — why they are separate

Given one level of 10 shares at 0.60 with a 1.00 stake:

| Quantity | Value | Where |
| --- | --- | --- |
| level capacity | `10 × 0.60 = 6.000000` | `levels[].level_capacity_notional_raw` |
| walked capacity | `6.000000` | `walk.walked_capacity_notional_raw` |
| **model notional** | `min(1.666667 × 0.60, 1.00) = 1.000000` | `ExactFill.notional` |
| gross shares | `1.00 / 0.60 = 1.666667` | `walk.gross_shares` |

Conflating capacity with notional would overstate the position value sixfold.
`r1_level_capacity_is_not_the_model_notional` locks this apart.

### 3.4 Raw vs clamped

The engine accumulates the **raw** product and clamps only what it reports:

```rust
let level_notional = s_dec.checked_mul(p_dec)...;   // raw
accumulated = accumulated.checked_add(level_notional)...;
// ...later, for the reported figure only:
let notional = if raw_notional > stake_usdc { stake_usdc } else { raw_notional };
```

The walk records the raw accumulation, because a clamped total can sit below the
stake and would break re-derivation exactly at the crossing level.

---

## 4. `recomputation` — per-quantity claims

| Field | Type | Re-derived how |
| --- | --- | --- |
| `entry_price` | bool | ascending capacity walk, first level reaching `stake_usdc` |
| `gross_shares` | bool | `stake_usdc / entry_price` @ `VENUE_SHARE_DP`, HalfEven |
| `walked_capacity_notional` | bool | `sum(levels[].walked_capacity_notional_raw)` |
| `model_notional` | bool | follows from the two above |
| `real_filled_shares` | `"NOT_AVAILABLE"` | nothing to re-derive: no fill exists |

Each `false` also appends a specific degradation:

| Degradation | Cause |
| --- | --- |
| `walk_does_not_reproduce_entry_price` | capacity walk derives a different price |
| `gross_shares_not_reproducible` | recorded shares ≠ `stake / entry` |
| `walked_capacity_not_reproducible` | summary ≠ sum of levels |

### 4.1 What E2 does not claim

E2 = *the simulator's own snapshot can be re-executed offline*. It does **not**
claim a real fill was achievable. That requires E3 (external corroboration),
which this stage does not produce. `real_filled_shares` is never a number.

---

## 5. Evidence levels

| Level | Label | Requires |
| --- | --- | --- |
| E0 | Unverified | no entry price and not `filled` |
| E1 | Incomplete Evidence | any E2 condition unmet |
| E2 | Snapshot-Reproducible | all conditions below |
| E3 | Externally Corroborated | **not produced** |
| E4 | Venue-Confirmed | **not produced** |

### 5.1 E2 conditions

1. no `time.anomaly`;
2. `clock_epoch_id` non-null;
3. `clock_anchor_utc_ms` non-null;
4. `book_snapshot_ms` non-null;
5. walk not truncated;
6. walk non-empty;
7. entry price reproduced;
8. gross shares reproduced;
9. walked capacity reproduced;
10. `book.generation` is null (stage-1 invariant);
11. `book_full == true`;
12. `fill_provable == true`.

---

## 6. Decimal semantics every reader must know

`crate::money::Decimal` **derives** `PartialEq/Eq/PartialOrd/Ord` over
`(mantissa, scale)` — a *structural* order, not a numeric one:

```text
0.05 -> mant = 50000, scale = 6
1    -> mant = 1,     scale = 0
structural order: 0.05 > 1        <-- wrong numerically
```

Therefore:

- never compare two `Decimal` values with `>`, `<`, `>=`, `<=`, `==`;
- always use `cmp_numeric()`;
- `Display` prints at the value's own scale (`0.7` vs `0.70`), so never compare
  decimal values as strings.

Both mistakes were made and caught during implementation.

---

## 7. Terminal states keep their reasons

All four states carry evidence, so a No Match can be diagnosed rather than only
asserted:

| State | Daily rate (measured) | Evidence kept |
| --- | --- | --- |
| `filled` | 66.7 | full walk + entry + capacities |
| `no_match` | 16.4 | scanned levels + reason (`needed X > cap`, `book covers only X`, `cap below pl`, `window closed before fill`) |
| `unhealthy` | 1.8 | reason (`no ask liquidity`, `book unhealthy at fill`) |
| `stale` | 0.4 | reason (`book stale or gap during delay`) |

---

## 8. Known pre-existing quirk (unchanged)

When the book cannot cover the stake, the fill returns
`ExactFill::non_fill(...)` whose `levels` field is hard-coded `0`, even though
the loop examined levels. The **evidence** record correctly reports
`levels_examined` and `book_level_count`, so this quirk affects only the legacy
`ExactFill.levels` field. It is pre-existing behaviour and was deliberately not
changed (changing it would alter existing output).

---

## 9. Backwards compatibility

| Reader | With `evidence` present | Without |
| --- | --- | --- |
| `TrackTradeRecord` | parses the object | `evidence == None` |
| `desktop::shadow_ledger::ShadowRecord` | ignores unknown key | unchanged |
| Older binaries | ignores unknown key | unchanged |

The frozen ledger contains **zero** rows with `evidence` (verified), so the
`WalkLevel` field rename requires no migration.

---

## 10. Size

| Shape | Bytes |
| --- | --- |
| 1-level E2 record (compact JSON) | 1,304 |
| each additional level | +113 |
| 3-level typical | 1,530 |
| 8-level cap | 2,095 |

At 85.3 records/day that is 127.4 KiB/day → **3.73 MiB (3.92 MB) per 30 days**
for a 3-level average across all four terminal states.

---

## 11. Limits

1. `generation` is absent; a non-null value forces E1 until stage 2 is approved.
2. `snapshot_sequence` is always null: this feed publishes none.
3. No external corroboration exists, so **E3 is unreachable by construction**.
4. `real_filled_shares` is always null: the simulator places no orders.
5. Per-level partial consumption is not modelled and is marked `NOT_MODELED`.

---

## 12. R2-Finalization additions

### 12.1 `delay_ms` and the due-time derivation

`time` now carries `delay_ms`, and `due_ms` is **derived, not trusted**:

```rust
match self.eval_ms.checked_add(self.delay_ms) {
    Some(expected) => {
        if self.due_ms != expected { out.push(TimeAnomaly::DueMismatch); }
    }
    None => out.push(TimeAnomaly::DueArithmeticOverflow),
}
if self.due_ms < self.eval_ms { out.push(TimeAnomaly::DueBeforeEval); }
```

| Field | Type | Meaning |
| --- | --- | --- |
| `delay_ms` | i64 | nominal track delay (250 / 1000) |
| `due_ms` | i64 | must equal `eval_ms + delay_ms` |

| Anomaly | Trigger | Effect |
| --- | --- | --- |
| `due_mismatch` | `due_ms != eval_ms + delay_ms` | E1 |
| `due_before_eval` | `due_ms < eval_ms` | E1 |
| `due_arithmetic_overflow` | the addition overflows `i64` | E1 |

**No saturating arithmetic.** The production call site uses `checked_add` and
records `i64::MAX` on overflow, so the writer's own `checked_add` reports
`due_arithmetic_overflow` rather than a boundary value that looks like a valid
schedule.

The caller's `anomaly` field is ignored for gating: F2 builds `anomaly: None`
with a skewed `due_ms` for both 250 ms and 1000 ms tracks and is still rejected.

### 12.2 Per-level capacity equality

For every level the walk records:

```text
walked_capacity_notional_raw == level_capacity_notional_raw
```

The engine accumulates each **whole** level's raw `size × price` and stops on the
level that reaches the stake. There is no per-level partial consumption, so a
recorded walked amount below the level capacity would describe a model this
simulator does not have.

Comparison uses `cmp_numeric`, never string equality and never the derived `Ord`
(which orders by mantissa/scale rather than by value).

| Case | Result |
| --- | --- |
| `walked < capacity` | E1, `walked_not_equal_to_capacity` |
| `walked == capacity` | passes |
| `walked > capacity` | E1, `walked_not_equal_to_capacity` |

This is **not** a step toward a real partial-fill model; it states that the model
has none.

### 12.3 What E2 still does not claim

E2 = the simulator's own snapshot can be re-executed offline and its numbers
re-derived. It does **not** verify:

- the real order book (no `generation`, Stage 2 not approved);
- a real fill (`real_filled_shares` is always `NOT_AVAILABLE`);
- real order-queue position (no queue model);
- external corroboration (E3 not implemented).

---

## 13. R2-R1 additions — Clock Anchor and Book time consistency

The R2-Finalization sample shipped an internally impossible record: its
`clock_anchor_utc_ms` sat **44.98 h after** the execution it described, and
nothing rejected it. The writer checked that the anchor was *present* but never
that it was *consistent with the instants around it*. Two families close this.

### 13.1 Clock Anchor consistency

On `clock_domain = monotonic_anchored`, every timestamp is
`anchor_ms + Instant::elapsed`. `Instant` cannot run backwards, so the anchor is
a hard lower bound on anything the clock can produce. An instant before it did
not come from that clock.

```text
eval_ms           >= clock_anchor_utc_ms
actual_sample_ms  >= clock_anchor_utc_ms
```

| Violation | Tag | Effect |
| --- | --- | --- |
| `eval_ms < anchor` | `eval_before_clock_anchor` | E1 |
| `actual_sample_ms < anchor` | `sample_before_clock_anchor` | E1 |

Both bounds are inclusive (`>=`): an anchor exactly equal to the sample is
consistent.

**Only the anchored domain.** An `injected` sample has no anchor to be
consistent with — it is already `injected_clock_domain` and can never reach E2.
Applying the bound there would add a second, misleading reason for one fact.

**The caller's `anomaly` is not consulted.** `clock_anchor_consistent()` compares
`eval_ms`, `actual_sample_ms` and `clock_anchor_utc_ms` directly, so a record
that hand-sets `anomaly: None` over a future anchor is still E1.

### 13.2 Book time consistency

`book_snapshot_ms` and `book_received_ms` are **local receive-domain** values.
`book_snapshot_ms` is `tracker.book.snapshot_ms`, and that field is *established*
in `shadow.rs::on_book_events` from the frame's `recv_ms`
(`apply_snapshot_levels(snap_ms, ..)`), never from a venue timestamp. Both
therefore share the sample's clock and obey the same bounds:

```text
clock_anchor_utc_ms <= book_snapshot_ms <= actual_sample_ms
clock_anchor_utc_ms <= book_received_ms <= actual_sample_ms
```

| Violation | Tag | Effect |
| --- | --- | --- |
| `book_snapshot_ms < anchor` | `book_snapshot_before_clock_anchor` | E1 |
| `book_snapshot_ms > actual_sample_ms` | `book_snapshot_after_sample` | E1 |
| `book_received_ms < anchor` | `book_received_before_clock_anchor` | E1 |
| `book_received_ms > actual_sample_ms` | `book_received_after_sample` | E1 |
| `book_received_ms` is `null` | `book_received_missing` | E1 |

A book stamped *after* the sample was not the book the walk read; a book stamped
*before* the anchor did not come from this clock. Either way the record cannot
describe an execution that happened.

**E2 requires a verifiable `book_received_ms`.** Without it, the book's age at
the sample instant is unbounded, so the record cannot claim the snapshot is
re-executable. A missing value is reported, never defaulted to the sample
instant — that would make an unverifiable book look verified.

**An old but correctly ordered book is fine.** A book carried forward from before
the window is legal as long as it sits inside `[anchor, sample]`. Age is a
staleness question for the gate; this is an ordering question for the evidence.
`a9_old_but_ordered_book_stays_e2` pins it.

### 13.3 Arithmetic

Every bound above is a plain ordered comparison on `i64`, which cannot overflow.
Nothing in these checks adds, subtracts or rescales a timestamp, so **no
saturation is possible**. `book_time_arithmetic_overflow` exists in the tag
vocabulary for a future bound that *would* need arithmetic; the writer never
produces it by saturating one.

The due-time derivation (§12.1) keeps `checked_add` / `checked_sub` as before.

### 13.4 The full degradation vocabulary

`anomaly` and `degradations` share one tag set. The `book_*` members describe the
`book` block even though they are raised through the time check.

| Tag | Family |
| --- | --- |
| `negative_sampling_overshoot`, `sample_before_signal`, `sample_after_window_end` | sample vs signal/window |
| `clock_epoch_missing`, `injected_clock_domain` | clock identity/domain |
| `overshoot_mismatch`, `clock_arithmetic_overflow` | sample arithmetic |
| `due_before_eval`, `due_mismatch`, `due_arithmetic_overflow` | due derivation (§12.1) |
| `eval_before_clock_anchor`, `sample_before_clock_anchor` | **§13.1 anchor** |
| `book_snapshot_before_clock_anchor`, `book_snapshot_after_sample` | **§13.2 snapshot** |
| `book_received_before_clock_anchor`, `book_received_after_sample`, `book_received_missing` | **§13.2 receive** |
| `book_time_arithmetic_overflow` | **§13.3 reserved, never raised** |

### 13.5 Schema capability, stated honestly

JSON Schema can require the fields to be present and can key the E2 branch on
`book_received_ms` being an integer. It **cannot** express
`anchor <= snapshot <= sample`; those are numeric orderings. The new schema's
`description` says so, and the reachable-check table is:

| Check | Schema | Writer |
| --- | --- | --- |
| `book_received_ms` present for E2 | yes (structural) | yes |
| degradation list empty for E2 | yes | yes |
| anchor is non-null for E2 | yes | yes |
| `anchor <= snapshot <= sample` | **no** | yes |
| `anchor <= eval`, `anchor <= sample` | **no** | yes |

### 13.6 The delivered SAMPLE

`DP-SHADOW-EXECUTION-EVIDENCE-02A-R2-R1-SAMPLE.json` is emitted by
`a11_sample_dump_is_the_real_build_output`, which calls the real
`ExecutionEvidence::build` and `serde_json::to_string_pretty`. It is not
hand-written and there is no second copy of its numbers.

Its clock is a **fixed test clock** (`TestClock::FIXED`, anchor
`1797188000000` = 2026-12-13T18:53:20Z), and every field is generated from that
anchor with a checked offset. The anchor was *not* adjusted to make the record
pass; the whole fixture is regenerated from one consistent origin, and the
writer independently verifies the result.

```text
clock_anchor_utc_ms  1797188000000   +0 ms
book_received_ms     1797188007200   +7200 ms
book_snapshot_ms     1797188008000   +8000 ms
eval_ms              1797188008200   +8200 ms
due_ms               1797188009200   +9200 ms
actual_sample_ms     1797188009203   +9203 ms
window_end_ms        1797188068000   +68000 ms
```

`clock_epoch_id` is `00000000000002a1` — a fixed 16-hex-digit value in the same
shape `clock::Clock::instance_id()` reports, so the sample is byte-stable across
runs instead of carrying whatever wall clock the test machine had.
---

## 14. 02B additions — Generation provenance

### 14.1 Schema version

`schema_version` 现在是 **`shadow-execution-evidence-v2`**。

v1 记录（`shadow-execution-evidence-v1`）**在新 Schema 下会被 `const` 直接拒绝**，
因此旧数据不可能被误读为"已验证"。旧账本保持原样：不迁移、不回填。

### 14.2 新增字段（`book` 块）

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `generation_id` | `int?` | 本记录**声称**的 Book 来源代次。E2 要求 `== book_generation`。 |
| `book_generation` | `int?` | **权威**来源：产生 walk 所用 Book 状态的那个订阅代次。 |
| `active_generation_at_sample` | `int?` | 采样时刻的活跃代次。**仅对照**，永不取代 `book_generation`。 |
| `generation_status` | `string` | 五态之一，或历史值 `NOT_CAPTURED_IN_STEP_1`。 |
| `generation_source` | `string` | `rx_batch` 或 `not_supplied`。 |

`generation_id` 在磁盘上序列化为 `generation_id`；旧记录的 `generation` 键通过
`#[serde(alias = "generation")]` 仍可读入。

### 14.3 核心关系

```text
book_generation == 产生 walk 所用 Book 状态的那个 generation
```

- `book_generation` 在 **snapshot 重建 Book 的那一刻**写入 tracker，
  来源是**该帧随行的代次**（`BookEvents::generation`）。
- **绝不**在执行时刻查询 `rx_probe.generation()` 来赋值。
- 若 `active_generation_at_sample != book_generation`，记录降级 E1 并写
  `active_generation_mismatch`，**不重贴标签**。

### 14.4 五态

| 状态 | 含义 | E2 |
| --- | --- | --- |
| `GENERATION_MATCHED` | 帧代次 == Book 代次 | 允许 |
| `GENERATION_UNKNOWN` | Book 无来源，或调用方未提供代次 | **禁止** |
| `GENERATION_MISMATCH` | 无法比对 / 未知字符串兜底 | **禁止** |
| `GENERATION_SUPERSEDED` | 帧来自**更旧**代次（迟到消息） | **禁止** |
| `WAITING_FOR_FRESH_SNAPSHOT` | 帧来自**更新**代次，Book 仍是旧的 | **禁止** |

未识别的 `generation_status` 字符串一律按 `GENERATION_MISMATCH` 处理
（`parse_generation_status`），**不会**被提升为 `MATCHED`。

### 14.5 E2 的 Generation 条件

以下全部满足才允许 E2：

```text
generation_status == GENERATION_MATCHED
book_generation != null
generation_id == book_generation
active_generation_at_sample == book_generation
generation_source == rx_batch
```

Generation 是 E2 的**前置条件**，不是升级路径：匹配的 generation **不能**把记录
升到 E3/E4（`b6_generation_never_upgrades_to_e3` 断言）。

### 14.6 `book_received_ms` 语义（任务 §11，澄清而非改名）

| 字段 | 写入者 | 含义 |
| --- | --- | --- |
| `book_snapshot_ms` | 仅 snapshot | 建立当前 Book 锚点那一帧的接收时刻 |
| `book_received_ms` | snapshot **与** delta 都写 | **最近一次改变 Book 的任何事件**的接收时刻 |

两者**不保证**先后关系；`book_received_ms` 是混合语义，不是"snapshot 到达时间"。
本轮**不改名、不排序、不修正**，保持原始时间戳。

### 14.7 向后兼容

- 新增字段全部 `#[serde(default)]`，缺省读作 `None` / `not_supplied`；
- `generation` 键作为 `generation_id` 的别名；
- 实测：02A-R2-R1 的旧 SAMPLE 能**解析**，但重新评级为 **E1**
  （`b8_a_stage_1_record_parses_and_stays_e1`）。

### 14.8 能力边界（诚实声明）

Generation 传播只解决**内部状态归属**：

- 证明 Book 来自哪一次订阅；
- **不**证明外部市场盘口真实；
- **不**证明真实 FOK 会成交；
- E3 仍需独立外部佐证；E4 仍需真实交易所回执。

---

## 15. SAFETY-01 additions — 粘性来源完整性、轮换失效与帧准入

本节是 `DP-SHADOW-GENERATION-SAFETY-01` 在本文件之上的增量。它改变的是
**Book 的来源可信状态**与**旧代次帧是否进入 Book**，不改变任何价格 / 份额 /
notional / PnL 公式。

### 15.1 `generation_status` 是粘性的

`generation_status` **不再**表示"最后一条 Delta 的关系"，而是表示
**自最近一次完整 Snapshot 重建 Book 以来的整个来源完整性**：

| 事件 | 状态变化 |
| --- | --- |
| 匹配的 Fresh Snapshot 重建 Book | → `GENERATION_MATCHED`（唯一允许 E2 的入口） |
| 旧代次 Delta / Snapshot 被拒 | → `GENERATION_SUPERSEDED`（粘性） |
| 新代次 Delta 在 Snapshot 之前到达并被拒 | → `WAITING_FOR_FRESH_SNAPSHOT`（粘性） |
| 数据缺口 `gap` | → `GENERATION_UNKNOWN`（Book 已不存在） |
| 已降级后到达的**同代次** Delta | **状态不变**，不会被"治好" |

反向约束：一旦 `Unknown` / `Mismatch` / `Superseded` / `WaitingForFreshSnapshot`，
后续普通 Delta 不得把它恢复成 `MATCHED`；只有**新的完整 Snapshot** 能重置。

### 15.2 轮换立即失效（R-1）与 `pending_generation`

订阅代次建立时（bootstrap、watchdog rebuild、普通重连、订阅轮换共用同一处
`RxProbe::connect()`），`BookMsg::Generation(u64)` 控制消息先于该 socket 的
第一帧到达引擎，`ShadowEngine::on_generation_established` 对**所有活跃窗口的
双腿**执行 `invalidate_on_replacement_generation`：

- 丢弃深度、锚点、`best_bid`/`best_ask`、`events_since_baseline`；
- `book_generation = Unknown`，`generation_status = WaitingForFreshSnapshot`；
- 已持有**同代次** Book 的 tracker 直接返回，不被重复通知清空。

轮换后 Book 无基线，`admit_snapshot`/`admit_delta` 无 `book_generation` 可比，
因此 tracker 额外记录 `pending_generation`（内部字段，不序列化）：

```text
pending_generation = 轮换建立的新代次（Book 必须达到的下限）
```

- 旧代次的**完整 Snapshot** 被拒（否则会把刚丢弃的旧 ladder 重建并标 `MATCHED`）；
- 旧代次 Delta 记为 `SUPERSEDED`，新代次 Delta 记为 `WAITING_FOR_FRESH_SNAPSHOT`；
- 被接受的 Snapshot 落地后 `pending_generation` 清回 `Unknown`。

### 15.3 R-2 帧准入（两侧）

| 位置 | 行为 |
| --- | --- |
| 生产者（socket 读循环） | `note_frame` 返回 `false`（旧 socket 代次）→ **不入队**，记 `refused_stale_generation` 诊断；原始帧元数据仍保留 |
| 消费者（`on_book_events_from`） | Snapshot 先过 `admit_snapshot`，Delta 先过 `admit_delta`；被拒帧**不触碰 ladder**，只记降级 verdict 与计数器 |

消费者侧保留防御的理由：未来读取并发化、消息重排、或控制消息与数据帧交错时，
生产者侧的过滤不足以证明"到达引擎的帧属于当前代次"。

引擎诊断计数器（不改变决策）：`generation_rejections() -> (superseded_deltas,
awaiting_snapshot_deltas, superseded_snapshots)`。

### 15.4 E2 条件的本轮机读化

14.5 的五条条件中，`generation_source == rx_batch` 此前只是
**降级标签**，没有进入 E1 分支的布尔条件；本轮把它补进 writer 的 E2 门槛
（`ExecutionEvidence::build`），因此：

```text
generation_status == GENERATION_MATCHED
book_generation != null
generation_id == book_generation
active_generation_at_sample != null   (缺失 => active_generation_missing => E1)
active_generation_at_sample == book_generation
generation_source == rx_batch
```

缺 `active_generation_at_sample` **必须** E1（`active_generation_missing`），
不再有 `_ => true` 的缺失容忍。

### 15.5 新增降级标签

| 标签 | 触发 |
| --- | --- |
| `active_generation_missing` | `active_generation_at_sample == null` |
| `active_generation_mismatch` | 活跃代次 != Book 代次 |
| `generation_source_not_supplied` | 来源通道不是 `rx_batch`（现在同时 E1） |
| `generation_superseded` | 旧代次帧被拒 / 已降级 |
| `waiting_for_fresh_snapshot` | 新代次帧在 Fresh Snapshot 前到达 |

### 15.6 本轮的 Schema 说明修正

Schema 中 `generation` 字段的描述此前仍是 Stage-1 文案
（"Always null ... forces E1 until generation propagation is approved"）。
该字段现在只作为 v1 别名存在，writer **不输出**它，也不参与评级；
描述已改为这一事实。`additionalProperties: false` 与要求列表未变。

### 15.7 行为变化边界（本轮明确授权）

只有以下场景的结果被允许改变，且都是**旧代次 / 无效 Book** 场景：

1. 轮换后、新 Snapshot 之前：旧 Book 不再产生信号、不再参与模拟成交；
2. 旧代次迟到 Snapshot / Delta：不重建、不修改 Book；
3. 已降级的状态不被同代次 Delta 恢复（记录维持 E1）；
4. `generation_source != rx_batch` 的记录从可能的 E2 降为 E1。

**正常同代次输入**下：Signal、entry price、shares、notional、PnL 逐字节不变
（60 例对拍 SHA256 与 R1 基线一致）。
