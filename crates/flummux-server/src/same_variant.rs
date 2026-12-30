//! Turning a variant of one enum into the variant of another that has the
//! same name.

/// The variant of `$to` with the name `$value` has in `$from`, or `None` for
/// the one variant that has no counterpart.
///
/// The variants are listed, so leaving one out does not compile.
macro_rules! same_variant {
    ($value:expr, $from:ident => $to:ident, [$($name:ident),+], none: $none:ident) => {
        match $value {
            $from::$none => None,
            $($from::$name => Some($to::$name),)+
        }
    };
}

pub(crate) use same_variant;
