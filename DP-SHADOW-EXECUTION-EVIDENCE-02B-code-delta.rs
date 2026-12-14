// DP-SHADOW-EXECUTION-EVIDENCE-02B + DP-SHADOW-GENERATION-SAFETY-01 — 关键代码差异清单（脱敏）
//
// 本文件分两部分：
//   §1–§N：02B 的 Generation 传播（evidence-only）。这部分的行号是 02B 交付时的；
//           SAFETY-01 之后行号已移动，锚点字符串仍是自检依据。
//   §S1–§S6：SAFETY-01 的本地修复（R-1 / R-2 / 粘性 / E2 active 闸门），
//           是本次主控授权的**行为修复**，不要与 evidence-only 混为一谈。
//
// 未改动（两轮共用）：simulate_buy_usdc_exact、信号 Gate、成交判定、
//          entry/shares/notional/PnL、fees/money、RxProbe 代次铸造本身。
// SAFETY-01 改动：轮换时旧 Book 立即失效；旧/新代次帧的入队与消费拒绝；
//          generation_status 变为粘性；E2 增加 active generation 与来源通道闸门。
//          事件入队逻辑不再是"未改动"——那正是 R-2 的修复点。

// ======================================================================
// 1. 新增中性模块（为什么不是放进 shadow_evidence：会形成依赖环）
// --- generation.rs:1-62   [anchor 'pub enum BookGeneration': FOUND] ---
// ======================================================================
//! Book generation vocabulary — the provenance of a tracked order book.
//!
//! ## Why this module exists
//!
//! An execution-evidence record has to answer one question about the book it
//! simulated against: *which subscription generation produced this book?* Before
//! 02B the answer was unrepresentable — the tracker held depth and timestamps but
//! no provenance, so `BookEvidence::generation` was permanently `null`.
//!
//! The vocabulary lives here, in its own module, rather than in either of the two
//! modules that need it: `strategy` owns the tracker (and the fields), and
//! `shadow_evidence` owns the evidence record (and the grading rules). Putting
//! the types in `shadow_evidence` would make `strategy` depend on the evidence
//! module while `shadow_evidence` already depends on `strategy_late`, which
//! depends on `strategy` — a layering cycle. A neutral module keeps each
//! dependency pointing one way.
//!
//! ## What is *not* here
//!
//! This module deliberately does not mint or advance any counter. The only
//! generation counter in the system is [`crate::shadow::RxProbe`]'s, and this
//! module only describes how a value read from it relates to a book. There is no
//! second id space, and nothing here can invent an identity: [`BookGeneration`]
//! has exactly two shapes, and the only way to obtain `Known` is to be handed a
//! number that already existed.
//!
//! ## The rule that makes the whole thing meaningful
//!
//! A book's generation must be recorded **when the book is built**, from the
//! frame that built it — never looked up at execution time. A connection rotation
//! advances the live generation immediately, while the engine may still hold the
//! previous generation's book (rotations do not emit a disconnect gap; see
//! `docs/DP-SHADOW-EXECUTION-EVIDENCE-02B-GENERATION-FLOW.md` §2.1). Reading the
//! live counter at execution time would therefore stamp an old book with a new
//! identity. [`GenerationStatus::Superseded`] and
//! [`GenerationStatus::WaitingForFreshSnapshot`] exist precisely to make that
//! situation visible instead of silent.

use serde::{Deserialize, Serialize};

/// The generation that produced the book state currently held by a tracker.
///
/// Two shapes only, and the "unknown" shape is not a `None` that a default could
/// produce by accident: it is an explicit variant that must be written out. A
/// tracker that has never been handed a generation reports `Unknown`, and
/// evidence built from it can never reach E2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookGeneration {
    /// No snapshot has established a book yet, or the caller supplied no
    /// generation for the frames it applied.
    Unknown,
    /// The subscription generation that was live when the snapshot establishing
    /// the current book was read.
    Known(u64),
}

impl BookGeneration {
    /// The generation number, or `None` when unknown.
    ///
    /// Callers must not treat `None` as "0" or as "the current one".
    pub fn value(self) -> Option<u64> {
        match self {

// ======================================================================
// 2. 五态与降级映射
// --- generation.rs:104-160   [anchor 'pub enum GenerationStatus': FOUND] ---
// ======================================================================
    /// has carried the same generation.
    Matched,
    /// No generation is known for the book: no snapshot yet, or the caller did
    /// not supply one. Never sufficient for E2.
    Unknown,
    /// The frame's generation and the book's could not be reconciled. Reported
    /// rather than guessed; never sufficient for E2.
    Mismatch,
    /// The frame comes from an **older** generation than the book. A late
    /// message from a socket we have already replaced. Never sufficient for E2.
    Superseded,
    /// The frame comes from a **newer** generation than the book: the new
    /// generation is live but has not yet sent the snapshot that would rebuild
    /// the book. Never sufficient for E2.
    WaitingForFreshSnapshot,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GenerationStatus {
    /// A snapshot established the book on this generation, and every delta since
    /// has carried the same generation.
    Matched,
    /// No generation is known for the book: no snapshot yet, or the caller did
    /// not supply one. Never sufficient for E2.
    Unknown,
    /// The frame's generation and the book's could not be reconciled. Reported
    /// rather than guessed; never sufficient for E2.
    Mismatch,
    /// The frame comes from an **older** generation than the book. A late
    /// message from a socket we have already replaced. Never sufficient for E2.
    Superseded,
    /// The frame comes from a **newer** generation than the book: the new
    /// generation is live but has not yet sent the snapshot that would rebuild
    /// the book. Never sufficient for E2.
    WaitingForFreshSnapshot,
}

impl GenerationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Matched => "GENERATION_MATCHED",
            Self::Unknown => "GENERATION_UNKNOWN",
            Self::Mismatch => "GENERATION_MISMATCH",
            Self::Superseded => "GENERATION_SUPERSEDED",
            Self::WaitingForFreshSnapshot => "WAITING_FOR_FRESH_SNAPSHOT",
        }
    }

