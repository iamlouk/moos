/* kernel/c-shim/libm.cc — the libm subset of the shared C shim, built in
 * the quickjs leg only (deps/quickjs links against a hosted libm; the kernel
 * has none; x86_64 has no leg at all: -msoft-float there).
 *
 * Instruction-backed ops (sqrt/fabs/copysign — single FP insns on
 * rv64/arm64 once -fno-math-errno is on) use __builtin_*; the rest are
 * fdlibm-style algorithms written out below. Accuracy is ~1 ulp for the
 * transcendental cores, which is all JS Math.* needs.
 */
#include <stdint.h>

namespace {

union du {
  double d;
  uint64_t u;
};

inline uint64_t bits(double x) {
  du v;
  v.d = x;
  return v.u;
}
inline double frombits(uint64_t u) {
  du v;
  v.u = u;
  return v.d;
}

constexpr double kInf = __builtin_huge_val();
constexpr double kNaN = __builtin_nan("");
constexpr double kLn2Hi = 6.93147180369123816490e-01;  /* 0x3FE62E42FEE00000 */
constexpr double kLn2Lo = 1.90821492927058770002e-10;  /* 0x3DEA39EF35793C76 */
constexpr double kInvLn2 = 1.44269504088896338700e+00; /* 0x3FF71547652B82FE */
constexpr double kInvLn10 = 4.34294481903251827651e-01;
constexpr double kPi = 3.14159265358979323846;
constexpr double kHalfPi = 1.57079632679489661923;
constexpr double kTwoOverPi = 6.36619772367581382433e-01;
constexpr double kHalfPi1 = 1.57079632673412561417e+00; /* 0x3FF921FB54400000 */
constexpr double kHalfPi1t =
    6.07710050650619224932e-11; /* 0x3DD0B4611A626331 */

double d_fabs(double x) { return __builtin_fabs(x); }

/* toward-zero truncation; exact for |x| < 2^63, identity beyond */
double d_trunc(double x) {
  if (!(d_fabs(x) < 0x1p63)) /* nan/inf/|x|>=2^63 */
    return x;
  return (double)(int64_t)x;
}

double d_floor(double x) {
  double t = d_trunc(x);
  if (x < 0 && t != x)
    t -= 1.0;
  return t;
}

double d_ceil(double x) {
  double t = d_trunc(x);
  if (x > 0 && t != x)
    t += 1.0;
  return t;
}

/* round half to even (current FP rounding mode) */
double d_rint(double x) {
  double t = d_trunc(x);
  double d = d_fabs(x - t);
  if (d > 0.5 || (d == 0.5 && ((int64_t)t & 1)))
    t += x >= 0 ? 1.0 : -1.0;
  return t;
}

} /* namespace */

