#include "arith.h"

unsigned int udivmod(unsigned int n, unsigned int d, unsigned int *rem) {
    if (d == 0) {
        if (rem) {
            *rem = 0;
        }
        return 0;
    }
    unsigned int q = 0;
    unsigned int r = 0;
    for (int i = 31; i >= 0; i--) {
        r = (r << 1) | ((n >> i) & 1);
        if (r >= d) {
            r -= d;
            q |= (1u << i);
        }
    }
    if (rem) {
        *rem = r;
    }
    return q;
}

unsigned int __mulsi3(unsigned int a, unsigned int b) {
    unsigned int res = 0;
    while (b > 0) {
        if (b & 1) {
            res += a;
        }
        a <<= 1;
        b >>= 1;
    }
    return res;
}

unsigned int __udivsi3(unsigned int n, unsigned int d) {
    return udivmod(n, d, 0);
}

int __divsi3(int a, int b) {
    int neg = 0;
    if (a < 0) {
        a = -a;
        neg = !neg;
    }
    if (b < 0) {
        b = -b;
        neg = !neg;
    }
    int res = (int)udivmod((unsigned int)a, (unsigned int)b, 0);
    return neg ? -res : res;
}

int __modsi3(int a, int b) {
    int neg = (a < 0);
    if (a < 0) {
        a = -a;
    }
    if (b < 0) {
        b = -b;
    }
    unsigned int rem = 0;
    udivmod((unsigned int)a, (unsigned int)b, &rem);
    return neg ? -(int)rem : (int)rem;
}

unsigned int __umodsi3(unsigned int a, unsigned int b) {
    unsigned int rem = 0;
    udivmod(a, b, &rem);
    return rem;
}

long long __muldi3(long long a, long long b) {
    unsigned long long res = 0;
    unsigned long long ub = (unsigned long long)b;
    unsigned long long ua = (unsigned long long)a;
    while (ub > 0) {
        if (ub & 1) {
            res += ua;
        }
        ua <<= 1;
        ub >>= 1;
    }
    return (long long)res;
}

unsigned long long __udivdi3(unsigned long long n, unsigned long long d) {
    if (d == 0) return 0;
    unsigned long long q = 0;
    unsigned long long r = 0;
    for (int i = 63; i >= 0; i--) {
        r = (r << 1) | ((n >> i) & 1);
        if (r >= d) {
            r -= d;
            q |= (1ULL << i);
        }
    }
    return q;
}

unsigned long long __umoddi3(unsigned long long n, unsigned long long d) {
    if (d == 0) return 0;
    unsigned long long r = 0;
    for (int i = 63; i >= 0; i--) {
        r = (r << 1) | ((n >> i) & 1);
        if (r >= d) {
            r -= d;
        }
    }
    return r;
}

long long __divdi3(long long a, long long b) {
    int neg = 0;
    if (a < 0) { a = -a; neg = !neg; }
    if (b < 0) { b = -b; neg = !neg; }
    long long res = (long long)__udivdi3((unsigned long long)a, (unsigned long long)b);
    return neg ? -res : res;
}

long long __moddi3(long long a, long long b) {
    int neg = (a < 0);
    if (a < 0) a = -a;
    if (b < 0) b = -b;
    long long res = (long long)__umoddi3((unsigned long long)a, (unsigned long long)b);
    return neg ? -res : res;
}

typedef union {
    unsigned long long all;
    struct {
        unsigned int low;
        unsigned int high;
    } s;
} u64_parts_t;

unsigned long long __ashldi3(unsigned long long a, int b) {
    if (b <= 0) return a;
    if (b >= 64) return 0;
    u64_parts_t u = { .all = a };
    if (b >= 32) {
        u.s.high = u.s.low << (b - 32);
        u.s.low = 0;
    } else {
        u.s.high = (u.s.high << b) | (u.s.low >> (32 - b));
        u.s.low = u.s.low << b;
    }
    return u.all;
}

unsigned long long __lshrdi3(unsigned long long a, int b) {
    if (b <= 0) return a;
    if (b >= 64) return 0;
    u64_parts_t u = { .all = a };
    if (b >= 32) {
        u.s.low = u.s.high >> (b - 32);
        u.s.high = 0;
    } else {
        u.s.low = (u.s.low >> b) | (u.s.high << (32 - b));
        u.s.high = u.s.high >> b;
    }
    return u.all;
}

long long __ashrdi3(long long a, int b) {
    if (b <= 0) return a;
    if (b >= 64) return (a < 0) ? -1LL : 0LL;
    typedef union {
        long long all;
        struct {
            unsigned int low;
            int high;
        } s;
    } i64_parts_t;
    i64_parts_t u = { .all = a };
    if (b >= 32) {
        u.s.low = (unsigned int)(u.s.high >> (b - 32));
        u.s.high = u.s.high >> 31;
    } else {
        u.s.low = (u.s.low >> b) | ((unsigned int)u.s.high << (32 - b));
        u.s.high = u.s.high >> b;
    }
    return u.all;
}

// Float stubs
int __fixsfsi(float a) { (void)a; return 0; }
unsigned int __fixunssfsi(float a) { (void)a; return 0; }
float __floatsisf(int a) { (void)a; return 0.0f; }
float __floatunsisf(unsigned int a) { (void)a; return 0.0f; }
int __eqsf2(float a, float b) { (void)a; (void)b; return 0; }
int __nesf2(float a, float b) { (void)a; (void)b; return 0; }
int __ltsf2(float a, float b) { (void)a; (void)b; return 0; }
int __lesf2(float a, float b) { (void)a; (void)b; return 0; }
int __gtsf2(float a, float b) { (void)a; (void)b; return 0; }
int __gesf2(float a, float b) { (void)a; (void)b; return 0; }
float __addsf3(float a, float b) { (void)a; (void)b; return 0.0f; }
float __subsf3(float a, float b) { (void)a; (void)b; return 0.0f; }
float __mulsf3(float a, float b) { (void)a; (void)b; return 0.0f; }
float __divsf3(float a, float b) { (void)a; (void)b; return 0.0f; }
float __negsf2(float a) { (void)a; return 0.0f; }
int __unordsf2(float a, float b) { (void)a; (void)b; return 0; }

double __extendsfdf2(float a) { (void)a; return 0.0; }
float __truncdfsf2(double a) { (void)a; return 0.0f; }

double __floatdidf(long long a) { (void)a; return 0.0; }
long long __fixdfdi(double a) { (void)a; return 0LL; }

int __fixdfsi(double a) { (void)a; return 0; }

unsigned int __fixunsdfsi(double a) { (void)a; return 0; }
double __floatsidf(int a) { (void)a; return 0.0; }
double __floatunsidf(unsigned int a) { (void)a; return 0.0; }
int __unorddf2(double a, double b) { (void)a; (void)b; return 0; }
int __eqdf2(double a, double b) { (void)a; (void)b; return 0; }
int __nedf2(double a, double b) { (void)a; (void)b; return 0; }
int __ltdf2(double a, double b) { (void)a; (void)b; return 0; }
int __ledf2(double a, double b) { (void)a; (void)b; return 0; }
int __gtdf2(double a, double b) { (void)a; (void)b; return 0; }
int __gedf2(double a, double b) { (void)a; (void)b; return 0; }
double __adddf3(double a, double b) { (void)a; (void)b; return 0.0; }
double __subdf3(double a, double b) { (void)a; (void)b; return 0.0; }
double __muldf3(double a, double b) { (void)a; (void)b; return 0.0; }
double __divdf3(double a, double b) { (void)a; (void)b; return 0.0; }
double __negdf2(double a) { (void)a; return 0.0; }