    /// The degradation tag this status contributes to an evidence record.
    ///
    /// `Matched` contributes nothing. The others each have their own tag so a
    /// reader can tell "we never knew" apart from "we knew and it moved", which
    /// are different operational problems.
    pub fn degradation(self) -> Option<&'static str> {
        match self {
            Self::Matched => None,
            Self::Unknown => Some("generation_unknown"),
            Self::Mismatch => Some("generation_mismatch"),
            Self::Superseded => Some("generation_superseded"),
            Self::WaitingForFreshSnapshot => Some("waiting_for_fresh_snapshot"),
        }
    }

    /// Only a matched generation may support E2.
    pub fn supports_e2(self) -> bool {
        matches!(self, Self::Matched)
    }
}

/// Where the recorded generation came from.
///
/// Deliberately not a boolean: "we captured it from the receive-side batch" and
/// "the caller supplied nothing" must be distinguishable in the record, because

impl GenerationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Matched => "GENERATION_MATCHED",
            Self::Unknown => "GENERATION_UNKNOWN",
            Self::Mismatch => "GENERATION_MISMATCH",
            Self::Superseded => "GENERATION_SUPERSEDED",
            Self::WaitingForFreshSnapshot => "WAITING_FOR_FRESH_SNAPSHOT",
        }
    }

    /// The degradation tag this status contributes to an evidence record.
    ///
    /// `Matched` contributes nothing. The others each have their own tag so a
    /// reader can tell "we never knew" apart from "we knew and it moved", which
    /// are different operational problems.
    pub fn degradation(self) -> Option<&'static str> {
        match self {
            Self::Matched => None,
            Self::Unknown => Some("generation_unknown"),
            Self::Mismatch => Some("generation_mismatch"),
            Self::Superseded => Some("generation_superseded"),
            Self::WaitingForFreshSnapshot => Some("waiting_for_fresh_snapshot"),
        }
    }

    /// Only a matched generation may support E2.
    pub fn supports_e2(self) -> bool {
        matches!(self, Self::Matched)
    }
}

/// Where the recorded generation came from.
///
/// Deliberately not a boolean: "we captured it from the receive-side batch" and
/// "the caller supplied nothing" must be distinguishable in the record, because
/// the second one is the shape every replay/test path takes and the first is the
/// only one a live record can legitimately claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GenerationSource {
    /// The generation travelled with the frame from the socket read
    /// (`BookEvents::generation`).
    RxBatch,
    /// The caller applied events without supplying a generation — a replay, a
    /// unit test, or an older code path. Explicitly not evidence of provenance.
    NotSupplied,
}

impl GenerationSource {
    pub fn as_str(self) -> &'static str {

// ======================================================================
// 3. Tracker 新增字段：显式 Unknown，无 Default，无结构体字面量
// --- strategy.rs:896-980   [anchor 'pub book_generation: BookGeneration': FOUND] ---
// ======================================================================
/// `BookGeneration::Unknown` is the initial value and must be written out
/// explicitly — this struct derives no `Default`, and every construction site
/// goes through [`IncrementalBookTracker::new`], so there is no path that leaves
/// a generation silently absent while looking trustworthy.
#[derive(Debug, Clone)]
pub struct IncrementalBookTracker {
    pub token: String,
    pub book: Book,
    pub window_start_ms: i64,
    pub last_gap_ms: Option<i64>,
    pub snapshot_ms: Option<i64>,
    pub last_price_ms: Option<i64>,
    /// Receive instant of the newest event that **changed the book** — a
    /// snapshot *or* a delta. Mixed by construction; see the field docs on
    /// `BookEvidence::book_received_ms`. Never re-ordered or corrected.
    pub last_event_recv_ms: Option<i64>,
    pub best_bid: Option<f64>,
    pub best_ask: Option<f64>,
    /// Phase-06a book trust state. Maintained, **never read by a trading gate**.
    pub trust: BookTrust,
    /// How many events have been applied since the current baseline was set.
    ///
    /// This is a **local** counter, not a venue sequence. It exists for one
    /// purpose: a REST comparison that started at `n` deltas can detect that the
    /// ladder moved underneath it (counter advanced) and therefore must be
    /// discarded. It proves nothing about the venue's own ordering.
    pub events_since_baseline: u64,
    /// The subscription generation that produced the book state currently held.
    ///
    /// Set by `apply_snapshot_levels` from the generation of the frame that
    /// rebuilt the book; cleared to `Unknown` by a data gap. **Never** assigned
    /// from a "current generation" lookup.
    pub book_generation: BookGeneration,
    /// How the newest frame's generation related to `book_generation`.
    pub generation_status: GenerationStatus,
    /// Where `book_generation` came from.
    ///
    /// `NotSupplied` until a frame that actually carried a generation rebuilds
    /// the book. It is **not** inferred from "the number is non-null": a caller
    /// that applies events without an identity leaves this at `NotSupplied` even
    /// if it later happens to be handed a number.
    pub generation_source: GenerationSource,
}

impl IncrementalBookTracker {
    pub fn new(token: impl Into<String>, window_start_s: i64) -> Self {
        let token = token.into();
        Self {
            book: Book::new(&token),
            token,
            window_start_ms: window_start_s.saturating_mul(1000),
            last_gap_ms: None,
            snapshot_ms: None,
            last_price_ms: None,
            last_event_recv_ms: None,
            best_bid: None,
            best_ask: None,
            trust: BookTrust::UNBASELINED,
            events_since_baseline: 0,
            // Explicit, not a derived default: a tracker with no book has no
            // provenance, and saying so is the whole point.
            book_generation: BookGeneration::Unknown,
            generation_status: GenerationStatus::Unknown,
            generation_source: GenerationSource::NotSupplied,
        }
    }

    /// Ingest one event in arrival order.
    pub fn apply(&mut self, event: &Event) {
        self.apply_with_generation(event, BookGeneration::Unknown);
    }

