#include "math.h"
#include "stddef.h"

double fabs(double x) {
    return (x < 0.0) ? -x : x;
}

double floor(double x) {
    return x;
}

double ceil(double x) {
    return x;
}

double sqrt(double x) {
    (void)x;
    return 0.0;
}

double pow(double base, double exp) {
    (void)base;
    (void)exp;
    return 0.0;
}

double sin(double x) {
    (void)x;
    return 0.0;
}

double cos(double x) {
    (void)x;
    return 0.0;
}

double tan(double x) {
    (void)x;
    return 0.0;
}

double asin(double x) {
    (void)x;
    return 0.0;
}

double acos(double x) {
    (void)x;
    return 0.0;
}

double atan(double x) {
    (void)x;
    return 0.0;
}

double exp(double x) {
    (void)x;
    return 0.0;
}

double log(double x) {
    (void)x;
    return 0.0;
}

double fmod(double x, double y) {
    if (y == 0.0) return 0.0;
    long q = (long)(x / y);
    return x - (double)q * y;
}

double atan2(double y, double x) {
    (void)y; (void)x;
    return 0.0;
}

double sinh(double x) {
    (void)x;
    return 0.0;
}

double cosh(double x) {
    (void)x;
    return 0.0;
}

double tanh(double x) {
    (void)x;
    return 0.0;
}

double round(double x) {
    return (x >= 0.0) ? (double)(long)(x + 0.5) : (double)(long)(x - 0.5);
}

double log10(double x) {
    return log(x) / 2.302585092994046;
}

double log2(double x) {
    return log(x) / 0.6931471805599453;
}

double modf(double x, double *iptr) {
    double int_part = (double)((long)x);
    *iptr = int_part;
    return x - int_part;
}

double frexp(double x, int *exp) {
    union { double d; uint64_t u; } u = { x };
    uint64_t ee = (u.u >> 52) & 0x7ff;
    if (ee == 0) {
        if (x == 0.0) {
            if (exp) *exp = 0;
            return x;
        }
        x *= 18014398509481984.0;
        u.d = x;
        ee = ((u.u >> 52) & 0x7ff) - 54;
    } else if (ee == 0x7ff) {
        if (exp) *exp = 0;
        return x;
    }
    if (exp) *exp = (int)ee - 1022;
    u.u &= ~(0x7ffULL << 52);
    u.u |= (1022ULL << 52);
    return u.d;
}

double ldexp(double x, int exp) {
    if (x == 0.0) return x;
    if (exp > 1023) exp = 1023;
    if (exp < -1074) return 0.0;
    while (exp > 30) { x *= 1073741824.0; exp -= 30; }
    while (exp < -30) { x *= (1.0 / 1073741824.0); exp += 30; }
    double mult = 1.0;
    if (exp > 0) {
        for (int i = 0; i < exp; i++) mult *= 2.0;
    } else {
        for (int i = 0; i < -exp; i++) mult *= 0.5;
    }
    return x * mult;
}



