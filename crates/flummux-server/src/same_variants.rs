//! Turning a variant of one enum into the variant of another that has the
//! same name.

/// A function `$name` that maps each variant of `$from` to the variant of
/// `$to` with the same name, for the variants listed. One that returns an
/// `Option` first names the variant without a counterpart: `$none => None`.
macro_rules! same_variants {
    (
        $(#[$doc:meta])*
        fn $name:ident($from:ident => $to:ident) { $($variant:ident),+ $(,)? }
    ) => {
        $(#[$doc])*
        fn $name(value: $from) -> $to {
            match value {
                $($from::$variant => $to::$variant,)+
            }
        }
    };
    (
        $(#[$doc:meta])*
        fn $name:ident($from:ident => Option<$to:ident>) {
            $none:ident => None, $($variant:ident),+ $(,)?
        }
    ) => {
        $(#[$doc])*
        fn $name(value: $from) -> Option<$to> {
            match value {
                $from::$none => None,
                $($from::$variant => Some($to::$variant),)+
            }
        }
    };
}
pub(crate) use same_variants;
