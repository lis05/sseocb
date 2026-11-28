#pragma once

double fabs(double x);
double floor(double x);
double ceil(double x);
double sqrt(double x);
double pow(double base, double exp);
double sin(double x);
double cos(double x);
double tan(double x);
double asin(double x);
double acos(double x);
double atan(double x);
double exp(double x);
double log(double x);
double fmod(double x, double y);
double atan2(double y, double x);
double sinh(double x);
double cosh(double x);
double tanh(double x);
double round(double x);
double log10(double x);
double log2(double x);
double modf(double x, double *iptr);
double frexp(double x, int *exp);
double ldexp(double x, int exp);

#define HUGE_VAL __builtin_huge_val()


#define isnan(x) ((x) != (x))
#define isinf(x) (__builtin_isinf(x))
