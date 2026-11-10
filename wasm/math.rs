//! nostd float math — core has no sqrt/floor/ceil/trunc/round_ties_even (they
//! live in std/libm). Bit-level impls, IEEE-correct incl. NaN/inf/-0.0; sqrt
//! uses the hardware instruction (all 3 targets have one). Host unit tests
//! compare every function against std over edge cases + random bit patterns.

macro_rules! float_math {
    ($pfx:ident, $f:ty, $u:ty, $EXP_BITS:expr, $MANT_BITS:expr) => {
        pub fn $pfx(x: $f) -> $f {
            #[allow(unused_mut)]
            let mut x = x;
            let bits = x.to_bits();
            let bias = (1 << ($EXP_BITS - 1)) - 1;
            let exp = ((bits >> $MANT_BITS) & ((1 << $EXP_BITS) - 1) as $u) as i32 - bias;
            if exp < 0 {
                // |x| < 1: trunc is +/-0.0 (sign preserved, incl. -0.0 input)
                return if x.is_sign_negative() { -0.0 } else { 0.0 };
            }
            if exp as u32 >= $MANT_BITS {
                return x; // already an integer
            }
            let mask = !0 as $u << ($MANT_BITS - exp as u32);
            x = <$f>::from_bits(bits & mask);
            x
        }
    };
}

macro_rules! float_rounding {
    ($trunc:ident, $floor:ident, $ceil:ident, $nearest:ident, $f:ty) => {
        pub fn $floor(x: $f) -> $f {
            if !x.is_finite() {
                return x;
            }
            let t = $trunc(x);
            if x < t {
                t - 1.0
            } else {
                t
            }
        }
        pub fn $ceil(x: $f) -> $f {
            if !x.is_finite() {
                return x;
            }
            let t = $trunc(x);
            if x > t {
                t + 1.0
            } else {
                t
            }
        }
        pub fn $nearest(x: $f) -> $f {
            if !x.is_finite() {
                return x;
            }
            let t = $trunc(x);
            let d = (x - t).abs();
            if d < 0.5 {
                return t;
            }
            if d > 0.5 {
                return if x > 0.0 { t + 1.0 } else { t - 1.0 };
            }
            // tie: to even (|t| < 2^MANT here, so the i64 cast is exact)
            let ti = t as i64;
            if ti % 2 == 0 {
                t
            } else if x > 0.0 {
                t + 1.0
            } else {
                t - 1.0
            }
        }
    };
}

float_math!(trunc_bits_f32, f32, u32, 8, 23);
float_math!(trunc_bits_f64, f64, u64, 11, 52);

/// trunc toward zero.
pub fn f32_trunc(x: f32) -> f32 {
    trunc_bits_f32(x)
}
/// trunc toward zero.
pub fn f64_trunc(x: f64) -> f64 {
    trunc_bits_f64(x)
}

float_rounding!(trunc_bits_f32, f32_floor, f32_ceil, f32_nearest, f32);
float_rounding!(trunc_bits_f64, f64_floor, f64_ceil, f64_nearest, f64);

/// IEEE square root via the hardware instruction; sqrt(-0.0) = -0.0 and
/// sqrt(negative) = NaN come free with the ISA.
pub fn f32_sqrt(x: f32) -> f32 {
    #[cfg(target_arch = "aarch64")]
    unsafe {
        let mut r = x;
        core::arch::asm!("fsqrt {0:s}, {0:s}", inout(vreg) r, options(nostack));
        r
    }
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let mut r = x;
        core::arch::asm!("sqrtss {0}, {0}", inout(xmm_reg) r, options(nostack));
        r
    }
    #[cfg(target_arch = "riscv64")]
    unsafe {
        let mut r = x;
        core::arch::asm!("fsqrt.s {0}, {0}", inout(freg) r, options(nostack));
        r
    }
}

/// IEEE square root via the hardware instruction.
pub fn f64_sqrt(x: f64) -> f64 {
    #[cfg(target_arch = "aarch64")]
    unsafe {
        let mut r = x;
        core::arch::asm!("fsqrt {0:d}, {0:d}", inout(vreg) r, options(nostack));
        r
    }
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let mut r = x;
        core::arch::asm!("sqrtsd {0}, {0}", inout(xmm_reg) r, options(nostack));
        r
    }
    #[cfg(target_arch = "riscv64")]
    unsafe {
        let mut r = x;
        core::arch::asm!("fsqrt.d {0}, {0}", inout(freg) r, options(nostack));
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_f64(x: f64) {
        let pairs: [(f64, f64); 5] = [
            (f64_trunc(x), x.trunc()),
            (f64_floor(x), x.floor()),
            (f64_ceil(x), x.ceil()),
            (f64_nearest(x), x.round_ties_even()),
            (f64_sqrt(x), x.sqrt()),
        ];
        for (a, b) in pairs {
            if x.is_nan() {
                assert!(a.is_nan(), "x={x:e}");
            } else {
                assert_eq!(a.to_bits(), b.to_bits(), "x={x:e}");
            }
        }
    }

    fn check_f32(x: f32) {
        let pairs: [(f32, f32); 5] = [
            (f32_trunc(x), x.trunc()),
            (f32_floor(x), x.floor()),
            (f32_ceil(x), x.ceil()),
            (f32_nearest(x), x.round_ties_even()),
            (f32_sqrt(x), x.sqrt()),
        ];
        for (a, b) in pairs {
            if x.is_nan() {
                assert!(a.is_nan(), "x={x:e}");
            } else {
                assert_eq!(a.to_bits(), b.to_bits(), "x={x:e}");
            }
        }
    }

    #[test]
    fn edge_cases_match_std() {
        let f64s = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.5,
            -0.5,
            2.5,
            -2.5,
            3.5,
            -3.5,
            0.49999999999999994,
            -0.49999999999999994,
            4503599627370495.5,
            4503599627370496.0,
            1e300,
            -1e300,
            5e-324,
            -5e-324,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            -1.0 / 3.0,
        ];
        for x in f64s {
            check_f64(x);
        }
        let f32s = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.5,
            -0.5,
            2.5,
            -2.5,
            16777215.0,
            16777216.0,
            1e38,
            -1e38,
            1e-45,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ];
        for x in f32s {
            check_f32(x);
        }
    }

    #[test]
    fn random_bits_match_std() {
        let mut s = 0x9E3779B97F4A7C15u64;
        for _ in 0..200_000 {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            check_f64(f64::from_bits(s));
            check_f32(f32::from_bits(s as u32));
        }
    }
}
