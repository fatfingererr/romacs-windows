use crate::{
    CursorAnimStyle, EffectOperation, EffectValue, TransitionEasing, TransitionEffect, VisualConfig,
};
use std::time::Duration;

#[test]
fn effect_updates_reject_unknown_properties_and_wrong_types() {
    let config = VisualConfig::default();

    let unknown = config
        .apply_effects(&[EffectOperation::set(
            "cursor-motion",
            [("sped", EffectValue::Number(12.0))],
        )])
        .unwrap_err();
    assert_eq!(
        unknown.to_string(),
        "effect `cursor-motion` has no property `sped`"
    );

    let wrong_type = config
        .apply_effects(&[EffectOperation::set(
            "cursor-motion",
            [("speed", EffectValue::Symbol("fast".to_owned()))],
        )])
        .unwrap_err();
    assert_eq!(
        wrong_type.to_string(),
        "effect `cursor-motion` property `speed` expects a number"
    );
}

#[test]
fn operations_are_atomic() {
    let config = VisualConfig::default();
    let error = config
        .apply_effects(&[
            EffectOperation::set("cursor-motion", [("enabled", EffectValue::Bool(false))]),
            EffectOperation::set("missing-effect", [("enabled", EffectValue::Bool(true))]),
        ])
        .unwrap_err();
    assert_eq!(error.to_string(), "unknown effect `missing-effect`");
    assert_eq!(config, VisualConfig::default());
}

#[test]
fn one_registry_configures_motion_and_window_transitions() {
    let configured = VisualConfig::default()
        .apply_effects(&[
            EffectOperation::set(
                "cursor-motion",
                [
                    ("enabled", EffectValue::Bool(true)),
                    ("speed", EffectValue::Number(18.0)),
                    ("style", EffectValue::Symbol("ease-in-out-cubic".to_owned())),
                    ("duration", EffectValue::Number(0.2)),
                ],
            ),
            EffectOperation::set(
                "scroll-transition",
                [
                    ("effect", EffectValue::Symbol("page-curl".to_owned())),
                    ("easing", EffectValue::Symbol("spring".to_owned())),
                ],
            ),
        ])
        .unwrap();

    assert_eq!(configured.cursor_motion.speed, 18.0);
    assert_eq!(
        configured.cursor_motion.style,
        CursorAnimStyle::EaseInOutCubic
    );
    assert_eq!(
        configured.cursor_motion.duration,
        Duration::from_millis(200)
    );
    assert_eq!(
        configured.scroll_transition.effect,
        TransitionEffect::PageCurl
    );
    assert_eq!(
        configured.scroll_transition.easing,
        TransitionEasing::Spring
    );
    assert!(
        configured
            .effect_names()
            .contains(&"cursor-motion".to_owned())
    );
}

#[test]
fn buffer_transition_is_the_canonical_transition_configuration() {
    let defaults = VisualConfig::default();
    assert!(
        defaults
            .effect_names()
            .contains(&"buffer-transition".to_owned())
    );

    let configured = defaults
        .apply_effects(&[EffectOperation::set(
            "buffer-transition",
            [
                ("effect", EffectValue::Symbol("slide".to_owned())),
                ("axis", EffectValue::Symbol("vertical".to_owned())),
                ("direction", EffectValue::Symbol("backward".to_owned())),
            ],
        )])
        .expect("the semantic buffer-transition name is configurable");

    assert_eq!(configured.buffer_transition.effect, TransitionEffect::Slide);
    assert_eq!(
        configured.buffer_transition.axis,
        crate::TransitionAxisPreference::Vertical
    );
    assert_eq!(
        configured.buffer_transition.direction,
        crate::TransitionDirection::Backward
    );
}

#[test]
fn buffer_transition_defaults_to_slide() {
    assert_eq!(
        VisualConfig::default().buffer_transition.effect,
        TransitionEffect::Slide
    );
}

#[test]
fn registry_rejects_renderer_unsafe_numeric_ranges() {
    let config = VisualConfig::default();

    for (effect, property, value) in [
        ("cursor-look", "glow-reach", -1.0),
        ("cursor-motion", "speed", -1.0),
        ("cursor-motion", "duration", -0.1),
        ("cursor-look", "glow-opacity", 1.1),
        ("cursor-motion", "trail-size", 1.1),
    ] {
        let error = config
            .apply_effects(&[EffectOperation::set(
                effect,
                [(property, EffectValue::Number(value))],
            )])
            .unwrap_err();
        assert!(
            error.to_string().contains("expects"),
            "unexpected validation error for {effect}.{property}: {error}"
        );
    }
}