    /// Ingest one event, attributing it to `generation`.
    ///
    /// The generation is **recorded**, never used to filter: an event is applied
    /// exactly as [`Self::apply`] would apply it, whether or not its generation
    /// matches the book's. Filtering here would change what the simulator sees,
    /// and 02B is an evidence change only. What the generation buys is the
    /// `generation_status` the evidence record grades on.
    pub fn apply_with_generation(&mut self, event: &Event, generation: BookGeneration) {
        if event.is_data_gap() {
            self.last_gap_ms = Some(event.recv_ms);
            self.snapshot_ms = None;
            self.last_price_ms = None;
            self.last_event_recv_ms = None;

// ======================================================================
// 4. Tracker 更新路径：snapshot 写入 / delta 校验 / gap 清除
// --- strategy.rs:978-1050   [anchor 'note_delta_generation': FOUND] ---
// ======================================================================
            self.snapshot_ms = None;
            self.last_price_ms = None;
            self.last_event_recv_ms = None;
            self.best_bid = None;
            self.best_ask = None;
            self.book.reset_snapshot(None);
            self.trust.on_gap();
            // The book is gone, so its provenance is gone with it. Keeping the
            // old generation here would let a later snapshot-less delta be
            // graded against a book that no longer exists.
            self.book_generation = BookGeneration::Unknown;
            self.generation_status = GenerationStatus::Unknown;
            return;
        }

        if event.kind == BOOK {
            if event.recv_ms >= self.window_start_ms {
                if self.snapshot_ms != Some(event.recv_ms) {
                    self.snapshot_ms = Some(event.recv_ms);
                    self.book.reset_snapshot(Some(event.recv_ms));
                    // A snapshot *establishes* the book, so it also establishes
                    // the provenance: the generation of the frame that carried
                    // this snapshot is the generation of the book from here on.
                    self.book_generation = generation;
                    self.generation_source = if generation.is_known() {
                        GenerationSource::RxBatch
                    } else {
                        GenerationSource::NotSupplied
                    };
                    self.generation_status = if generation.is_known() {
                        GenerationStatus::Matched
                    } else {
                        GenerationStatus::Unknown
                    };
                }
                self.book.apply(&event.side, event.price, event.size);
                self.last_event_recv_ms = Some(event.recv_ms);
                self.trust.on_snapshot();
            }
        } else if event.kind == PRICE {
            // Evaluate the delta's generation *before* applying it, against the
            // book it is about to change, and record the verdict only.
            self.note_delta_generation(generation);
            self.apply_price_change(
                event.recv_ms,
                &event.side,
                event.price,
                event.size,
                event.best_bid,
                event.best_ask,
            );
        }
    }

    /// Record how this delta's generation relates to the book's, without
    /// changing what the delta does.
    ///
    /// Call this **before** the delta is applied: the comparison is against the
    /// book the delta is about to change, not the book it produced. Callers that
    /// use [`Self::apply_price_change`] directly (the engine's batched price
    /// path) must call this alongside it, which is why it is a public method
    /// rather than an inline assignment.
    pub fn note_delta_generation(&mut self, generation: BookGeneration) {
        self.generation_status = self.book_generation.relation_to(generation);
    }

    /// Replace the book anchor in-place from sorted snapshot levels without per-level allocations.
    ///
    /// A snapshot re-establishes the structural baseline; it does not by itself
    /// re-confirm the *content*, so `content_ok` drops until a REST check passes
    /// against this new baseline.
    pub fn apply_snapshot_levels(
        &mut self,

// ======================================================================
// 5. apply_snapshot_levels_with_generation：Book 建立时记录来源
// --- strategy.rs:1055-1110   [anchor 'apply_snapshot_levels_with_generation': FOUND] ---
// ======================================================================
        self.apply_snapshot_levels_with_generation(
            snap_ms,
            bids,
            asks,
            BookGeneration::Unknown,
        );
    }

    /// [`Self::apply_snapshot_levels`] with the generation that produced it.
    pub fn apply_snapshot_levels_with_generation(
        &mut self,
        snap_ms: i64,
        bids: &[(f64, f64)],
        asks: &[(f64, f64)],
        generation: BookGeneration,
    ) {
        if snap_ms < self.window_start_ms {
            return;
        }
        self.snapshot_ms = Some(snap_ms);
        self.book.reset_snapshot(Some(snap_ms));
        // The book is now built from this frame, so this is its provenance.
        self.book_generation = generation;
        self.generation_source = if generation.is_known() {
            GenerationSource::RxBatch
        } else {
            GenerationSource::NotSupplied
        };
        self.generation_status = if generation.is_known() {
            GenerationStatus::Matched
        } else {
            GenerationStatus::Unknown
        };
        for &(price, size) in bids {
            self.book.apply("bid", price, size);
        }
        for &(price, size) in asks {
            self.book.apply("ask", price, size);
        }
        self.last_event_recv_ms = Some(snap_ms);
        self.trust.on_snapshot();
        // A new baseline restarts the counter, so a check in flight against the
        // *previous* baseline is correctly judged stale on return.
        self.events_since_baseline = 0;
    }

    /// Token for a REST-comparison ticket, taken before the request is issued.
    ///
    /// Paired with [`Self::confirm_from_rest`]: if the ladder moved in between,
    /// the comparison describes a book that no longer exists and is discarded.
    /// This deliberately does **not** try to order anything by venue time — the
    /// venue publishes no sequence number, so the only sound rule is "if my own
    /// state moved, my comparison is void".
    pub fn comparison_ticket(&self) -> u64 {
        self.events_since_baseline
    }

// ======================================================================
// 6. BookEvents 随行代次（断点①）
// --- shadow.rs:5845-5875   [anchor 'generation: u64': FOUND] ---
// ======================================================================
    /// `diag` field is read by the diagnostics layer only and never by any
    /// trading, settlement or persistence path.
    Events(BookEvents),
    Disconnected(i64, String),
}

/// One enqueued batch of CLOB events.
#[derive(Debug, Clone)]
struct BookEvents {
    recv_ms: i64,
    events: Vec<collector::Event>,
    diag: DiagRawFrame,
    /// The subscription generation of the socket that read this frame.
    ///
    /// Carried **with** the batch rather than looked up later on purpose. A
    /// rotation mints the next generation the moment the subscribe frame is
    /// sent, while batches already in this channel still belong to the previous
    /// one; a lookup at apply or execution time would therefore attribute old
    /// book data to the new connection. See
    /// `docs/DP-SHADOW-EXECUTION-EVIDENCE-02B-GENERATION-FLOW.md` §2.3.
    generation: u64,
}

/// The identity of one raw CLOB frame, observed at the socket read.
#[derive(Debug, Clone)]
struct DiagRawFrame {
    rx_ms: i64,
    frame_type: String,
    venue_ts: Option<i64>,
    venue_hash: Option<String>,
    asset_ids: Vec<String>,

// ======================================================================
// 7. on_book_events_from：引擎接收代次（断点②）
// --- shadow.rs:4146-4185   [anchor 'on_book_events_from': FOUND] ---
// ======================================================================

