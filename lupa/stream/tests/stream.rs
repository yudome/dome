use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use lupa_stream::{
    AudioChunk, AudioSource, ControlAction, ControlEvent, CropRequest, DecodeReason, DecodeStatus,
    DigestBuilder, DigestConfig, Event, FixedText, KvCache, KvEntry, KvPolicy, Modality,
    OmniConfig, OmniModel, OmniScheduler, PcmRef, ScreenDigest, Text, Timeline, TokenGroupItem,
    TranscriptFinal, TranscriptPartial, crop_tokens, fit_crop,
};

fn rect(x: i32, y: i32, w: i32, h: i32) -> lupa_eyes::Rect {
    lupa_eyes::Rect::new(x, y, w, h)
}

fn detection<'a>(
    x: i32,
    y: i32,
    text: Option<&'a str>,
) -> lupa_eyes::Detection<'a> {
    lupa_eyes::Detection {
        rect: rect(x, y, 100, 30),
        kind: lupa_eyes::ElementKind::Button,
        score: 0.9,
        text,
        icon_label: None,
    }
}

#[test]
fn timeline_window_is_time_ordered_across_producers() {
    let mut timeline = Timeline::new(64).unwrap();
    let mut p1 = timeline.add_producer().unwrap();
    let mut p2 = timeline.add_producer().unwrap();
    let mut p3 = timeline.add_producer().unwrap();
    let ts = |t: u64| {
        Event::TranscriptFinal(TranscriptFinal {
            t_ns: t,
            text: Text::from_str("x"),
            confidence: 0.5,
        })
    };
    assert!(p1.push(ts(10)));
    assert!(p1.push(ts(30)));
    assert!(p1.push(ts(50)));
    assert!(p2.push(ts(20)));
    assert!(p2.push(ts(40)));
    assert!(p3.push(ts(5)));
    assert!(p3.push(ts(45)));
    assert!(p3.push(ts(60)));
    let all: Vec<u64> = timeline.window(0, 1000).map(Event::timestamp).collect();
    assert_eq!(all, vec![5, 10, 20, 30, 40, 45, 50, 60]);
    let middle: Vec<u64> = timeline.window(15, 46).map(Event::timestamp).collect();
    assert_eq!(middle, vec![20, 30, 40, 45]);
    assert_eq!(timeline.window(45, 45).count(), 0);
    assert!(p1.push(ts(1)));
    let all_after: Vec<u64> = timeline.window(0, 1000).map(Event::timestamp).collect();
    assert_eq!(all_after, vec![1, 5, 10, 20, 30, 40, 45, 50, 60]);
}

