#ifdef __cplusplus
extern "C" {
#endif
#pragma once
double floor(double);
double ceil(double);
double fabs(double);
double pow(double, double);
double fmod(double, double);
double sqrt(double);
double sin(double);
double cos(double);
double tan(double);
double atan(double);
double atan2(double, double);
double exp(double);
double log(double);
double log2(double);
double log10(double);
double cosh(double);
double sinh(double);
double tanh(double);
double asin(double);
double acos(double);
double expm1(double);
double log1p(double);
double trunc(double);
double round(double);
double copysign(double, double);
#define NAN (0.0 / 0.0)
#define INFINITY (1.0 / 0.0)
#define HUGE_VAL (1.0 / 0.0)
#define M_PI 3.14159265358979323846
int isnan(double);
int isinf(double);
int isfinite(double);
double frexp(double, int *);
double ldexp(double, int);
double scalbn(double, int);
long lrint(double);
long long llrint(double);
int signbit(double);
double modf(double, double *);
double hypot(double, double);
double cbrt(double);
double acosh(double);
double asinh(double);
double atanh(double);
#ifdef __cplusplus
}
#endif
