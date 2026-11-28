/*
 *	BOOK.C
 *	Tom Kerrigan's Simple Chess Program (TSCP)
 *
 *	Copyright 1997 Tom Kerrigan
 */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "defs.h"
#include "data.h"
#include "protos.h"
#include "embedded_book.h"

static int book_available = 0;

void open_book(void)
{
	srand(12345);
	book_available = 1;
}

void close_book(void)
{
	book_available = 0;
}

BOOL book_match(char *s1, char *s2)
{
	int i;
	for (i = 0; i < (signed int)strlen(s1); ++i)
		if (s2[i] == '\0' || s2[i] != s1[i])
			return FALSE;
	return TRUE;
}

int book_move(void)
{
	char line[256];
	char book_line[256];
	int i, j, m;
	int move[50];
	int count[50];
	int moves = 0;
	int total_count = 0;
	const char *p;

	if (!book_available || hply > 25)
		return -1;

	first_move[0] = 0; gen(); line[0] = '\0';
	j = 0;
	for (i = 0; i < hply; ++i)
		j += sprintf(line + j, "%s ", move_str(hist_dat[i].m.b));

	p = book_data;
	while (*p) {
		int len = 0;
		while (p[len] && p[len] != '\n' && len < 255) {
			book_line[len] = p[len];
			len++;
		}
		book_line[len] = '\0';
		if (p[len] == '\n') len++;
		p += len;

		if (book_match(line, book_line)) {
			m = parse_move(&book_line[strlen(line)]);
			if (m == -1)
				continue;
			m = gen_dat[m].m.u;

			for (j = 0; j < moves; ++j) {
				if (move[j] == m) {
					++count[j];
					break;
				}
			}
			if (j == moves) {
				move[moves] = m;
				count[moves] = 1;
				++moves;
			}
			++total_count;
		}
	}

	if (moves == 0)
		return -1;

	j = rand() % total_count;
	for (i = 0; i < moves; ++i) {
		j -= count[i];
		if (j < 0)
			return move[i];
	}
	return -1;
}