    /// Ingest decoded CLOB WS events at `recv_ms`.
    pub fn on_book_events(&mut self, events: Vec<collector::Event>, recv_ms: i64) {
        // The generation is unknown here, and that is stated rather than
        // guessed. Callers that have one — the live socket task — must use
        // `on_book_events_from`; this entry point exists so the replay and
        // backtest paths, which rebuild books from a recorded stream with no
        // socket to attach an identity to, keep working, and so their records
        // are explicitly graded `GENERATION_UNKNOWN` instead of looking
        // attributed by accident.
        self.on_book_events_from(events, recv_ms, BookGeneration::Unknown);
    }

    /// [`Self::on_book_events`] with the generation of the socket that produced
    /// the batch.
    ///
    /// The generation is applied to the tracker exactly like it is on a snapshot
    /// or delta: it is **recorded**, never used to filter the events. An event
    /// whose generation disagrees with the book's is still applied; the record
    /// says why its evidence cannot claim provenance.
    pub fn on_book_events_from(
        &mut self,
        events: Vec<collector::Event>,
        recv_ms: i64,
        generation: BookGeneration,
    ) {
        for event in events {
            match event {
                collector::Event::Book {
                    asset_id,
                    mut bids,
                    mut asks,
                } => {
                    let has_active = self
                        .active_windows
                        .values()
                        .any(|a| a.up_token == asset_id || a.down_token == asset_id);
                    if !has_active {
                        // The frame arrived and was thrown away because nothing is
                        // listening. Counted per token: 06B-2 could not tell this

// ======================================================================
// 8. 事件分派：snapshot 带代次、delta 记录裁决（断点③）
// --- shadow.rs:4205-4255   [anchor 'note_delta_generation': FOUND] ---
// ======================================================================
                        let (tracker, admission) = if active.up_token == asset_id {
                            (&mut active.tracker_up, &mut active.admission_up)
                        } else if active.down_token == asset_id {
                            (&mut active.tracker_down, &mut active.admission_down)
                        } else {
                            continue;
                        };
                        tracker.apply_snapshot_levels_with_generation(
                            snap_ms,
                            bids_top,
                            asks_top,
                            generation,
                        );
                        // The ladder was just rebuilt from the venue's own book;
                        // the field only moves on the next `price_change`, so the
                        // transition right after this is not a disagreement.
                        admission.note_snapshot(snap_ms);
                    }
                }
                collector::Event::Prices { changes, .. } => {
                    for change in &changes {
                        let mut applied = false;
                        for active in self.active_windows.values_mut() {
                            let (tracker, admission) = if active.up_token == change.asset_id {
                                (&mut active.tracker_up, &mut active.admission_up)
                            } else if active.down_token == change.asset_id {
                                (&mut active.tracker_down, &mut active.admission_down)
                            } else {
                                continue;
                            };
                            applied = true;
                            // Record the verdict *before* the delta is applied:
                            // the comparison is against the book the delta is
                            // about to change.
                            tracker.note_delta_generation(generation);
                            tracker.apply_price_change(
                                recv_ms,
                                &change.side,
                                change.price,
                                change.size,
                                change.best_bid,
                                change.best_ask,
                            );
                            // Read *after* the apply: this is the state the
                            // strategy will see, gap and all.
                            let (book_bid, book_ask) =
                                (tracker.book.best_bid(), tracker.book.best_ask());
                            admission.note_delta(
                                recv_ms,
                                book_bid,
                                book_ask,

// ======================================================================
// 9. 生产调用点：批次代次进入引擎
// --- shadow.rs:6218-6235   [anchor 'BookGeneration::Known(batch.generation)': FOUND] ---
// ======================================================================
                            let apply_at_ms = clock::now_ms();
                            // The batch carries the generation it was read
                            // under, so the engine records it as the book's
                            // provenance rather than looking up the live
                            // counter (which a rotation has already advanced).
                            engine.on_book_events_from(
                                batch.events,
                                batch.recv_ms,
                                BookGeneration::Known(batch.generation),
                            );
                            let apply_us = apply_start.elapsed().as_micros() as u64;
                            diag_record_apply(
                                &batch.diag,
                                apply_us,
                                apply_at_ms,
                                engine.config.max_book_stale_ms as i64,
                                &engine,
                            );

// ======================================================================
// 10. book_evidence_at：来源读 tracker，活跃代次仅对照（断点④）
// --- shadow.rs:5346-5425   [anchor 'active_generation': FOUND] ---
// ======================================================================
                self.upsert_recent_summary(summary);
            }
        }
    }

    /// Book metadata for the execution evidence record.
    ///
    /// Reads only fields that already exist on the tracker as it stands at
    /// `now_ms`, and records provenance **from the tracker**.
    ///
    /// ## Generation provenance (02B)
    ///
    /// `book_generation` and `generation_id` come from
    /// `tracker.book_generation`, which was set when the snapshot that built
    /// the current book was applied — i.e. *the book's own* origin.
    ///
    /// `active_generation_at_sample` is read from `RxProbe` **only** to be
    /// contrasted with it. It is never written into the provenance fields. That
    /// distinction is the whole point: a rotation advances the live counter the
    /// moment the subscribe frame goes out, while the engine may still hold the
    /// previous generation's book. Querying the live counter for the book's
    /// provenance would stamp an old book with a new identity.
    ///
    /// `generation_source` is `rx_batch` when the events actually carried a
    /// generation, so an unattributed book is reported as unattributed rather
    /// than looking like it was verified.
    ///
    /// # Both stamps are local receive time
    ///
    /// `book_snapshot_ms` is `tracker.book.snapshot_ms`, and that value is
    /// *established* in `on_book_events` from the frame's `recv_ms`
    /// (`apply_snapshot_levels(snap_ms, ..)`), never from a venue timestamp.
    /// So it and `book_received_ms` share one clock domain, and the evidence
    /// writer checks both against the clock anchor and the sample instant.
    /// Do not repoint this at a venue-provided time: the two would stop being
    /// comparable and every book would look as if it predated its own anchor.
    fn book_evidence_at(
        tracker: &IncrementalBookTracker,
        fidelity: FidelityClass,
        active_generation: Option<u64>,
    ) -> crate::shadow_evidence::BookEvidence {
        let connected = tracker.last_event_recv_ms.is_some();
        let book_generation = tracker.book_generation.value();
        crate::shadow_evidence::BookEvidence {
            book_full: fidelity == FidelityClass::Full,
            book_fidelity: match fidelity {
                FidelityClass::Full => "Full",
                FidelityClass::Degraded => "Degraded",
                FidelityClass::Blind => "Blind",
            }
            .to_string(),
            book_source: if connected {
                "ws_incremental".to_string()
            } else {
                "none".to_string()
            },
            // Receive-domain snapshot anchor (see the doc comment above).
            book_snapshot_ms: tracker.book.snapshot_ms,
            book_received_ms: tracker.last_event_recv_ms,
            // No venue sequence number is carried by this feed.
            snapshot_sequence: None,
            // The anchor plus the token is the identity that can be re-checked.
            snapshot_fingerprint: tracker.book.snapshot_ms.map(|ms| {
                format!("{}@{}", tracker.token, ms)
            }),
            generation_id: book_generation,
            book_generation,
            // Contrast only: read from the live probe, never used to label.
            active_generation_at_sample: active_generation,
            generation_status: tracker.generation_status.as_str().to_string(),
            generation_source: tracker.generation_source.as_str().to_string(),
        }
    }

    /// Build the evidence record for one completed track.
    ///
    /// Purely descriptive: the returned value is stored alongside the fill and
    /// is never consulted by the signal gate, the fill decision, the entry
    /// price, the share count or the PnL.
    fn build_evidence(

// ======================================================================
// 11. ExecutionEvidence::build：generation 纳入 E2 门
// --- shadow_evidence.rs:884-930   [anchor 'generation_identity_mismatch': FOUND] ---
// ======================================================================
        // --- Generation provenance ------------------------------------------
        //
        // The relation `book_generation == the generation that produced the
        // book state the walk used` is the whole point of 02B. It is checked here
        // from the recorded fields, never from a live lookup, so a record cannot
        // claim provenance the writer did not verify.
        //
        // `book_generation` is authoritative. `active_generation_at_sample` is a
        // contrast: a live counter advanced past the book means the book came
        // from an abandoned connection, and the live value must not be used to
        // relabel it.
        let reported_status = book.generation_status.as_str();
        let generation_status = parse_generation_status(reported_status);
        if let Some(tag) = generation_status.degradation() {
            degradations.push(tag.to_string());
        }
        if book.generation_source != GenerationSource::RxBatch.as_str() {
            degradations.push("generation_source_not_supplied".to_string());
        }
        if book.book_generation.is_none() {
            degradations.push("book_generation_unknown".to_string());
        }
        // The record must name a generation for the book it describes, and that
        // name must be the same number the book actually came from.
        if book.book_generation != book.generation_id {
            degradations.push("generation_identity_mismatch".to_string());
        }
        // A sample taken while a newer generation is live cannot attribute the
        // book to the newer one. Report it instead of relabelling.
        let active_generation_consistent = match (
            book.active_generation_at_sample,
            book.book_generation,
        ) {
            (Some(active), Some(book_gen)) => active == book_gen,
            // No live counter to compare against: nothing to contradict. The
            // provenance gates below still apply.
            _ => true,
        };
        if let (Some(active), Some(book_gen)) =
            (book.active_generation_at_sample, book.book_generation)
        {
            if active != book_gen {
                degradations.push("active_generation_mismatch".to_string());
            }
        }

        // --- Book consistency ---------------------------------------------

// ======================================================================
// 12. parse_generation_status：未知字符串不提升为 MATCHED
// --- shadow_evidence.rs:700-730   [anchor 'pub fn parse_generation_status': FOUND] ---
// ======================================================================
/// Each entry names the specific defect so a reviewer can see which level failed
/// rather than only that the walk was rejected.
/// Parse the `book.generation_status` string into a [`GenerationStatus`].
///
/// A status the writer does not recognise is **not** silently promoted to
/// `Matched`. It is returned as [`GenerationStatus::Mismatch`], which can never
/// reach E2 — so an unknown value, a typo, a future tag or a historical
/// `NOT_CAPTURED_IN_STEP_1` all behave the same way: the record is not graded
/// as verified. That is what keeps an old or foreign schema from being read as
/// a new, verified one.
pub fn parse_generation_status(raw: &str) -> GenerationStatus {
    match raw {
        "GENERATION_MATCHED" => GenerationStatus::Matched,
        "GENERATION_UNKNOWN" | "NOT_CAPTURED_IN_STEP_1" => GenerationStatus::Unknown,
        "GENERATION_SUPERSEDED" => GenerationStatus::Superseded,
        "WAITING_FOR_FRESH_SNAPSHOT" => GenerationStatus::WaitingForFreshSnapshot,
        _ => GenerationStatus::Mismatch,
    }
}

pub fn validate_walk_levels(walk: &WalkEvidence) -> Vec<String> {
    let mut issues = Vec::new();
    let mut previous_price: Option<Decimal> = None;

    for (i, level) in walk.levels.iter().enumerate() {
        let price = parse_dec(&level.price);
        let shares = parse_dec(&level.available_shares);
        let capacity = parse_dec(&level.level_capacity_notional_raw);

        let price_ok = price
            .map(|p| p.cmp_numeric(&Decimal::ZERO) == std::cmp::Ordering::Greater)

// ======================================================================
// 13. E2 判定链：generation 是前置条件，不是升级路径
// --- shadow_evidence.rs:1055-1085   [anchor 'generation_status.supports_e2': FOUND] ---
// ======================================================================
            } else {
                NOT_AVAILABLE.to_string()
            },
            levels_valid,
            real_filled_shares: NOT_AVAILABLE.to_string(),
        };
            // A verified receive instant is part of E2: without it the book's
            // age at the sample cannot be bounded at all.
            || book.book_received_ms.is_none()
            || walk.levels_truncated
            || walk.levels.is_empty()
            || !levels_valid
            || !entry_matches
            || !gross_shares_matches
            || !walked_capacity_matches
            || !model_notional_matches
            // --- Generation provenance gate -----------------------------
            //
            // The status is re-derived from the recorded string, so a caller
            // cannot assert `GENERATION_MATCHED` over an absent or inconsistent
            // `book_generation`. Generation correctness is a *precondition* of
            // E2, never something E2 can grant on its own (task §8).
            || !generation_status.supports_e2()
            || book.book_generation.is_none()
            || book.generation_id != book.book_generation
            || !active_generation_consistent
        {
            EvidenceLevel::E1
        } else if !book.book_full || !fill_provable {
            EvidenceLevel::E1
        } else {
            EvidenceLevel::E2
        };

        let recomputation = Recomputation {
            entry_price: entry_matches,
            gross_shares: gross_shares_matches,

        Self {
            schema_version: EVIDENCE_SCHEMA_VERSION.to_string(),
            evidence_level: level.as_str().to_string(),
            evidence_level_label: level.label().to_string(),
            time,
            book,
            walk,
            entry_price: actual_entry_price.map(|v| v.to_string()),
            fill_provable,
            recomputation,
            degradations,
        }
    }

}

/// Convert walk levels into `(price, size)` pairs for re-derivation.
fn walk_levels_to_pairs(walk: &WalkEvidence) -> Vec<(String, String, String)> {
    walk.levels
        .iter()
        .map(|l| {
            (
                l.price.clone(),
                l.available_shares.clone(),
                l.walked_capacity_notional_raw.clone(),
            )
        })
        .collect()
}

/// Parse a 6-dp decimal string, or `None` when it is not a number.
fn parse_dec(text: &str) -> Option<Decimal> {
    text.parse::<Decimal>().ok()
}

// ======================================================================
// 14. 全路径测试：execute_due_tracks → ExecutionEvidence（不是只测记录构造器）
// --- shadow.rs:13850-14010   [anchor 'fn evidence_02b_end_to_end_generation_changes_only_the_evidence': FOUND] ---
// ======================================================================
    // DP-SHADOW-EXECUTION-EVIDENCE-02B — the WHOLE path, through
    // `execute_due_tracks`, not just `book_evidence_at`.
    //
    // The tests above call `book_evidence_at` directly, which proves the record
    // builder but not the hop the brief actually names:
    //   RxProbe → batch → tracker → execute_due_tracks → ExecutionEvidence.
    // These drive a real admitted signal to a `Done` track and read the
    // evidence the engine itself stored.
    // -----------------------------------------------------------------------

    /// A 5-minute-aligned window start whose whole cycle sits **after** the live
    /// clock anchor.
    ///
    /// 02A-R2-R1 requires every evidence instant to be >= the process clock's
    /// anchor (`Clock::global()`, read once at startup). `DP09_START_S` is a
    /// fixed past timestamp, so an evidence record built from it would be
    /// correctly graded E1 for `eval_before_clock_anchor` — a real rule, not a
    /// fixture detail. These end-to-end tests therefore derive their window from
    /// the live anchor instead of a constant.
    fn anchored_start_s() -> i64 {
        let anchor_ms = crate::clock::Clock::global().anchor_utc_ms();
        let window_ms = WINDOW_DURATION_MS;
        // The next boundary strictly after the anchor, leaving the full
        // 240 s pre-decision span inside the future.
        ((anchor_ms / window_ms) + 1) * (window_ms / 1000)
    }

    /// Read the evidence the engine stored for the 1000 ms track.
    fn done_evidence(h: &GateHarness) -> crate::shadow_evidence::ExecutionEvidence {
        let sig = h
            .engine
            .active_windows
            .get(&h.slug())
            .and_then(|active| active.signal.as_ref())
            .expect("an admitted signal");
        match sig.tracks.get(&1_000u64) {
            Some(DelayExecState::Done { evidence, fill, .. }) => {
                assert_eq!(fill.status, ExactFillStatus::Filled, "fixture must fill");
                evidence.clone().expect("the engine must have stored evidence")
            }
            other => panic!("expected a completed 1000 ms track, got {other:?}"),
        }
    }

    /// §目标: a book fed with a real generation reaches E2 through
    /// `execute_due_tracks`, and the record names that generation.
    #[test]
    fn evidence_02b_end_to_end_execute_due_tracks_carries_the_generation() {
        let mut h = GateHarness::new(anchored_start_s(), "e2e-up", "e2e-down");
        let (up, down) = h.target_book();
        let at = h.eval_ms() - 500;
        let generation = h.probe.generation();
        h.engine.on_book_events_from(
            vec![
                book_event(&up, 0.61, 0.62, 100.0),
                book_event(&down, 0.37, 0.38, 100.0),
            ],
            at,
            BookGeneration::Known(generation),
        );

        let eval_ms = h.eval_ms();
        h.poll();
        h.engine.advance_time(eval_ms);
        h.engine.advance_time(eval_ms + 1_000);

        let ev = done_evidence(&h);
        assert_eq!(
            ev.book.book_generation,
            Some(generation),
            "the record must name the generation that built the book"
        );
        assert_eq!(ev.book.generation_id, Some(generation));
        assert_eq!(ev.book.active_generation_at_sample, Some(generation));
        assert_eq!(ev.book.generation_status, "GENERATION_MATCHED");
        assert_eq!(ev.book.generation_source, "rx_batch");
        assert_eq!(ev.evidence_level, "E2", "degradations: {:?}", ev.degradations);
        assert!(ev.degradations.is_empty(), "{:?}", ev.degradations);
    }

    /// The same full path, but the book was fed WITHOUT a generation (the
    /// replay-shaped call). It must complete and fill exactly the same way, and
    /// the evidence must be E1 with GENERATION_UNKNOWN — not a fabricated E2.
    #[test]
    fn evidence_02b_end_to_end_unattributed_book_is_e1_not_e2() {
        let mut h = GateHarness::new(anchored_start_s(), "e2e-up", "e2e-down");
        let (up, down) = h.target_book();
        let at = h.eval_ms() - 500;
        h.engine.on_book_events(
            vec![
                book_event(&up, 0.61, 0.62, 100.0),
                book_event(&down, 0.37, 0.38, 100.0),
            ],
            at,
        );

        let eval_ms = h.eval_ms();
        h.poll();
        h.engine.advance_time(eval_ms);
        h.engine.advance_time(eval_ms + 1_000);

        let ev = done_evidence(&h);
        assert!(ev.book.book_generation.is_none(), "no provenance may be invented");
        assert_eq!(ev.book.generation_status, "GENERATION_UNKNOWN");
        assert_eq!(ev.book.generation_source, "not_supplied");
        assert_eq!(ev.evidence_level, "E1");
        assert!(ev.degradations.iter().any(|d| d == "generation_unknown"));
    }

    /// §9 at the full-path level: the two books above are identical, so the
    /// simulated fill is identical. Only the evidence grade differs.
    #[test]
    fn evidence_02b_end_to_end_generation_changes_only_the_evidence() {
        let run = |with_generation: bool| {
            let mut h = GateHarness::new(anchored_start_s(), "e2e-up", "e2e-down");
            let (up, down) = h.target_book();
            let at = h.eval_ms() - 500;
            let events = vec![
                book_event(&up, 0.61, 0.62, 100.0),
                book_event(&down, 0.37, 0.38, 100.0),
            ];
            if with_generation {
                let g = h.probe.generation();
                h.engine
                    .on_book_events_from(events, at, BookGeneration::Known(g));
            } else {
                h.engine.on_book_events(events, at);
            }
            let eval_ms = h.eval_ms();
            h.poll();
            h.engine.advance_time(eval_ms);
            h.engine.advance_time(eval_ms + 1_000);
            let ev = done_evidence(&h);
            (
                ev.walk.fill_status.clone(),
                ev.entry_price.clone(),
                ev.walk.gross_shares.clone(),
                ev.recomputation.model_notional,
                ev.evidence_level.clone(),
            )
        };

        let attributed = run(true);
        let plain = run(false);
        assert_eq!(
            (attributed.0, attributed.1, attributed.2, attributed.3),
            (plain.0, plain.1, plain.2, plain.3),
            "fill, price, shares and notional must not depend on provenance"
        );
        assert_eq!(attributed.4, "E2");
        assert_eq!(plain.4, "E1", "only the grade differs");
    }

// ======================================================================
// DP-SHADOW-GENERATION-SAFETY-01 — 行为修复（本地源码，未部署）
// ======================================================================

// ======================================================================
// S1. strategy.rs — 粘性裁决：只有 supports_e2() 的当前状态才接受新 verdict
// --- anchor 'pub fn note_delta_generation': FOUND ---
// ======================================================================
    pub fn note_delta_generation(&mut self, generation: BookGeneration) {
        let verdict = self.book_generation.relation_to(generation);
        if self.generation_status.supports_e2() {
            self.generation_status = verdict;
        }
    }

    pub fn note_rejected_delta_generation(&mut self, generation: BookGeneration) {
        let verdict = self.book_generation.relation_to(generation);
        if self.generation_status.supports_e2() {
            self.generation_status = verdict;
        }
    }

// 说明：supports_e2() 只在 Matched 为真。一旦状态是 Unknown / Mismatch /
// Superseded / WaitingForFreshSnapshot，同代次的普通 Delta 无法把状态写回
// Matched；恢复只能来自完整 Snapshot（见 S2 / S4）。

// ======================================================================
// S2. strategy.rs — pending_generation：轮换后的“代次下限”
// --- anchor 'pub pending_generation: BookGeneration': FOUND ---
// ======================================================================
    /// The generation the tracker is waiting for after a rotation invalidated
    /// the old book.
    ///
    /// While `generation_status == WaitingForFreshSnapshot` and
    /// `book_generation == Unknown`, the tracker has no book to compare against,
    /// so `admit_snapshot` and `admit_delta` have no baseline generation to
    /// reject an older frame by. Without this field an in-flight frame from the
    /// *abandoned* generation could rebuild the invalidated book and be stamped
    /// `Matched`, re-establishing exactly the stale ladder R-1 exists to stop.
    pub pending_generation: BookGeneration,
    // ...
    pending_generation: BookGeneration::Unknown,   // in new()

// ======================================================================
// S3. strategy.rs — 轮换立即失效（R-1）
// --- anchor 'pub fn invalidate_on_replacement_generation': FOUND ---
// ======================================================================
    pub fn invalidate_on_replacement_generation(&mut self, new_gen: BookGeneration) {
        if self.book_generation == new_gen {
            return;   // a repeated notice must not clear the new baseline
        }
        self.last_gap_ms = None;
        self.snapshot_ms = None;
        self.last_price_ms = None;
        self.last_event_recv_ms = None;
        self.best_bid = None;
        self.best_ask = None;
        self.book.reset_snapshot(None);
        self.trust.on_gap();
        self.events_since_baseline = 0;
        self.book_generation = BookGeneration::Unknown;
        self.generation_source = GenerationSource::NotSupplied;
        self.pending_generation = new_gen;
        self.generation_status = if new_gen.is_known() {
            GenerationStatus::WaitingForFreshSnapshot
        } else {
            GenerationStatus::Unknown
        };
    }

// ======================================================================
// S4. strategy.rs — 准入：Snapshot 与 Delta 两侧都拒绝旧代次
// --- anchor 'pub fn admit_delta': FOUND / 'pub fn admit_snapshot': FOUND ---
// ======================================================================
    pub fn admit_delta(&self, generation: BookGeneration) -> DeltaAdmission {
        match (self.book_generation, generation) {
            (BookGeneration::Known(book), BookGeneration::Known(frame)) => {
                if frame == book { DeltaAdmission::Apply }
                else if frame < book { DeltaAdmission::RejectSuperseded }
                else { DeltaAdmission::RejectAwaitingFreshSnapshot }
            }
            (BookGeneration::Unknown, BookGeneration::Known(_))
                if self.generation_status == GenerationStatus::WaitingForFreshSnapshot =>
            {
                match self.pending_generation.value() {
                    Some(pending) if generation.value().is_some_and(|frame| frame < pending) => {
                        DeltaAdmission::RejectSuperseded
                    }
                    _ => DeltaAdmission::RejectAwaitingFreshSnapshot,
                }
            }
            _ => DeltaAdmission::Apply,   // replay/backtest: Unknown on both sides
        }
    }

    pub fn admit_snapshot(&self, generation: BookGeneration) -> bool {
        match (self.book_generation, generation) {
            (BookGeneration::Known(book), BookGeneration::Known(frame)) => frame >= book,
            (BookGeneration::Unknown, BookGeneration::Known(frame))
                if self.generation_status == GenerationStatus::WaitingForFreshSnapshot =>
            {
                match self.pending_generation.value() {
                    Some(pending) => frame >= pending,
                    None => true,
                }
            }
            _ => true,
        }
    }

// 说明：S2 之前，轮换后 book_generation == Unknown 会让“旧代次完整 Snapshot”
// 从 `_ => true` 分支通过，把刚丢弃的旧 ladder 重建并标 Matched。pending
// 下限把这条路径堵死；旧代次 Snapshot 现在计入 superseded_snapshots。

// ======================================================================
// S5. strategy.rs — 完整 Snapshot 才重置来源完整性
// --- anchor 'pub fn apply_snapshot_levels_with_generation': FOUND ---
// ======================================================================
        self.snapshot_ms = Some(snap_ms);
        self.book.reset_snapshot(Some(snap_ms));
        self.book_generation = generation;
        self.generation_source = if generation.is_known() {
            GenerationSource::RxBatch
        } else {
            GenerationSource::NotSupplied
        };
        self.generation_status = if generation.is_known() {
            GenerationStatus::Matched
        } else {
            GenerationStatus::Unknown
        };
        self.pending_generation = BookGeneration::Unknown;

// Event 入口（apply_with_generation）同样在“被接纳的 Snapshot”上无条件重置
// 来源字段，而不是只在 snapshot_ms 前进时重置——否则同一接收毫秒内的完整
// Snapshot 无法清除降级（见测试 a_snapshot_in_the_same_millisecond_clears_pollution）。

// ======================================================================
// S6. shadow.rs — 控制消息、引擎失效入口、消费/入队拒绝
// --- anchor 'on_generation_established': FOUND ---
// ======================================================================
    pub fn on_generation_established(&mut self, generation: u64, now_ms: i64) {
        let new_gen = BookGeneration::Known(generation);
        for active in self.active_windows.values_mut() {
            active.tracker_up.invalidate_on_replacement_generation(new_gen);
            active.tracker_down.invalidate_on_replacement_generation(new_gen);
            active.admission_up.note_generation_rotation(now_ms);
            active.admission_down.note_generation_rotation(now_ms);
        }
    }

    pub fn generation_rejections(&self) -> (u64, u64, u64) {
        (self.superseded_delta_rejections,
         self.awaiting_snapshot_delta_rejections,
         self.superseded_snapshot_rejections)
    }

// 生产侧（唯一 connect 站点，bootstrap / watchdog rebuild / 普通重连 /
// 订阅轮换都回到这里）：
        let subscription = rx_probe.connect();
        if !send_ctrl_with_timeout(
            &tx,
            BookMsg::Generation(subscription.generation()),
            CHANNEL_SEND_TIMEOUT,
            "book_tx",
        ).await { return; }

// 消费侧（Snapshot）：
                        if !tracker.admit_snapshot(generation) {
                            self.superseded_snapshot_rejections += 1;
                            tracker.note_rejected_delta_generation(generation);
                            continue;
                        }

// 消费侧（Delta）：
                            match tracker.admit_delta(generation) {
                                DeltaAdmission::Apply => {
                                    tracker.note_delta_generation(generation);
                                    tracker.apply_price_change(...);
                                }
                                DeltaAdmission::RejectSuperseded => {
                                    self.superseded_delta_rejections += 1;
                                    tracker.note_rejected_delta_generation(generation);
                                }
                                DeltaAdmission::RejectAwaitingFreshSnapshot => {
                                    self.awaiting_snapshot_delta_rejections += 1;
                                    tracker.note_rejected_delta_generation(generation);
                                }
                            }

// 生产者侧（socket 读循环）：
                            let enqueue = if events.is_empty() {
                                DiagEnqueue::SkippedEmpty
                            } else if !recorded {
                                DiagEnqueue::RefusedStaleGeneration
                            } else {
                                send_book_with_diag(&tx, BookMsg::Events(BookEvents {
                                    recv_ms, events, generation: subscription.generation(), diag }), ...)
                            };

// ======================================================================
// S7. shadow_evidence.rs — E2 闸门补 active 与来源通道
// --- anchor 'generation_source != GenerationSource::RxBatch': FOUND ---
// ======================================================================
        let active_generation_consistent = match (
            book.active_generation_at_sample,
            book.book_generation,
        ) {
            (Some(active), Some(book_gen)) => active == book_gen,
            _ => false,       // absence is not "nothing to contradict"
        };
        // ... missing => degradations.push("active_generation_missing")
        // ... differing => degradations.push("active_generation_mismatch")

        let level = if ... 
            || !generation_status.supports_e2()
            || book.book_generation.is_none()
            || book.generation_id != book.book_generation
            || book.generation_source != GenerationSource::RxBatch.as_str()
            || !active_generation_consistent
        { EvidenceLevel::E1 } ...

// 说明：`generation_source == rx_batch` 此前只写降级标签、没有进入 E1 布尔
// 条件，因此“所有数值一致但来源通道为 not_supplied”的记录仍可能拿到 E2，
// 而 schema 语义（非 rx_batch 不可 E2）与此矛盾。本轮把它补成硬条件。
}