#[test]
fn every_effect_in_the_registry_can_report_its_values() {
    // The registry is pure serde reflection over `VisualConfig`, and a property
    // that serializes to an object (anything but the `Duration` special case)
    // makes `effect_values` fail for the *whole* effect — which takes
    // `romacs-effect-get` down for it and `romacs-effects-apply`, which walks
    // every effect, down entirely. That failure is invisible from the Rust side
    // until someone asks from Lisp, so it is asserted here instead.
    let config = VisualConfig::default();
    for name in config.effect_names() {
        assert!(
            config.effect_values(&name).is_ok(),
            "effect `{name}` has a property the registry cannot represent; \
             give it scalar fields and convert internally, as `pane-motion` does"
        );
    }
}

#[test]
fn every_window_animation_slot_reaches_the_registry_as_scalars() {
    use crate::motion_spec::MotionSpec;

    let config = VisualConfig::default();
    for slot in [
        "window-open",
        "window-close",
        "window-resize",
        "window-movement",
    ] {
        // Sorted, not in declaration order: the registry walks a serde JSON
        // map, which orders its keys. Which properties exist is the contract;
        // the order they arrive in is not.
        let mut values: Vec<String> = config
            .effect_values(slot)
            .unwrap_or_else(|_| panic!("{slot} is a registry effect"))
            .into_iter()
            .map(|(property, _)| property)
            .collect();
        values.sort();
        assert_eq!(
            values,
            vec![
                "bezier-x1",
                "bezier-x2",
                "bezier-y1",
                "bezier-y2",
                "damping-ratio",
                "duration",
                "easing",
                "enabled",
                "kind",
                "stiffness"
            ],
            "{slot} carries every scalar whichever kind it is"
        );
    }

    let mut globals: Vec<String> = config
        .effect_values("window-animations")
        .expect("window-animations is a registry effect")
        .into_iter()
        .map(|(property, _)| property)
        .collect();
    globals.sort();
    assert_eq!(globals, vec!["off", "slowdown"]);

    // Every slot carries all six properties whichever `kind` it is, and that is
    // the registry's requirement rather than a modelling choice: a property key
    // is validated against the value already stored, so a shape holding only
    // the active variant's fields would make switching kind unreachable.
    let sprung = config
        .apply_effects(&[EffectOperation::set(
            "window-open",
            [
                ("kind", EffectValue::Symbol("spring".into())),
                ("stiffness", EffectValue::Number(1000.0)),
            ],
        )])
        .expect("an easing slot accepts spring properties");
    assert!(matches!(
        sprung.window_open.motion(sprung.window_animations),
        MotionSpec::Spring(_)
    ));
    // And the registry still answers about it. This is the case that would
    // break if a slot stored a `MotionSpec` directly: every variant but
    // `Instant` serializes to an object, which the registry cannot represent,
    // so `romacs-effect-get` would fail for the slot — and
    // `romacs-effects-apply`, which walks every effect, with it.
    assert!(sprung.effect_values("window-open").is_ok());
}

#[test]
fn the_master_switch_and_a_zero_duration_both_resolve_to_instant() {
    use crate::motion_spec::MotionSpec;

    let off = VisualConfig::default()
        .apply_effects(&[EffectOperation::set(
            "window-animations",
            [("off", EffectValue::Bool(true))],
        )])
        .expect("window-animations accepts its own properties");
    assert_eq!(
        off.window_resize.motion(off.window_animations),
        MotionSpec::Instant
    );

    let instant = VisualConfig::default()
        .apply_effects(&[EffectOperation::set(
            "window-open",
            [("duration", EffectValue::Number(0.0))],
        )])
        .expect("window-open accepts a zero duration");
    assert_eq!(
        instant.window_open.motion(instant.window_animations),
        MotionSpec::Instant
    );
}

#[test]
fn every_effect_publishes_a_schema_for_every_property_it_accepts() {
    // The schema is stated beside the struct, so it can fall out of step with
    // what the registry actually accepts, which is what this checks: for a
    // sample of effects, the published property names are exactly the ones
    // `effect_values` reports.
    let config = VisualConfig::default();
    for (effect, schema) in [
        (
            "window-resize",
            crate::window_animation::WindowAnimation::PROPERTIES,
        ),
        (
            "window-animations",
            crate::window_animation::WindowAnimationsConfig::PROPERTIES,
        ),
        (
            "cursor-motion",
            crate::visual_config::CursorMotionConfig::PROPERTIES,
        ),
        (
            "buffer-transition",
            crate::visual_config::BufferTransitionConfig::PROPERTIES,
        ),
        (
            "scroll-transition",
            crate::visual_config::ScrollTransitionConfig::PROPERTIES,
        ),
    ] {
        let mut published: Vec<String> = schema
            .iter()
            .map(|property| property.property.replace('_', "-"))
            .collect();
        published.sort();
        let mut accepted: Vec<String> = config
            .effect_values(effect)
            .unwrap_or_else(|_| panic!("{effect} is a registry effect"))
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        accepted.sort();
        assert_eq!(published, accepted, "schema drifted for {effect}");
    }
}

