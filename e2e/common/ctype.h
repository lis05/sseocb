#pragma once

#ifndef isascii
#define isascii(c) (((unsigned int)(c)) < 128)
#endif

int isspace(char c);

int isdigit(char c);
int isalpha(char c);
int isalnum(char c);
int isupper(char c);
int islower(char c);
int iscntrl(int c);
int isgraph(int c);
int ispunct(int c);
int isxdigit(int c);
int tolower(int c);
int toupper(int c);

