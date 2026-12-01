//! The schema of the renderer's behavioural slots: what each property of
//! cursor motion, cursor look, transitions and window and child-frame
//! animation is, published to Lisp by `romacs-effect-schema`.

/// What one effect property is, in enough detail to build a typed
/// customization widget for it.
///
/// The registry *validates* all of this when a value arrives
/// (`number_for_target`); this states it ahead of time, so Lisp learns more
/// about a property than the shape of its current value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyKind {
    Boolean,
    /// A whole number. Fractions are refused by the registry, not rounded.
    Integer,
    Number,
    /// A number the registry refuses outside `0.0..=1.0`.
    UnitInterval,
    /// A duration, carried to Lisp as seconds.
    Seconds,
    /// One of a fixed set of symbols.
    Symbol(&'static [&'static str]),
}

/// The kind a property has by virtue of its Rust type.
///
/// A trait rather than a match inside the macro, so adding a property type
/// fails to compile until its kind is stated rather than silently degrading to
/// something vague.
pub(crate) trait EffectProperty {
    const KIND: PropertyKind;
}

impl EffectProperty for bool {
    const KIND: PropertyKind = PropertyKind::Boolean;
}
impl EffectProperty for f32 {
    const KIND: PropertyKind = PropertyKind::Number;
}
impl EffectProperty for u32 {
    const KIND: PropertyKind = PropertyKind::Integer;
}
impl EffectProperty for std::time::Duration {
    const KIND: PropertyKind = PropertyKind::Seconds;
}
/// The legal names of a symbol-valued property, straight from the enum.
///
/// `strum::VariantNames` rather than a hand-written list: a new variant then
/// appears in the widget automatically instead of being silently missing from
/// a menu the user picks from.
macro_rules! symbol_property {
    ($ty:ty) => {
        impl EffectProperty for $ty {
            const KIND: PropertyKind = PropertyKind::Symbol(<$ty as strum::VariantNames>::VARIANTS);
        }
    };
}

symbol_property!(crate::TransitionEasing);
symbol_property!(crate::TransitionEffect);
symbol_property!(crate::TransitionAxisPreference);
symbol_property!(crate::TransitionDirection);
symbol_property!(crate::CursorAnimStyle);
symbol_property!(crate::CursorLookStyle);
symbol_property!(crate::window_animation::MotionKind);

/// One property, as a customization widget would need it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropertySchema {
    /// The name Lisp sees, kebab-cased.
    pub property: &'static str,
    pub kind: PropertyKind,
}

impl PropertySchema {
    /// Refine a type-derived kind with what the registry knows by name.
    ///
    /// `glow_opacity: f32` is not merely a number: `number_for_target` refuses
    /// it outside the unit interval, and a widget should say so. The name rules live in
    /// `effect_command.rs` because that is where they are enforced; this is the
    /// one place they are *published*, and the test beside it pins the two
    /// together.
    #[must_use]
    pub const fn refined(self) -> Self {
        let kind = match self.kind {
            PropertyKind::Number => crate::effect_command::kind_for_number_property(self.property),
            other => other,
        };
        Self { kind, ..self }
    }
}

/// A `PROPERTIES` table for a behavioural slot's config struct, stated from
/// the same field-and-type pairs as the struct.
#[macro_export]
macro_rules! effect_schema {
    ($name:ty { $($field:ident : $ty:ty),* $(,)? }) => {
        impl $name {
            pub const PROPERTIES: &'static [$crate::effect_config::PropertySchema] = &[
                $($crate::effect_config::PropertySchema {
                    property: stringify!($field),
                    kind: <$ty as $crate::effect_config::EffectProperty>::KIND,
                }),*
            ];
        }
    };
}

#[cfg(test)]
mod tests;

/// Look an effect's schema up by the name Lisp uses.
#[must_use]
pub fn schema_for(effect: &str) -> Option<&'static [PropertySchema]> {
    match effect.replace('-', "_").as_str() {
        "cursor_motion" => Some(crate::visual_config::CursorMotionConfig::PROPERTIES),
        "cursor_look" => Some(crate::visual_config::CursorLookConfig::PROPERTIES),
        "motion" => Some(crate::visual_config::MotionConfig::PROPERTIES),
        "buffer_transition" => Some(crate::visual_config::BufferTransitionConfig::PROPERTIES),
        "scroll_transition" => Some(crate::visual_config::ScrollTransitionConfig::PROPERTIES),
        "window_animations" => Some(crate::window_animation::WindowAnimationsConfig::PROPERTIES),
        "window_open" | "window_close" | "window_resize" | "window_movement" => {
            Some(crate::window_animation::WindowAnimation::PROPERTIES)
        }
        "child_frame_animations" => {
            Some(crate::child_frame_animation::ChildFrameAnimationsConfig::PROPERTIES)
        }
        "child_frame_open" | "child_frame_close" | "child_frame_movement"
        | "child_frame_resize" | "child_frame_selection" => {
            Some(crate::child_frame_animation::ChildFrameAnimation::PROPERTIES)
        }
        _ => None,
    }
}
