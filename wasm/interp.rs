//! The bytecode VM: a match-dispatch loop over an explicit value stack and
//! frame pools (never C-stack recursion — nothing >2 KiB on a kernel stack).
//! A trap kills the guest instance with a reason, never the host.

use core::fmt::Display;

/// Runtime trap reasons (spec trap conditions + resource limits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trap {
    Unreachable,
    OutOfBoundsMemory,
    OutOfBoundsTable,
    IndirectCallTypeMismatch,
    UndefinedElement,
    InvalidConversionToInteger,
    IntegerOverflow,
    IntegerDivideByZero,
    CallStackExhausted,
    OutOfFuel,
}

impl Display for Trap {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        use Trap::*;
        f.write_str(match self {
            Unreachable => "unreachable executed",
            OutOfBoundsMemory => "out of bounds memory access",
            OutOfBoundsTable => "out of bounds table access",
            IndirectCallTypeMismatch => "indirect call type mismatch",
            UndefinedElement => "undefined element",
            InvalidConversionToInteger => "invalid conversion to integer",
            IntegerOverflow => "integer overflow",
            IntegerDivideByZero => "integer divide by zero",
            CallStackExhausted => "call stack exhausted",
            OutOfFuel => "out of fuel",
        })
    }
}
