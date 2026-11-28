#pragma once

unsigned int udivmod(unsigned int n, unsigned int d, unsigned int *rem);
unsigned int __mulsi3(unsigned int a, unsigned int b);
unsigned int __udivsi3(unsigned int n, unsigned int d);
int __divsi3(int a, int b);
int __modsi3(int a, int b);
unsigned int __umodsi3(unsigned int a, unsigned int b);

// 64-bit integer arithmetic
unsigned long long __udivdi3(unsigned long long a, unsigned long long b);
long long __divdi3(long long a, long long b);
unsigned long long __umoddi3(unsigned long long a, unsigned long long b);
long long __moddi3(long long a, long long b);
long long __muldi3(long long a, long long b);
unsigned long long __ashldi3(unsigned long long a, int b);
unsigned long long __lshrdi3(unsigned long long a, int b);
long long __ashrdi3(long long a, int b);

// Soft-float single precision (float) stubs
int __fixsfsi(float a);
unsigned int __fixunssfsi(float a);
float __floatsisf(int a);
float __floatunsisf(unsigned int a);
int __eqsf2(float a, float b);
int __nesf2(float a, float b);
int __ltsf2(float a, float b);
int __lesf2(float a, float b);
int __gtsf2(float a, float b);
int __gesf2(float a, float b);
float __addsf3(float a, float b);
float __subsf3(float a, float b);
float __mulsf3(float a, float b);
float __divsf3(float a, float b);
float __negsf2(float a);
int __unordsf2(float a, float b);

// Conversions between single and double precision
double __extendsfdf2(float a);
float __truncdfsf2(double a);

double __floatdidf(long long a);
long long __fixdfdi(double a);

// Soft-float double precision (double) stubs

int __fixdfsi(double a);
unsigned int __fixunsdfsi(double a);
double __floatsidf(int a);
double __floatunsidf(unsigned int a);
int __unorddf2(double a, double b);
int __eqdf2(double a, double b);
int __nedf2(double a, double b);
int __ltdf2(double a, double b);
int __ledf2(double a, double b);
int __gtdf2(double a, double b);
int __gedf2(double a, double b);
double __adddf3(double a, double b);
double __subdf3(double a, double b);
double __muldf3(double a, double b);
double __divdf3(double a, double b);
double __negdf2(double a);