#[test]
fn number_property_kinds_match_the_rules_that_enforce_them() {
    use crate::effect_command::kind_for_number_property;
    use crate::effect_config::PropertyKind;

    // `kind_for_number_property` is what a widget is built from;
    // `value_for_target` is what actually checks an incoming value. They are
    // separate code because one is `const` and the other is not, so a widget
    // could promise a range the registry does not enforce — or worse, not
    // promise one it does, and refuse a user's value it never warned about.
    assert_eq!(
        kind_for_number_property("opacity"),
        PropertyKind::UnitInterval
    );
    assert_eq!(
        kind_for_number_property("glow_opacity"),
        PropertyKind::UnitInterval,
        "the rule is `contains`, not equality"
    );
    assert_eq!(kind_for_number_property("glow_reach"), PropertyKind::Number);

    // And the refinement is applied where a schema is read.
    let glow = crate::visual_config::CursorLookConfig::PROPERTIES
        .iter()
        .find(|property| property.property == "glow_opacity")
        .expect("cursor-look has a glow opacity");
    assert_eq!(glow.kind, PropertyKind::Number, "unrefined, from the type");
    assert_eq!(
        glow.refined().kind,
        PropertyKind::UnitInterval,
        "refined, from the name"
    );
}

#[test]
fn every_symbol_property_offers_names_the_registry_accepts() {
    use crate::effect_config::PropertyKind;

    // A symbol property's menu is built from `VariantNames`, and the registry
    // validates against serde's names. Those come from different attributes —
    // `strum(serialize_all)` and `serde(rename_all)` — so an enum can publish
    // `Easing` while the registry only accepts `easing`, and the user picks a
    // value from a menu that is then refused. `MotionKind` shipped exactly that
    // for one commit.
    //
    // Checked by round-tripping every published name through `apply_effects`,
    // which is the path a customization `:set` will take.
    let config = VisualConfig::default();
    for effect in config.effect_names() {
        let Some(schema) = crate::effect_config::schema_for(&effect) else {
            continue;
        };
        for property in schema {
            let PropertyKind::Symbol(allowed) = property.refined().kind else {
                continue;
            };
            let lisp_name = property.property.replace('_', "-");
            for name in allowed {
                assert!(
                    config
                        .apply_effects(&[EffectOperation::set(
                            effect.as_str(),
                            [(lisp_name.as_str(), EffectValue::Symbol((*name).into()))],
                        )])
                        .is_ok(),
                    "`{effect}` offers `{lisp_name} = {name}` but the registry refuses it"
                );
            }
        }
    }
}

#[test]
fn every_transition_easing_name_round_trips() {
    use crate::TransitionEasing;
    use strum::VariantNames;

    // The widget offers these names; the parser must accept every one, or a
    // user picks a value from a menu and the registry rejects it. `VARIANTS`
    // comes straight from the enum, so a new easing joins the menu without
    // anyone remembering to add it — and this proves the menu is parseable.
    for name in <TransitionEasing as VariantNames>::VARIANTS {
        let parsed = TransitionEasing::from_str(name);
        let back: &'static str = parsed.into();
        assert_eq!(
            back, *name,
            "`{name}` did not round-trip; the published list has drifted from the enum"
        );
    }
}

#[test]
fn every_effect_name_has_a_schema_covering_exactly_its_properties() {
    // The one guarantee that makes a hand-maintained lookup table safe. Every
    // effect the registry will answer about must publish a schema, and that
    // schema must name exactly the properties the registry accepts — no more,
    // no fewer. A customization widget is built from this, so a missing entry
    // is an effect nobody can configure and a stale one is a widget for a
    // property that does not exist.
    let config = VisualConfig::default();
    let mut missing = Vec::new();
    for effect in config.effect_names() {
        let Some(schema) = crate::effect_config::schema_for(&effect) else {
            missing.push(effect);
            continue;
        };
        let mut published: Vec<String> = schema
            .iter()
            .map(|property| property.property.replace('_', "-"))
            .collect();
        published.sort();
        let mut accepted: Vec<String> = config
            .effect_values(&effect)
            .expect("a named effect answers")
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        accepted.sort();
        assert_eq!(published, accepted, "schema drifted for `{effect}`");
    }
    assert!(
        missing.is_empty(),
        "these effects publish no schema, so nothing can build a widget for \
         them: {missing:?}"
    );
}
