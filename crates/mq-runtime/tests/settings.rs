use mq_runtime::views::settings::{SubtitleBackground, SubtitleLayout, SubtitleLook, SubtitleSize};
use mq_runtime::{Core, SettingsView};
use mq_streams::QualityPref;
use serde_json::json;
use std::time::Duration;

#[tokio::test]
async fn patches_merge_per_field_and_the_view_follows() {
    let core = Core::temporary("p").unwrap();
    let view = SettingsView::open(&core);
    assert!(view.snapshot().autoplay_next, "default on");

    core.set_prefs(&json!({"streams": {"languages": ["tr", "en"], "maxHeight": 1080}}))
        .unwrap();
    // A later nested patch keeps the fields it does not name.
    let prefs = core
        .set_prefs(&json!({"streams": {"quality": "dataSaver"}, "autoplayNext": false}))
        .unwrap();
    assert_eq!(prefs.streams.languages, ["tr", "en"]);
    assert_eq!(prefs.streams.quality, QualityPref::DataSaver);
    // The old `quality` is stored as the fields it maps to
    // (plans/m13-stream-choice.md 4.1): Data saver is 720p and 2 GB.
    assert_eq!(prefs.streams.max_height, Some(720));
    assert_eq!(prefs.streams.size_limit_bytes, Some(2 << 30));
    assert_eq!(core.prefs(), prefs, "stored and read back");

    for _ in 0..100 {
        if !view.snapshot().autoplay_next {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(view.snapshot(), prefs);

    assert!(core.set_prefs(&json!({"nope": 1})).is_err());
    assert!(core.set_prefs(&json!({"autoplayNext": "yes"})).is_err());
    assert_eq!(core.prefs(), prefs, "rejected patches change nothing");
}

/// Journey reviews 2026-10-20: the subtitle size is a synced preference,
/// medium until set; a size this version does not know is refused.
#[tokio::test]
async fn the_subtitle_size_is_a_preference() {
    let core = Core::temporary("p").unwrap();
    assert_eq!(core.prefs().subtitle_size, SubtitleSize::Medium);
    let prefs = core
        .set_prefs(&json!({"subtitleSize": "extraLarge"}))
        .unwrap();
    assert_eq!(prefs.subtitle_size, SubtitleSize::ExtraLarge);
    assert_eq!(core.prefs().subtitle_size, SubtitleSize::ExtraLarge);
    assert!(core.set_prefs(&json!({"subtitleSize": "huge"})).is_err());
    let stored = core.library().settings("p").unwrap();
    assert!(stored.contains(&("subtitleSize".into(), "\"extraLarge\"".into())));
}

/// Plans/player-bar.md section 4: the subtitle position (5 to 25 percent,
/// 8 until set) and background (box until set) are synced preferences. A
/// patch out of range or with an unknown background is refused and writes
/// nothing; a stored row from a newer device reads clamped and never blocks
/// other changes.
#[tokio::test]
async fn the_subtitle_position_and_background_are_preferences() {
    let core = Core::temporary("p").unwrap();
    let prefs = core.prefs();
    assert_eq!(prefs.subtitle_position, 8);
    assert_eq!(prefs.subtitle_background, SubtitleBackground::Box);

    let prefs = core
        .set_prefs(&json!({"subtitlePosition": 12, "subtitleBackground": "outline"}))
        .unwrap();
    assert_eq!(prefs.subtitle_position, 12);
    assert_eq!(prefs.subtitle_background, SubtitleBackground::Outline);
    assert_eq!(core.prefs(), prefs, "stored and read back");
    let stored = core.library().settings("p").unwrap();
    assert!(stored.contains(&("subtitlePosition".into(), "12".into())));
    assert!(stored.contains(&("subtitleBackground".into(), "\"outline\"".into())));

    for patch in [
        json!({"subtitlePosition": 4}),
        json!({"subtitlePosition": 26}),
        json!({"subtitleBackground": "glow"}),
        json!({"subtitlePosition": 26, "autoplayNext": false}),
    ] {
        assert!(core.set_prefs(&patch).is_err(), "{patch}");
    }
    assert_eq!(core.prefs(), prefs, "a refused patch writes nothing");
    assert_eq!(core.library().settings("p").unwrap(), stored);

    // A synced row from a newer device with a wider range.
    core.library()
        .set_setting("p", "subtitlePosition", "30", &core.hlc())
        .unwrap();
    assert_eq!(core.prefs().subtitle_position, 25);
    let prefs = core.set_prefs(&json!({"autoplayNext": false})).unwrap();
    assert!(!prefs.autoplay_next);
    assert_eq!(prefs.subtitle_position, 25);
    core.library()
        .set_setting("p", "subtitlePosition", "2", &core.hlc())
        .unwrap();
    assert_eq!(core.prefs().subtitle_position, 5, "clamped from below too");
}

/// Plans/dual-subtitles.md 3.1: the second subtitle line's preferences.
/// A profile written before them reads the defaults (no second line,
/// stacked, always shown); null clears the line; a layout this version
/// does not know is refused.
#[tokio::test]
async fn the_second_subtitle_line_is_a_preference() {
    let core = Core::temporary("p").unwrap();
    // An older profile row: only the fields it knew.
    core.set_prefs(&json!({"subtitleSize": "large"})).unwrap();
    let prefs = core.prefs();
    assert_eq!(prefs.second_subtitle, None);
    assert_eq!(prefs.subtitle_layout, SubtitleLayout::Stacked);
    assert!(!prefs.second_on_pause);

    let prefs = core
        .set_prefs(
            &json!({"secondSubtitle": "audio", "subtitleLayout": "oneBox", "secondOnPause": true}),
        )
        .unwrap();
    assert_eq!(prefs.second_subtitle.as_deref(), Some("audio"));
    assert_eq!(prefs.subtitle_layout, SubtitleLayout::OneBox);
    assert!(prefs.second_on_pause);
    assert_eq!(core.prefs(), prefs, "stored and read back");

    let prefs = core.set_prefs(&json!({"secondSubtitle": null})).unwrap();
    assert_eq!(prefs.second_subtitle, None, "null clears the line");
    assert_eq!(core.prefs().second_subtitle, None);
    assert!(
        core.set_prefs(&json!({"subtitleLayout": "sideBySide"}))
            .is_err()
    );
    assert_eq!(core.prefs().subtitle_layout, SubtitleLayout::OneBox);
}

#[tokio::test]
async fn nested_fields_are_separate_registers_and_bad_leaves_write_nothing() {
    let core = Core::temporary("p").unwrap();
    core.set_prefs(&json!({"streams": {"quality": "balanced", "maxHeight": 720}}))
        .unwrap();
    let keys: Vec<String> = core
        .library()
        .settings("p")
        .unwrap()
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    assert!(keys.contains(&"streams.quality".to_string()), "{keys:?}");
    assert!(keys.contains(&"streams.maxHeight".to_string()), "{keys:?}");

    let before = core.prefs();
    assert!(
        core.set_prefs(&json!({"streams": {"quality": "best", "bogus": 1}}))
            .is_err()
    );
    assert_eq!(core.prefs(), before, "nothing of the bad patch was stored");

    // A value from a newer app version this one cannot read is skipped alone.
    core.library()
        .set_setting("p", "streams.quality", "\"ultra\"", &core.hlc())
        .unwrap();
    let prefs = core.prefs();
    assert_eq!(prefs.streams.max_height, Some(720));
}

/// Plans/2026-12-18-subtitle-menu-versions-panel.md 2.1: the subtitle look
/// is a preference, the Netflix-like one by default; one this version does
/// not know is refused.
#[tokio::test]
async fn the_subtitle_look_is_a_preference() {
    let core = Core::temporary("p").unwrap();
    assert_eq!(core.prefs().subtitle_look, SubtitleLook::Standard);
    let prefs = core.set_prefs(&json!({"subtitleLook": "softBox"})).unwrap();
    assert_eq!(prefs.subtitle_look, SubtitleLook::SoftBox);
    assert_eq!(core.prefs(), prefs, "stored and read back");
    assert!(core.set_prefs(&json!({"subtitleLook": "neon"})).is_err());
    assert_eq!(core.prefs().subtitle_look, SubtitleLook::SoftBox);
}

/// 2.1.2: a Background the viewer picked in the Style row reads as a look
/// until a look is set: Box the classic one, Outline the clean edge, Shadow
/// the default; a stored look wins.
#[tokio::test]
async fn an_earlier_background_reads_as_a_look() {
    for (background, look) in [
        ("box", SubtitleLook::Classic),
        ("outline", SubtitleLook::CleanEdge),
        ("shadow", SubtitleLook::Standard),
    ] {
        let core = Core::temporary("p").unwrap();
        core.library()
            .set_setting(
                "p",
                "subtitleBackground",
                &format!("\"{background}\""),
                &core.hlc(),
            )
            .unwrap();
        assert_eq!(core.prefs().subtitle_look, look, "{background}");
        let prefs = core.set_prefs(&json!({"subtitleLook": "bars"})).unwrap();
        assert_eq!(
            prefs.subtitle_look,
            SubtitleLook::Bars,
            "a stored look wins"
        );
    }
    // The mapping is read, never stored: no look row until one is set.
    let core = Core::temporary("q").unwrap();
    core.set_prefs(&json!({"subtitleBackground": "box"}))
        .unwrap();
    assert_eq!(core.prefs().subtitle_look, SubtitleLook::Classic);
    let stored = core.library().settings("q").unwrap();
    assert!(!stored.iter().any(|(key, _)| key == "subtitleLook"));
}

/// 2.4.2: the size filter's cap, as Settings reads it: the File size when
/// Settings chose it, else 10 GB whatever is stored (first run, an older
/// app), none at a chosen Any size; written, it stores nothing.
#[tokio::test]
async fn the_size_filters_cap_follows_a_size_chosen_in_settings() {
    let core = Core::temporary("p").unwrap();
    let cap = |core: &Core| core.prefs().streams.hide_over_bytes;
    assert_eq!(cap(&core), Some(10 << 30), "the default");
    assert!(core.prefs().streams.hide_larger, "on by default");
    // First run's Start fast writes the size alone.
    core.set_prefs(&json!({"streams": {"sizeLimitBytes": 5u64 << 30}}))
        .unwrap();
    assert_eq!(cap(&core), Some(10 << 30), "not chosen in Settings");
    let prefs = core
        .set_prefs(&json!({"streams": {"sizeLimitBytes": 5u64 << 30, "sizeChosen": true}}))
        .unwrap();
    assert_eq!(
        prefs.streams.hide_over_bytes,
        Some(5 << 30),
        "the answer says it"
    );
    assert_eq!(cap(&core), Some(5 << 30));
    // The switch never moves the cap Settings names: off, it still says
    // the cap it would hide over.
    core.set_prefs(&json!({"streams": {"hideLarger": false}}))
        .unwrap();
    assert_eq!(cap(&core), Some(5 << 30));
    core.set_prefs(&json!({"streams": {"hideOverBytes": 1}}))
        .unwrap();
    assert_eq!(cap(&core), Some(5 << 30), "a write of the cap is ignored");
    core.set_prefs(&json!({"streams": {"sizeLimitBytes": null, "sizeChosen": true}}))
        .unwrap();
    assert_eq!(cap(&core), None, "Any size hides nothing");
    let stored = core.library().settings("p").unwrap();
    assert!(!stored.iter().any(|(key, _)| key == "streams.hideOverBytes"));
}