#[test]
fn timeline_merges_concurrent_producers() {
    let mut timeline = Timeline::new(256).unwrap();
    let mut p1 = timeline.add_producer().unwrap();
    let mut p2 = timeline.add_producer().unwrap();
    let h1 = std::thread::spawn(move || {
        for i in 0..100u64 {
            let event = Event::TranscriptFinal(TranscriptFinal {
                t_ns: i * 2,
                text: Text::from_str("a"),
                confidence: 0.5,
            });
            while !p1.push(event) {
                std::hint::spin_loop();
            }
        }
    });
    let h2 = std::thread::spawn(move || {
        for i in 0..100u64 {
            let event = Event::TranscriptFinal(TranscriptFinal {
                t_ns: i * 2 + 1,
                text: Text::from_str("b"),
                confidence: 0.5,
            });
            while !p2.push(event) {
                std::hint::spin_loop();
            }
        }
    });
    h1.join().unwrap();
    h2.join().unwrap();
    let all: Vec<u64> = timeline.window(0, 1000).map(Event::timestamp).collect();
    assert_eq!(all.len(), 200);
    assert!(all.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!(all.first().copied(), Some(0));
    assert_eq!(all.last().copied(), Some(199));
}

#[test]
fn digest_emits_on_change_rate_limits_and_keeps_cadence() {
    let cfg = DigestConfig {
        thumbnail_interval_ns: 5_000_000_000,
        ..Default::default()
    };
    let mut builder = DigestBuilder::new(cfg);
    let full = rect(0, 0, 1920, 1080);
    assert!(
        builder
            .observe(0, 1, "app", "title", &[], &[], None)
            .is_none()
    );
    let first = builder
        .observe(
            0,
            1,
            "app",
            "title",
            &[full],
            &[detection(10, 10, Some("Go"))],
            None,
        )
        .expect("first change");
    assert!(!first.thumbnail);
    assert_eq!(first.marks().len(), 1);
    assert_eq!(first.marks()[0].text_delta.as_str(), "Go");
    assert!(!first.marks()[0].removed);

    assert!(
        builder
            .observe(100_000_000, 1, "app", "title", &[], &[], None)
            .is_none()
    );
    let second = builder
        .observe(
            100_000_000,
            1,
            "app",
            "title",
            &[full],
            &[detection(20, 10, Some("Go"))],
            None,
        )
        .expect("second change");
    assert_eq!(second.marks()[0].rect.x, 20);

    let third = builder.observe(
        200_000_000,
        1,
        "app",
        "title",
        &[full],
        &[detection(30, 10, Some("Go"))],
        None,
    );
    assert!(third.is_none());

    let fourth = builder.observe(
        300_000_000,
        1,
        "app",
        "title",
        &[full],
        &[detection(40, 10, Some("Go"))],
        None,
    );
    assert!(fourth.is_none());

    let flushed = builder
        .observe(1_000_000_000, 1, "app", "title", &[], &[], None)
        .expect("pending change flushed after refill");
    assert_eq!(flushed.marks().len(), 1);
    assert_eq!(flushed.marks()[0].rect.x, 40);

    let thumb = builder
        .observe(5_000_000_000, 1, "app", "title", &[], &[], None)
        .expect("thumbnail due");
    assert!(thumb.thumbnail);
    assert_eq!(thumb.marks().len(), 0);
    assert!(
        builder
            .observe(5_500_000_000, 1, "app", "title", &[], &[], None)
            .is_none()
    );
    let next_thumb = builder
        .observe(10_000_000_000, 1, "app", "title", &[], &[], None)
        .expect("second thumbnail");
    assert!(next_thumb.thumbnail);
}

#[test]
fn digest_crop_respects_cap_and_196_side() {
    assert_eq!(DigestConfig { max_crop_tokens: 1, ..Default::default() }.effective_crop_tokens(), 64);
    assert_eq!(DigestConfig { max_crop_tokens: 999, ..Default::default() }.effective_crop_tokens(), 196);
    let cfg = DigestConfig {
        max_crop_tokens: 64,
        ..Default::default()
    };
    let mut builder = DigestBuilder::new(cfg);
    let full = rect(0, 0, 1920, 1080);
    let digest: ScreenDigest = builder
        .observe(
            0,
            1,
            "app",
            "title",
            &[full],
            &[detection(10, 10, Some("Go"))],
            Some(CropRequest {
                rect: rect(0, 0, 1000, 800),
                pool_slot: 7,
            }),
        )
        .unwrap();
    let crop = digest.crop.expect("crop present");
    assert_eq!(crop.pool_slot, 7);
    assert!(crop.width <= 196 && crop.height <= 196);
    assert_eq!(crop_tokens(crop.width, crop.height), crop.tokens());
    assert!(crop.tokens() <= 64);
    assert_eq!(crop.width, 112);
    assert_eq!(crop.height, 112);
    let clamped = fit_crop(CropRequest { rect: rect(0, 0, 5000, 5000), pool_slot: 1 }, 64).unwrap();
    assert!(clamped.width <= 196 && clamped.height <= 196);
    assert!(clamped.tokens() <= 64);
    assert!(fit_crop(CropRequest { rect: rect(0, 0, 0, 10), pool_slot: 1 }, 64).is_none());
}

#[derive(Default)]
struct FakeModel {
    prefills: Vec<Vec<TokenGroupItem>>,
    decode_calls: usize,
    decode_tokens: usize,
    aborts: usize,
    working_ticks: usize,
    evictions: Vec<KvPolicy>,
}

impl OmniModel for FakeModel {
    fn prefill(&mut self, group: &[TokenGroupItem]) {
        self.prefills.push(group.to_vec());
    }

    fn decode(&mut self, cancel: &lupa_stream::CancelFlag) -> DecodeStatus {
        self.decode_calls += 1;
        if cancel.is_cancelled() {
            self.aborts += 1;
            return DecodeStatus::Done;
        }
        self.decode_tokens += 1;
        if self.working_ticks > 0 {
            self.working_ticks -= 1;
            DecodeStatus::Working
        } else {
            DecodeStatus::Done
        }
    }

    fn evict(&mut self, policy: &KvPolicy) {
        self.evictions.push(*policy);
    }
}

fn audio_event(t0_ns: u64) -> Event {
    Event::AudioChunk(AudioChunk {
        source: AudioSource::Mic,
        t0_ns,
        frames: PcmRef {
            offset: 0,
            frames: 640,
            rate_hz: 16_000,
        },
    })
}

#[test]
fn scheduler_prefills_interleaved_group_each_macro_tick() {
    let mut sched = OmniScheduler::new(OmniConfig::default(), KvPolicy::default());
    let mut model = FakeModel::default();
    for tick in 1..=25u64 {
        let now = tick * 40_000_000;
        let mut events = Vec::new();
        if tick == 1 {
            events.push(audio_event(10_000_000));
            events.push(Event::TranscriptPartial(TranscriptPartial {
                t_ns: 30_000_000,
                text: Text::from_str("hello"),
                predicted: true,
                confidence: 0.7,
            }));
        } else if tick == 2 {
            events.push(Event::ScreenDigest(ScreenDigest {
                t_ns: 50_000_000,
                window: 1,
                app: FixedText::from_str("app"),
                title: FixedText::from_str("title"),
                marks: [lupa_stream::DigestMark::empty(); lupa_stream::MAX_DIGEST_MARKS],
                marks_len: 0,
                crop: Some(lupa_stream::CropRef {
                    pool_slot: 1,
                    width: 28,
                    height: 28,
                }),
                thumbnail: false,
            }));
        } else if tick == 3 {
            events.push(audio_event(70_000_000));
        }
        let report = sched.step(now, &events, &mut model);
        if tick < 25 {
            assert!(!report.prefilled);
        } else {
            assert!(report.prefilled);
            assert_eq!(report.group_len, 4);
        }
    }
    assert_eq!(model.prefills.len(), 1);
    let group = &model.prefills[0];
    assert_eq!(
        group.iter().map(|i| i.t_ns).collect::<Vec<_>>(),
        vec![10_000_000, 30_000_000, 50_000_000, 70_000_000]
    );
    assert_eq!(
        group.iter().map(|i| i.modality).collect::<Vec<_>>(),
        vec![
            Modality::Audio,
            Modality::Text,
            Modality::Vision,
            Modality::Audio
        ]
    );
}

#[test]
fn scheduler_accounts_audio_tokens_by_config() {
    for (config, expected) in [
        (OmniConfig::qwen2_5_omni(), 25u64),
        (OmniConfig::gemma4(), 25u64),
        (OmniConfig::minicpm_o(), 10u64),
    ] {
        let mut sched = OmniScheduler::new(config, KvPolicy::default());
        let mut model = FakeModel::default();
        for tick in 1..=25u64 {
            let now = tick * 40_000_000;
            let event = audio_event((tick - 1) * 40_000_000);
            sched.step(now, &[event], &mut model);
        }
        assert_eq!(sched.token_totals().audio, expected);
        let group = &model.prefills[0];
        assert_eq!(group.len(), 25);
        assert_eq!(
            group.iter().map(|i| i.tokens as u64).sum::<u64>(),
            expected
        );
    }
}

#[test]
fn cancel_preempts_decode_within_one_tick() {
    let mut sched = OmniScheduler::new(OmniConfig::default(), KvPolicy::default());
    let mut model = FakeModel {
        working_ticks: 100,
        ..Default::default()
    };
    sched.request_decode(DecodeReason::Reflex);
    let first = sched.step(0, &[], &mut model);
    assert!(first.decode_started);
    assert!(first.decode_working);
    assert!(sched.is_decode_active());
    assert_eq!(model.decode_calls, 1);
    assert_eq!(model.decode_tokens, 1);

    let cancel = Event::Control(ControlEvent {
        t_ns: 40_000_000,
        action: ControlAction::Cancel,
    });
    let second = sched.step(40_000_000, &[cancel], &mut model);
    assert!(second.decode_preempted);
    assert!(!second.decode_working);
    assert!(!sched.is_decode_active());
    assert_eq!(model.decode_calls, 2);
    assert_eq!(model.aborts, 1);
    assert_eq!(model.decode_tokens, 1);

    let third = sched.step(80_000_000, &[], &mut model);
    assert!(!third.decode_started);
    assert!(!third.decode_working);
    assert_eq!(model.decode_calls, 2);
}

#[test]
fn cancel_same_tick_preempts_pending_decode_before_start() {
    let mut sched = OmniScheduler::new(OmniConfig::default(), KvPolicy::default());
    let mut model = FakeModel::default();
    sched.request_decode(DecodeReason::VoiceRequest);
    let cancel = Event::Control(ControlEvent {
        t_ns: 0,
        action: ControlAction::Cancel,
    });
    let report = sched.step(40_000_000, &[cancel], &mut model);
    assert!(report.decode_preempted);
    assert!(!report.decode_started);
    assert_eq!(model.decode_calls, 0);
}

#[test]
fn pause_and_resume_gate_decode() {
    let mut sched = OmniScheduler::new(OmniConfig::default(), KvPolicy::default());
    let mut model = FakeModel::default();
    let pause = Event::Control(ControlEvent {
        t_ns: 0,
        action: ControlAction::Pause,
    });
    sched.step(40_000_000, &[pause], &mut model);
    assert!(sched.is_paused());
    sched.request_decode(DecodeReason::ProactiveCheck);
    let held = sched.step(80_000_000, &[], &mut model);
    assert!(!held.decode_started);
    assert_eq!(model.decode_calls, 0);
    let resume = Event::Control(ControlEvent {
        t_ns: 120_000_000,
        action: ControlAction::Resume,
    });
    let resumed = sched.step(120_000_000, &[resume], &mut model);
    assert!(resumed.decode_started);
    assert_eq!(model.decode_calls, 1);
}

#[test]
fn eviction_respects_sinks_and_vision_window() {
    let policy = KvPolicy {
        sink_tokens: 5,
        text_audio_window_ns: 60_000_000_000,
        vision_window_ns: 10_000_000_000,
        hard_cap_tokens: 100_000,
    };
    let mut cache = KvCache::new();
    cache.push(KvEntry {
        t_ns: 0,
        modality: Modality::Audio,
        tokens: 5,
    });
    cache.push(KvEntry {
        t_ns: 1_000_000_000,
        modality: Modality::Vision,
        tokens: 20,
    });
    cache.push(KvEntry {
        t_ns: 12_000_000_000,
        modality: Modality::Audio,
        tokens: 30,
    });
    let report = cache.evict(20_000_000_000, &policy);
    assert_eq!(report.tokens_for(Modality::Vision), 20);
    assert_eq!(report.tokens_for(Modality::Audio), 0);
    assert_eq!(cache.total_tokens(), 35);
    assert!(cache.entries().iter().any(|e| e.t_ns == 0 && e.tokens == 5));

    let sink_policy = KvPolicy {
        sink_tokens: 5,
        text_audio_window_ns: 0,
        vision_window_ns: 0,
        hard_cap_tokens: 1,
    };
    let mut sink_cache = KvCache::new();
    sink_cache.push(KvEntry {
        t_ns: 0,
        modality: Modality::Text,
        tokens: 3,
    });
    sink_cache.push(KvEntry {
        t_ns: 1,
        modality: Modality::Text,
        tokens: 5,
    });
    let inner_policy = KvPolicy {
        hard_cap_tokens: 100_000,
        ..sink_policy
    };
    let sink_report = sink_cache.evict(100, &inner_policy);
    assert_eq!(sink_report.total_tokens(), 3);
    assert_eq!(sink_cache.total_tokens(), 5);
    let sink_report2 = sink_cache.evict(100, &sink_policy);
    assert!(sink_report2.is_empty());
    assert_eq!(sink_cache.total_tokens(), 5);
}

#[test]
fn eviction_evicts_oldest_vision_first_under_cap() {
    let policy = KvPolicy {
        sink_tokens: 0,
        text_audio_window_ns: 1_000_000_000_000,
        vision_window_ns: 1_000_000_000_000,
        hard_cap_tokens: 120,
    };
    let mut cache = KvCache::new();
    cache.push(KvEntry {
        t_ns: 0,
        modality: Modality::Text,
        tokens: 100,
    });
    cache.push(KvEntry {
        t_ns: 5,
        modality: Modality::Vision,
        tokens: 30,
    });
    cache.push(KvEntry {
        t_ns: 6,
        modality: Modality::Vision,
        tokens: 20,
    });
    let report = cache.evict(10, &policy);
    assert_eq!(cache.total_tokens(), 120);
    assert_eq!(report.evicted.len(), 1);
    assert_eq!(report.evicted[0].modality, Modality::Vision);
    assert_eq!(report.evicted[0].t_ns, 5);
    assert_eq!(report.evicted[0].tokens, 30);
    assert!(cache.entries().iter().any(|e| e.modality == Modality::Text && e.tokens == 100));
    assert!(cache.entries().iter().any(|e| e.modality == Modality::Vision && e.t_ns == 6));
}

struct SummaryHook {
    calls: Arc<AtomicUsize>,
    tokens_seen: Arc<AtomicU32>,
    reply: u32,
}

impl lupa_stream::TextSummaryHook for SummaryHook {
    fn summarize(&mut self, evicted: &[KvEntry]) -> u32 {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let total: u32 = evicted.iter().map(|e| e.tokens).sum();
        self.tokens_seen.store(total, Ordering::Relaxed);
        self.reply
    }
}

#[test]
fn scheduler_evicts_shorter_vision_window_and_calls_summary_hook() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(AtomicU32::new(0));
    let policy = KvPolicy {
        sink_tokens: 0,
        text_audio_window_ns: 20_000_000_000,
        vision_window_ns: 2_000_000_000,
        hard_cap_tokens: 100_000,
    };
    let hook = SummaryHook {
        calls: calls.clone(),
        tokens_seen: seen.clone(),
        reply: 7,
    };
    let mut sched = OmniScheduler::new(OmniConfig::default(), policy)
        .with_summary_hook(Box::new(hook));
    let mut model = FakeModel::default();
    let events = [
        audio_event(0),
        Event::TranscriptFinal(TranscriptFinal {
            t_ns: 0,
            text: Text::from_str("abcdefgh"),
            confidence: 0.9,
        }),
        Event::ScreenDigest(ScreenDigest {
            t_ns: 0,
            window: 1,
            app: FixedText::from_str("app"),
            title: FixedText::from_str("title"),
            marks: [lupa_stream::DigestMark::empty(); lupa_stream::MAX_DIGEST_MARKS],
            marks_len: 0,
            crop: Some(lupa_stream::CropRef {
                pool_slot: 1,
                width: 28,
                height: 28,
            }),
            thumbnail: false,
        }),
    ];
    sched.step(1_000_000_000, &events, &mut model);
    assert!(sched.kv().entries().iter().any(|e| e.modality == Modality::Vision));
    assert!(sched.kv().entries().iter().any(|e| e.modality == Modality::Text));

    let report = sched.step(5_000_000_000, &[], &mut model);
    assert!(report.evicted_tokens > 0);
    assert!(!sched.kv().entries().iter().any(|e| e.modality == Modality::Vision && e.t_ns == 0));
    assert!(sched.kv().entries().iter().any(|e| e.modality == Modality::Audio));
    assert!(sched.kv().entries().iter().any(|e| e.t_ns == 0 && e.modality == Modality::Text));
    assert_eq!(model.evictions.len(), 1);

    let text_policy = KvPolicy {
        sink_tokens: 0,
        text_audio_window_ns: 2_000_000_000,
        vision_window_ns: 1_000_000_000,
        hard_cap_tokens: 100_000,
    };
    let hook2_calls = Arc::new(AtomicUsize::new(0));
    let hook2_seen = Arc::new(AtomicU32::new(0));
    let hook2 = SummaryHook {
        calls: hook2_calls.clone(),
        tokens_seen: hook2_seen.clone(),
        reply: 7,
    };
    let mut sched2 =
        OmniScheduler::new(OmniConfig::default(), text_policy).with_summary_hook(Box::new(hook2));
    let mut model2 = FakeModel::default();
    let text_event = Event::TranscriptFinal(TranscriptFinal {
        t_ns: 0,
        text: Text::from_str("abcdefgh"),
        confidence: 0.9,
    });
    sched2.step(1_000_000_000, &[text_event], &mut model2);
    let report2 = sched2.step(3_000_000_000, &[], &mut model2);
    assert!(report2.evicted_tokens > 0);
    assert_eq!(hook2_calls.load(Ordering::Relaxed), 1);
    assert_eq!(hook2_seen.load(Ordering::Relaxed), report2.evicted_tokens as u32);
    assert!(
        sched2
            .kv()
            .entries()
            .iter()
            .any(|e| e.modality == Modality::Text && e.t_ns == 3_000_000_000 && e.tokens == 7)
    );
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(seen.load(Ordering::Relaxed), 0);
}