extern "C" {

int isnan(double x) { return x != x; }
int isinf(double x) {
  return (bits(x) & 0x7fffffffffffffffull) == 0x7ff0000000000000ull;
}
int isfinite(double x) {
  return (bits(x) & 0x7ff0000000000000ull) != 0x7ff0000000000000ull;
}
int signbit(double x) { return (int)(bits(x) >> 63); }

double fabs(double x) { return d_fabs(x); }
double copysign(double x, double y) { return __builtin_copysign(x, y); }
double sqrt(double x) { return __builtin_sqrt(x); }

double trunc(double x) { return d_trunc(x); }
double floor(double x) { return d_floor(x); }
double ceil(double x) { return d_ceil(x); }
/* round half away from zero */
double round(double x) {
  double t = d_trunc(x);
  if (d_fabs(x - t) >= 0.5)
    t += x >= 0 ? 1.0 : -1.0;
  return t;
}
long lrint(double x) { return (long)d_rint(x); }
long long llrint(double x) { return (long long)d_rint(x); }

double modf(double x, double *iptr) {
  double t = d_trunc(x);
  *iptr = t;
  return x - t;
}

double scalbn(double x, int n) {
  uint64_t ax = bits(x) & 0x7fffffffffffffffull;
  if (ax >= 0x7ff0000000000000ull || ax == 0)
    return x; /* inf/nan/zero */
  int e = (int)(ax >> 52);
  uint64_t mant = bits(x) & 0xfffffffffffffull;
  if (e == 0) { /* subnormal: normalize first */
    x *= 0x1p64;
    e = (int)((bits(x) & 0x7ff0000000000000ull) >> 52) - 64;
    mant = bits(x) & 0xfffffffffffffull;
  }
  e += n;
  uint64_t sign = bits(x) & 0x8000000000000000ull;
  if (e >= 0x7ff)
    return frombits(sign | 0x7ff0000000000000ull); /* overflow -> inf */
  if (e > 0)
    return frombits(sign | mant | ((uint64_t)e << 52));
  if (e < -53)
    return frombits(sign); /* underflow -> signed zero */
  /* subnormal result: shift the 53-bit mantissa (implicit bit set) right */
  uint64_t m = mant | 0x10000000000000ull;
  int sh = 1 - e;
  uint64_t rem = m & ((1ull << sh) - 1);
  m >>= sh;
  uint64_t half = 1ull << (sh - 1);
  if (rem > half || (rem == half && (m & 1)))
    m++; /* round half to even */
  return frombits(sign | m);
}

double ldexp(double x, int n) { return scalbn(x, n); }

double frexp(double x, int *e) {
  uint64_t ax = bits(x) & 0x7fffffffffffffffull;
  if (ax >= 0x7ff0000000000000ull || ax == 0) {
    *e = 0;
    return x;
  }
  int ex = (int)(ax >> 52);
  if (ex == 0) {
    x *= 0x1p64;
    ex = (int)((bits(x) & 0x7ff0000000000000ull) >> 52) - 64;
  }
  *e = ex - 1022;
  return frombits((bits(x) & 0x800fffffffffffffull) | 0x3fe0000000000000ull);
}

/* exact: x = X*2^(ex-1075), y = Y*2^(ey-1075) with 53-bit X,Y; the
 * remainder is (X<<n) mod Y computed in 128-bit, n = ex-ey */
double fmod(double x, double y) {
  uint64_t ax = bits(x) & 0x7fffffffffffffffull;
  uint64_t ay = bits(y) & 0x7fffffffffffffffull;
  if (ay == 0 || ax >= 0x7ff0000000000000ull || ay >= 0x7ff0000000000000ull)
    return (x * y) / (x * y); /* nan */
  if (ax < ay)
    return x;
  int ex = (int)(ax >> 52), ey = (int)(ay >> 52);
  if (ex == 0) {
    x *= 0x1p64;
    ax = bits(x) & 0x7fffffffffffffffull;
    ex = (int)(ax >> 52) - 64;
  }
  if (ey == 0) {
    y *= 0x1p64;
    ay = bits(y) & 0x7fffffffffffffffull;
    ey = (int)(ay >> 52) - 64;
  }
  unsigned __int128 X = (ax & 0xfffffffffffffull) | 0x10000000000000ull;
  unsigned __int128 Y = (ay & 0xfffffffffffffull) | 0x10000000000000ull;
  int n = ex - ey;
  while (n > 74) { /* keep X<<74 inside 128 bits */
    X = (X << 74) % Y;
    n -= 74;
  }
  unsigned __int128 r = (X << n) % Y;
  if (r == 0)
    return copysign(0.0, x);
  return scalbn((double)(uint64_t)r, ey - 1075);
}

double exp(double x) {
  if (x != x)
    return x;
  if (x > 709.782712893384)
    return kInf;
  if (x < -745.133219101941)
    return 0.0;
  int k = (int)d_rint(x * kInvLn2);
  double r = x - k * kLn2Hi - k * kLn2Lo; /* |r| <= ln2/2 */
  /* exp(r) = sum r^i/i!, Horner to i=13 (|r|^14/14! ~ 1e-16) */
  double p = 1.0 / 6227020800.0; /* 1/13! */
  p = 1.0 / 479001600.0 + r * p; /* 1/12! */
  p = 1.0 / 39916800.0 + r * p;  /* 1/11! */
  p = 1.0 / 3628800.0 + r * p;   /* 1/10! */
  p = 1.0 / 362880.0 + r * p;    /* 1/9! */
  p = 1.0 / 40320.0 + r * p;     /* 1/8! */
  p = 1.0 / 5040.0 + r * p;
  p = 1.0 / 720.0 + r * p;
  p = 1.0 / 120.0 + r * p;
  p = 1.0 / 24.0 + r * p;
  p = 1.0 / 6.0 + r * p;
  p = 0.5 + r * p;
  p = 1.0 + r * p;
  return scalbn(1.0 + r * p, k);
}

double log(double x) {
  if (x != x)
    return x;
  if (x < 0)
    return kNaN;
  if (x == 0)
    return -kInf;
  int k;
  double f = frexp(x, &k);
  if (f < 0.70710678118654752440) { /* sqrt(1/2) */
    f *= 2;
    k--;
  }
  /* f in [sqrt(2)/2, sqrt(2)); log(f) = 2s*(1 + s^2/3 + s^4/5 + ...) */
  double s = (f - 1) / (f + 1);
  double s2 = s * s;
  double p = 1.0 / 21.0;
  p = 1.0 / 19.0 + s2 * p;
  p = 1.0 / 17.0 + s2 * p;
  p = 1.0 / 15.0 + s2 * p;
  p = 1.0 / 13.0 + s2 * p;
  p = 1.0 / 11.0 + s2 * p;
  p = 1.0 / 9.0 + s2 * p;
  p = 1.0 / 7.0 + s2 * p;
  p = 1.0 / 5.0 + s2 * p;
  p = 1.0 / 3.0 + s2 * p;
  p = 1.0 + s2 * p;
  return k * kLn2Hi + 2 * s * p + k * kLn2Lo;
}

double log2(double x) {
  if (x <= 0)
    return log(x);
  int k;
  double f = frexp(x, &k);
  if (f < 0.70710678118654752440) {
    f *= 2;
    k--;
  }
  double s = (f - 1) / (f + 1);
  double s2 = s * s;
  double p = 1.0 / 21.0;
  p = 1.0 / 19.0 + s2 * p;
  p = 1.0 / 17.0 + s2 * p;
  p = 1.0 / 15.0 + s2 * p;
  p = 1.0 / 13.0 + s2 * p;
  p = 1.0 / 11.0 + s2 * p;
  p = 1.0 / 9.0 + s2 * p;
  p = 1.0 / 7.0 + s2 * p;
  p = 1.0 / 5.0 + s2 * p;
  p = 1.0 / 3.0 + s2 * p;
  p = 1.0 + s2 * p;
  return k + 2 * s * p * kInvLn2;
}

double log10(double x) { return log(x) * kInvLn10; }

double log1p(double x) {
  if (x != x)
    return x;
  if (x == -1)
    return -kInf;
  if (x < -1)
    return kNaN;
  if (d_fabs(x) > 0.5)
    return log(1 + x);
  /* log1p(x) = 2*(s + s^3/3 + s^5/5 + ...), s = x/(2+x), |s| <= 1/9 */
  double s = x / (2 + x);
  double s2 = s * s;
  double p = 1.0 / 15.0;
  p = 1.0 / 13.0 + s2 * p;
  p = 1.0 / 11.0 + s2 * p;
  p = 1.0 / 9.0 + s2 * p;
  p = 1.0 / 7.0 + s2 * p;
  p = 1.0 / 5.0 + s2 * p;
  p = 1.0 / 3.0 + s2 * p;
  p = 1.0 + s2 * p;
  return 2 * s * p;
}

double expm1(double x) {
  if (x != x)
    return x;
  if (d_fabs(x) < 0.25) {
    /* expm1 = x + x^2/2 + ... + x^13/13! */
    double p = 1.0 / 6227020800.0;
    p = 1.0 / 479001600.0 + x * p;
    p = 1.0 / 39916800.0 + x * p;
    p = 1.0 / 3628800.0 + x * p;
    p = 1.0 / 362880.0 + x * p;
    p = 1.0 / 40320.0 + x * p;
    p = 1.0 / 5040.0 + x * p;
    p = 1.0 / 720.0 + x * p;
    p = 1.0 / 120.0 + x * p;
    p = 1.0 / 24.0 + x * p;
    p = 1.0 / 6.0 + x * p;
    p = 0.5 + x * p;
    return x + x * x * p;
  }
  if (x > 709.782712893384)
    return kInf;
  if (x < -709.782712893384)
    return -1.0;
  return exp(x) - 1.0;
}

/* sin/cos of the reduced argument r (|r| <= pi/4), Taylor to r^15/r^16 */
static void sincos_small(double r, double *so, double *co) {
  double r2 = r * r;
  double s = -1.0 / 1307674368000.0; /* -1/15! */
  s = 1.0 / 6227020800.0 + r2 * s;
  s = -1.0 / 39916800.0 + r2 * s;
  s = 1.0 / 362880.0 + r2 * s;
  s = -1.0 / 5040.0 + r2 * s;
  s = 1.0 / 120.0 + r2 * s;
  s = -1.0 / 6.0 + r2 * s;
  *so = r + r * r2 * s;
  double c = 1.0 / 20922789888000.0; /* 1/16! */
  c = -1.0 / 87178291200.0 + r2 * c; /* -1/14! */
  c = 1.0 / 479001600.0 + r2 * c;    /* 1/12! */
  c = -1.0 / 3628800.0 + r2 * c;     /* -1/10! */
  c = 1.0 / 40320.0 + r2 * c;        /* 1/8! */
  c = -1.0 / 720.0 + r2 * c;
  c = 1.0 / 24.0 + r2 * c;
  c = -0.5 + r2 * c;
  *co = 1.0 + r2 * c;
}

static void sincos(double x, double *so, double *co) {
  if (!isfinite(x)) {
    *so = *co = kNaN;
    return;
  }
  double y = d_fabs(x);
  if (y > 2 * kPi)
    y = fmod(y, 2 * kPi); /* loses precision for huge args: fine for JS */
  int j = (int)d_rint(y * kTwoOverPi);
  double r = y - j * kHalfPi1 - j * kHalfPi1t;
  double s, c;
  sincos_small(r, &s, &c);
  switch (j & 3) {
  case 0:
    *so = s;
    *co = c;
    break;
  case 1:
    *so = c;
    *co = -s;
    break;
  case 2:
    *so = -s;
    *co = -c;
    break;
  default:
    *so = -c;
    *co = s;
    break;
  }
  if (x < 0)
    *so = -*so;
}

double sin(double x) {
  double s, c;
  sincos(x, &s, &c);
  return s;
}
double cos(double x) {
  double s, c;
  sincos(x, &s, &c);
  return c;
}
double tan(double x) {
  double s, c;
  sincos(x, &s, &c);
  return s / c;
}

double atan(double x) {
  if (x != x)
    return x;
  int neg = x < 0;
  double ax = d_fabs(x);
  int inv = 0;
  if (ax > 1) {
    ax = 1 / ax;
    inv = 1;
  }
  /* atan(x) = 2*atan(x/(1+sqrt(1+x^2))): halve until |x| <= 0.25 */
  int k = 0;
  while (ax > 0.25) {
    ax = ax / (1 + sqrt(1 + ax * ax));
    k++;
  }
  double x2 = ax * ax;
  double p = 1.0 / 17.0;
  p = -1.0 / 15.0 + x2 * p;
  p = 1.0 / 13.0 + x2 * p;
  p = -1.0 / 11.0 + x2 * p;
  p = 1.0 / 9.0 + x2 * p;
  p = -1.0 / 7.0 + x2 * p;
  p = 1.0 / 5.0 + x2 * p;
  p = -1.0 / 3.0 + x2 * p;
  p = 1.0 + x2 * p;
  double r = ax * p;
  while (k--)
    r *= 2;
  if (inv)
    r = kHalfPi - r;
  return neg ? -r : r;
}

double atan2(double y, double x) {
  if (x == 0) {
    if (y == 0)
      return signbit(x) ? kPi : 0; /* atan2(+-0, -0) = +-pi */
    return y > 0 ? kHalfPi : -kHalfPi;
  }
  if (x > 0)
    return atan(y / x);
  if (y >= 0)
    return atan(y / x) + kPi;
  return atan(y / x) - kPi;
}

double asin(double x) {
  if (x != x || d_fabs(x) > 1)
    return kNaN;
  if (x == 1)
    return kHalfPi;
  if (x == -1)
    return -kHalfPi;
  return atan(x / sqrt(1 - x * x));
}
double acos(double x) {
  if (x != x || d_fabs(x) > 1)
    return kNaN;
  return kHalfPi - asin(x);
}

double sinh(double x) {
  if (!isfinite(x))
    return x;
  double e = exp(d_fabs(x));
  double r = 0.5 * (e - 1.0 / e);
  return x < 0 ? -r : r;
}
double cosh(double x) {
  if (!isfinite(x))
    return d_fabs(x);
  double e = exp(d_fabs(x));
  return 0.5 * (e + 1.0 / e);
}
double tanh(double x) {
  if (!isfinite(x))
    return x > 0 ? 1.0 : -1.0;
  double e = exp(2 * d_fabs(x));
  double r = (e - 1) / (e + 1);
  return x < 0 ? -r : r;
}
double acosh(double x) {
  if (x < 1)
    return x == 1 ? 0 : kNaN;
  return log(x + sqrt(x - 1) * sqrt(x + 1));
}
double asinh(double x) {
  double ax = d_fabs(x);
  double r = log(ax + sqrt(ax * ax + 1));
  return x < 0 ? -r : r;
}
double atanh(double x) {
  if (d_fabs(x) >= 1)
    return d_fabs(x) == 1 ? copysign(kInf, x) : kNaN;
  return 0.5 * log1p(2 * x / (1 - x));
}

double hypot(double x, double y) {
  double ax = d_fabs(x), ay = d_fabs(y);
  if (ax < ay) {
    double t = ax;
    ax = ay;
    ay = t;
  }
  if (ax == 0)
    return 0;
  if (!isfinite(ax))
    return ax;
  double r = ay / ax;
  return ax * sqrt(1 + r * r);
}

double cbrt(double x) {
  if (x == 0 || !isfinite(x))
    return x;
  double ax = d_fabs(x);
  /* initial guess from the exponent, then Newton: y = (2y + x/y^2)/3 */
  int e;
  frexp(ax, &e);
  double y = scalbn(1.0, (e + 2) / 3 - 1); /* rough */
  for (int i = 0; i < 5; i++)
    y = (2 * y + ax / (y * y)) / 3;
  return x < 0 ? -y : y;
}

double pow(double x, double y) {
  if (y != y)
    return y;
  if (y == 0)
    return 1.0;
  if (x != x)
    return x;
  if (x == 1 || y == 1)
    return x;
  if (x == 0) {
    if (y < 0)
      return copysign(kInf, x);
    return copysign(0.0, x);
  }
  int yodd = 0;
  if (x < 0) {
    double t = d_trunc(y);
    if (y != t)
      return kNaN;
    yodd = (int)(((long long)t) & 1);
    x = -x;
  }
  double r = exp(y * log(x));
  return yodd ? -r : r;
}

} /* extern "C" */
